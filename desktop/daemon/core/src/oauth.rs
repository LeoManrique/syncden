//! The Google OAuth PKCE loopback login flow: bind a loopback callback, open
//! the browser at the authorization URL, wait for the redirect, and exchange
//! the code for an `id_token` carrying the relay's nonce. The endpoints and the
//! browser opener come from [`AuthConfig`] and default to Google's.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::response::Html;
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use tokio::sync::{Notify, oneshot};

use crate::config::AuthConfig;

/// The OAuth scope.
const SCOPE: &str = "openid email profile";
/// How long the loopback waits for the browser redirect before giving up.
use syncden_ipc_contract::auth::LOGIN_FLOW_TIMEOUT as LOGIN_TIMEOUT;

/// What one sign-in asks Google for: an ID token for the desktop OAuth client
/// (both credentials come from the relay's `/api/v1/auth/config`), carrying
/// the relay's single-use sign-in nonce.
#[derive(Clone)]
pub struct SignInRequest {
    /// The Google desktop OAuth client id.
    pub client_id: String,
    /// The Google desktop OAuth client secret, which the code exchange
    /// requires (RFC 8252 permits a native client to hold it).
    pub client_secret: String,
    /// The relay nonce the ID token must carry as its `nonce` claim.
    pub nonce: String,
}

/// Prints the client id only: the secret and the nonce stay out of logs.
impl std::fmt::Debug for SignInRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInRequest")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// Typed errors of the OAuth flow.
#[derive(Debug, thiserror::Error)]
pub enum OAuthError {
    /// Binding the loopback callback listener failed.
    #[error("bind loopback callback server: {0}")]
    Bind(#[source] std::io::Error),

    /// No redirect arrived within [`LOGIN_TIMEOUT`].
    #[error("login timed out after 5 minutes")]
    Timeout,

    /// The attempt was cancelled before the redirect; the login handler
    /// answers `cancelled: true`.
    #[error("login cancelled")]
    Cancelled,

    /// The redirect carried an `error=` param or no `code`.
    #[error("login failed: {0}")]
    Callback(String),

    /// The token exchange's HTTP client could not be built.
    #[error("token exchange client: {0}")]
    Client(#[source] crate::relay::RelayError),

    /// A transport error talking to the token endpoint.
    #[error("token exchange transport: {0}")]
    Http(#[source] reqwest::Error),

    /// The token endpoint returned a non-2xx (`error`/`error_description`).
    #[error("token exchange failed (status {status}): {code} {description}")]
    Exchange {
        /// The HTTP status.
        status: u16,
        /// Google's `error` code (e.g. `invalid_grant`).
        code: String,
        /// Google's `error_description`.
        description: String,
    },

    /// The token response failed to parse.
    #[error("decode token response: {0}")]
    Decode(#[source] serde_json::Error),

    /// The token response carried no `id_token`.
    #[error("the token response carried no id_token")]
    NoIdToken,

    /// The authorization URL could not be built from the configured base.
    #[error("build auth url: {0}")]
    AuthUrl(String),
}

/// How long the flow waits for the loopback server's graceful shutdown before
/// aborting it, so a half-open connection cannot hold the login slot.
const SERVER_STOP_BOUND: Duration = Duration::from_secs(2);

/// Stop the loopback server: signal the graceful shutdown, wait a bounded time
/// for in-flight connections, then abort the task and await the abort.
async fn stop_server(shutdown: &Notify, mut server: tokio::task::JoinHandle<()>) {
    shutdown.notify_one();
    if tokio::time::timeout(SERVER_STOP_BOUND, &mut server)
        .await
        .is_err()
    {
        tracing::debug!("oauth: loopback server held by an unfinished connection; aborting it");
        server.abort();
        let _ = server.await;
    }
}

/// The cancellation handle of one login attempt, shared by clones. Tripping it
/// ends the redirect wait and shuts the loopback server down.
#[derive(Clone, Debug, Default)]
pub struct LoginCancel {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl LoginCancel {
    /// Trip the handle: every current and future [`Self::cancelled`] resolves.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Whether `other` is a clone of this handle (the same attempt).
    #[must_use]
    pub fn same_attempt(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }

    /// Resolve once cancelled (at once if already). The `Notified` is armed
    /// before the flag is read, so a racing `cancel` is never missed.
    pub async fn cancelled(&self) {
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// Run the production login flow against the endpoints and browser opener in
/// `auth`. `on_auth_url` fires with the authorization URL right before the
/// browser opens; `cancel` ends the redirect wait early. Returns the Google
/// `id_token` on success.
pub async fn run_login_flow(
    request: &SignInRequest,
    auth: &AuthConfig,
    cancel: &LoginCancel,
    on_auth_url: impl FnOnce(&str),
) -> Result<String, OAuthError> {
    run_login_flow_with(
        request,
        &auth.google_auth_url,
        &auth.google_token_url,
        LOGIN_TIMEOUT,
        |url| open_browser(auth.browser_cmd.as_deref(), url),
        cancel,
        on_auth_url,
    )
    .await
}

/// The core of [`run_login_flow`], with the endpoints, the callback timeout and
/// the browser opener as arguments. A failed browser open is not fatal: the
/// flow keeps waiting for the redirect until `timeout` or `cancel`.
pub async fn run_login_flow_with<F>(
    request: &SignInRequest,
    auth_base: &str,
    token_url: &str,
    timeout: Duration,
    open_browser: F,
    cancel: &LoginCancel,
    on_auth_url: impl FnOnce(&str),
) -> Result<String, OAuthError>
where
    F: FnOnce(&str) -> std::io::Result<()>,
{
    if cancel.is_cancelled() {
        return Err(OAuthError::Cancelled);
    }
    let pkce = Pkce::generate();
    // Built first, so a client that cannot be built fails the flow at once.
    let http = crate::relay::client::build_http().map_err(OAuthError::Client)?;

    // 1) Bind the ephemeral loopback callback server.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(OAuthError::Bind)?;
    let port = listener.local_addr().map_err(OAuthError::Bind)?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (code_tx, code_rx) = oneshot::channel::<Result<String, String>>();
    let shutdown = Arc::new(Notify::new());
    let state = CallbackState {
        sender: Arc::new(StdMutex::new(Some(code_tx))),
        shutdown: Arc::clone(&shutdown),
    };
    let app = Router::new()
        .route("/callback", get(callback_handler))
        .with_state(state);
    // The server stops on the redirect's notify or on cancellation.
    let serve_shutdown = Arc::clone(&shutdown);
    let serve_cancel = cancel.clone();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                tokio::select! {
                    () = serve_shutdown.notified() => {}
                    () = serve_cancel.cancelled() => {}
                }
            })
            .await;
    });

    // 2) Build the authorization URL, hand it to the client, open the browser.
    let auth_url = build_auth_url(auth_base, request, &redirect_uri, &pkce.challenge)?;
    if cancel.is_cancelled() {
        // Cancelled during the bind: announce nothing, open nothing.
        stop_server(&shutdown, server).await;
        return Err(OAuthError::Cancelled);
    }
    on_auth_url(&auth_url);
    tracing::info!(
        port,
        "oauth: callback server listening; opening browser for Google sign-in"
    );
    if let Err(e) = open_browser(&auth_url) {
        // Non-fatal: the client holds the URL as its fallback link.
        tracing::warn!(error = %e, "oauth: could not open the browser; waiting for the user to open the login URL");
    }

    // 3) Wait for the redirect (bounded, cancellable), then stop the server.
    // A cancel also closes the channel, so a closed channel under a tripped
    // handle reads as the cancel.
    let cancelled = cancel.cancelled();
    tokio::pin!(cancelled);
    let waited = tokio::select! {
        biased;
        () = &mut cancelled => Err(OAuthError::Cancelled),
        outcome = tokio::time::timeout(timeout, code_rx) => match outcome {
            Ok(Ok(Ok(code))) => Ok(code),
            Ok(Ok(Err(msg))) => Err(OAuthError::Callback(msg)),
            Ok(Err(_recv)) if cancel.is_cancelled() => Err(OAuthError::Cancelled),
            // The sender dropped without sending: a failed callback.
            Ok(Err(_recv)) => Err(OAuthError::Callback("callback channel closed".to_owned())),
            Err(_elapsed) => Err(OAuthError::Timeout),
        },
    };
    stop_server(&shutdown, server).await;
    let code = waited?;
    if cancel.is_cancelled() {
        // The cancel wins over a redirect until the token exchange starts.
        return Err(OAuthError::Cancelled);
    }
    tracing::debug!("oauth: redirect received; exchanging authorization code");

    // 4) Exchange the code for the ID token.
    let tokens = exchange_code(
        &http,
        token_url,
        request,
        &code,
        &redirect_uri,
        &pkce.verifier,
    )
    .await?;
    if tokens.id_token.is_empty() {
        return Err(OAuthError::NoIdToken);
    }
    tracing::info!("oauth: token exchange complete");
    Ok(tokens.id_token)
}

/// A PKCE verifier/challenge pair (RFC 7636, S256).
struct Pkce {
    /// The high-entropy verifier (43-char base64url of 32 random bytes).
    verifier: String,
    /// `base64url(SHA256(verifier))`.
    challenge: String,
}

impl Pkce {
    /// Generate a fresh pair. The 32 verifier bytes come from two v4 UUIDs,
    /// drawn from the OS CSPRNG.
    fn generate() -> Self {
        let mut bytes = [0u8; 32];
        bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest);
        Self {
            verifier,
            challenge,
        }
    }
}

/// Build the Google authorization URL from raw params. It asks for no Google
/// refresh token and always shows the account chooser.
fn build_auth_url(
    auth_base: &str,
    request: &SignInRequest,
    redirect_uri: &str,
    challenge: &str,
) -> Result<String, OAuthError> {
    let url = reqwest::Url::parse_with_params(
        auth_base,
        &[
            ("client_id", request.client_id.as_str()),
            ("redirect_uri", redirect_uri),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("nonce", request.nonce.as_str()),
            ("prompt", "select_account"),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .map_err(|e| OAuthError::AuthUrl(e.to_string()))?;
    Ok(url.into())
}

/// The single-use sender that delivers the captured `code` (or an error message)
/// from the loopback handler back to the waiting flow.
type CodeSender = Arc<StdMutex<Option<oneshot::Sender<Result<String, String>>>>>;

/// The shared callback state: the single-use code sender + the server-shutdown
/// signal. `Clone` (Arc-internals) so axum can hand it to the handler.
#[derive(Clone)]
struct CallbackState {
    sender: CodeSender,
    shutdown: Arc<Notify>,
}

/// `?code=&error=` on the loopback redirect (both default-empty so a bare hit
/// still deserializes).
#[derive(Debug, Default, Deserialize)]
struct CallbackParams {
    #[serde(default)]
    code: String,
    #[serde(default)]
    error: String,
}

/// The loopback `GET /callback` handler: capture the `code` (or `error`), signal
/// the waiting flow + the server shutdown, and return an auto-closing HTML page.
async fn callback_handler(
    State(state): State<CallbackState>,
    Query(params): Query<CallbackParams>,
) -> Html<String> {
    let result = if !params.error.is_empty() {
        Err(params.error.clone())
    } else if params.code.is_empty() {
        Err("no authorization code received".to_owned())
    } else {
        Ok(params.code.clone())
    };
    let ok = result.is_ok();
    if let Ok(mut guard) = state.sender.lock()
        && let Some(tx) = guard.take()
    {
        let _ = tx.send(result);
    }
    state.shutdown.notify_one();
    Html(callback_html(ok))
}

/// The auto-closing browser page shown after the redirect.
fn callback_html(ok: bool) -> String {
    let (title, body) = if ok {
        (
            "Login Successful",
            "You can return to Syncden. This tab will close automatically.",
        )
    } else {
        (
            "Login Failed",
            "Something went wrong. You can close this tab.",
        )
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
<body style=\"font-family:sans-serif;text-align:center;padding-top:3rem\">\
<h2>{title}</h2><p>{body}</p>\
<script>setTimeout(function(){{window.close()}},1500)</script></body></html>"
    )
}

/// The Google `/token` success body (the subset the daemon reads).
#[derive(Debug, Default, Deserialize)]
struct GoogleTokenResponse {
    #[serde(default)]
    id_token: String,
}

/// The Google `/token` error body.
#[derive(Debug, Default, Deserialize)]
struct GoogleErrorResponse {
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_description: String,
}

/// POST the authorization code to the token endpoint (form-encoded), returning
/// the parsed token response.
async fn exchange_code(
    http: &reqwest::Client,
    token_url: &str,
    request: &SignInRequest,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<GoogleTokenResponse, OAuthError> {
    let body = form_encode(&[
        ("client_id", request.client_id.as_str()),
        ("client_secret", request.client_secret.as_str()),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("grant_type", "authorization_code"),
        ("code_verifier", verifier),
    ]);
    let resp = http
        .post(token_url)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(body)
        .send()
        .await
        .map_err(OAuthError::Http)?;
    let status = resp.status();
    let text = resp.text().await.map_err(OAuthError::Http)?;
    if !status.is_success() {
        let err: GoogleErrorResponse = serde_json::from_str(&text).unwrap_or_default();
        return Err(OAuthError::Exchange {
            status: status.as_u16(),
            code: err.error,
            description: err.error_description,
        });
    }
    serde_json::from_str(&text).map_err(OAuthError::Decode)
}

/// Encode `pairs` as an `application/x-www-form-urlencoded` body: every byte
/// outside the RFC 3986 unreserved set, spaces included, becomes `%XX`.
fn form_encode(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        percent_encode_into(&mut out, k);
        out.push('=');
        percent_encode_into(&mut out, v);
    }
    out
}

/// Percent-encode `s` into `out` (unreserved set passes through; the rest as
/// `%XX`). Writing to a `String` is infallible; the `write!` Result is discarded.
fn percent_encode_into(out: &mut String, s: &str) {
    use std::fmt::Write as _;
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            other => {
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
}

/// Open `url` in the browser: through `custom_cmd` when the host configured
/// one (run as `<prog> <args...> <url>`), else the per-OS default (`open` /
/// `xdg-open` / `rundll32`). Spawned detached, never blocking.
pub(crate) fn open_browser(custom_cmd: Option<&str>, url: &str) -> std::io::Result<()> {
    use std::process::Command;
    if let Some(custom) = custom_cmd {
        let mut parts = custom.split_whitespace();
        let prog = parts.next().unwrap_or(custom);
        let mut cmd = Command::new(prog);
        for arg in parts {
            cmd.arg(arg);
        }
        cmd.arg(url);
        return cmd.spawn().map(|_| ());
    }
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(target_os = "windows") {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any authorization endpoint: the synthetic browsers here never open it.
    const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";

    /// A sign-in for `client_id` carrying `nonce`.
    fn request(client_id: &str, nonce: &str) -> SignInRequest {
        SignInRequest {
            client_id: client_id.to_owned(),
            client_secret: "secret".to_owned(),
            nonce: nonce.to_owned(),
        }
    }

    #[test]
    fn pkce_verifier_is_43_char_base64url_and_challenge_matches() {
        let p = Pkce::generate();
        // 32 bytes base64url-no-pad => 43 chars.
        assert_eq!(p.verifier.len(), 43, "verifier should be 43 chars");
        assert!(
            p.verifier
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "verifier must be base64url"
        );
        // challenge == base64url(SHA256(verifier))
        let want = URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes()));
        assert_eq!(p.challenge, want);
    }

    #[test]
    fn pkce_pairs_are_unique() {
        let a = Pkce::generate();
        let b = Pkce::generate();
        assert_ne!(a.verifier, b.verifier, "verifiers must be random");
    }

    #[test]
    fn auth_url_carries_all_required_params() {
        let u = build_auth_url(
            AUTH_URL,
            &request("client-123", "relay-nonce"),
            "http://127.0.0.1:5000/callback",
            "CHALLENGE",
        )
        .unwrap();
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(u.contains("client_id=client-123"));
        assert!(u.contains("response_type=code"));
        assert!(u.contains("code_challenge=CHALLENGE"));
        assert!(u.contains("code_challenge_method=S256"));
        assert!(u.contains("nonce=relay-nonce"));
        assert!(u.contains("prompt=select_account"));
        assert!(
            !u.contains("access_type"),
            "no Google refresh token is asked for"
        );
        assert!(
            !u.contains("client_secret"),
            "the secret never leaves in the URL"
        );
        // scope "openid email profile", spaces percent-encoded.
        assert!(
            u.contains("scope=openid+email+profile")
                || u.contains("scope=openid%20email%20profile")
        );
        // redirect_uri percent-encoded.
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2Fcallback"));
    }

    #[test]
    fn auth_url_respects_override_base() {
        let u = build_auth_url(
            "http://127.0.0.1:9/authz",
            &request("c", "n"),
            "http://127.0.0.1:1/callback",
            "x",
        )
        .unwrap();
        assert!(u.starts_with("http://127.0.0.1:9/authz?"));
    }

    /// Build an unsigned JWT (`alg: none`, dummy signature).
    fn unsigned_jwt(payload: &serde_json::Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
        let body = URL_SAFE_NO_PAD.encode(serde_json::to_vec(payload).unwrap());
        let sig = URL_SAFE_NO_PAD.encode(b"e2e-unsigned");
        format!("{header}.{body}.{sig}")
    }

    /// The unsigned ID token the mock Google mints.
    fn minted_id_token() -> String {
        unsigned_jwt(&serde_json::json!({
            "sub": "user-1",
            "email": "flow@example.com",
            "nonce": "relay-nonce",
            "exp": 9_999_999_999i64,
        }))
    }

    /// Full in-process flow: a mock token server + a synthetic "browser" that
    /// fires the redirect at the loopback, from bind to token exchange.
    #[tokio::test]
    async fn run_login_flow_with_drives_full_pkce_loopback() {
        // 1) Mock Google /token: returns a minted unsigned id_token.
        let token_router = Router::new().route(
            "/token",
            axum::routing::post(|| async {
                Html(format!(
                    r#"{{"id_token":"{}","access_token":"at","expires_in":3600,"token_type":"Bearer"}}"#,
                    minted_id_token()
                ))
            }),
        );
        let token_listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let token_url = format!("http://{}/token", token_listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(token_listener, token_router).await;
        });

        // 2) The synthetic browser: parse redirect_uri out of the auth URL and
        //    fire the loopback callback with a code (simulating Google's redirect
        //    after consent).
        let open = |auth_url: &str| -> std::io::Result<()> {
            let url = reqwest::Url::parse(auth_url).unwrap();
            let redirect = url
                .query_pairs()
                .find(|(k, _)| k == "redirect_uri")
                .map(|(_, v)| v.into_owned())
                .unwrap();
            tokio::spawn(async move {
                let client = crate::tls::http_client_builder().build().unwrap();
                let _ = client
                    .get(format!("{redirect}?code=MOCK_CODE"))
                    .send()
                    .await;
            });
            Ok(())
        };

        let id_token = run_login_flow_with(
            &request("client-id", "relay-nonce"),
            AUTH_URL, // never fetched by the synthetic browser
            &token_url,
            Duration::from_secs(10),
            open,
            &LoginCancel::default(),
            |_| {},
        )
        .await
        .expect("login flow should succeed");

        assert_eq!(id_token, minted_id_token());
    }

    #[tokio::test]
    async fn run_login_flow_with_times_out_when_no_redirect() {
        // A browser opener that does nothing => the callback never fires.
        let open = |_url: &str| -> std::io::Result<()> { Ok(()) };
        let err = run_login_flow_with(
            &request("c", "n"),
            AUTH_URL,
            "http://127.0.0.1:1/token",
            Duration::from_millis(150),
            open,
            &LoginCancel::default(),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, OAuthError::Timeout));
    }

    #[tokio::test]
    async fn run_login_flow_with_surfaces_callback_error() {
        let open = |auth_url: &str| -> std::io::Result<()> {
            let url = reqwest::Url::parse(auth_url).unwrap();
            let redirect = url
                .query_pairs()
                .find(|(k, _)| k == "redirect_uri")
                .map(|(_, v)| v.into_owned())
                .unwrap();
            tokio::spawn(async move {
                let client = crate::tls::http_client_builder().build().unwrap();
                let _ = client
                    .get(format!("{redirect}?error=access_denied"))
                    .send()
                    .await;
            });
            Ok(())
        };
        let err = run_login_flow_with(
            &request("c", "n"),
            AUTH_URL,
            "http://127.0.0.1:1/token",
            Duration::from_secs(5),
            open,
            &LoginCancel::default(),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(matches!(err, OAuthError::Callback(msg) if msg == "access_denied"));
    }

    /// Cancelling an attempt whose browser never fired ends the wait at once
    /// with `Cancelled` (not the timeout), after the URL was handed out, and
    /// the loopback listener is closed.
    #[tokio::test]
    async fn run_login_flow_with_cancel_ends_the_wait_and_closes_the_listener() {
        let cancel = LoginCancel::default();
        let seen_url = Arc::new(StdMutex::new(String::new()));
        let seen = Arc::clone(&seen_url);
        let trip = cancel.clone();
        // The "browser" never redirects; it just trips the cancel shortly after.
        let open = move |_url: &str| -> std::io::Result<()> {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                trip.cancel();
            });
            Ok(())
        };
        let err = run_login_flow_with(
            &request("c", "n"),
            AUTH_URL,
            "http://127.0.0.1:1/token",
            Duration::from_secs(30),
            open,
            &cancel,
            |url| *seen.lock().unwrap() = url.to_owned(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, OAuthError::Cancelled));
        let url = seen_url.lock().unwrap().clone();
        assert!(
            url.contains("redirect_uri="),
            "the URL was handed out: {url}"
        );
        // The listener is gone: the redirect port refuses a connection.
        let port: u16 = url
            .split("127.0.0.1%3A")
            .nth(1)
            .and_then(|rest| rest.split("%2F").next())
            .and_then(|p| p.parse().ok())
            .expect("redirect port in the auth url");
        assert!(
            tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err(),
            "the loopback listener must be closed after a cancel"
        );
    }
}
