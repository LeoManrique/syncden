//! The tracked-file ledger (`/api/files`), the confirmed-on-relay mirror
//! (`/api/files/remote`), and the aggregate stats (`/api/stats`).

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::{Int64, UInt64};

/// The complete per-row sync status vocabulary. The wire literal is the
/// `snake_case` variant name, identical to what the daemon stores.
///
/// `Ignored` is a tracked row that stopped syncing; no copy is deleted.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Pending,
    PendingDelete,
    Uploading,
    Downloading,
    Synced,
    ErrorUpload,
    ErrorDownload,
    ErrorSave,
    Ignored,
}

impl FileStatus {
    /// Every status, for exhaustive vocabulary tests.
    pub const ALL: [Self; 9] = [
        Self::Pending,
        Self::PendingDelete,
        Self::Uploading,
        Self::Downloading,
        Self::Synced,
        Self::ErrorUpload,
        Self::ErrorDownload,
        Self::ErrorSave,
        Self::Ignored,
    ];

    /// The wire literal (identical to the `serde` `snake_case` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::PendingDelete => "pending_delete",
            Self::Uploading => "uploading",
            Self::Downloading => "downloading",
            Self::Synced => "synced",
            Self::ErrorUpload => "error_upload",
            Self::ErrorDownload => "error_download",
            Self::ErrorSave => "error_save",
            Self::Ignored => "ignored",
        }
    }

    /// Parse a wire literal; `None` for anything outside the vocabulary.
    #[must_use]
    pub fn parse(literal: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == literal)
    }
}

/// Why a row in error failed. Served beside a row whose status is
/// `error_upload` or `error_download`, and on no other row.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    /// Over the account's per-file limit. The upload is parked: it is not
    /// retried until the limit allows it or the file changes.
    FileTooLarge,
    /// The account's storage cannot hold the file. Retried on the backoff,
    /// since space can free up on any device.
    StorageFull,
    /// The relay refused the request for another reason. Retried on the
    /// backoff.
    RelayRejected,
    /// The file could not be read on this device. Retried on the backoff.
    Unreadable,
    /// The relay could not be reached, or answered with a passing error.
    /// Retried on the backoff.
    RelayUnavailable,
    /// The downloaded file could not be written, verified or decrypted on this
    /// device. Retried by the next reconcile.
    DownloadFailed,
}

impl FailReason {
    /// Every reason, for exhaustive vocabulary tests.
    pub const ALL: [Self; 6] = [
        Self::FileTooLarge,
        Self::StorageFull,
        Self::RelayRejected,
        Self::Unreadable,
        Self::RelayUnavailable,
        Self::DownloadFailed,
    ];

    /// The wire literal (identical to the `serde` `snake_case` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FileTooLarge => "file_too_large",
            Self::StorageFull => "storage_full",
            Self::RelayRejected => "relay_rejected",
            Self::Unreadable => "unreadable",
            Self::RelayUnavailable => "relay_unavailable",
            Self::DownloadFailed => "download_failed",
        }
    }

    /// Parse a wire literal; `None` for anything outside the vocabulary.
    #[must_use]
    pub fn parse(literal: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == literal)
    }
}

/// One tracked file (`GET /api/files` row). `id` is a positive stable
/// identifier; timestamps are `RFC3339Nano` UTC.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackedFile {
    pub id: UInt64,
    pub relative_path: String,
    pub sync_folder: String,
    pub status: FileStatus,
    pub file_size: Int64,
    pub last_modified: String,
    pub file_hash: String,
    pub retry_count: Int64,
    /// The durable upload-retry schedule; absent once the row settles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at: Option<String>,
    /// Present only during an in-flight rename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    /// `true` iff this row tracks a directory (empty hash, zero size). Absent
    /// on file rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_directory: Option<bool>,
    /// Why the row failed; present only on an `error_upload` or
    /// `error_download` row that recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<FailReason>,
    /// The raw error behind `fail_reason`, truncated, for a details view only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_detail: Option<String>,
}

/// `GET /api/files[?folder=]` body. An empty ledger is `{"files":[]}`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilesResponse {
    pub files: Vec<TrackedFile>,
}

/// One entry this device has confirmed on the relay (`GET /api/files/remote`
/// row). A directory carries an empty `remote_hash` and zero `remote_size`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFileStateInfo {
    pub file_identity_id: String,
    pub sync_folder: String,
    pub remote_path: String,
    pub remote_hash: String,
    pub remote_size: Int64,
    pub synced_at: String,
    /// The ledger's status for the row: `synced` for a confirmed file;
    /// `pending_delete` while a delete awaits its announce; `pending`,
    /// `uploading` or `error_upload` while a newer local version goes up;
    /// `downloading`, `error_download` or `error_save` while a newer remote one
    /// comes down.
    pub status: FileStatus,
    /// `true` iff this entry is a directory. Absent on file rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_directory: Option<bool>,
}

/// `GET /api/files/remote[?folder=]` body.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RemoteFilesResponse {
    pub states: Vec<RemoteFileStateInfo>,
}

/// `DELETE /api/files/remote` body: delete one file on every device. The
/// daemon trashes the local copy (a directory only when empty) and tombstones
/// the row, so every peer trashes its copy too. Answers `OkResponse`, or an
/// `ErrorResponse` with 400 (empty field, unknown folder), 404 (not in the
/// folder's remote list), 409 (paused folder, delete in progress, ignored path,
/// non-empty directory) or 500.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeleteRemoteFileRequest {
    #[serde(default)]
    pub file_identity_id: String,
    #[serde(default)]
    pub sync_folder: String,
}

/// The aggregate sync stats of one folder, or of every folder unscoped. The
/// file counts and `total_size` cover the folder's files only: no directory,
/// ignored file or file being deleted. The `sync_*` counters are
/// process-cumulative.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncStats {
    pub total_files: Int64,
    pub total_size: Int64,
    pub synced_files: Int64,
    pub pending_files: Int64,
    pub error_files: Int64,
    pub sync_skipped_same_hash: UInt64,
    pub sync_aborted_local_diverged: UInt64,
    pub sync_conflict_copies_created: UInt64,
    /// When the folder last changed: its newest local edit, download, rename
    /// or delete. A retry or a pause is not a change. Absent when none is on
    /// record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_changed_at: Option<String>,
}

/// `GET /api/stats[?folder=]` body.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StatsResponse {
    pub stats: SyncStats,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_round_trips_through_serde_and_as_str() {
        for status in FileStatus::ALL {
            let json = serde_json::to_string(&status).unwrap();
            assert_eq!(json, format!("\"{}\"", status.as_str()));
            assert_eq!(FileStatus::parse(status.as_str()), Some(status));
            let back: FileStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(back, status);
        }
        assert_eq!(FileStatus::parse("complete"), None);
    }

    #[test]
    fn every_fail_reason_round_trips_through_serde_and_as_str() {
        for reason in FailReason::ALL {
            let json = serde_json::to_string(&reason).unwrap();
            assert_eq!(json, format!("\"{}\"", reason.as_str()));
            assert_eq!(FailReason::parse(reason.as_str()), Some(reason));
            let back: FailReason = serde_json::from_str(&json).unwrap();
            assert_eq!(back, reason);
        }
        assert_eq!(FailReason::parse(""), None);
    }

    #[test]
    fn synced_file_row_omits_the_optional_keys() {
        let row = TrackedFile {
            id: 1,
            relative_path: "docs/readme.md".to_owned(),
            sync_folder: "main".to_owned(),
            status: FileStatus::Synced,
            file_size: 42,
            last_modified: "2023-11-14T22:13:20Z".to_owned(),
            file_hash: "abc123".to_owned(),
            retry_count: 0,
            next_retry_at: None,
            old_path: None,
            is_directory: None,
            fail_reason: None,
            fail_detail: None,
        };
        let json = serde_json::to_string(&row).unwrap();
        for absent in [
            "next_retry_at",
            "old_path",
            "is_directory",
            "fail_reason",
            "fail_detail",
        ] {
            assert!(!json.contains(absent), "{json}");
        }
        assert!(json.contains(r#""status":"synced""#), "{json}");
    }

    #[test]
    fn empty_files_response_is_an_empty_array() {
        assert_eq!(
            serde_json::to_string(&FilesResponse::default()).unwrap(),
            r#"{"files":[]}"#
        );
    }
}
