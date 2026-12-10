//! The upload queue (`/api/uploads/pending`), the download queue
//! (`/api/downloads/pending`) and the `upload:*` / `download:*` /
//! `queue:stats-changed` push payloads.
//!
//! A client pulls the snapshot route on connect and resync, then applies the
//! row events keyed on `(folder_id, file_identity_id)`: `queued`, `started` and
//! `failed` put the row in with its new status, `completed` and `removed` take
//! it out. Events with an id at or below the snapshot's `head_id` are already
//! in the snapshot and are dropped.

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::activity::FileEventType;
use crate::files::{FailReason, FileStatus};
use crate::{Int64, UInt64};

/// One queued (or backing-off) upload: a `GET /api/uploads/pending` row and the
/// payload of every `upload:*` event. Clients key rows on
/// `(folder_id, file_identity_id)`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpload {
    pub folder_id: String,
    pub file_path: String,
    /// The previous path of a rename; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub event_type: FileEventType,
    pub file_identity_id: String,
    /// Absent for a delete tombstone or a directory (content-less).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_hash: Option<String>,
    pub file_size: Int64,
    /// The row's ledger status: `pending`, `pending_delete`, `uploading` or
    /// `error_upload` on a snapshot row and on `upload:queued`, `started` and
    /// `failed`; `synced` on `upload:completed`; the last listed status on
    /// `upload:removed`. Clients take it verbatim.
    pub status: FileStatus,
    /// Why an `error_upload` row failed; absent on every other status. A row
    /// with `file_too_large` is parked, not retrying: clients count it apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<FailReason>,
    /// `RFC3339Nano` UTC.
    pub updated_at: String,
}

/// `GET /api/uploads/pending` body. An empty queue is
/// `{"uploads":[],"head_id":…}`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PendingUploadsResponse {
    pub uploads: Vec<PendingUpload>,
    /// The bus head (the last event id assigned) when the rows were read: every
    /// queue event at or below it is already in `uploads`.
    pub head_id: UInt64,
}

/// One in-flight (or failed, awaiting the next reconcile pass) download: a
/// `GET /api/downloads/pending` row and the payload of every `download:*`
/// event. Clients key rows on `(folder_id, file_identity_id)`, as for uploads.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingDownload {
    pub folder_id: String,
    pub file_path: String,
    pub file_identity_id: String,
    /// The placed file's size, known only once the fetch settled
    /// (`download:completed`); absent in flight, on failure and on a snapshot
    /// row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size: Option<Int64>,
    /// The row's ledger status: `downloading` or `error_download` on a snapshot
    /// row and on `download:started` and `failed`; `synced` on
    /// `download:completed`; the last listed status on `download:removed`.
    /// Clients take it verbatim.
    pub status: FileStatus,
    /// Why an `error_download` row failed; absent on every other status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fail_reason: Option<FailReason>,
    /// `RFC3339Nano` UTC.
    pub updated_at: String,
}

/// `GET /api/downloads/pending` body. An empty queue is
/// `{"downloads":[],"head_id":…}`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PendingDownloadsResponse {
    pub downloads: Vec<PendingDownload>,
    /// The bus head when the rows were read, as for uploads.
    pub head_id: UInt64,
}

/// Upload-queue depth by bucket: `pending` = `pending` + `pending_delete`,
/// `retrying` = `error_upload` in backoff, `too_large` = `error_upload` parked
/// as over the per-file limit, `total` = the four summed.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UploadStats {
    pub pending: Int64,
    pub uploading: Int64,
    pub retrying: Int64,
    pub too_large: Int64,
    pub total: Int64,
}

impl UploadStats {
    /// Build the buckets from raw counts, deriving `total`.
    #[must_use]
    pub const fn from_buckets(
        pending: Int64,
        uploading: Int64,
        retrying: Int64,
        too_large: Int64,
    ) -> Self {
        Self {
            pending,
            uploading,
            retrying,
            too_large,
            total: pending + uploading + retrying + too_large,
        }
    }
}

/// Download-queue depth by bucket: `downloading` = fetches in flight,
/// `retrying` = `error_download` (re-attempted by the next reconcile pass),
/// `total` = the two summed.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DownloadStats {
    pub downloading: Int64,
    pub retrying: Int64,
    pub total: Int64,
}

impl DownloadStats {
    /// Build the buckets from raw counts, deriving `total`.
    #[must_use]
    pub const fn from_buckets(downloading: Int64, retrying: Int64) -> Self {
        Self {
            downloading,
            retrying,
            total: downloading + retrying,
        }
    }
}

/// The payload of `queue:stats-changed`: both queues' depth, each `total` the
/// length of that queue's snapshot list at the moment of the push. A re-pull
/// hint, not a count to show: a client whose listed rows disagree with a
/// `total` re-pulls that list.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct QueueStats {
    pub uploads: UploadStats,
    pub downloads: DownloadStats,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_buckets_sums_the_total() {
        let stats = UploadStats::from_buckets(2, 1, 3, 4);
        assert_eq!(stats.total, 10);
        let downloads = DownloadStats::from_buckets(4, 1);
        assert_eq!(downloads.total, 5);
    }

    #[test]
    fn pending_download_omits_an_unknown_size() {
        let row = PendingDownload {
            folder_id: "f".to_owned(),
            file_path: "a.txt".to_owned(),
            file_identity_id: "id".to_owned(),
            file_size: None,
            status: FileStatus::Downloading,
            fail_reason: None,
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let json = serde_json::to_value(&row).unwrap();
        assert!(json.get("file_size").is_none());
        assert!(json.get("fail_reason").is_none());
        assert_eq!(json["status"], "downloading");
    }
}
