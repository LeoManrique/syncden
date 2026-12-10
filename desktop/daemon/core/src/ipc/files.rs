//! `GET /api/files`: the tracked-file ledger, projected row by row into the
//! contract's [`TrackedFile`]. External tests depend on this shape.

use axum::Json;
use axum::extract::{Query, State};
use syncden_ipc_contract::files::{FilesResponse, TrackedFile};

use crate::db::time::nanos_to_wire;
use crate::db::tracked_files::TrackedRow;
use crate::ipc::{AppState, FolderQuery, non_empty};

/// `GET /api/files[?folder=<id>]` handler: the tracked rows of one folder, or
/// of every folder. Serves `{"files":[]}` when there is no DB or the read fails.
pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<FolderQuery>,
) -> Json<FilesResponse> {
    let files = match state.db() {
        Some(db) => match db.list_tracked(query.normalized()).await {
            Ok(rows) => rows.into_iter().map(project_row).collect(),
            Err(e) => {
                tracing::warn!(error = %e, "GET /api/files: DB read failed, serving empty list");
                Vec::new()
            }
        },
        None => Vec::new(),
    };
    Json(FilesResponse { files })
}

/// Project one stored [`TrackedRow`] into the wire DTO. Timestamps render via
/// [`nanos_to_wire`] (0 is omitted); `is_directory` and the failure appear only
/// when they apply.
fn project_row(row: TrackedRow) -> TrackedFile {
    let (fail_reason, fail_detail) = row
        .failure
        .map_or((None, None), |f| (Some(f.reason), non_empty(f.detail)));
    TrackedFile {
        id: u64::try_from(row.id).unwrap_or(0),
        relative_path: row.relative_path,
        sync_folder: row.sync_folder,
        status: row.status,
        file_size: row.file_size,
        last_modified: nanos_to_wire(row.last_modified),
        file_hash: row.file_hash,
        retry_count: row.retry_count,
        next_retry_at: non_empty(nanos_to_wire(row.next_retry_at)),
        old_path: non_empty(row.old_path),
        is_directory: row.is_directory.then_some(true),
        fail_reason,
        fail_detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tracked_files::Failure;
    use syncden_ipc_contract::files::{FailReason, FileStatus};

    fn row(is_directory: bool) -> TrackedRow {
        TrackedRow {
            id: 1,
            relative_path: "docs/readme.md".to_owned(),
            sync_folder: "main".to_owned(),
            old_path: String::new(),
            status: FileStatus::Synced,
            file_size: 42,
            file_hash: "abc123".to_owned(),
            last_modified: 1_700_000_000_000_000_000,
            retry_count: 0,
            next_retry_at: 0,
            is_directory,
            failure: None,
        }
    }

    #[test]
    fn synced_file_row_projects_absent_optionals() {
        let wire = project_row(row(false));
        assert_eq!(wire.next_retry_at, None);
        assert_eq!(wire.old_path, None);
        assert_eq!(wire.is_directory, None);
        let json = serde_json::to_string(&wire).unwrap();
        assert!(!json.contains("is_directory"), "{json}");
        assert!(!json.contains("fail_"), "{json}");
    }

    #[test]
    fn a_failed_row_projects_its_reason_and_detail() {
        let failed = TrackedRow {
            status: FileStatus::ErrorUpload,
            failure: Some(Failure {
                reason: FailReason::FileTooLarge,
                detail: "file exceeds plan size limit".to_owned(),
            }),
            ..row(false)
        };
        let wire = project_row(failed);
        assert_eq!(wire.fail_reason, Some(FailReason::FileTooLarge));
        assert_eq!(
            wire.fail_detail.as_deref(),
            Some("file exceeds plan size limit")
        );
    }

    #[test]
    fn a_failure_with_no_detail_projects_only_its_reason() {
        let failed = TrackedRow {
            status: FileStatus::ErrorDownload,
            failure: Some(Failure {
                reason: FailReason::DownloadFailed,
                detail: String::new(),
            }),
            ..row(false)
        };
        assert_eq!(project_row(failed).fail_detail, None);
    }

    #[test]
    fn directory_row_projects_the_flag() {
        assert_eq!(project_row(row(true)).is_directory, Some(true));
    }
}
