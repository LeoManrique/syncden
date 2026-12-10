//! Why a transfer failed, as the ledger records it ([`Failure`]). One mapping
//! from the error each side settles on, so the reason a client shows never
//! depends on which request carried the row.

use syncden_ipc_contract::files::FailReason;

use crate::db::tracked_files::Failure;
use crate::relay::RelayError;
use crate::sync::SyncError;

/// The failure an upload that ended in `error` records.
#[must_use]
pub fn upload_failure(error: &RelayError) -> Failure {
    let reason = match error {
        RelayError::FileTooLarge => FailReason::FileTooLarge,
        RelayError::StorageQuotaExceeded => FailReason::StorageFull,
        RelayError::Local(_) => FailReason::Unreadable,
        other => relay_reason(other),
    };
    Failure::new(reason, error)
}

/// The failure a download that ended in `error` records. Every failure on
/// this device's side (writing, verifying or decrypting the file, or the
/// ledger) is one reason until a finer one is needed.
#[must_use]
pub fn download_failure(error: &SyncError) -> Failure {
    let reason = match error {
        SyncError::Relay(RelayError::Local(_)) | SyncError::Db(_) => FailReason::DownloadFailed,
        SyncError::Relay(relay) => relay_reason(relay),
    };
    Failure::new(reason, error)
}

/// The reason for an answer from (or a failure to reach) the relay that is not
/// about the file's size or the account's storage. Listed whole, so a new
/// variant needs a decision here.
fn relay_reason(error: &RelayError) -> FailReason {
    match error {
        RelayError::Transient(_)
        | RelayError::RetryableStatus { .. }
        | RelayError::Throttled { .. }
        | RelayError::Body(_)
        | RelayError::Unauthorized
        | RelayError::DeviceRemoved => FailReason::RelayUnavailable,
        RelayError::DeviceLimitExceeded { .. }
        | RelayError::ParentUnknown
        | RelayError::Terminal4xx { .. }
        | RelayError::Decode(_)
        | RelayError::Build(_) => FailReason::RelayRejected,
        RelayError::FileTooLarge => FailReason::FileTooLarge,
        RelayError::StorageQuotaExceeded => FailReason::StorageFull,
        RelayError::Local(_) => FailReason::Unreadable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::tracked_files::FAIL_DETAIL_MAX_CHARS;

    #[test]
    fn a_413_file_too_large_upload_records_file_too_large() {
        assert_eq!(
            upload_failure(&RelayError::FileTooLarge).reason,
            FailReason::FileTooLarge
        );
    }

    #[test]
    fn a_413_storage_quota_upload_records_storage_full() {
        assert_eq!(
            upload_failure(&RelayError::StorageQuotaExceeded).reason,
            FailReason::StorageFull
        );
    }

    #[test]
    fn an_unreadable_source_records_unreadable() {
        let failure = upload_failure(&RelayError::Local("read /x for upload: denied".to_owned()));
        assert_eq!(failure.reason, FailReason::Unreadable);
        assert_eq!(failure.detail, "read /x for upload: denied");
    }

    #[test]
    fn a_retryable_answer_records_relay_unavailable() {
        assert_eq!(
            upload_failure(&RelayError::RetryableStatus { code: 503 }).reason,
            FailReason::RelayUnavailable
        );
    }

    #[test]
    fn another_refusal_records_relay_rejected() {
        let failure = upload_failure(&RelayError::Terminal4xx {
            code: 413,
            body: "request body too large".to_owned(),
        });
        assert_eq!(failure.reason, FailReason::RelayRejected);
    }

    #[test]
    fn a_local_download_failure_records_download_failed() {
        let failure = download_failure(&SyncError::Relay(RelayError::Local(
            "block 0 hash mismatch".to_owned(),
        )));
        assert_eq!(failure.reason, FailReason::DownloadFailed);
    }

    #[test]
    fn a_download_the_relay_could_not_serve_records_relay_unavailable() {
        assert_eq!(
            download_failure(&SyncError::Relay(RelayError::RetryableStatus { code: 502 })).reason,
            FailReason::RelayUnavailable
        );
    }

    #[test]
    fn a_long_error_is_cut_to_the_detail_limit() {
        let failure = upload_failure(&RelayError::Local("é".repeat(FAIL_DETAIL_MAX_CHARS * 2)));
        assert_eq!(failure.detail.chars().count(), FAIL_DETAIL_MAX_CHARS);
    }
}
