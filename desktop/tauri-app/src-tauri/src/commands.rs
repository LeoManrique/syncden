//! The Tauri command surface: one `#[tauri::command]` per method the webview
//! `client` invokes, with every route, body and response type taken from the
//! contract. Error convention:
//!
//! - **Reject** (`Result::Err`, a rejected promise) on a missing daemon or a
//!   daemon error, via `state.require_client()`.
//! - **Resolve-with-empty** (always `Ok`, zero value on failure) for the
//!   high-frequency polled and status calls, via `state.client()`.

use std::path::{Path, PathBuf};

use hyper::Method;
use syncden_ipc_contract::activity::{FileEventInfo, RecentEventsResponse};
use syncden_ipc_contract::auth::LoginResponse;
use syncden_ipc_contract::autostart::{AutostartInfo, AutostartUpdateRequest};
use syncden_ipc_contract::billing::BillingMeResponse;
use syncden_ipc_contract::client_policy::{
    DAEMON_LOG_FILE, DASHBOARD_DEVICES_PATH, DASHBOARD_PLAN_PATH, GUI_LOG_FILE, dashboard_url,
    login_deadline,
};
use syncden_ipc_contract::files::{
    DeleteRemoteFileRequest, FilesResponse, RemoteFilesResponse, StatsResponse, SyncStats,
    TrackedFile,
};
use syncden_ipc_contract::folders::{
    AddFolderRequest, ConfigResponse, FolderMode, FolderRulesResponse, FolderWatchStatus,
    FolderWatchStatusesResponse, IgnoreListRequest, UpdateFolderRequest,
};
use syncden_ipc_contract::queue::{PendingDownloadsResponse, PendingUploadsResponse};
use syncden_ipc_contract::relay::{AccountDevicesResponse, RelayStatusInfo};
use syncden_ipc_contract::routes::{self, FolderAction};
use tauri::{AppHandle, State};

use crate::ipc::client::IpcError;
use crate::ipc::events::VersionMismatch;
use crate::state::{AppState, DaemonPhase};
use crate::window_visibility::WindowVisibility;
use crate::{native, paths, service, updater, window_visibility};

type Cmd<T> = Result<T, String>;

/// The resolve-with-empty commands' one swallow point: a daemon call that
/// fails answers with `fallback`, and the failure goes to the log.
fn or_fallback<T>(what: &str, result: Result<T, IpcError>, fallback: T) -> T {
    result.unwrap_or_else(|e| {
        tracing::warn!("{what}: {e}");
        fallback
    })
}

// ===================== Daemon service =====================

/// Resolves once the launch attempt has settled: `ready`, or `unavailable`
/// with the reason. The webview gates its shell on this.
#[tauri::command]
pub async fn await_daemon(state: State<'_, AppState>) -> Cmd<DaemonPhase> {
    Ok(state.await_settled().await)
}

/// Re-runs the service attempt (the daemon-unavailable card's Retry) and
/// resolves with the phase it reached.
#[tauri::command]
pub async fn retry_daemon(app: AppHandle) -> Cmd<DaemonPhase> {
    Ok(service::attempt(&app).await)
}

// ===================== Config / folders =====================

#[tauri::command]
pub async fn get_config(state: State<'_, AppState>) -> Cmd<ConfigResponse> {
    let client = state.require_client().await?;
    client.get(routes::CONFIG).await.map_err(|e| e.to_string())
}

/// Every device on the account, this one first, each with the folders it
/// syncs (the daemon reads the relay's device list).
#[tauri::command]
pub async fn get_account_devices(state: State<'_, AppState>) -> Cmd<AccountDevicesResponse> {
    let client = state.require_client().await?;
    client
        .get(routes::ACCOUNT_DEVICES)
        .await
        .map_err(|e| e.to_string())
}

/// The add form's request as the contract shapes it: `ignore`, `mode` and
/// `include` are the folder's own rules, each list in order, and the daemon
/// refuses the whole add when one line is invalid. Without `replace` they
/// join the rules a folder another device syncs already holds; with it they
/// become its whole rules on every device.
#[tauri::command]
pub async fn add_folder(state: State<'_, AppState>, request: AddFolderRequest) -> Cmd<()> {
    let client = state.require_client().await?;
    client
        .send_void(Method::POST, routes::FOLDERS, &request)
        .await
        .map_err(|e| e.to_string())
}

/// The description is the one field a folder edit changes: id and path are
/// immutable once registered.
#[tauri::command]
pub async fn update_folder(state: State<'_, AppState>, id: String, description: String) -> Cmd<()> {
    let client = state.require_client().await?;
    let body = UpdateFolderRequest { description };
    client
        .send_void(Method::PATCH, &routes::folder_by_id(&id), &body)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn remove_folder(state: State<'_, AppState>, id: String) -> Cmd<()> {
    let client = state.require_client().await?;
    client
        .call_void(Method::DELETE, &routes::folder_by_id(&id))
        .await
        .map_err(|e| e.to_string())
}

/// Makes `patterns`, in order, the whole ignore list: a folder's own with
/// `folder_id`, saved with the folder's `mode` (required) and `include`
/// list, else the global one (no mode, no include). The daemon drops blank
/// lines and refuses the whole save, naming the line, when one pattern is
/// invalid.
#[tauri::command]
pub async fn replace_ignore(
    state: State<'_, AppState>,
    folder_id: Option<String>,
    patterns: Vec<String>,
    mode: Option<FolderMode>,
    include: Vec<String>,
) -> Cmd<()> {
    let client = state.require_client().await?;
    let body = IgnoreListRequest {
        folder_id,
        patterns,
        mode,
        include,
    };
    client
        .send_void(Method::PUT, routes::CONFIG_IGNORE, &body)
        .await
        .map_err(|e| e.to_string())
}

// ===================== Watch statuses =====================

#[tauri::command]
pub async fn get_all_folder_watch_statuses(
    state: State<'_, AppState>,
) -> Cmd<Vec<FolderWatchStatus>> {
    // Resolve-with-empty.
    let Some(client) = state.client().await else {
        return Ok(Vec::new());
    };
    let resp: FolderWatchStatusesResponse = or_fallback(
        "get_all_folder_watch_statuses",
        client.get(routes::FOLDER_STATUSES).await,
        FolderWatchStatusesResponse::default(),
    );
    Ok(resp.statuses)
}

// ===================== Files =====================

#[tauri::command]
pub async fn get_tracked_files(
    state: State<'_, AppState>,
    folder: String,
) -> Cmd<Vec<TrackedFile>> {
    let client = state.require_client().await?;
    let resp: FilesResponse = client
        .get(&routes::with_folder(routes::FILES, &folder))
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.files)
}

#[tauri::command]
pub async fn get_sync_stats(state: State<'_, AppState>, folder: String) -> Cmd<SyncStats> {
    let client = state.require_client().await?;
    let resp: StatsResponse = client
        .get(&routes::with_folder(routes::STATS, &folder))
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.stats)
}

#[tauri::command]
pub async fn open_file_in_explorer(
    state: State<'_, AppState>,
    folder_id: String,
    relative_path: String,
) -> Cmd<()> {
    let client = state.require_client().await?;
    let cfg: ConfigResponse = client
        .get(routes::CONFIG)
        .await
        .map_err(|e| e.to_string())?;
    let Some(folder) = cfg.folders.iter().find(|f| f.id == folder_id) else {
        // No-op when the folder id is unknown.
        return Ok(());
    };
    let folder_path = PathBuf::from(&folder.path);
    let full = folder_path.join(&relative_path);
    native::reveal(&full, &folder_path)
}

/// Opens a folder itself in the OS file manager (its row's "Open in
/// Finder"), where `open_file_in_explorer` reveals an entry inside it. No-op
/// when the folder id is unknown, as there.
#[tauri::command]
pub async fn open_folder(state: State<'_, AppState>, folder_id: String) -> Cmd<()> {
    let client = state.require_client().await?;
    let cfg: ConfigResponse = client
        .get(routes::CONFIG)
        .await
        .map_err(|e| e.to_string())?;
    let Some(folder) = cfg.folders.iter().find(|f| f.id == folder_id) else {
        return Ok(());
    };
    native::open_dir(Path::new(&folder.path))
}

// ===================== Remote state =====================

/// One round trip: the daemon's response carries both the states and the
/// stats, and the store splits it.
#[tauri::command]
pub async fn get_remote_files(
    state: State<'_, AppState>,
    folder: String,
) -> Cmd<RemoteFilesResponse> {
    let client = state.require_client().await?;
    client
        .get(&routes::with_folder(routes::FILES_REMOTE, &folder))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_remote_file(
    state: State<'_, AppState>,
    file_identity_id: String,
    sync_folder: String,
) -> Cmd<()> {
    let client = state.require_client().await?;
    let body = DeleteRemoteFileRequest {
        file_identity_id,
        sync_folder,
    };
    client
        .send_void(Method::DELETE, routes::FILES_REMOTE, &body)
        .await
        .map_err(|e| e.to_string())
}

// ===================== Activity =====================

/// The newest `limit` Activity rows of every folder, or only `folder`'s when
/// it is non-empty.
#[tauri::command]
pub async fn get_recent_events(
    state: State<'_, AppState>,
    limit: i64,
    folder: String,
) -> Cmd<Vec<FileEventInfo>> {
    let client = state.require_client().await?;
    let resp: RecentEventsResponse = client
        .get(&routes::events_recent(limit, &folder))
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.events)
}

/// Empties the Activity ring, or only `folder`'s rows when it is non-empty.
#[tauri::command]
pub async fn clear_events(state: State<'_, AppState>, folder: String) -> Cmd<()> {
    let client = state.require_client().await?;
    client
        .call_void(
            Method::POST,
            &routes::with_folder(routes::EVENTS_CLEAR, &folder),
        )
        .await
        .map_err(|e| e.to_string())
}

// ===================== Queue / uploads =====================

/// The outbound queue with the bus `head_id` it was read at. Resolve-with-empty:
/// a failure is an empty list at head 0, so every live event after it applies.
#[tauri::command]
pub async fn get_pending_uploads(state: State<'_, AppState>) -> Cmd<PendingUploadsResponse> {
    let Some(client) = state.client().await else {
        return Ok(PendingUploadsResponse::default());
    };
    Ok(or_fallback(
        "get_pending_uploads",
        client.get(routes::UPLOADS_PENDING).await,
        PendingUploadsResponse::default(),
    ))
}

/// The inbound half of the queue: the same resolve-with-empty convention as
/// the uploads.
#[tauri::command]
pub async fn get_pending_downloads(state: State<'_, AppState>) -> Cmd<PendingDownloadsResponse> {
    let Some(client) = state.client().await else {
        return Ok(PendingDownloadsResponse::default());
    };
    Ok(or_fallback(
        "get_pending_downloads",
        client.get(routes::DOWNLOADS_PENDING).await,
        PendingDownloadsResponse::default(),
    ))
}

// ===================== Pause / resume =====================

/// Pause and resume reject alike: a missing daemon is
/// `ERR_DAEMON_NOT_RUNNING`, an unknown folder the daemon's 500 carrying its
/// `ErrorResponse`, so the webview shows the failure under the row.
async fn folder_action(state: &AppState, folder_id: &str, action: FolderAction) -> Cmd<()> {
    let client = state.require_client().await?;
    let route = routes::folder_action(folder_id, action);
    client
        .call_void(Method::POST, &route)
        .await
        .map_err(|e| e.to_string())
}

/// A folder's stored rules, configured here or not: what the Add folder
/// sheet shows for a folder another device syncs. The daemon asks the relay
/// first, for a few seconds at most.
#[tauri::command]
pub async fn folder_rules(
    state: State<'_, AppState>,
    folder_id: String,
) -> Cmd<FolderRulesResponse> {
    let client = state.require_client().await?;
    client
        .get(&routes::folder_action(&folder_id, FolderAction::Rules))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pause_folder(state: State<'_, AppState>, folder_id: String) -> Cmd<()> {
    folder_action(&state, &folder_id, FolderAction::Pause).await
}

#[tauri::command]
pub async fn resume_folder(state: State<'_, AppState>, folder_id: String) -> Cmd<()> {
    folder_action(&state, &folder_id, FolderAction::Resume).await
}

// ===================== Auth =====================

/// Long-blocking: the daemon holds the request open for the browser OAuth
/// flow, bounded by its own `LOGIN_FLOW_TIMEOUT`; the client deadline is that
/// bound plus grace, so the daemon's answer is what ends the call.
#[tauri::command]
pub async fn login(state: State<'_, AppState>) -> Cmd<LoginResponse> {
    let client = state.require_client().await?;
    client
        .post_decode(routes::AUTH_LOGIN, login_deadline())
        .await
        .map_err(|e| e.to_string())
}

/// Ends the in-flight login: the daemon closes its
/// loopback listener and answers the blocking `login` with `cancelled: true`.
/// Always 200 daemon-side (a no-op when nothing is in flight); rejects only
/// when the daemon cannot be reached.
#[tauri::command]
pub async fn cancel_login(state: State<'_, AppState>) -> Cmd<()> {
    let client = state.require_client().await?;
    client
        .call_void(Method::POST, routes::AUTH_LOGIN_CANCEL)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn logout(state: State<'_, AppState>) -> Cmd<()> {
    let client = state.require_client().await?;
    client
        .call_void(Method::POST, routes::AUTH_LOGOUT)
        .await
        .map_err(|e| e.to_string())
}

/// A web dashboard page the app links to.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashboardPage {
    /// "Manage devices": the device-limit sign-in card, the Devices page.
    Devices,
    /// "Manage plan": the Account page's plan card, the storage issues.
    Plan,
}

impl DashboardPage {
    const fn path(self) -> &'static str {
        match self {
            Self::Devices => DASHBOARD_DEVICES_PATH,
            Self::Plan => DASHBOARD_PLAN_PATH,
        }
    }
}

/// Opens a web dashboard page under the relay the daemon is
/// pinned to when its status can be read, else the contract's managed relay.
/// The daemon read is best-effort; only the open itself rejects (an unsafe
/// URL, no browser), and the caller shows or logs that.
#[tauri::command]
pub async fn open_web_dashboard(state: State<'_, AppState>, page: DashboardPage) -> Cmd<()> {
    let mut relay_url = String::new();
    if let Some(client) = state.client().await
        && let Ok(status) = client.get::<RelayStatusInfo>(routes::RELAY).await
    {
        relay_url = status.relay_url;
    }
    native::open_url(&dashboard_url(&relay_url, page.path()))
}

// ===================== Relay =====================

/// The relay's only command: the daemon has no relay setter.
#[tauri::command]
pub async fn get_relay_status(state: State<'_, AppState>) -> Cmd<RelayStatusInfo> {
    // Rejects: a failed read is not a signed-out status.
    let client = state.require_client().await?;
    client.get(routes::RELAY).await.map_err(|e| e.to_string())
}

// ===================== Billing =====================

#[tauri::command]
pub async fn get_billing_me(state: State<'_, AppState>) -> Cmd<BillingMeResponse> {
    let client = state.require_client().await?;
    client
        .get(routes::BILLING_ME)
        .await
        .map_err(|e| e.to_string())
}

// ===================== Native / host =====================

#[tauri::command]
pub async fn open_folder_dialog(app: AppHandle) -> Cmd<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select Sync Folder")
        .pick_folder(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|e| e.to_string())?;
    let path = picked
        .and_then(|fp| fp.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(path)
}

#[tauri::command]
pub async fn open_config_file() -> Cmd<()> {
    let path = paths::sync_folders_path()?;
    native::open(&path.to_string_lossy())
}

/// Settings' Show logs: reveals the daemon's log in the file manager, else
/// the GUI's, else opens the config folder, so the click always shows
/// something.
#[tauri::command]
pub async fn show_logs() -> Cmd<()> {
    let dir = paths::config_dir()?;
    match [DAEMON_LOG_FILE, GUI_LOG_FILE]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|log| log.exists())
    {
        Some(log) => native::reveal(&log, &dir),
        None => native::open_dir(&dir),
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Cmd<()> {
    native::open_url(&url)
}

#[tauri::command]
pub async fn get_environment() -> Cmd<native::Environment> {
    Ok(native::environment())
}

#[tauri::command]
pub async fn get_version(state: State<'_, AppState>) -> Cmd<String> {
    Ok(state.version().to_string())
}

#[tauri::command]
pub async fn check_for_update(state: State<'_, AppState>) -> Cmd<updater::UpdateInfo> {
    let version = state.version().to_string();
    // Blocking HTTP off the async runtime; never rejects.
    let info = tokio::task::spawn_blocking(move || updater::check_for_update(&version))
        .await
        .unwrap_or_else(|e| {
            tracing::warn!("check_for_update: {e}");
            updater::UpdateInfo::default()
        });
    Ok(info)
}

// ===================== Lifecycle / autostart =====================

/// Exits and starts the same bundle again: the relaunched app's startup
/// handshake retires the mismatched daemon and spawns this build's.
#[tauri::command]
pub async fn relaunch(app: AppHandle) -> Cmd<()> {
    app.restart()
}

/// The latched mid-session version mismatch, if any, for a webview store
/// that subscribed after it was published.
#[tauri::command]
pub async fn get_version_mismatch(state: State<'_, AppState>) -> Cmd<Option<VersionMismatch>> {
    Ok(state.version_mismatch())
}

/// The window's current visibility sample, since `window:visibility` goes out
/// on change only.
#[allow(
    clippy::needless_pass_by_value,
    reason = "Tauri injects its `Window` argument by value"
)]
#[tauri::command]
pub fn get_window_visibility(window: tauri::Window) -> WindowVisibility {
    window_visibility::sample(&window)
}

/// Appends a webview failure to the host log: a warning when `level` is
/// `warn` (a degraded state the UI rides out), an error otherwise (something
/// was lost). Runs off the main thread, so the file write never stalls the UI.
#[allow(
    clippy::needless_pass_by_value,
    reason = "Tauri deserializes a command's arguments into owned values"
)]
#[tauri::command(async)]
pub fn report_error(level: String, scope: String, message: String) {
    if level == "warn" {
        tracing::warn!(target: "webview", "{scope}: {message}");
    } else {
        tracing::error!(target: "webview", "{scope}: {message}");
    }
}

/// Read the daemon's launch-at-login preference. Resolve-with-empty, where
/// empty is `None` (unknown): no daemon client yet, or a failed read (logged).
#[tauri::command]
pub async fn is_autostart_enabled(state: State<'_, AppState>) -> Cmd<Option<bool>> {
    let Some(client) = state.client().await else {
        return Ok(None);
    };
    let info: Option<AutostartInfo> = or_fallback(
        "is_autostart_enabled",
        client.get(routes::AUTOSTART).await.map(Some),
        None,
    );
    Ok(info.map(|info| info.enabled))
}

/// Set the daemon's launch-at-login preference via `PATCH /api/autostart`.
#[tauri::command]
pub async fn set_autostart_enabled(state: State<'_, AppState>, enabled: bool) -> Cmd<()> {
    let client = state.require_client().await?;
    let body = AutostartUpdateRequest { enabled };
    client
        .send_void(Method::PATCH, routes::AUTOSTART, &body)
        .await
        .map_err(|e| e.to_string())
}
