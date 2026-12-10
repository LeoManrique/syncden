//! The IPC server: an axum router served over a Unix socket on Unix and a
//! named pipe on Windows. Every route path and wire type comes from
//! `syncden-ipc-contract`; the handlers project daemon state into those types.

pub mod auth;
pub mod autostart;
pub mod billing;
pub mod control;
pub mod events;
pub mod files;
pub mod folders;
pub mod relay;
pub mod remote;
pub mod response;
pub mod stats;
pub mod sync_activity;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::routing::{get, patch, post, put};
use serde::Deserialize;
#[cfg(windows)]
use std::io;
use syncden_ipc_contract::routes;
#[cfg(unix)]
use tokio::net::UnixListener;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::RwLock;

use crate::auth_provider::TokenProvider;
use crate::config::folders::{ConfigDamage, Folders, FoldersFile};
use crate::config::{AuthConfig, Config};
use crate::db::DbHandle;
use crate::error::IpcError;
use crate::events::EventBus;
use crate::metrics::SyncCounters;
// Only the Unix serve path uses `os`.
#[cfg(unix)]
use crate::os;
use crate::relay_state::RelayState;
use crate::shutdown::Shutdown;
use crate::sync::SyncEngine;
use crate::watch::WatcherManager;

/// Shared application state injected into every handler via axum's `State`
/// extractor.
#[derive(Clone)]
pub struct AppState {
    version: &'static str,
    started_at: Instant,
    shutdown: Arc<Shutdown>,
    /// The DB writer handle, or `None` when boot could not open the DB
    /// (`/api/files` then serves `[]`).
    db: Option<DbHandle>,
    /// The authoritative folder config: the IPC layer reads and mutates it, and
    /// the engine reads the same handle.
    folders: Arc<RwLock<Folders>>,
    /// The process-cumulative engine counters, shared with the `/metrics`
    /// listener.
    counters: Arc<SyncCounters>,
    /// The sync engine handle, or `None` when the engine did not start (no DB).
    engine: Option<SyncEngine>,
    /// The runtime watcher manager (add/remove/pause/resume), or `None` when the
    /// engine did not start.
    watcher_manager: Option<Arc<WatcherManager>>,
    /// The only writer of `sync-folders.yaml`. It carries the boot load's
    /// [`ConfigDamage`], which makes every config write refuse.
    folders_file: Arc<FoldersFile>,
    /// The live event bus. Present even with no engine.
    bus: Arc<EventBus>,
    /// The relay origin, fixed for the process.
    relay_url: Arc<str>,
    /// This device's configured 12-hex id; empty if none was minted.
    device_id: Arc<str>,
    /// What other devices call this one.
    device_name: Arc<str>,
    /// The relay connection-state holder. Present even with no engine.
    relay_state: Arc<RelayState>,
    /// The live network-reachability hint from the netmon watcher.
    reachability: tokio::sync::watch::Receiver<crate::netmon::Reachability>,
    /// The log file the binary edge opened, `None` when it logs to stderr
    /// alone. Read by diagnostics as `log_file`.
    log_file: Option<Arc<Path>>,
    /// The login endpoints and the browser command.
    auth: Arc<AuthConfig>,
    /// The daemon's one relay-JWT source and the only writer of `auth.json`.
    token_provider: Arc<TokenProvider>,
}

impl AppState {
    /// Construct the IPC application state.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "AppState aggregates the shared daemon handles (version/shutdown/db/folders/counters/engine/manager/config-dir) injected into every IPC handler"
    )]
    pub fn new(
        version: &'static str,
        shutdown: Arc<Shutdown>,
        db: Option<DbHandle>,
        folders: Arc<RwLock<Folders>>,
        counters: Arc<SyncCounters>,
        engine: Option<SyncEngine>,
        watcher_manager: Option<Arc<WatcherManager>>,
        folders_file: Arc<FoldersFile>,
        bus: Arc<EventBus>,
        relay_url: String,
        device_id: String,
        device_name: &str,
        relay_state: Arc<RelayState>,
        reachability: tokio::sync::watch::Receiver<crate::netmon::Reachability>,
        log_file: Option<PathBuf>,
        auth: Arc<AuthConfig>,
        token_provider: Arc<TokenProvider>,
    ) -> Self {
        Self {
            version,
            started_at: Instant::now(),
            shutdown,
            db,
            folders,
            counters,
            engine,
            watcher_manager,
            folders_file,
            bus,
            relay_url: Arc::from(relay_url),
            device_id: Arc::from(device_id),
            device_name: Arc::from(device_name),
            relay_state,
            reachability,
            log_file: log_file.map(Arc::from),
            auth,
            token_provider,
        }
    }

    /// The login endpoints and the browser command.
    #[must_use]
    pub fn auth_config(&self) -> &Arc<AuthConfig> {
        &self.auth
    }

    /// The daemon's one relay-JWT source.
    #[must_use]
    pub fn token_provider(&self) -> &Arc<TokenProvider> {
        &self.token_provider
    }

    /// The core's build version, as `GET /api/ping` and the stream's hello
    /// report it.
    #[must_use]
    pub fn version(&self) -> &'static str {
        self.version
    }

    /// The DB writer handle, if boot opened the DB.
    #[must_use]
    pub fn db(&self) -> Option<&DbHandle> {
        self.db.as_ref()
    }

    /// The shared folder-config handle (read for the GET routes, mutated by the
    /// `folder_ops` orchestrator).
    #[must_use]
    pub fn folders(&self) -> &Arc<RwLock<Folders>> {
        &self.folders
    }

    /// The shared engine counters (the `GET /api/stats` cumulative fields).
    #[must_use]
    pub fn counters(&self) -> &Arc<SyncCounters> {
        &self.counters
    }

    /// The sync engine handle, if the engine started (mutation routes need it).
    #[must_use]
    pub fn engine(&self) -> Option<&SyncEngine> {
        self.engine.as_ref()
    }

    /// The runtime watcher manager, if the engine started.
    #[must_use]
    pub fn watcher_manager(&self) -> Option<&Arc<WatcherManager>> {
        self.watcher_manager.as_ref()
    }

    /// The resolved config and state directory.
    #[must_use]
    pub fn config_dir(&self) -> &Path {
        self.folders_file.dir()
    }

    /// The `sync-folders.yaml` writer: the folder-mutation routes persist
    /// through it, and [`AppState::config_damage`] reads its boot state.
    #[must_use]
    pub fn folders_file(&self) -> &Arc<FoldersFile> {
        &self.folders_file
    }

    /// The damage the boot load found in `sync-folders.yaml`, if any. `Some`
    /// means the file is preserved unread: no folder is configured, no device
    /// id was minted, and every config write is refused.
    #[must_use]
    pub fn config_damage(&self) -> Option<&ConfigDamage> {
        self.folders_file.damage()
    }

    /// The daemon's open log file, or `None` when it logs to stderr alone.
    #[must_use]
    pub fn log_file(&self) -> Option<&Path> {
        self.log_file.as_deref()
    }

    /// The live event bus.
    #[must_use]
    pub fn bus(&self) -> &Arc<EventBus> {
        &self.bus
    }

    /// The process-wide shutdown signal.
    #[must_use]
    pub fn shutdown(&self) -> &Arc<Shutdown> {
        &self.shutdown
    }

    /// The pending-login slot, owned by the shutdown signal so a stop can
    /// cancel a pending login.
    #[must_use]
    pub(crate) fn login_slot(&self) -> &auth::LoginSlot {
        self.shutdown.login_slot()
    }

    /// The relay origin.
    #[must_use]
    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    /// This device's configured id.
    #[must_use]
    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    /// What other devices call this one.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// The relay connection-state holder.
    #[must_use]
    pub fn relay_state(&self) -> &Arc<RelayState> {
        &self.relay_state
    }

    /// The current network-reachability hint (netmon): whether the OS has a
    /// path toward the relay right now.
    #[must_use]
    pub fn reachability(&self) -> crate::netmon::Reachability {
        *self.reachability.borrow()
    }
}

/// The `?folder=<id>` query string of the folder-scoped read routes. An absent
/// or empty value means all folders.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct FolderQuery {
    #[serde(default)]
    pub(crate) folder: Option<String>,
}

impl FolderQuery {
    /// The folder filter with the empty string collapsed to `None`.
    pub(crate) fn normalized(self) -> Option<String> {
        self.folder.filter(|s| !s.is_empty())
    }
}

/// The omit-when-empty projection: the daemon stores an empty string where the
/// wire carries absence (`Option::None`, skipped by the contract types).
pub(crate) fn non_empty(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

/// Build the IPC router over the contract's route table.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(routes::PING, get(control::ping))
        .route(routes::DIAGNOSTICS, get(control::diagnostics))
        .route(routes::SHUTDOWN, post(control::shutdown))
        // Config and folders.
        .route(routes::CONFIG, get(folders::get_config))
        .route(routes::CONFIG_IGNORE, put(folders::replace_ignore))
        .route(
            routes::FOLDERS,
            get(folders::list_folders).post(folders::add_folder),
        )
        .route(routes::FOLDER_STATUSES, get(folders::folder_statuses))
        .route(
            routes::FOLDER_BY_ID_PATTERN,
            patch(folders::update_folder).delete(folders::remove_folder),
        )
        .route(
            routes::FOLDER_ACTION_PATTERN,
            get(folders::folder_action).post(folders::folder_action),
        )
        // Files, remote mirror, stats, upload queue.
        .route(routes::FILES, get(files::list))
        .route(
            routes::FILES_REMOTE,
            get(remote::list_remote).delete(remote::delete_remote),
        )
        .route(routes::STATS, get(stats::get_stats))
        .route(routes::UPLOADS_PENDING, get(stats::pending_uploads))
        .route(routes::DOWNLOADS_PENDING, get(stats::pending_downloads))
        .route(routes::SYNC_ACTIVITY, get(sync_activity::get_sync_activity))
        // Activity feed (live SSE and the durable recent ring).
        .route(routes::EVENTS, get(events::stream))
        .route(routes::EVENTS_RECENT, get(events::recent))
        .route(routes::EVENTS_CLEAR, post(events::clear))
        // Auth status, login and logout.
        .route(routes::AUTH, get(auth::get_auth))
        .route(routes::AUTH_LOGIN, post(auth::login))
        .route(routes::AUTH_LOGIN_CANCEL, post(auth::login_cancel))
        .route(routes::AUTH_LOGOUT, post(auth::logout))
        .route(
            routes::AUTH_ID_TOKEN_CHALLENGE,
            post(auth::id_token_challenge),
        )
        .route(routes::AUTH_ID_TOKEN, post(auth::id_token_sign_in))
        // Relay status; the account's devices.
        .route(routes::RELAY, get(relay::get_relay))
        .route(routes::ACCOUNT_DEVICES, get(relay::account_devices))
        // Launch at login.
        .route(
            routes::AUTOSTART,
            get(autostart::get_autostart).patch(autostart::patch_autostart),
        )
        // Billing (the account's plan and usage, from the relay).
        .route(routes::BILLING_ME, get(billing::me))
        .with_state(state)
}

/// Bind the local IPC transport and serve the router until the [`Shutdown`]
/// signal fires (`Ok`) or the listener fails ([`IpcError`], fatal).
///
/// On Unix: a socket at `cfg.socket_path()` (parent 0700, socket 0600, removed
/// on return). On Windows: a named pipe named by
/// `config::paths::derive_pipe_name`.
pub async fn serve(cfg: &Config, state: AppState, shutdown: Arc<Shutdown>) -> Result<(), IpcError> {
    let app = router(state);

    #[cfg(unix)]
    {
        let socket_path = cfg.socket_path().to_path_buf();

        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent).map_err(IpcError::Bind)?;
            os::set_mode(parent, rustix::fs::Mode::from_bits_truncate(0o700))
                .map_err(IpcError::Chmod)?;
        }

        // Remove any stale socket (ENOENT is fine).
        match std::fs::remove_file(&socket_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(IpcError::Bind(e)),
        }

        let listener = UnixListener::bind(&socket_path).map_err(IpcError::Bind)?;

        if let Err(e) = os::set_mode(&socket_path, rustix::fs::Mode::from_bits_truncate(0o600)) {
            // Chmod failure is fatal; drop the listener and remove the partial
            // socket before returning so the next start is clean.
            drop(listener);
            let _ = std::fs::remove_file(&socket_path);
            return Err(IpcError::Chmod(e));
        }

        let serve_result = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown.cancelled().await;
            })
            .await;

        // Remove the socket file on return so the next Start/Restart is clean.
        let _ = std::fs::remove_file(&socket_path);

        serve_result.map_err(IpcError::Serve)
    }

    #[cfg(windows)]
    {
        let pipe_name = crate::config::paths::derive_pipe_name(cfg.socket_path());
        let listener = NamedPipeListener::bind(pipe_name).map_err(IpcError::Bind)?;

        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                shutdown.cancelled().await;
            })
            .await
            .map_err(IpcError::Serve)
        // No socket file to remove; the pipe object is reclaimed on drop.
    }
}

/// A custom [`axum::serve::Listener`] that accepts Windows named-pipe
/// connections.
///
/// One armed [`NamedPipeServer`] always waits; the next is armed before a
/// connected one is handed to axum. `first_pipe_instance(true)` makes a second
/// daemon binding the same name fail.
#[cfg(windows)]
struct NamedPipeListener {
    pipe_name: String,
    /// The armed, not yet connected, server instance.
    server: NamedPipeServer,
}

#[cfg(windows)]
impl NamedPipeListener {
    fn bind(pipe_name: String) -> io::Result<Self> {
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&pipe_name)?;
        Ok(Self { pipe_name, server })
    }
}

#[cfg(windows)]
impl axum::serve::Listener for NamedPipeListener {
    type Io = NamedPipeServer;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            // On failure, re-arm and retry: `Listener` cannot surface errors.
            if let Err(e) = self.server.connect().await {
                tracing::error!(error = %e, "named pipe: connect failed; re-arming");
                self.server = rearm_named_pipe(&self.pipe_name).await;
                continue;
            }
            // Arm the next instance before handing the connected one to axum.
            let next = rearm_named_pipe(&self.pipe_name).await;
            let connected = std::mem::replace(&mut self.server, next);
            return (connected, ());
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(())
    }
}

/// Create a fresh armed named-pipe server instance, retrying every 50 ms until
/// it succeeds.
#[cfg(windows)]
async fn rearm_named_pipe(pipe_name: &str) -> NamedPipeServer {
    loop {
        match ServerOptions::new().create(pipe_name) {
            Ok(server) => return server,
            Err(e) => {
                tracing::warn!(error = %e, "named pipe: re-arm failed; retrying in 50ms");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    }
}
