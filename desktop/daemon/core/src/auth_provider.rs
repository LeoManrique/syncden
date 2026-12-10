//! Relay-JWT lifetime management. [`TokenProvider`] renews the JWT through the
//! relay session before it expires ([`TokenProvider::bearer`]) or after a 401
//! ([`TokenProvider::force_refresh`]), single-flight, and is the only writer of
//! `auth.json`. A `session_invalid` or `device_removed` refusal ends the sign-in.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::Mutex;

use crate::config::AuthConfig;
use crate::events::EventBus;
use crate::relay::client::{CODE_DEVICE_REMOVED, CODE_SESSION_INVALID, error_code_of};
use crate::relay::wire::{SessionRefreshRequest, SessionRefreshResponse};
use crate::token_store::{self, StoredTokens};

/// Typed errors of the refresh exchange. Only the permanent ones
/// ([`RefreshError::ends_sign_in`]) clear the stored credentials.
#[derive(Debug, thiserror::Error)]
pub enum RefreshError {
    /// No stored tokens at all (never signed in, or cleared by a permanent
    /// refusal or a logout).
    #[error("not authenticated (no stored tokens)")]
    NotAuthenticated,

    /// Tokens exist but carry no relay session. The stored JWT is used as-is
    /// until it is refused.
    #[error("no refresh token stored — cannot refresh")]
    NoRefreshToken,

    /// A transport error talking to the relay's session refresh.
    #[error("token refresh transport: {0}")]
    Http(#[source] reqwest::Error),

    /// The refresh client could not be built. Credentials are kept.
    #[error("no token refresh client")]
    NoHttpClient,

    /// The relay ended the session (`session_invalid`: revoked, or its
    /// refresh token reused). Stored credentials have been cleared.
    #[error("relay session ended (session_invalid) — sign-in required")]
    SessionEnded,

    /// The device was removed from its account (`device_removed`). Stored
    /// credentials have been cleared.
    #[error("this device was removed from its account (device_removed) — sign-in required")]
    DeviceRemoved,

    /// The daemon has no device id, so the renewal is not tried. Credentials
    /// are kept.
    #[error("no device id configured — the relay session cannot be renewed")]
    NoDeviceId,

    /// The relay's session refresh failed any other way (transient: outage,
    /// rate limit). Credentials are kept.
    #[error("relay session refresh failed (status {status}): {body}")]
    SessionRefresh {
        /// The HTTP status the relay returned.
        status: u16,
        /// The (truncated) response body for the log line.
        body: String,
    },

    /// A refresh response failed to decode.
    #[error("decode refresh response: {0}")]
    Decode(#[source] serde_json::Error),
}

impl RefreshError {
    /// True for a refusal no retry can overcome: the sign-in is over.
    #[must_use]
    pub fn ends_sign_in(&self) -> bool {
        matches!(self, Self::SessionEnded | Self::DeviceRemoved)
    }
}

/// Told the account (`account_id`) of each session renewed
/// ([`TokenProvider::on_renewed_account`]).
pub type AccountListener = Box<dyn Fn(String) + Send + Sync>;

/// The daemon's relay-JWT source: cached `auth.json` tokens, the refresh
/// exchange, and the sign-in and sign-out that write them. One provider is
/// shared by every relay client and the sign-in routes.
pub struct TokenProvider {
    /// The config dir holding `auth.json` (reload + persist + clear target).
    config_dir: PathBuf,
    /// The relay origin whose session refresh re-mints the JWT.
    relay_url: String,
    /// This device's id: a relay session renews only for the device it was
    /// opened for.
    device_id: String,
    /// The proactive-refresh buffer.
    auth: Arc<AuthConfig>,
    /// The unauthenticated client for the refresh exchange; `None` when it
    /// could not be built, and every refresh then fails.
    http: Option<reqwest::Client>,
    /// The cached tokens, `None` when not authenticated (reloaded from disk on
    /// demand). The async mutex makes refreshes single-flight.
    state: Mutex<Option<StoredTokens>>,
    /// The relay JWT of a sign-in that ended while `auth.json` could not be
    /// removed; the file is read as absent while it still holds it.
    ended_jwt: std::sync::Mutex<Option<String>>,
    /// Publishes `auth:changed` when a permanent refusal clears the
    /// credentials.
    bus: Option<Arc<EventBus>>,
    /// Told the account of each session renewed; set once, after the
    /// database opens.
    renewed_account: std::sync::OnceLock<AccountListener>,
}

impl std::fmt::Debug for TokenProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Shallow: the state holds secrets.
        f.debug_struct("TokenProvider")
            .field("config_dir", &self.config_dir)
            .field("relay_url", &self.relay_url)
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

impl TokenProvider {
    /// Build a provider for `relay_url` and this device, seeding the cache from
    /// `<config_dir>/auth.json` when it exists.
    #[must_use]
    pub fn load(
        config_dir: &Path,
        relay_url: String,
        device_id: String,
        auth: Arc<AuthConfig>,
        bus: Option<Arc<EventBus>>,
    ) -> Self {
        let cached = token_store::load(config_dir).ok().flatten();
        // The bounded control-plane transport. A client that cannot be built is
        // not replaced by a default one, which would skip the installed trust.
        let http = match crate::relay::client::build_http() {
            Ok(http) => Some(http),
            Err(e) => {
                tracing::warn!(error = %e, "could not build the token refresh client; refreshes will fail");
                None
            }
        };
        Self {
            config_dir: config_dir.to_path_buf(),
            relay_url,
            device_id,
            auth,
            http,
            state: Mutex::new(cached),
            ended_jwt: std::sync::Mutex::new(None),
            bus,
            renewed_account: std::sync::OnceLock::new(),
        }
    }

    /// Tell `listener` the account (`account_id`) of every session renewed
    /// from now on. Set once; a later call is ignored.
    pub fn on_renewed_account(&self, listener: AccountListener) {
        if self.renewed_account.set(listener).is_err() {
            tracing::warn!("a renewed-account listener is already set; ignoring another");
        }
    }

    /// The signed-in tokens `auth.json` holds, or `None` when it holds none
    /// (absent, unreadable, or a sign-in that already ended). Reads the file
    /// without taking the renewal lock, so it never waits on the network.
    #[must_use]
    pub fn stored(&self) -> Option<StoredTokens> {
        let tokens = token_store::load(&self.config_dir).ok().flatten()?;
        let ended = self
            .ended_jwt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (ended.as_deref() != Some(tokens.relay_jwt.as_str())).then_some(tokens)
    }

    /// Sign in with `tokens`: persist them (0600, atomic) and adopt them. Waits
    /// for a renewal in flight, so the renewal cannot overwrite them.
    ///
    /// # Errors
    /// The `auth.json` write failed; nothing was adopted.
    pub async fn sign_in(&self, tokens: StoredTokens) -> Result<(), token_store::TokenStoreError> {
        let mut state = self.state.lock().await;
        token_store::store(&self.config_dir, &tokens)?;
        *state = Some(tokens);
        *self
            .ended_jwt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        Ok(())
    }

    /// Sign out: remove `auth.json` and forget the tokens. Waits for a renewal
    /// in flight and removes what it wrote. Returns the relay session's
    /// refresh token, which the caller hands the relay to end the session;
    /// `None` when the sign-in held no session or nobody was signed in.
    ///
    /// # Errors
    /// `auth.json` could not be removed; the device is still signed in.
    pub async fn sign_out(&self) -> Result<Option<String>, token_store::TokenStoreError> {
        let mut state = self.state.lock().await;
        self.reload_if_absent(&mut state);
        token_store::clear(&self.config_dir)?;
        *self
            .ended_jwt
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        Ok(state
            .take()
            .map(|t| t.relay_refresh_token)
            .filter(|t| !t.is_empty()))
    }

    /// The current Bearer token, proactively refreshed when within the buffer
    /// of its expiry.
    ///
    /// Never errors: when a refresh is impossible or fails, the stored token is
    /// returned as-is. Returns an empty string when not authenticated.
    pub async fn bearer(&self) -> String {
        let mut state = self.state.lock().await;
        self.reload_if_absent(&mut state);
        let Some(tokens) = state.as_ref() else {
            return String::new();
        };

        let buffer = self.auth.jwt_refresh_buffer;
        if jwt_outlives_buffer(tokens, buffer) || !self.can_renew(tokens) {
            return tokens.relay_jwt.clone();
        }

        tracing::info!(
            expires_at = %tokens.relay_jwt_expires_at,
            ?buffer,
            "relay jwt at/near expiry; refreshing proactively"
        );
        match self.refresh_locked(&mut state).await {
            Ok(jwt) => jwt,
            Err(e) => {
                tracing::warn!(error = %e, "proactive refresh failed; using the stored token");
                state
                    .as_ref()
                    .map(|t| t.relay_jwt.clone())
                    .unwrap_or_default()
            }
        }
    }

    /// Force a re-mint regardless of the expiry buffer, after a 401 observed
    /// with `stale`. When a concurrent caller already rotated past `stale`, the
    /// fresh token is returned without a network call.
    pub async fn force_refresh(&self, stale: &str) -> Result<String, RefreshError> {
        let mut guard = self.state.lock().await;
        self.reload_if_absent(&mut guard);
        if let Some(tokens) = guard.as_ref()
            && !tokens.relay_jwt.is_empty()
            && tokens.relay_jwt != stale
        {
            return Ok(tokens.relay_jwt.clone());
        }
        self.refresh_locked(&mut guard).await
    }

    /// Whether a non-empty relay JWT is stored (cache or disk). Never
    /// refreshes or touches the network.
    pub async fn authenticated(&self) -> bool {
        let mut guard = self.state.lock().await;
        self.reload_if_absent(&mut guard);
        guard.as_ref().is_some_and(|t| !t.relay_jwt.is_empty())
    }

    /// End the sign-in the relay refused because this device was removed from
    /// its account (`device_removed`). `refused` is the JWT the refusal
    /// answered: only a sign-in still holding it ends.
    pub async fn end_removed_sign_in(&self, refused: &str) {
        let mut state = self.state.lock().await;
        self.reload_if_absent(&mut state);
        if state.as_ref().is_some_and(|t| t.relay_jwt == refused) {
            self.end_sign_in(&mut state, &RefreshError::DeviceRemoved);
        }
    }

    /// Whether `tokens` can be renewed from here: they hold a relay session,
    /// and this device has the id the session renews for.
    fn can_renew(&self, tokens: &StoredTokens) -> bool {
        !tokens.relay_refresh_token.is_empty() && !self.device_id.is_empty()
    }

    /// Re-seed the cache from disk when empty, so an `auth.json` written by
    /// another process is picked up without a restart.
    fn reload_if_absent(&self, state: &mut Option<StoredTokens>) {
        if state.is_none() {
            *state = self.stored();
        }
    }

    /// The locked re-mint through the relay session, updating the cache and
    /// `auth.json`. The caller holds the state lock. A permanent refusal
    /// clears the credentials.
    async fn refresh_locked(
        &self,
        state: &mut Option<StoredTokens>,
    ) -> Result<String, RefreshError> {
        let Some(tokens) = state.as_mut() else {
            return Err(RefreshError::NotAuthenticated);
        };
        if tokens.relay_refresh_token.is_empty() {
            return Err(RefreshError::NoRefreshToken);
        }
        let renewed = self.renew_session(tokens).await;
        if let Err(e) = &renewed
            && e.ends_sign_in()
        {
            self.end_sign_in(state, e);
        }
        renewed
    }

    /// Clear the stored credentials after a permanent refusal and tell the
    /// GUI, which then shows the sign-in.
    fn end_sign_in(&self, state: &mut Option<StoredTokens>, reason: &RefreshError) {
        tracing::warn!(error = %reason, "sign-in ended; clearing stored credentials");
        if let Err(e) = token_store::clear(&self.config_dir) {
            tracing::warn!(error = %e, "could not clear auth.json after the sign-in ended; ignoring what it holds");
            *self
                .ended_jwt
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                state.as_ref().map(|t| t.relay_jwt.clone());
        }
        *state = None;
        if let Some(bus) = &self.bus {
            bus.publish(syncden_ipc_contract::events::EventKind::AuthChanged, ());
        }
    }

    /// Renew through the relay session: spend the stored refresh token for a
    /// fresh JWT and its successor. The new refresh token is adopted only once
    /// persisted; on a failed write the old one is kept.
    async fn renew_session(&self, tokens: &mut StoredTokens) -> Result<String, RefreshError> {
        if self.device_id.is_empty() {
            return Err(RefreshError::NoDeviceId);
        }
        let renewed = self.session_refresh(&tokens.relay_refresh_token).await?;
        if let Some(listener) = self.renewed_account.get() {
            listener(renewed.account_id.clone());
        }
        let mut next = tokens.clone();
        next.relay_refresh_token = renewed.refresh_token;
        next.relay_jwt.clone_from(&renewed.token);
        next.relay_jwt_expires_at = renewed.expires_at;
        match token_store::store(&self.config_dir, &next) {
            Ok(()) => *tokens = next,
            Err(e) => {
                tracing::warn!(error = %e, "could not persist the renewed session; keeping the previous refresh token");
                tokens.relay_jwt = next.relay_jwt;
                tokens.relay_jwt_expires_at = next.relay_jwt_expires_at;
            }
        }
        tracing::info!(expires_at = %tokens.relay_jwt_expires_at, "relay jwt renewed from the session");
        Ok(renewed.token)
    }

    /// The refresh client, or [`RefreshError::NoHttpClient`] when it could
    /// not be built.
    fn http(&self) -> Result<&reqwest::Client, RefreshError> {
        self.http.as_ref().ok_or(RefreshError::NoHttpClient)
    }

    /// `POST /api/v1/auth/session/refresh`: the relay's 401 `session_invalid`
    /// is [`RefreshError::SessionEnded`], its 401 `device_removed`
    /// [`RefreshError::DeviceRemoved`]; any other failure is transient.
    async fn session_refresh(
        &self,
        refresh_token: &str,
    ) -> Result<SessionRefreshResponse, RefreshError> {
        let req = SessionRefreshRequest {
            refresh_token: refresh_token.to_owned(),
            device_id: self.device_id.clone(),
        };
        let body = serde_json::to_vec(&req).map_err(RefreshError::Decode)?;
        let resp = self
            .http()?
            .post(format!("{}/api/v1/auth/session/refresh", self.relay_url))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .map_err(RefreshError::Http)?;
        let status = resp.status();
        let text = resp.text().await.map_err(RefreshError::Http)?;
        if !status.is_success() {
            if status == reqwest::StatusCode::UNAUTHORIZED {
                match error_code_of(&text).as_str() {
                    CODE_SESSION_INVALID => return Err(RefreshError::SessionEnded),
                    CODE_DEVICE_REMOVED => return Err(RefreshError::DeviceRemoved),
                    _ => {}
                }
            }
            return Err(RefreshError::SessionRefresh {
                status: status.as_u16(),
                body: text,
            });
        }
        serde_json::from_str(&text).map_err(RefreshError::Decode)
    }
}

/// True while the stored JWT is non-empty and `now + buffer` is still before
/// its expiry. An absent or unparseable expiry counts as never-expiring.
fn jwt_outlives_buffer(tokens: &StoredTokens, buffer: Duration) -> bool {
    if tokens.relay_jwt.is_empty() {
        return false;
    }
    match tokens.relay_jwt_expires_at.parse::<Timestamp>() {
        Ok(expires_at) => {
            let horizon = Timestamp::now().as_nanosecond()
                + i128::try_from(buffer.as_nanos()).unwrap_or(i128::MAX);
            horizon < expires_at.as_nanosecond()
        }
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use axum::routing::post;
    use axum::{Json, Router};

    use super::*;

    /// The production proactive-refresh buffer.
    const BUFFER: Duration = Duration::from_mins(1);

    /// The device every test provider renews for.
    const TEST_DEVICE: &str = "dev-1";

    impl TokenProvider {
        /// A provider renewing from `relay_url` (a mock relay) for
        /// [`TEST_DEVICE`], with the production defaults otherwise.
        fn for_relay(config_dir: &Path, relay_url: String, bus: Option<Arc<EventBus>>) -> Self {
            Self::load(
                config_dir,
                relay_url,
                TEST_DEVICE.to_owned(),
                Arc::default(),
                bus,
            )
        }
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-authprov-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn future_rfc3339(secs: i64) -> String {
        (Timestamp::now() + jiff::SignedDuration::from_secs(secs)).to_string()
    }

    #[test]
    fn fresh_jwt_outlives_buffer_stale_does_not() {
        let fresh = session_tokens("tok", &future_rfc3339(3600));
        assert!(jwt_outlives_buffer(&fresh, BUFFER));
        let stale = session_tokens("tok", &future_rfc3339(5)); // < 1m buffer
        assert!(!jwt_outlives_buffer(&stale, BUFFER));
        let expired = session_tokens("tok", "2020-01-01T00:00:00Z");
        assert!(!jwt_outlives_buffer(&expired, BUFFER));
    }

    #[test]
    fn absent_or_malformed_expiry_is_static_token() {
        let no_expiry = session_tokens("tok", "");
        assert!(
            jwt_outlives_buffer(&no_expiry, BUFFER),
            "harness static tokens must never trigger refresh"
        );
        let garbage = session_tokens("tok", "not-a-timestamp");
        assert!(jwt_outlives_buffer(&garbage, BUFFER));
        let empty_jwt = session_tokens("", &future_rfc3339(3600));
        assert!(!jwt_outlives_buffer(&empty_jwt, BUFFER));
    }

    #[tokio::test]
    async fn bearer_returns_fresh_token_without_refresh() {
        let dir = scratch_dir("fresh");
        token_store::store(&dir, &session_tokens("tok", &future_rfc3339(3600))).unwrap();
        let p = TokenProvider::load(
            &dir,
            "http://127.0.0.1:1".to_owned(),
            TEST_DEVICE.to_owned(),
            Arc::default(),
            None,
        );
        assert_eq!(
            p.bearer().await,
            "tok",
            "fresh token must be returned as-is"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn bearer_without_refresh_token_returns_stored_jwt_even_when_expired() {
        let dir = scratch_dir("static");
        let mut t = session_tokens("static-tok", "2020-01-01T00:00:00Z");
        t.relay_refresh_token = String::new();
        token_store::store(&dir, &t).unwrap();
        let p = TokenProvider::load(
            &dir,
            "http://127.0.0.1:1".to_owned(),
            TEST_DEVICE.to_owned(),
            Arc::default(),
            None,
        );
        assert_eq!(
            p.bearer().await,
            "static-tok",
            "no refresh token => stale fallback, relay decides"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn force_refresh_skips_when_token_already_rotated() {
        let dir = scratch_dir("rotated");
        token_store::store(&dir, &session_tokens("new-tok", &future_rfc3339(3600))).unwrap();
        let p = TokenProvider::load(
            &dir,
            "http://127.0.0.1:1".to_owned(),
            TEST_DEVICE.to_owned(),
            Arc::default(),
            None,
        );
        // A 401 observed with an old token while the cache already holds a
        // newer one => return the cached token, no network.
        let got = p.force_refresh("old-tok").await.unwrap();
        assert_eq!(got, "new-tok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn session_tokens(jwt: &str, expires_at: &str) -> StoredTokens {
        StoredTokens {
            relay_refresh_token: "srt_first".to_owned(),
            relay_jwt: jwt.to_owned(),
            relay_jwt_expires_at: expires_at.to_owned(),
            user_id: "u1".to_owned(),
            email: "a@example.com".to_owned(),
            ..Default::default()
        }
    }

    /// How the mock relay answers a session refresh.
    #[derive(Clone, Copy)]
    enum SessionAnswer {
        Renewed,
        /// Renewed, answered after [`LATE_ANSWER`].
        RenewedLate,
        Ended,
        DeviceRemoved,
        Unavailable,
    }

    /// How long a late renewal's answer takes: long enough for a test to act
    /// while it is out.
    const LATE_ANSWER: Duration = Duration::from_millis(300);

    /// A mock relay answering `/api/v1/auth/session/refresh`, recording the
    /// last request body it saw.
    async fn spawn_session_relay(
        answer: SessionAnswer,
        seen: Arc<std::sync::Mutex<Option<serde_json::Value>>>,
    ) -> String {
        let app = Router::new().route(
            "/api/v1/auth/session/refresh",
            post(move |Json(body): Json<serde_json::Value>| {
                let seen = seen.clone();
                async move {
                    *seen.lock().unwrap() = Some(body);
                    if matches!(answer, SessionAnswer::RenewedLate) {
                        tokio::time::sleep(LATE_ANSWER).await;
                    }
                    match answer {
                        SessionAnswer::Renewed | SessionAnswer::RenewedLate => (
                            axum::http::StatusCode::OK,
                            Json(serde_json::json!({
                                "token": "session-jwt",
                                "expires_at": "2099-01-01T00:00:00Z",
                                "refresh_token": "srt_second",
                                "account_id": "acct-renewed"
                            })),
                        ),
                        SessionAnswer::Ended => (
                            axum::http::StatusCode::UNAUTHORIZED,
                            Json(serde_json::json!({
                                "error": "the refresh token opens no session",
                                "code": "session_invalid"
                            })),
                        ),
                        SessionAnswer::DeviceRemoved => (
                            axum::http::StatusCode::UNAUTHORIZED,
                            Json(serde_json::json!({
                                "error": "the device was removed from its account",
                                "code": "device_removed"
                            })),
                        ),
                        SessionAnswer::Unavailable => (
                            axum::http::StatusCode::SERVICE_UNAVAILABLE,
                            Json(serde_json::json!({"error": "unavailable"})),
                        ),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn a_session_renews_from_the_relay_and_rotates_its_refresh_token() {
        let dir = scratch_dir("session-renew");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let relay = spawn_session_relay(SessionAnswer::Renewed, seen.clone()).await;

        let p = TokenProvider::for_relay(&dir, relay, None);
        assert_eq!(p.bearer().await, "session-jwt");

        let sent = seen.lock().unwrap().clone().expect("the relay was asked");
        assert_eq!(sent["refresh_token"], "srt_first");
        assert_eq!(sent["device_id"], TEST_DEVICE);
        let stored = token_store::load(&dir).unwrap().unwrap();
        assert_eq!(stored.relay_refresh_token, "srt_second");
        assert_eq!(stored.relay_jwt, "session-jwt");
        assert_eq!(stored.relay_jwt_expires_at, "2099-01-01T00:00:00Z");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_renewed_session_tells_the_listener_its_account() {
        let dir = scratch_dir("session-account");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::Renewed, Arc::default()).await;
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));

        let p = TokenProvider::for_relay(&dir, relay, None);
        let sink = heard.clone();
        p.on_renewed_account(Box::new(move |account_id| {
            sink.lock().unwrap().push(account_id);
        }));
        assert_eq!(p.bearer().await, "session-jwt");

        assert_eq!(*heard.lock().unwrap(), vec!["acct-renewed".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_failed_renewal_tells_the_listener_nothing() {
        let dir = scratch_dir("session-account-failed");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::Unavailable, Arc::default()).await;
        let heard = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

        let p = TokenProvider::for_relay(&dir, relay, None);
        let sink = heard.clone();
        p.on_renewed_account(Box::new(move |account_id| {
            sink.lock().unwrap().push(account_id);
        }));
        let _ = p.bearer().await;

        assert!(heard.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_ended_session_clears_credentials_and_publishes() {
        let dir = scratch_dir("session-ended");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::Ended, Arc::default()).await;
        let bus = Arc::new(EventBus::new());
        let mut events = bus.subscribe();

        let p = TokenProvider::for_relay(&dir, relay, Some(bus));
        let err = p.force_refresh("old").await.unwrap_err();
        assert!(matches!(err, RefreshError::SessionEnded));
        assert!(
            token_store::load(&dir).unwrap().is_none(),
            "auth.json must be cleared once the session ended"
        );
        expect_auth_changed(&mut events).await;
        assert_eq!(p.bearer().await, "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Waits for the `auth:changed` an ended sign-in publishes.
    async fn expect_auth_changed(events: &mut crate::events::Subscription) {
        let changed = events.recv().await.expect("auth:changed was published");
        assert_eq!(
            changed.kind,
            syncden_ipc_contract::events::EventKind::AuthChanged
        );
    }

    /// A refresh the relay refuses because the device was removed ends the
    /// sign-in as an ended session does.
    #[tokio::test]
    async fn a_removed_device_s_refresh_clears_credentials_and_publishes() {
        let dir = scratch_dir("session-device-removed");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::DeviceRemoved, Arc::default()).await;
        let bus = Arc::new(EventBus::new());
        let mut events = bus.subscribe();

        let p = TokenProvider::for_relay(&dir, relay, Some(bus));
        let err = p.force_refresh("old").await.unwrap_err();
        assert!(matches!(err, RefreshError::DeviceRemoved));
        assert!(token_store::load(&dir).unwrap().is_none());
        expect_auth_changed(&mut events).await;
        assert!(!p.authenticated().await);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A request refused as the removed device's ends the sign-in holding
    /// the refused JWT.
    #[tokio::test]
    async fn a_removed_device_refusal_ends_the_sign_in_it_answered() {
        let dir = scratch_dir("refusal-ends");
        token_store::store(&dir, &session_tokens("refused", &future_rfc3339(3600))).unwrap();
        let bus = Arc::new(EventBus::new());
        let mut events = bus.subscribe();
        let p = TokenProvider::for_relay(&dir, "http://127.0.0.1:1".to_owned(), Some(bus));

        p.end_removed_sign_in("refused").await;
        assert!(token_store::load(&dir).unwrap().is_none());
        expect_auth_changed(&mut events).await;
        assert_eq!(p.bearer().await, "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A refusal that crossed a new sign-in leaves that sign-in alone.
    #[tokio::test]
    async fn a_removed_device_refusal_leaves_a_newer_sign_in_alone() {
        let dir = scratch_dir("refusal-crossed");
        let p = TokenProvider::for_relay(&dir, "http://127.0.0.1:1".to_owned(), None);
        p.sign_in(session_tokens("signed-in-again", &future_rfc3339(3600)))
            .await
            .unwrap();

        p.end_removed_sign_in("refused-before").await;
        assert_eq!(p.bearer().await, "signed-in-again");
        assert!(token_store::load(&dir).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_unavailable_relay_keeps_the_session() {
        let dir = scratch_dir("session-unavailable");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::Unavailable, Arc::default()).await;

        let p = TokenProvider::for_relay(&dir, relay, None);
        assert_eq!(p.bearer().await, "old", "stale fallback, the relay decides");
        let err = p.force_refresh("old").await.unwrap_err();
        assert!(matches!(
            err,
            RefreshError::SessionRefresh { status: 503, .. }
        ));
        let stored = token_store::load(&dir).unwrap().unwrap();
        assert_eq!(
            stored.relay_refresh_token, "srt_first",
            "the session is kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A renewal whose write fails still hands out the new JWT but keeps the
    /// refresh token that is on disk, so memory and disk present the same one.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_renewal_that_cannot_be_saved_keeps_the_previous_refresh_token() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch_dir("session-unsaved");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let relay = spawn_session_relay(SessionAnswer::Renewed, seen.clone()).await;
        let p = TokenProvider::for_relay(&dir, relay, None);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();

        assert_eq!(p.force_refresh("old").await.unwrap(), "session-jwt");
        assert_eq!(p.force_refresh("session-jwt").await.unwrap(), "session-jwt");
        let sent = seen
            .lock()
            .unwrap()
            .clone()
            .expect("the relay was asked twice");
        assert_eq!(
            sent["refresh_token"], "srt_first",
            "the unsaved successor is never presented"
        );

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let stored = token_store::load(&dir).unwrap().unwrap();
        assert_eq!(stored.relay_refresh_token, "srt_first");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sign-out while a renewal is out waits for it and removes what it
    /// wrote, handing back the renewed refresh token to revoke.
    #[tokio::test]
    async fn a_sign_out_waits_for_a_renewal_in_flight_and_clears_what_it_wrote() {
        let dir = scratch_dir("sign-out-mid-renewal");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let relay = spawn_session_relay(SessionAnswer::RenewedLate, Arc::default()).await;
        let p = Arc::new(TokenProvider::for_relay(&dir, relay, None));

        let renewal = tokio::spawn({
            let p = Arc::clone(&p);
            async move { p.bearer().await }
        });
        tokio::time::sleep(LATE_ANSWER / 3).await;
        let session = p.sign_out().await.unwrap();

        assert_eq!(
            renewal.await.unwrap(),
            "session-jwt",
            "the renewal completed"
        );
        assert_eq!(
            session.as_deref(),
            Some("srt_second"),
            "the newest refresh token is revoked"
        );
        assert!(
            token_store::load(&dir).unwrap().is_none(),
            "auth.json stays cleared"
        );
        assert!(!p.authenticated().await);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sign-in that ended while its auth.json could not be removed reads as
    /// signed out, and the dead session is never presented again.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_ended_sign_in_that_cannot_be_cleared_is_not_renewed_again() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch_dir("session-ended-uncleared");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let relay = spawn_session_relay(SessionAnswer::Ended, seen.clone()).await;
        let p = TokenProvider::for_relay(&dir, relay, None);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();

        let err = p.force_refresh("old").await.unwrap_err();
        assert!(matches!(err, RefreshError::SessionEnded));
        *seen.lock().unwrap() = None;
        assert_eq!(p.bearer().await, "", "the dead sign-in is not reloaded");
        assert!(p.stored().is_none(), "the status reads signed out");
        assert!(
            seen.lock().unwrap().is_none(),
            "the relay is not asked again"
        );

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With no device id, a relay session is never presented: the relay would
    /// end it. The stored JWT is used as it is.
    #[tokio::test]
    async fn a_session_without_a_device_id_is_never_renewed() {
        let dir = scratch_dir("session-no-device");
        token_store::store(&dir, &session_tokens("old", "2020-01-01T00:00:00Z")).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let relay = spawn_session_relay(SessionAnswer::Renewed, seen.clone()).await;
        let p = TokenProvider::load(&dir, relay, String::new(), Arc::default(), None);

        assert_eq!(p.bearer().await, "old");
        let err = p.force_refresh("old").await.unwrap_err();
        assert!(matches!(err, RefreshError::NoDeviceId));
        assert!(seen.lock().unwrap().is_none(), "the relay is never asked");
        let stored = token_store::load(&dir).unwrap().unwrap();
        assert_eq!(
            stored.relay_refresh_token, "srt_first",
            "the session is kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sign-in persists its tokens and serves them at once.
    #[tokio::test]
    async fn a_sign_in_persists_and_serves_its_tokens() {
        let dir = scratch_dir("sign-in");
        let p = TokenProvider::for_relay(&dir, "http://127.0.0.1:1".to_owned(), None);
        p.sign_in(session_tokens("signed-in", &future_rfc3339(3600)))
            .await
            .unwrap();
        assert_eq!(p.bearer().await, "signed-in");
        let stored = p.stored().expect("auth.json holds the sign-in");
        assert_eq!(stored.relay_refresh_token, "srt_first");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
