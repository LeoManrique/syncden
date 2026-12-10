//! Sync-stats and queue read routes: `GET /api/stats`, `GET /api/uploads/pending`,
//! `GET /api/downloads/pending`, and the `queue:stats-changed` payload. `stats`
//! answers 500 on a DB failure; the queue routes serve `[]` instead.

use axum::Json;
use axum::extract::{Query, State};
use syncden_ipc_contract::files::{StatsResponse, SyncStats};
use syncden_ipc_contract::queue::{
    DownloadStats, PendingDownload, PendingDownloadsResponse, PendingUpload,
    PendingUploadsResponse, QueueStats, UploadStats,
};

use crate::db::time::nanos_to_wire;
use crate::db::tracked_files::{PendingDownloadRow, PendingUploadRow, StatusCounts};
use crate::ipc::response::ApiError;
use crate::ipc::{AppState, FolderQuery, non_empty};

/// `GET /api/stats[?folder=X]`: the folder-scoped (or global) aggregate and when
/// the folder last changed. The `sync_*` fields are the process-cumulative
/// engine counters `/metrics` also reads. A 500 on a DB failure.
pub(crate) async fn get_stats(
    State(state): State<AppState>,
    Query(query): Query<FolderQuery>,
) -> Result<Json<StatsResponse>, ApiError> {
    let db = state
        .db()
        .ok_or_else(|| ApiError::internal("database unavailable"))?;
    let folder = query.normalized();
    let row = db
        .sync_stats(folder.clone())
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let last_changed_at = db
        .folder_last_changed_at(folder)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let counters = state.counters();
    Ok(Json(StatsResponse {
        stats: SyncStats {
            total_files: row.total_files,
            total_size: row.total_size,
            synced_files: row.synced,
            pending_files: row.pending,
            error_files: row.error,
            sync_skipped_same_hash: counters.skipped_same_hash(),
            sync_aborted_local_diverged: counters.aborted_local_diverged(),
            sync_conflict_copies_created: counters.conflict_copies_created(),
            last_changed_at: non_empty(nanos_to_wire(last_changed_at)),
        },
    }))
}

/// Both queues' depth, the `queue:stats-changed` payload. Each `total` is the
/// length of the matching queue list.
pub(crate) fn queue_stats_from(counts: &StatusCounts) -> QueueStats {
    QueueStats {
        uploads: UploadStats::from_buckets(
            counts.pending + counts.pending_delete,
            counts.uploading,
            counts.error_upload,
            counts.too_large,
        ),
        downloads: DownloadStats::from_buckets(counts.downloading, counts.error_download),
    }
}

/// `GET /api/uploads/pending`: every queued or backing-off row, with the bus
/// head it was read at. `[]` at head 0 on a DB failure.
pub(crate) async fn pending_uploads(State(state): State<AppState>) -> Json<PendingUploadsResponse> {
    let snapshot = match state.db() {
        Some(db) => match db.list_pending_uploads().await {
            Ok(snapshot) => Some(snapshot),
            Err(e) => {
                tracing::warn!(error = %e, "GET /api/uploads/pending: DB read failed, serving empty list");
                None
            }
        },
        None => None,
    };
    Json(snapshot.map_or_else(PendingUploadsResponse::default, |s| {
        PendingUploadsResponse {
            uploads: s.rows.into_iter().map(project_pending_upload).collect(),
            head_id: s.head_id,
        }
    }))
}

/// `GET /api/downloads/pending`: every in-flight or failed download. `[]` on a
/// DB failure.
pub(crate) async fn pending_downloads(
    State(state): State<AppState>,
) -> Json<PendingDownloadsResponse> {
    let snapshot = match state.db() {
        Some(db) => match db.list_pending_downloads().await {
            Ok(snapshot) => Some(snapshot),
            Err(e) => {
                tracing::warn!(error = %e, "GET /api/downloads/pending: DB read failed, serving empty list");
                None
            }
        },
        None => None,
    };
    Json(
        snapshot.map_or_else(PendingDownloadsResponse::default, |s| {
            PendingDownloadsResponse {
                downloads: s.rows.into_iter().map(project_pending_download).collect(),
                head_id: s.head_id,
            }
        }),
    )
}

/// Project one [`PendingUploadRow`] into the wire DTO (empty values absent).
fn project_pending_upload(row: PendingUploadRow) -> PendingUpload {
    PendingUpload {
        event_type: row.event_type(),
        status: row.status,
        folder_id: row.folder_id,
        file_path: row.file_path,
        old_path: non_empty(row.old_path),
        file_identity_id: row.file_identity_id,
        file_hash: non_empty(row.file_hash),
        file_size: row.file_size,
        fail_reason: row.fail_reason,
        updated_at: nanos_to_wire(row.updated_at),
    }
}

/// Project one [`PendingDownloadRow`] into the wire DTO. The size is absent:
/// a snapshot row's incoming size is unknown.
fn project_pending_download(row: PendingDownloadRow) -> PendingDownload {
    PendingDownload {
        folder_id: row.folder_id,
        file_path: row.file_path,
        file_identity_id: row.file_identity_id,
        file_size: None,
        status: row.status,
        fail_reason: row.fail_reason,
        updated_at: nanos_to_wire(row.updated_at),
    }
}
