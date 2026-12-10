//! Folder + config routes: the read projections (`GET /api/config`,
//! `GET /api/folders`, `GET /api/folders/statuses`) and the mutations
//! (`POST /api/folders`, `PATCH`/`DELETE /api/folders/{id}`,
//! `/api/folders/{id}/{pause|resume|sync|status}`, `PUT /api/config/ignore`).
//!
//! The reads project the shared [`Folders`] handle, sorted by folder ID, and
//! never reject. The mutations delegate to [`folder_ops`] and publish
//! `config:changed` on success; watch status changes are the watcher's own push.
//!
//! [`Folders`]: crate::config::folders::Folders

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::Method;
use serde::Serialize;
use syncden_ipc_contract::control::OkResponse;
use syncden_ipc_contract::events::EventKind;
use syncden_ipc_contract::folders::{
    AddFolderRequest, ConfigDamage, ConfigResponse, FolderInfo, FolderRulesResponse,
    FolderWatchStatus, FolderWatchStatusesResponse, FoldersListResponse, IgnoreListRequest,
    UpdateFolderRequest, watch_status,
};
use syncden_ipc_contract::routes::FolderAction;

use crate::config::folders::Folders;
use crate::folder_ops;
use crate::ipc::AppState;
use crate::ipc::response::ApiError;
use crate::settings::SettingsSnapshot;
use crate::shutdown::Shutdown;
use crate::sync::SyncEngine;
use crate::watch::WatcherManager;

/// Project the shared [`Folders`] into the wire folder list, sorted by ID.
fn folder_infos(folders: &Folders, snapshot: &SettingsSnapshot) -> Vec<FolderInfo> {
    let mut infos: Vec<FolderInfo> = folders
        .sync_folders()
        .iter()
        .map(|(id, entry)| FolderInfo {
            id: id.clone(),
            path: entry.path.clone(),
            description: entry.description.clone(),
            ignore: snapshot.folder(id).ignore.clone(),
            mode: snapshot.folder(id).mode,
            include: snapshot.folder(id).include.clone(),
        })
        .collect();
    infos.sort_by(|a, b| a.id.cmp(&b.id));
    infos
}

/// The synced ignore-pattern snapshot for the config projections, or an empty one
/// when no engine is running.
fn ignore_snapshot(state: &AppState) -> SettingsSnapshot {
    state
        .engine()
        .map(|e| e.settings().snapshot())
        .unwrap_or_default()
}

/// The `GET /api/config` projection, also the `config:changed` payload. `damage`
/// says the folder list is empty because `sync-folders.yaml` could not be read
/// and was preserved.
async fn config_projection(state: &AppState) -> ConfigResponse {
    let snapshot = ignore_snapshot(state);
    let folders = state.folders().read().await;
    ConfigResponse {
        folders: folder_infos(&folders, &snapshot),
        global_ignore: snapshot.user().to_vec(),
        damage: state.config_damage().map(project_damage),
    }
}

/// Project the boot load's damage into the wire shape.
fn project_damage(damage: &crate::config::folders::ConfigDamage) -> ConfigDamage {
    ConfigDamage {
        path: damage.path().display().to_string(),
        reason: damage.reason(),
        detail: damage.error().to_owned(),
    }
}

/// `GET /api/config`: folders and the global ignore list. Never rejects.
pub(crate) async fn get_config(State(state): State<AppState>) -> Json<ConfigResponse> {
    Json(config_projection(&state).await)
}

/// `GET /api/folders`: the folder list. Never rejects.
pub(crate) async fn list_folders(State(state): State<AppState>) -> Json<FoldersListResponse> {
    let snapshot = ignore_snapshot(&state);
    let folders = state.folders().read().await;
    Json(FoldersListResponse {
        folders: folder_infos(&folders, &snapshot),
    })
}

/// `GET /api/folders/statuses`: one entry per folder, sorted by ID, from the live
/// [`WatcherManager`]. Never rejects: with no engine every configured folder
/// reports `"error"`.
pub(crate) async fn folder_statuses(
    State(state): State<AppState>,
) -> Json<FolderWatchStatusesResponse> {
    let statuses = if let Some(manager) = state.watcher_manager() {
        manager
            .all_statuses()
            .into_iter()
            .map(|(folder_id, status)| status.into_contract(folder_id))
            .collect()
    } else {
        let folders = state.folders().read().await;
        let mut s: Vec<FolderWatchStatus> = folders
            .sync_folders()
            .keys()
            .map(|id| FolderWatchStatus {
                folder_id: id.clone(),
                status: watch_status::ERROR.to_owned(),
                reason: None,
            })
            .collect();
        s.sort_by(|a, b| a.folder_id.cmp(&b.folder_id));
        s
    };
    Json(FolderWatchStatusesResponse { statuses })
}

// Mutation handlers: each runs a `crate::folder_ops` operation and maps its result to a status.

/// Publish `config:changed` carrying the current [`ConfigResponse`] projection.
/// Every config mutation below emits this after it succeeds.
async fn publish_config_changed(state: &AppState) {
    let payload = config_projection(state).await;
    state.bus().publish(EventKind::ConfigChanged, payload);
}

/// Spawn the publisher of `config:changed` for patterns learned from the relay
/// (another device's edit); runs until the [`Shutdown`] signal fires.
pub(crate) fn spawn_remote_settings_publisher(state: AppState, shutdown: Arc<Shutdown>) {
    let Some(mut changes) = state.engine().map(|e| e.settings().remote_changes()) else {
        return;
    };
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                alive = changes.changed() => {
                    if alive.is_err() {
                        return; // The store is gone: the process is shutting down.
                    }
                    publish_config_changed(&state).await;
                }
            }
        }
    });
}

/// Unpack the engine and watcher manager, rejecting (500) when the engine did
/// not start.
fn require_engine(state: &AppState) -> Result<(&SyncEngine, &Arc<WatcherManager>), ApiError> {
    if let (Some(engine), Some(manager)) = (state.engine(), state.watcher_manager()) {
        Ok((engine, manager))
    } else {
        Err(ApiError::internal("sync engine not running"))
    }
}

/// Refuse (409) every route that would rewrite `sync-folders.yaml` while the
/// boot load could not read it, so the damaged file is never replaced.
fn require_writable_config(state: &AppState) -> Result<(), ApiError> {
    match state.config_damage() {
        None => Ok(()),
        Some(damage) => Err(ApiError::conflict(damage.refusal())),
    }
}

/// Run a configuration change on its own task and answer with its outcome, so
/// a client that disconnects cannot cut the change short.
async fn run_to_the_end(
    change: impl Future<Output = Result<Json<OkResponse>, ApiError>> + Send + 'static,
) -> Result<Json<OkResponse>, ApiError> {
    tokio::spawn(change)
        .await
        .map_err(|e| ApiError::internal(format!("configuration change failed: {e}")))?
}

/// `POST /api/folders`: create a folder with its own ignore patterns; answers once
/// it is watched. `400` malformed or an invalid pattern, `409` id or root already
/// configured, `500` persist failure. Runs to its end ([`run_to_the_end`]).
pub(crate) async fn add_folder(
    State(state): State<AppState>,
    Json(req): Json<AddFolderRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    run_to_the_end(async move { apply_add_folder(&state, &req).await }).await
}

/// [`add_folder`]'s change, from the checks to `config:changed`.
async fn apply_add_folder(
    state: &AppState,
    req: &AddFolderRequest,
) -> Result<Json<OkResponse>, ApiError> {
    let (engine, manager) = require_engine(state)?;
    require_writable_config(state)?;
    folder_ops::add_folder(
        engine,
        manager,
        state.folders(),
        state.folders_file(),
        state.relay_state(),
        req,
    )
    .await
    .map_err(|e| match e {
        folder_ops::AddFolderError::BadRequest(m) => ApiError::bad_request(m),
        folder_ops::AddFolderError::Conflict(m) => ApiError::conflict(m),
        folder_ops::AddFolderError::Internal(m) => ApiError::internal(m),
    })?;
    publish_config_changed(state).await;
    Ok(Json(OkResponse::OK))
}

/// `PATCH /api/folders/{id}`: set the description; the id and path are immutable.
/// `404` unknown id, `500` persist failure; `config:changed` only on a change.
/// Needs no engine.
pub(crate) async fn update_folder(
    Path(id): Path<String>,
    State(state): State<AppState>,
    Json(req): Json<UpdateFolderRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    require_writable_config(&state)?;
    let changed =
        folder_ops::update_folder(state.folders(), state.folders_file(), &id, &req.description)
            .await
            .map_err(|e| match e {
                folder_ops::UpdateFolderError::NotFound(m) => ApiError::not_found(m),
                folder_ops::UpdateFolderError::Internal(m) => ApiError::internal(m),
            })?;
    if changed {
        publish_config_changed(&state).await;
    }
    Ok(Json(OkResponse::OK))
}

/// `DELETE /api/folders/{id}`: remove a folder and its ledger. `400` on error.
/// Runs to its end ([`run_to_the_end`]).
pub(crate) async fn remove_folder(
    Path(id): Path<String>,
    State(state): State<AppState>,
) -> Result<Json<OkResponse>, ApiError> {
    run_to_the_end(async move { apply_remove_folder(&state, &id).await }).await
}

/// [`remove_folder`]'s change, from the checks to `config:changed`.
async fn apply_remove_folder(state: &AppState, id: &str) -> Result<Json<OkResponse>, ApiError> {
    let (engine, manager) = require_engine(state)?;
    require_writable_config(state)?;
    folder_ops::remove_folder(engine, manager, state.folders(), state.folders_file(), id)
        .await
        .map_err(ApiError::bad_request)?;
    publish_config_changed(state).await;
    Ok(Json(OkResponse::OK))
}

/// `/api/folders/{id}/{action}`: `POST .../pause|resume|sync` and
/// `GET .../status|rules`. A known action with the wrong method is a 405, an
/// unknown action a 404.
pub(crate) async fn folder_action(
    method: Method,
    Path((id, action)): Path<(String, String)>,
    State(state): State<AppState>,
) -> Result<Json<FolderActionBody>, ApiError> {
    let Some(action) = FolderAction::parse(&action) else {
        return Err(ApiError::not_found(format!(
            "unknown folder action: {action}"
        )));
    };
    let expected = if matches!(action, FolderAction::Status | FolderAction::Rules) {
        Method::GET
    } else {
        Method::POST
    };
    if method != expected {
        return Err(ApiError::method_not_allowed());
    }
    match action {
        FolderAction::Pause => {
            let (engine, manager) = require_engine(&state)?;
            folder_ops::pause_folder(engine, manager, &id).map_err(ApiError::internal)?;
            Ok(Json(FolderActionBody::Ok(OkResponse::OK)))
        }
        FolderAction::Resume => {
            let (engine, manager) = require_engine(&state)?;
            folder_ops::resume_folder(engine, manager, &id)
                .await
                .map_err(ApiError::internal)?;
            Ok(Json(FolderActionBody::Ok(OkResponse::OK)))
        }
        FolderAction::Sync => {
            let (engine, manager) = require_engine(&state)?;
            // A paused folder is a 409; an unknown folder the usual 500.
            folder_ops::trigger_sync(engine, manager, &id).map_err(|e| match e {
                folder_ops::TriggerSyncError::Paused(_) => ApiError::conflict(e.to_string()),
                folder_ops::TriggerSyncError::NotFound(_) => ApiError::internal(e.to_string()),
            })?;
            Ok(Json(FolderActionBody::Ok(OkResponse::OK)))
        }
        FolderAction::Status => {
            let status = state.watcher_manager().map_or(
                FolderWatchStatus {
                    folder_id: id.clone(),
                    status: watch_status::ERROR.to_owned(),
                    reason: None,
                },
                |m| m.status(&id).into_contract(id.clone()),
            );
            Ok(Json(FolderActionBody::Status(status)))
        }
        FolderAction::Rules => {
            // Any valid folder ID, including one not configured here yet.
            let (engine, _) = require_engine(&state)?;
            let rules = folder_ops::stored_rules(engine, state.folders(), state.relay_state(), &id)
                .await
                .map_err(ApiError::bad_request)?;
            Ok(Json(FolderActionBody::Rules(rules)))
        }
    }
}

/// The `/api/folders/{id}/{action}` response body: `{"ok":true}` (the POST
/// actions), a [`FolderWatchStatus`] (GET status) or a [`FolderRulesResponse`]
/// (GET rules), each serialized with no wrapper.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum FolderActionBody {
    Ok(OkResponse),
    Status(FolderWatchStatus),
    Rules(FolderRulesResponse),
}

/// `PUT /api/config/ignore`: replace the global or a folder's ignore list. `400`
/// for an unknown folder or a refused line, `500` when the edit could not be
/// recorded. Runs to its end ([`run_to_the_end`]).
pub(crate) async fn replace_ignore(
    State(state): State<AppState>,
    Json(req): Json<IgnoreListRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    run_to_the_end(async move { apply_replace_ignore(&state, &req).await }).await
}

/// [`replace_ignore`]'s change, from the checks to `config:changed`.
async fn apply_replace_ignore(
    state: &AppState,
    req: &IgnoreListRequest,
) -> Result<Json<OkResponse>, ApiError> {
    let (engine, _) = require_engine(state)?;
    folder_ops::replace_ignore(engine, state.folders(), req)
        .await
        .map_err(|e| match e {
            folder_ops::ReplaceIgnoreError::BadRequest(m) => ApiError::bad_request(m),
            folder_ops::ReplaceIgnoreError::Internal(m) => ApiError::internal(m),
        })?;
    publish_config_changed(state).await;
    Ok(Json(OkResponse::OK))
}
