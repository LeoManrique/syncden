//! The remote-files inspector: `GET /api/files/remote` lists what this device
//! knows the relay holds, read from the local ledger with no relay round trip
//! (a file with a non-empty `remote_hash`, a directory once `synced`), and
//! `DELETE /api/files/remote` deletes one entry on every device by trashing the
//! local copy and tombstoning the row as a local delete would.

use axum::Json;
use axum::extract::{Query, State};
use syncden_ipc_contract::control::OkResponse;
use syncden_ipc_contract::files::{
    DeleteRemoteFileRequest, FileStatus, RemoteFileStateInfo, RemoteFilesResponse,
};

use crate::db::time::nanos_to_wire;
use crate::db::tracked_files::RemoteStateRow;
use crate::ipc::response::ApiError;
use crate::ipc::{AppState, FolderQuery};
use crate::watch::WatchEvent;

/// `GET /api/files/remote[?folder=X]` handler. Rejects (500) when the DB is
/// unavailable or the read fails.
pub(crate) async fn list_remote(
    State(state): State<AppState>,
    Query(query): Query<FolderQuery>,
) -> Result<Json<RemoteFilesResponse>, ApiError> {
    let db = state
        .db()
        .ok_or_else(|| ApiError::internal("database unavailable"))?;
    let rows = db
        .list_remote_states(query.normalized())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;

    Ok(Json(RemoteFilesResponse {
        states: rows.into_iter().map(project_remote).collect(),
    }))
}

/// Project one [`RemoteStateRow`] into the wire DTO (`synced_at` rendered to the
/// wire timestamp; the directory flag present only on directory rows).
fn project_remote(row: RemoteStateRow) -> RemoteFileStateInfo {
    RemoteFileStateInfo {
        file_identity_id: row.file_identity_id,
        sync_folder: row.sync_folder,
        remote_path: row.remote_path,
        remote_hash: row.remote_hash,
        remote_size: row.remote_size,
        synced_at: nanos_to_wire(row.synced_at),
        status: row.status,
        is_directory: row.is_directory.then_some(true),
    }
}

/// `DELETE /api/files/remote` handler. Checks before it destroys: 400 for an unconfigured
/// folder, 409 for a paused or busy one, 404 for an entry the remote list does not show, 409
/// for a row being deleted, an ignored path or a non-empty directory; 200 once tombstoned.
pub(crate) async fn delete_remote(
    State(state): State<AppState>,
    Json(req): Json<DeleteRemoteFileRequest>,
) -> Result<Json<OkResponse>, ApiError> {
    let folder_id = req.sync_folder.trim();
    let identity = req.file_identity_id.trim();
    if folder_id.is_empty() || identity.is_empty() {
        return Err(ApiError::bad_request(
            "sync_folder and file_identity_id are required",
        ));
    }
    let engine = state
        .engine()
        .ok_or_else(|| ApiError::internal("sync engine unavailable"))?;
    let Some(root) = engine.root_of(folder_id) else {
        return Err(ApiError::bad_request(format!(
            "folder {folder_id} is not configured"
        )));
    };
    match engine.halt_reason(folder_id) {
        // A paused folder would not announce the tombstone until it resumes.
        Some(crate::sync::Halt::Paused) => {
            return Err(ApiError::conflict(format!(
                "folder {folder_id} is paused; resume it first"
            )));
        }
        // A folder being removed would purge the tombstone unannounced.
        Some(crate::sync::Halt::Removing) => {
            return Err(ApiError::conflict(format!(
                "folder {folder_id} is being removed"
            )));
        }
        None => {}
    }
    // Hold the folder as a writer so a removal waits instead of purging underneath.
    let Some(_claim) = engine.claim_work(folder_id) else {
        return Err(ApiError::conflict(format!(
            "folder {folder_id} is being removed"
        )));
    };
    let db = state
        .db()
        .ok_or_else(|| ApiError::internal("database unavailable"))?;
    let row = db
        .find_in_folder_by_identity(folder_id.to_owned(), identity.to_owned())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    // Same predicate as `list_remote_states`: what the list cannot show cannot be deleted.
    let Some(row) = row.filter(|r| {
        r.status != FileStatus::Ignored
            && (!r.remote_hash.is_empty() || (r.is_directory && r.status == FileStatus::Synced))
    }) else {
        return Err(ApiError::not_found(format!(
            "identity {identity} is not in the remote state of folder {folder_id}"
        )));
    };
    let rel = row.relative_path;
    if row.status == FileStatus::PendingDelete {
        return Err(ApiError::conflict(format!(
            "{rel} is already being deleted"
        )));
    }
    // Only the user's patterns: an entry only a system pattern hides stays deletable.
    if engine
        .user_ignorer(folder_id)
        .is_ignored_path(&rel, row.is_directory)
    {
        return Err(ApiError::conflict(format!(
            "{rel} matches an ignore pattern on this device; remove the pattern first"
        )));
    }
    let abs = root.join(crate::sync::rel_to_native(&rel));

    // An absent local copy is fine: the tombstone below still announces.
    match std::fs::symlink_metadata(&abs) {
        Ok(meta) if meta.is_dir() => match std::fs::remove_dir(&abs) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ApiError::conflict(format!(
                    "directory {rel} is not empty; delete its contents first ({e})"
                )));
            }
        },
        Ok(_) => {
            crate::os::trash::dispose_file(&abs)
                .await
                .map_err(|e| ApiError::internal(format!("remove {rel}: {e}")))?;
        }
        Err(_) => {}
    }
    // Apply exactly what a local delete of the path does.
    engine
        .apply_watch_event(WatchEvent::Deleted {
            folder_id: folder_id.to_owned(),
            rel: rel.clone(),
        })
        .await;
    // A 200 means the row is gone or tombstoned; anything else means the apply skipped.
    let after = db
        .find_in_folder_by_identity(folder_id.to_owned(), identity.to_owned())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if after.is_some_and(|r| r.status != FileStatus::PendingDelete) {
        return Err(ApiError::internal(format!(
            "{rel}: the delete was not recorded"
        )));
    }
    Ok(Json(OkResponse::OK))
}
