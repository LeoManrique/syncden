//! Auth routes: `GET /api/auth`, the desktop OAuth sign-in, the ID-token sign-in
//! for a host that gets its own token, and logout. Every token store write goes
//! through the daemon's one [`TokenProvider`]. A sign-in into another account
//! starts the sync state clean ([`crate::account`]), and a device cap answers 200
//! with `auth: null` and the `device_limit`.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use syncden_ipc_contract::auth::{
    AuthStatusInfo, DeviceLimitDetail, IdTokenChallenge, IdTokenSignIn, LoginResponse,
    LoginStartedInfo, SIGN_IN_RELAY_TIMEOUT,
};
use syncden_ipc_contract::control::OkResponse;
use syncden_ipc_contract::events::EventKind;
use tokio::time::{Instant, timeout_at};

use crate::account::{self, SyncState};
use crate::auth_provider::TokenProvider;
use crate::db::account_owner::Ownership;
use crate::events::EventBus;
use crate::ipc::AppState;
use crate::ipc::response::ApiError;
use crate::oauth::{OAuthError, SignInRequest};
use crate::relay::{RelayClient, RelayError, register_on_boot};
use crate::{oauth, token_store};

/// `GET /api/auth`: the live token store's sign-in, or the zero value. Never
/// rejects (a read error reads as signed out) and never waits on a renewal.
pub(crate) async fn get_auth(State(state): State<AppState>) -> Json<AuthStatusInfo> {
    Json(project_auth(state.token_provider().stored()))
}

/// Project a loaded token store into the wire `AuthStatusInfo`: authenticated iff
/// present with a non-empty relay JWT, else the zero value.
fn project_auth(tokens: Option<token_store::StoredTokens>) -> AuthStatusInfo {
    match tokens {
        Some(t) if t.authenticated() => AuthStatusInfo {
            authenticated: true,
            email: t.email,
            name: t.name,
            picture: t.picture,
        },
        _ => AuthStatusInfo::default(),
    }
}

/// How long a logout waits on the relay to end the session before answering
/// anyway. The device is signed out either way.
const SESSION_REVOKE_TIMEOUT: Duration = Duration::from_secs(5);

/// `POST /api/auth/logout`: sign out through the token provider, deactivate the
/// relay, emit `auth:changed`, then end the relay session. Rejects (500) on a
/// clear failure, before anything else changes.
pub(crate) async fn logout(State(state): State<AppState>) -> Result<Json<OkResponse>, ApiError> {
    let session = state
        .token_provider()
        .sign_out()
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    uninstall_signed_out_relay(&state);
    report_relay_signed_out(&state);
    state.bus().publish(EventKind::AuthChanged, ());
    if let Some(refresh_token) = session {
        revoke_session(state.relay_url(), state.device_id(), &refresh_token).await;
    }
    Ok(Json(OkResponse::OK))
}

/// Uninstall the engine's relay client once no sign-in is stored, decided under
/// the client's lock ([`crate::sync::SyncEngine::uninstall_relay_if`]). Returns
/// whether a client was uninstalled.
pub(crate) fn uninstall_signed_out_relay(state: &AppState) -> bool {
    let provider = state.token_provider();
    state
        .engine()
        .is_some_and(|engine| engine.uninstall_relay_if(|| provider.stored().is_none()))
}

/// Report the relay as a signed-out daemon sees it: disconnected, and without
/// the account's per-file limit.
pub(crate) fn report_relay_signed_out(state: &AppState) {
    state
        .relay_state()
        .set_status(crate::relay_state::RelayStatus::Disconnected);
    state.relay_state().forget_upload_limit();
}

/// End the relay session `refresh_token` belongs to, bounded by
/// [`SESSION_REVOKE_TIMEOUT`]. Best effort: an unreachable relay ends it by idle
/// expiry or the next sign-in.
async fn revoke_session(relay_url: &str, device_id: &str, refresh_token: &str) {
    let revoked = match pre_auth_client(relay_url, device_id) {
        Ok(client) => {
            tokio::time::timeout(SESSION_REVOKE_TIMEOUT, client.session_revoke(refresh_token))
                .await
                .map_err(|_| "timed out".to_owned())
                .and_then(|r| r.map_err(|e| e.to_string()))
        }
        Err(e) => Err(format!("{e:?}")),
    };
    if let Err(e) = revoked {
        tracing::warn!(error = %e, "could not end the relay session; it ends by idle expiry or the next sign-in");
    }
}

/// `POST /api/auth/login/cancel`: end the in-flight login; the blocking
/// `POST /api/auth/login` returns `cancelled: true` and its loopback listener
/// closes. Always `200`; a no-op when nothing is in flight.
pub(crate) async fn login_cancel(State(state): State<AppState>) -> Json<OkResponse> {
    state.login_slot().cancel();
    Json(OkResponse::OK)
}

/// Called once with the authorization URL right before the injected OAuth step
/// opens the browser.
pub(crate) type OnAuthUrl = Box<dyn FnOnce(String) + Send>;

/// The daemon's single in-flight login attempt: `begin` claims it (or reports
/// one is pending), `cancel` trips the pending attempt's handle. Shared by the
/// login and cancel handlers through [`AppState`].
#[derive(Clone, Debug, Default)]
pub(crate) struct LoginSlot {
    pending: Arc<std::sync::Mutex<Option<oauth::LoginCancel>>>,
}

impl LoginSlot {
    /// Claim the slot for a new attempt; `None` when one is already pending.
    pub(crate) fn begin(&self) -> Option<LoginAttempt> {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.is_some() {
            return None;
        }
        let cancel = oauth::LoginCancel::default();
        *pending = Some(cancel.clone());
        Some(LoginAttempt {
            slot: self.clone(),
            cancel,
        })
    }

    /// Trip the pending attempt, if any.
    pub(crate) fn cancel(&self) {
        if let Some(cancel) = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            cancel.cancel();
        }
    }

    fn release(&self, cancel: &oauth::LoginCancel) {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.as_ref().is_some_and(|p| p.same_attempt(cancel)) {
            *pending = None;
        }
    }
}

/// The claim on [`LoginSlot`] for one attempt. Dropping it, however the handler
/// ends, trips the cancel and frees the slot.
pub(crate) struct LoginAttempt {
    slot: LoginSlot,
    cancel: oauth::LoginCancel,
}

impl LoginAttempt {
    pub(crate) fn cancel(&self) -> &oauth::LoginCancel {
        &self.cancel
    }
}

impl Drop for LoginAttempt {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.slot.release(&self.cancel);
    }
}

/// `POST /api/auth/login`: the interactive OAuth sign-in, relay session and
/// device registration. Wraps [`run_login`] with [`oauth::run_login_flow`]; a
/// second call while one is pending is a 409.
pub(crate) async fn login(State(state): State<AppState>) -> Result<Json<LoginResponse>, ApiError> {
    let Some(attempt) = state.login_slot().begin() else {
        return Err(ApiError::conflict("a sign-in is already in progress"));
    };
    let cancel = attempt.cancel().clone();
    let folder_ids = login_folder_ids(&state).await;
    let auth = Arc::clone(state.auth_config());
    let (response, client) = run_login(
        sign_in_context(&state),
        folder_ids.clone(),
        |request, on_auth_url| async move {
            oauth::run_login_flow(&request, &auth, &cancel, |url| {
                on_auth_url(url.to_owned());
            })
            .await
        },
    )
    .await?;
    drop(attempt);
    activate_sign_in(&state, client, folder_ids);
    Ok(Json(response))
}

/// `POST /api/auth/id-token/challenge`: what the host needs to ask Google for
/// an ID token: the OAuth client the relay accepts it for, and a fresh relay
/// nonce the token must carry.
pub(crate) async fn id_token_challenge(
    State(state): State<AppState>,
) -> Result<Json<IdTokenChallenge>, ApiError> {
    let unauthed = pre_auth_client(state.relay_url(), state.device_id())?;
    let config = unauthed
        .auth_config()
        .await
        .map_err(|e| ApiError::internal(format!("fetch /api/v1/auth/config: {e}")))?;
    if config.web_client_id.is_empty() {
        return Err(ApiError::internal(
            "relay returned no google web oauth client id",
        ));
    }
    let nonce = unauthed.auth_nonce().await.map_err(nonce_refusal)?;
    Ok(Json(IdTokenChallenge {
        server_client_id: config.web_client_id,
        nonce: nonce.nonce,
    }))
}

/// Map a nonce failure; a 404 means the relay lacks the nonce route and needs
/// an update.
fn nonce_refusal(e: RelayError) -> ApiError {
    match e {
        RelayError::Terminal4xx { code: 404, .. } => ApiError::bad_gateway(
            "this relay does not offer sign-in from this app yet; it needs an update",
        ),
        e => ApiError::internal(format!("relay /api/v1/auth/nonce: {e}")),
    }
}

/// `POST /api/auth/id-token`: sign in with the ID token the host got for a
/// challenge: open the relay session, persist, register and activate as the
/// desktop login does. Shares the desktop login's single attempt slot.
pub(crate) async fn id_token_sign_in(
    State(state): State<AppState>,
    Json(req): Json<IdTokenSignIn>,
) -> Result<Json<LoginResponse>, ApiError> {
    let Some(attempt) = state.login_slot().begin() else {
        return Err(ApiError::conflict("a sign-in is already in progress"));
    };
    let folder_ids = login_folder_ids(&state).await;
    let (response, client) =
        run_id_token_sign_in(sign_in_context(&state), folder_ids.clone(), &req).await?;
    drop(attempt);
    activate_sign_in(&state, client, folder_ids);
    Ok(Json(response))
}

/// Live activation after a sign-in: install the authed client into the engine
/// and kick an initial reconcile per folder. `None` (a refused or cancelled
/// sign-in) activates nothing.
fn activate_sign_in(state: &AppState, client: Option<RelayClient>, folder_ids: Vec<String>) {
    if let Some(client) = client
        && let Some(engine) = state.engine()
    {
        engine.activate_relay(client);
        // Honest optimism (netmon): `connecting` only when a network path
        // exists; logging in while offline reports `offline` immediately.
        crate::netmon::mark_connecting_or_offline(
            state.relay_state(),
            state.reachability(),
            crate::db::time::nanos_to_wire(crate::db::time::now_utc_nanos()),
        );
        let engine = engine.clone();
        // Taken before the spawn: the passes are in hand from the sign-in on.
        let work = engine.begin_work();
        tokio::spawn(async move {
            let _work = work;
            for folder_id in folder_ids {
                if let Err(e) = crate::folder_ops::reconcile_now(&engine, &folder_id).await {
                    tracing::warn!(folder = %folder_id, error = %e, "post-login reconcile failed");
                }
            }
        });
    }
}

/// The device a login signs in and registers: its configured id, and what
/// other devices call it.
#[derive(Clone, Copy)]
struct LoginDevice<'a> {
    id: &'a str,
    name: &'a str,
}

/// What every sign-in works with: the token provider, the relay, the device,
/// the bus, and the sync state the account is settled against (`None` without
/// a database).
#[derive(Clone, Copy)]
struct SignInContext<'a> {
    provider: &'a Arc<TokenProvider>,
    relay_url: &'a str,
    device: LoginDevice<'a>,
    bus: &'a Arc<EventBus>,
    sync: Option<SyncState<'a>>,
}

/// The sign-in context of the running daemon.
fn sign_in_context(state: &AppState) -> SignInContext<'_> {
    let sync = state
        .engine()
        .zip(state.watcher_manager())
        .map(|(engine, manager)| SyncState {
            engine,
            manager,
            folders: state.folders(),
        });
    SignInContext {
        provider: state.token_provider(),
        relay_url: state.relay_url(),
        device: LoginDevice {
            id: state.device_id(),
            name: state.device_name(),
        },
        bus: state.bus(),
        sync,
    }
}

/// A client for the relay's unauthed auth routes (no Bearer: signing in is
/// how the daemon gets one).
fn pre_auth_client(relay_url: &str, device_id: &str) -> Result<RelayClient, ApiError> {
    RelayClient::new(relay_url.to_owned(), String::new(), device_id.to_owned())
        .map_err(|e| ApiError::internal(format!("build relay client: {e}")))
}

/// The pre-auth client a sign-in starts from, refused for a daemon with no
/// device id: the relay binds every sign-in to one.
fn sign_in_client(ctx: SignInContext<'_>) -> Result<RelayClient, ApiError> {
    if ctx.device.id.is_empty() {
        return Err(ApiError::internal("device id not configured"));
    }
    pre_auth_client(ctx.relay_url, ctx.device.id)
}

/// The client a sign-in registers through and activates, on the daemon's token
/// provider so the session renews itself.
fn authed_client(ctx: SignInContext<'_>) -> Result<RelayClient, ApiError> {
    RelayClient::with_provider(
        ctx.relay_url.to_owned(),
        Arc::clone(ctx.provider),
        ctx.device.id.to_owned(),
        ctx.device.name.to_owned(),
    )
    .map_err(|e| ApiError::internal(format!("build relay client: {e}")))
}

/// The answer to a sign-in the relay refused because the account has no room
/// for this device. Nothing is kept.
fn device_limit_response(current: i64, max: i64) -> LoginResponse {
    LoginResponse {
        auth: None,
        device_limit: Some(DeviceLimitDetail { current, max }),
        cancelled: false,
    }
}

/// The core of [`login`], with the Google OAuth step injected as `run_oauth`.
/// Returns the wire response and, on full success, the authed [`RelayClient`]
/// to activate; `None` on a device cap or a cancel.
async fn run_login<F, Fut>(
    ctx: SignInContext<'_>,
    folder_ids: Vec<String>,
    run_oauth: F,
) -> Result<(LoginResponse, Option<RelayClient>), ApiError>
where
    F: FnOnce(SignInRequest, OnAuthUrl) -> Fut,
    Fut: Future<Output = Result<String, OAuthError>>,
{
    // The Google desktop client credentials, and the nonce the ID token must carry.
    let unauthed = sign_in_client(ctx)?;
    tracing::info!("login: starting interactive Google OAuth flow");
    let auth_config = unauthed
        .auth_config()
        .await
        .map_err(|e| ApiError::internal(format!("fetch /api/v1/auth/config: {e}")))?;
    if auth_config.desktop_client_id.is_empty() {
        return Err(ApiError::internal(
            "relay returned no google desktop oauth client id",
        ));
    }
    let nonce = unauthed.auth_nonce().await.map_err(nonce_refusal)?.nonce;

    // The URL goes out as `auth:login-started` as soon as it is known.
    let started_bus = ctx.bus.clone();
    let on_auth_url: OnAuthUrl = Box::new(move |auth_url| {
        started_bus.publish(EventKind::AuthLoginStarted, LoginStartedInfo { auth_url });
    });
    let request = SignInRequest {
        client_id: auth_config.desktop_client_id,
        client_secret: auth_config.desktop_client_secret,
        nonce: nonce.clone(),
    };
    let id_token = match run_oauth(request, on_auth_url).await {
        Ok(id_token) => id_token,
        Err(OAuthError::Cancelled) => {
            tracing::info!("login: cancelled before the redirect");
            return Ok((
                LoginResponse {
                    auth: None,
                    device_limit: None,
                    cancelled: true,
                },
                None,
            ));
        }
        Err(e) => return Err(ApiError::internal(e.to_string())),
    };

    open_session(ctx, &unauthed, folder_ids, &id_token, &nonce).await
}

/// The testable core of [`id_token_sign_in`]: open the relay session with the
/// host's ID token. Returns what [`run_login`] returns.
async fn run_id_token_sign_in(
    ctx: SignInContext<'_>,
    folder_ids: Vec<String>,
    sign_in: &IdTokenSignIn,
) -> Result<(LoginResponse, Option<RelayClient>), ApiError> {
    let unauthed = sign_in_client(ctx)?;
    open_session(
        ctx,
        &unauthed,
        folder_ids,
        &sign_in.id_token,
        &sign_in.nonce,
    )
    .await
}

/// Open this device's relay session with an ID token carrying the relay's
/// `nonce`, then complete the sign-in. A new device the account has no room
/// for is refused here, and answered as the limit.
async fn open_session(
    ctx: SignInContext<'_>,
    unauthed: &RelayClient,
    folder_ids: Vec<String>,
    id_token: &str,
    nonce: &str,
) -> Result<(LoginResponse, Option<RelayClient>), ApiError> {
    let relay_deadline = Instant::now() + SIGN_IN_RELAY_TIMEOUT;
    let session = match timeout_at(
        relay_deadline,
        unauthed.auth_session(id_token, nonce, ctx.device.id),
    )
    .await
    {
        Ok(Ok(session)) => session,
        Ok(Err(RelayError::DeviceLimitExceeded { current, max })) => {
            return Ok((device_limit_response(current, max), None));
        }
        Ok(Err(e)) => {
            return Err(ApiError::internal(format!(
                "relay /api/v1/auth/session: {e}"
            )));
        }
        Err(_) => return Err(relay_too_slow("/api/v1/auth/session")),
    };
    tracing::info!(user_id = %session.user.id, account_id = %session.user.account_id, "sign-in: relay session opened");
    if session.user.account_id.is_empty() {
        revoke_session(ctx.relay_url, ctx.device.id, &session.refresh_token).await;
        return Err(ApiError::bad_gateway(
            "this relay does not name the account signing in; it needs an update",
        ));
    }

    let account_id = session.user.account_id;
    let tokens = token_store::StoredTokens {
        relay_refresh_token: session.refresh_token,
        relay_jwt: session.token,
        relay_jwt_expires_at: session.expires_at,
        user_id: session.user.id,
        email: session.user.email,
        name: session.user.name,
        picture: session.user.picture,
    };
    complete_sign_in(ctx, folder_ids, &account_id, tokens, relay_deadline).await
}

/// The rejection of a sign-in whose relay call did not answer by the
/// sign-in's [`SIGN_IN_RELAY_TIMEOUT`].
fn relay_too_slow(route: &str) -> ApiError {
    ApiError::internal(format!(
        "relay {route} did not answer within {}s",
        SIGN_IN_RELAY_TIMEOUT.as_secs()
    ))
}

/// The tail both sign-ins share: settle `account_id` ([`settle_account`]) before
/// storing `tokens`, sign the token provider in, register the device, and answer
/// with the client to activate. A device cap or a refused register signs out
/// again; any other register failure keeps the tokens for the register loop.
async fn complete_sign_in(
    ctx: SignInContext<'_>,
    folder_ids: Vec<String>,
    account_id: &str,
    tokens: token_store::StoredTokens,
    relay_deadline: Instant,
) -> Result<(LoginResponse, Option<RelayClient>), ApiError> {
    if let Err(refused) = settle_account(ctx, account_id).await {
        revoke_session(ctx.relay_url, ctx.device.id, &tokens.relay_refresh_token).await;
        return Err(refused);
    }
    let account = AuthStatusInfo {
        authenticated: true,
        email: tokens.email.clone(),
        name: tokens.name.clone(),
        picture: tokens.picture.clone(),
    };
    let user_id = tokens.user_id.clone();
    ctx.provider
        .sign_in(tokens)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let authed = authed_client(ctx)?;
    match timeout_at(
        relay_deadline,
        register_on_boot(&authed, ctx.device.id, folder_ids),
    )
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(RelayError::DeviceLimitExceeded { current, max })) => {
            undo_sign_in(ctx, "over the device cap").await?;
            return Ok((device_limit_response(current, max), None));
        }
        Ok(Err(e)) if e.refuses_the_sign_in() => {
            undo_sign_in(ctx, "the relay refused").await?;
            return Err(ApiError::bad_gateway(
                "the relay ended this sign-in right away; sign in again",
            ));
        }
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "device register after sign-in failed (non-fatal); tokens kept");
        }
        Err(_) => {
            tracing::warn!(
                "device register after sign-in did not answer in time (non-fatal); tokens kept"
            );
        }
    }

    tracing::info!(user_id = %user_id, "sign-in complete; tokens persisted");
    ctx.bus.publish(EventKind::AuthChanged, ());
    Ok((
        LoginResponse {
            auth: Some(account),
            device_limit: None,
            cancelled: false,
        },
        Some(authed),
    ))
}

/// Settle whose sync state the daemon holds as `account_id` signs in
/// ([`account::claim`]): another account's state is started clean
/// ([`account::start_clean`]) after ending a sign-in still stored. A failure
/// rejects the sign-in and leaves the recorded account unchanged.
async fn settle_account(ctx: SignInContext<'_>, account_id: &str) -> Result<(), ApiError> {
    let Some(sync) = ctx.sync else {
        tracing::warn!("sign-in: no database, so no sync state to settle for the account");
        return Ok(());
    };
    let ownership = account::claim(sync, account_id)
        .await
        .map_err(|e| ApiError::internal(format!("read whose sync state this device holds: {e}")))?;
    if ownership != Ownership::Other {
        return Ok(());
    }
    tracing::info!(
        account_id,
        "sign-in: the sync state is not this account's; starting it clean"
    );
    if ctx.provider.stored().is_some() {
        undo_sign_in(ctx, "another account signs in").await?;
    }
    account::start_clean(sync, account_id).await.map_err(|e| {
        ApiError::internal(format!(
            "could not start the sync state clean for this account: {e}"
        ))
    })
}

/// Sign out again a sign-in [`complete_sign_in`] cannot keep (`why` names the
/// reason in the error): clear the tokens, end the relay session if one was
/// opened, and tell the apps the sign-in changed.
async fn undo_sign_in(ctx: SignInContext<'_>, why: &str) -> Result<(), ApiError> {
    let session = ctx
        .provider
        .sign_out()
        .await
        .map_err(|e| ApiError::internal(format!("undo the sign-in {why}: {e}")))?;
    if let Some(refresh_token) = session {
        revoke_session(ctx.relay_url, ctx.device.id, &refresh_token).await;
    }
    ctx.bus.publish(EventKind::AuthChanged, ());
    Ok(())
}

/// The subscribe set sent on the post-login device register: the engine's live
/// folder ids when it started, else the configured folders.
async fn login_folder_ids(state: &AppState) -> Vec<String> {
    if let Some(engine) = state.engine() {
        return engine.folder_ids();
    }
    let folders = state.folders().read().await;
    folders.sync_folders().keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::path::Path;

    use axum::Router;
    use axum::response::IntoResponse as _;
    use axum::routing::{get, post};

    const TEST_DEVICE: LoginDevice<'static> = LoginDevice {
        id: "dev-123",
        name: "test-host",
    };

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-ipc-auth-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn store_with_jwt(jwt: &str) -> token_store::StoredTokens {
        token_store::StoredTokens {
            relay_jwt: jwt.to_owned(),
            email: "a@example.com".to_owned(),
            name: "Peer A".to_owned(),
            picture: "https://x/y.png".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn project_auth_authenticated_when_jwt_present() {
        let info = project_auth(Some(store_with_jwt("tok")));
        assert!(info.authenticated);
        assert_eq!(info.email, "a@example.com");
        assert_eq!(info.name, "Peer A");
        assert_eq!(info.picture, "https://x/y.png");
    }

    #[test]
    fn project_auth_unauthenticated_when_absent_or_empty_jwt() {
        let none = project_auth(None);
        assert!(!none.authenticated);
        assert!(none.email.is_empty());
        let empty = project_auth(Some(store_with_jwt("")));
        assert!(!empty.authenticated, "empty relay_jwt => unauthenticated");
    }

    #[test]
    fn a_relay_without_the_nonce_route_asks_for_a_relay_update() {
        let refusal = nonce_refusal(RelayError::Terminal4xx {
            code: 404,
            body: "404 page not found".to_owned(),
        });
        let rendered = format!("{refusal:?}");
        assert!(
            rendered.contains("502") && rendered.contains("needs an update"),
            "got {rendered}"
        );
    }

    /// Where the mock relay refuses the device for the account's cap, and
    /// which account its session names.
    #[derive(Clone, Copy, Default)]
    struct MockCaps {
        /// `/api/v1/auth/session` refuses a new device.
        sign_in: bool,
        /// `/api/v1/devices` refuses the register.
        register: bool,
        /// The session names no account, as a relay too old to know them.
        no_account: bool,
    }

    /// The account the mock relay's sessions sign into.
    const MOCK_ACCOUNT: &str = "acct-1";

    /// The relay's structured device-limit refusal.
    fn device_limit_refusal() -> axum::response::Response {
        (
            axum::http::StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "device limit exceeded",
                "code": "device_limit_exceeded",
                "current": 3,
                "max": 3
            })),
        )
            .into_response()
    }

    /// The nonce the mock relay issues, and the only one its session takes.
    const MOCK_NONCE: &str = "relay-nonce";

    /// A mock relay serving the auth config, the nonce, the session sign-in
    /// and the device register, refusing the device where `caps` says. The
    /// session takes only an ID token for this device carrying its nonce.
    async fn spawn_mock_relay(caps: MockCaps) -> String {
        let app = Router::new()
            .route(
                "/api/v1/auth/config",
                get(|| async {
                    Json(serde_json::json!({
                        "google_client_id": "web-client",
                        "google_desktop_client_id": "desktop-cid",
                        "google_desktop_client_secret": "desktop-secret"
                    }))
                }),
            )
            .route(
                "/api/v1/auth/nonce",
                post(|| async {
                    Json(serde_json::json!({
                        "nonce": MOCK_NONCE,
                        "expires_at": "2026-06-06T12:05:00Z"
                    }))
                }),
            )
            .route(
                "/api/v1/auth/session",
                post(move |Json(body): Json<serde_json::Value>| async move {
                    if body["nonce"] != MOCK_NONCE
                        || body["id_token"] != "google-id-token"
                        || body["device_id"] != TEST_DEVICE.id
                    {
                        return (
                            axum::http::StatusCode::UNAUTHORIZED,
                            Json(serde_json::json!({"error": "bad sign-in", "code": "nonce_invalid"})),
                        )
                            .into_response();
                    }
                    if caps.sign_in {
                        return device_limit_refusal();
                    }
                    let mut user = serde_json::json!({
                        "id": "user-1",
                        "account_id": MOCK_ACCOUNT,
                        "email": "relay@example.com",
                        "name": "Relay Name",
                        "picture": "relay-pic"
                    });
                    if caps.no_account {
                        user.as_object_mut().unwrap().remove("account_id");
                    }
                    Json(serde_json::json!({
                        "token": "session-jwt",
                        "expires_at": "2026-06-06T12:00:00Z",
                        "refresh_token": "srt_first",
                        "user": user
                    }))
                    .into_response()
                }),
            )
            .route(
                "/api/v1/auth/session/revoke",
                post(|| async { Json(serde_json::json!({})) }),
            )
            .route(
                "/api/v1/devices",
                post(move || async move {
                    if caps.register {
                        return device_limit_refusal();
                    }
                    Json(serde_json::json!({"status":"registered","device_id":"dev"}))
                        .into_response()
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

    /// The daemon's token provider over a scratch dir and a mock relay.
    fn test_provider(dir: &Path, relay: &str) -> Arc<TokenProvider> {
        Arc::new(TokenProvider::load(
            dir,
            relay.to_owned(),
            TEST_DEVICE.id.to_owned(),
            Arc::default(),
            None,
        ))
    }

    /// A sign-in context over a provider and a mock relay.
    fn test_ctx<'a>(
        provider: &'a Arc<TokenProvider>,
        relay: &'a str,
        bus: &'a Arc<EventBus>,
    ) -> SignInContext<'a> {
        SignInContext {
            provider,
            relay_url: relay,
            device: TEST_DEVICE,
            bus,
            sync: None,
        }
    }

    /// The ID token and nonce a host hands the daemon.
    fn host_sign_in() -> IdTokenSignIn {
        IdTokenSignIn {
            id_token: "google-id-token".to_owned(),
            nonce: MOCK_NONCE.to_owned(),
        }
    }

    /// A stub OAuth step that skips the browser entirely: Google answers the
    /// desktop client's request with an ID token, which the mock relay takes
    /// only with the nonce the request carried.
    async fn stub_oauth(
        request: SignInRequest,
        on_auth_url: OnAuthUrl,
    ) -> Result<String, OAuthError> {
        on_auth_url("https://accounts.example/auth?x=1".to_owned());
        assert_eq!(request.client_id, "desktop-cid");
        assert_eq!(request.client_secret, "desktop-secret");
        assert_eq!(
            request.nonce, MOCK_NONCE,
            "Google is asked for the relay's nonce"
        );
        Ok("google-id-token".to_owned())
    }

    /// A stub OAuth step that hands the URL out and is then cancelled.
    async fn cancelled_oauth(
        _request: SignInRequest,
        on_auth_url: OnAuthUrl,
    ) -> Result<String, OAuthError> {
        on_auth_url("https://accounts.example/auth?x=1".to_owned());
        Err(OAuthError::Cancelled)
    }

    /// A cancel is a typed outcome (`cancelled: true`, nothing persisted,
    /// nothing activated), and the URL went out as `auth:login-started`.
    #[tokio::test]
    async fn run_login_cancelled_is_an_outcome_not_an_error() {
        let dir = scratch_dir("login-cancelled");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let bus = Arc::new(EventBus::new());
        let mut events = bus.subscribe();
        let (resp, client) = run_login(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            cancelled_oauth,
        )
        .await
        .expect("a cancel is not an error");
        assert!(resp.cancelled);
        assert!(resp.auth.is_none() && resp.device_limit.is_none());
        assert!(client.is_none(), "nothing to activate");
        assert!(
            token_store::load(&dir).unwrap().is_none(),
            "nothing persisted"
        );
        let started = events
            .recv()
            .await
            .expect("auth:login-started was published");
        assert_eq!(started.kind, EventKind::AuthLoginStarted);
        assert_eq!(
            started.payload["auth_url"].as_str(),
            Some("https://accounts.example/auth?x=1")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The slot admits one attempt; a second claim fails until the first is
    /// dropped, and dropping trips the attempt's cancel handle.
    #[test]
    fn login_slot_admits_one_attempt_and_cancels_on_drop() {
        let slot = LoginSlot::default();
        let first = slot.begin().expect("first claim");
        assert!(slot.begin().is_none(), "a second attempt is refused");
        let handle = first.cancel().clone();
        assert!(!handle.is_cancelled());
        slot.cancel();
        assert!(handle.is_cancelled(), "cancel trips the pending attempt");
        drop(first);
        let second = slot
            .begin()
            .expect("the slot is free once the attempt is dropped");
        let handle = second.cancel().clone();
        drop(second);
        assert!(
            handle.is_cancelled(),
            "dropping the attempt trips its handle"
        );
        assert!(slot.begin().is_some());
    }

    /// The desktop sign-in opens a relay session, as the ID-token sign-in
    /// does, and keeps it: nothing of Google's is stored.
    #[tokio::test]
    async fn run_login_happy_path_persists_the_relay_session() {
        let dir = scratch_dir("login-ok");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_login(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec!["docs".to_owned()],
            stub_oauth,
        )
        .await
        .expect("login should succeed");

        // The relay identity; device_limit omitted; the authed client is
        // handed back for activation.
        let auth = resp.auth.expect("auth populated on success");
        assert!(auth.authenticated);
        assert_eq!(auth.email, "relay@example.com");
        assert!(resp.device_limit.is_none());
        assert!(client.is_some(), "a client is returned for live activation");

        let stored = token_store::load(&dir).unwrap().expect("auth.json written");
        assert_eq!(stored.relay_jwt, "session-jwt");
        assert_eq!(stored.relay_refresh_token, "srt_first");
        assert_eq!(stored.user_id, "user-1");
        assert_eq!(stored.email, "relay@example.com");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_login_device_cap_rolls_back_and_returns_limit_200() {
        let dir = scratch_dir("login-cap");
        let relay = spawn_mock_relay(MockCaps {
            register: true,
            ..MockCaps::default()
        })
        .await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_login(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            stub_oauth,
        )
        .await
        .expect("device cap is a 200, not an error");

        // auth is null; device_limit carries the counts; no client to activate.
        assert!(resp.auth.is_none(), "auth must be null on device-cap");
        assert!(client.is_none(), "no client on device-cap (rolled back)");
        let limit = resp.device_limit.expect("device_limit populated");
        assert_eq!(limit.current, 3);
        assert_eq!(limit.max, 3);

        // The tokens were rolled back: `auth.json` must not exist.
        assert!(
            token_store::load(&dir).unwrap().is_none(),
            "tokens must be rolled back on device-cap"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_login_empty_device_id_is_rejected() {
        let dir = scratch_dir("login-nodev");
        let bus = Arc::new(EventBus::new());
        let provider = test_provider(&dir, "http://127.0.0.1:1");
        let err = run_login(
            SignInContext {
                device: LoginDevice {
                    id: "",
                    name: TEST_DEVICE.name,
                },
                ..test_ctx(&provider, "http://127.0.0.1:1", &bus)
            },
            vec![],
            stub_oauth,
        )
        .await
        .unwrap_err();
        // ApiError has no public getters; its Display carries the message.
        assert!(format!("{err:?}").contains("device id"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new device over the cap is refused at the session sign-in itself:
    /// the limit is answered and nothing is kept.
    #[tokio::test]
    async fn run_login_refused_at_the_session_sign_in_answers_the_limit() {
        let dir = scratch_dir("login-refused");
        let relay = spawn_mock_relay(MockCaps {
            sign_in: true,
            ..MockCaps::default()
        })
        .await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_login(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            stub_oauth,
        )
        .await
        .expect("device cap is a 200, not an error");
        assert!(resp.auth.is_none());
        assert!(client.is_none());
        assert_eq!(
            resp.device_limit,
            Some(DeviceLimitDetail { current: 3, max: 3 })
        );
        assert!(token_store::load(&dir).unwrap().is_none(), "nothing kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ID-token sign-in keeps the relay session: the JWT renews through
    /// the relay.
    #[tokio::test]
    async fn run_id_token_sign_in_persists_the_relay_session() {
        let dir = scratch_dir("id-token-ok");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_id_token_sign_in(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec!["docs".to_owned()],
            &host_sign_in(),
        )
        .await
        .expect("sign-in should succeed");

        let auth = resp.auth.expect("auth populated on success");
        assert!(auth.authenticated);
        assert_eq!(auth.email, "relay@example.com");
        assert!(client.is_some(), "a client is returned for live activation");

        let stored = token_store::load(&dir).unwrap().expect("auth.json written");
        assert_eq!(stored.relay_jwt, "session-jwt");
        assert_eq!(stored.relay_refresh_token, "srt_first");
        assert_eq!(stored.user_id, "user-1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_id_token_sign_in_over_the_cap_answers_the_limit() {
        let dir = scratch_dir("id-token-cap");
        let relay = spawn_mock_relay(MockCaps {
            sign_in: true,
            ..MockCaps::default()
        })
        .await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_id_token_sign_in(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            &host_sign_in(),
        )
        .await
        .expect("device cap is a 200, not an error");
        assert!(resp.auth.is_none());
        assert!(client.is_none());
        assert_eq!(
            resp.device_limit,
            Some(DeviceLimitDetail { current: 3, max: 3 })
        );
        assert!(token_store::load(&dir).unwrap().is_none(), "nothing kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_id_token_sign_in_refused_at_register_rolls_back() {
        let dir = scratch_dir("id-token-register-cap");
        let relay = spawn_mock_relay(MockCaps {
            register: true,
            ..MockCaps::default()
        })
        .await;
        let bus = Arc::new(EventBus::new());
        let (resp, client) = run_id_token_sign_in(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            &host_sign_in(),
        )
        .await
        .expect("device cap is a 200, not an error");
        assert!(resp.auth.is_none());
        assert!(client.is_none());
        assert!(resp.device_limit.is_some());
        assert!(
            token_store::load(&dir).unwrap().is_none(),
            "tokens rolled back"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sign-in that settles its account against `sync`.
    async fn sign_in_over(
        dir: &Path,
        relay: &str,
        sync: SyncState<'_>,
    ) -> Result<(LoginResponse, Option<RelayClient>), ApiError> {
        let bus = Arc::new(EventBus::new());
        let provider = test_provider(dir, relay);
        run_id_token_sign_in(
            SignInContext {
                sync: Some(sync),
                ..test_ctx(&provider, relay, &bus)
            },
            vec!["docs".to_owned()],
            &host_sign_in(),
        )
        .await
    }

    /// The status of `path`'s ledger row in `docs`, if it has one.
    async fn docs_row_status(
        engine: &crate::sync::SyncEngine,
        path: &str,
    ) -> Option<syncden_ipc_contract::files::FileStatus> {
        engine
            .db()
            .list_in_folder("docs".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == path)
            .map(|r| r.status)
    }

    #[tokio::test]
    async fn a_first_sign_in_records_its_account() {
        let dir = account::tests::scratch("auth-first");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let (engine, manager, folders) = account::tests::running_folder(&dir).await;
        let sync = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        let (resp, _client) = sign_in_over(&dir, &relay, sync).await.unwrap();

        assert!(resp.auth.is_some());
        assert_eq!(
            engine.db().account_owner().await.unwrap().as_deref(),
            Some(MOCK_ACCOUNT)
        );
        assert!(!engine.awaits_first_reconcile("docs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signing in again into the account whose state the daemon holds keeps
    /// that state: the synced row, the first reconcile, the unheld uploads.
    #[tokio::test]
    async fn a_sign_in_into_the_recorded_account_keeps_the_sync_state() {
        let dir = account::tests::scratch("auth-same");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let (engine, manager, folders) = account::tests::running_folder(&dir).await;
        engine
            .db()
            .claim_account(MOCK_ACCOUNT.to_owned())
            .await
            .unwrap();
        account::tests::seed_synced_file(&engine, &dir).await;
        let sync = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        let (resp, _client) = sign_in_over(&dir, &relay, sync).await.unwrap();

        assert!(resp.auth.is_some());
        assert_eq!(
            docs_row_status(&engine, "a.txt").await,
            Some(syncden_ipc_contract::files::FileStatus::Synced)
        );
        assert_eq!(engine.db().reconciled_folders().await.unwrap().len(), 1);
        assert!(!engine.awaits_first_reconcile("docs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sign-in into another account (the old one deleted and created
    /// again) starts the sync state clean before it is signed in: the synced
    /// row and the first reconcile are forgotten, the uploads wait for the
    /// first reconcile, the rules wait as edits for the new account, and the
    /// account is recorded.
    #[tokio::test]
    async fn a_sign_in_into_another_account_starts_the_sync_state_clean() {
        let dir = account::tests::scratch("auth-other");
        std::fs::write(dir.join("docs").join("b.txt"), b"bee").unwrap();
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let (engine, manager, folders) = account::tests::running_folder(&dir).await;
        engine
            .db()
            .claim_account("acct-old".to_owned())
            .await
            .unwrap();
        account::tests::seed_synced_file(&engine, &dir).await;
        engine
            .settings()
            .replace_patterns(crate::settings::USER_SCOPE, &["*.log".to_owned()])
            .await
            .unwrap();
        let sync = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        let (resp, client) = sign_in_over(&dir, &relay, sync).await.unwrap();

        assert!(resp.auth.is_some() && client.is_some());
        assert_eq!(docs_row_status(&engine, "a.txt").await, None);
        assert!(engine.db().reconciled_folders().await.unwrap().is_empty());
        assert!(engine.awaits_first_reconcile("docs"));
        assert_eq!(
            engine.settings().snapshot().user(),
            &["*.log".to_owned()],
            "the rules stay in effect"
        );
        assert_eq!(
            engine.db().account_owner().await.unwrap().as_deref(),
            Some(MOCK_ACCOUNT)
        );
        assert_eq!(
            token_store::load(&dir).unwrap().unwrap().relay_jwt,
            "session-jwt"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A clean start the database refuses refuses the sign-in: nothing is
    /// stored, the state and the recorded account stay, so the next sign-in
    /// tries again.
    #[tokio::test]
    async fn a_sign_in_whose_clean_start_fails_is_refused_and_keeps_the_old_account() {
        let dir = account::tests::scratch("auth-refused");
        let relay = spawn_mock_relay(MockCaps::default()).await;
        let (engine, manager, folders) = account::tests::running_folder(&dir).await;
        engine
            .db()
            .claim_account("acct-old".to_owned())
            .await
            .unwrap();
        account::tests::seed_synced_file(&engine, &dir).await;
        account::tests::refuse_ledger_deletes(&dir);
        let sync = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        let refused = sign_in_over(&dir, &relay, sync).await;

        assert!(refused.is_err());
        assert!(token_store::load(&dir).unwrap().is_none(), "nothing stored");
        assert_eq!(
            engine.db().account_owner().await.unwrap().as_deref(),
            Some("acct-old")
        );
        assert_eq!(
            docs_row_status(&engine, "a.txt").await,
            Some(syncden_ipc_contract::files::FileStatus::Synced)
        );
        assert!(!engine.is_halted("docs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A relay that names no account cannot tell this device whose state it
    /// holds: the sign-in is refused and nothing is stored.
    #[tokio::test]
    async fn a_sign_in_whose_relay_names_no_account_is_refused() {
        let dir = scratch_dir("no-account");
        let relay = spawn_mock_relay(MockCaps {
            no_account: true,
            ..MockCaps::default()
        })
        .await;
        let bus = Arc::new(EventBus::new());
        let refused = run_id_token_sign_in(
            test_ctx(&test_provider(&dir, &relay), &relay, &bus),
            vec![],
            &host_sign_in(),
        )
        .await
        .unwrap_err();
        assert!(format!("{refused:?}").contains("needs an update"));
        assert!(token_store::load(&dir).unwrap().is_none(), "nothing stored");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
