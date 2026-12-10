//! How one upload-queue row settles once the relay has answered for it, the
//! same whether the row travelled alone or as one element of a batch.

use syncden_ipc_contract::files::FailReason;

use crate::db::folder_deletes::DeletedUnder;
use crate::db::tracked_files::{Failure, ParentRef, PendingRow, RemoteVersion};
use crate::relay::RelayError;
use crate::relay::wire::{AnnounceResponse, AnnounceStatus, FinalizeUploadResponse};
use crate::relay_state::UploadLimit;
use crate::sync::failure::upload_failure;
use crate::sync::upload::UploadOutcome;
use crate::sync::{SyncEngine, SyncError};

/// What the worker did with one claimed row. `settled` is the drain's progress
/// signal: the row left the immediately claimable queue. `needs_reconcile`
/// asks for one follow-up reconcile of the row's folder after the drain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowOutcome {
    pub settled: bool,
    pub needs_reconcile: bool,
}

impl RowOutcome {
    /// The row is still immediately claimable and nothing converged: a halted
    /// folder, a lost claim, a failed delete announce.
    pub const LEFT_QUEUED: Self = Self {
        settled: false,
        needs_reconcile: false,
    };

    /// The row left the queue without reaching the relay: the folder's ignore
    /// patterns match it now, so it was untracked instead of sent.
    pub const UNTRACKED: Self = Self {
        settled: true,
        needs_reconcile: false,
    };
}

/// One row's result for the drain, owning the folder and path it reports on.
#[derive(Debug)]
pub struct RowReport {
    pub outcome: Result<RowOutcome, SyncError>,
    pub sync_folder: String,
    pub relative_path: String,
}

impl RowReport {
    #[must_use]
    pub fn new(row: &PendingRow, outcome: Result<RowOutcome, SyncError>) -> Self {
        Self {
            outcome,
            sync_folder: row.sync_folder.clone(),
            relative_path: row.relative_path.clone(),
        }
    }
}

/// Settle a claimed file row on what its upload came to: published, or
/// abandoned before the finalize.
pub async fn settle_upload(
    engine: &SyncEngine,
    row: &PendingRow,
    outcome: UploadOutcome,
) -> Result<RowOutcome, SyncError> {
    match outcome {
        UploadOutcome::Finalized {
            finalize,
            wire_hash,
        } => settle_finalized(engine, row, &finalize, wire_hash).await,
        UploadOutcome::AbortedHalted => {
            // A CAS on `uploading`: requeues the row, or does nothing once a
            // removal purged it.
            tracing::info!(path = %row.relative_path, folder = %row.sync_folder, "upload aborted: the folder was halted before finalize");
            engine.db().reset_to_pending(row.id).await?;
            Ok(RowOutcome::LEFT_QUEUED)
        }
        UploadOutcome::AbortedVanished => {
            // The watcher's event owns the row; the CAS only keeps it from
            // staying `uploading` if that event has not landed yet.
            tracing::info!(path = %row.relative_path, "upload aborted: source vanished before finalize");
            engine.db().reset_to_pending(row.id).await?;
            Ok(RowOutcome {
                settled: false,
                needs_reconcile: true,
            })
        }
    }
}

/// Settle a claimed file row whose upload failed. A file refused as too large
/// is parked ([`settle_too_large`]), a missing parent is sent again, and every
/// other failure takes the durable retry with its reason recorded.
pub async fn settle_upload_failure(
    engine: &SyncEngine,
    row: &PendingRow,
    error: &RelayError,
) -> Result<RowOutcome, SyncError> {
    match error {
        RelayError::ParentUnknown => return settle_parent_unknown(engine, row).await,
        RelayError::FileTooLarge => return settle_refused_as_too_large(engine, row, error).await,
        _ => {}
    }
    if error.is_retryable() {
        tracing::info!(path = %row.relative_path, error = %error, "upload transient failure, scheduling retry");
    } else {
        tracing::warn!(path = %row.relative_path, error = %error, "upload terminal failure, scheduling retry");
    }
    schedule_retry_or_report_gone(engine, row, upload_failure(error)).await
}

/// Settle a row the relay refused as over the per-file limit (its 413): parked
/// ([`settle_too_large`]), unless the limit the relay last published admits
/// the file, in which case it takes the durable retry as refused.
async fn settle_refused_as_too_large(
    engine: &SyncEngine,
    row: &PendingRow,
    error: &RelayError,
) -> Result<RowOutcome, SyncError> {
    if engine
        .upload_limit()
        .is_some_and(|limit| !limit.refuses(row.file_size))
    {
        tracing::warn!(path = %row.relative_path, size = row.file_size, error = %error, "the relay refused as too large a file its published limit admits; scheduling retry");
        let failure = Failure::new(FailReason::RelayRejected, error);
        return schedule_retry_or_report_gone(engine, row, failure).await;
    }
    settle_too_large(engine, row, error.to_string()).await
}

/// Settle a file row over the account's per-file limit: park it out of the
/// queue until the limit allows it or its content changes. The limit is read
/// again after the park, so a raise that landed meanwhile requeues the row.
pub async fn settle_too_large(
    engine: &SyncEngine,
    row: &PendingRow,
    detail: String,
) -> Result<RowOutcome, SyncError> {
    if !engine
        .db()
        .park_too_large(row.id, row.file_hash.clone(), detail.clone())
        .await?
    {
        tracing::info!(path = %row.relative_path, "the row changed before it could be parked as too large");
        return Ok(RowOutcome {
            settled: true,
            needs_reconcile: false,
        });
    }
    if let Some(limit) = engine
        .upload_limit()
        .filter(|limit| !limit.refuses(row.file_size))
    {
        let queued = engine
            .db()
            .requeue_parked_that_fit(limit.max_file_size)
            .await?;
        tracing::info!(path = %row.relative_path, size = row.file_size, max_file_size = limit.max_file_size, queued, "the per-file limit was raised while the file was judged; queued it again");
        // The pass may have settled nothing, which would end the drain.
        engine.wake();
        return Ok(RowOutcome::LEFT_QUEUED);
    }
    tracing::warn!(path = %row.relative_path, size = row.file_size, detail = %detail, "upload over the plan's per-file limit; parked until the limit allows it or the file changes");
    Ok(RowOutcome {
        settled: true,
        needs_reconcile: false,
    })
}

/// Settle a row the pass found over `limit` before sending it: parked like a
/// refusal, with no relay call and no read of the file.
pub async fn settle_over_known_limit(
    engine: &SyncEngine,
    row: &PendingRow,
    limit: UploadLimit,
) -> Result<RowOutcome, SyncError> {
    let detail = format!(
        "{} bytes is over the relay's {}-byte per-file limit for this account",
        row.file_size, limit.max_file_size
    );
    settle_too_large(engine, row, detail).await
}

/// Settle a row whose upload the relay finalized: record the wire hash shipped
/// and the version the relay assigned ([`mark_synced_or_requeue`]).
async fn settle_finalized(
    engine: &SyncEngine,
    row: &PendingRow,
    finalize: &FinalizeUploadResponse,
    wire_hash: String,
) -> Result<RowOutcome, SyncError> {
    tracing::info!(
        path = %row.relative_path,
        file_id = %finalize.file_id,
        file_size = finalize.file_size,
        manifest_updated = finalize.manifest_updated,
        change_seq = finalize.change_seq,
        content_seq = finalize.content_seq,
        base_content_seq = row.remote_content_seq,
        status = %finalize.status,
        "upload finalized"
    );
    forget_sent_replaces(engine, row).await?;
    let remote = RemoteVersion::content(finalize.change_seq, finalize.content_seq);
    mark_synced_or_requeue(engine, row, wire_hash, remote).await
}

/// Forget the replaced files `row`'s write named, once the relay answered it.
/// Run before the row settles.
async fn forget_sent_replaces(engine: &SyncEngine, row: &PendingRow) -> Result<(), SyncError> {
    let sent = row
        .replaces
        .iter()
        .map(|r| r.file_identity_id.clone())
        .collect();
    engine
        .db()
        .forget_replaced(row.sync_folder.clone(), sent)
        .await?;
    Ok(())
}

/// The CAS every settled claim ends in: `uploading` to `synced` only if the
/// row's plaintext hash is still the one this worker read. On a miss the row
/// stays queued and the relay's committed version is recorded on it all the
/// same. Asks for a follow-up reconcile either way.
async fn mark_synced_or_requeue(
    engine: &SyncEngine,
    row: &PendingRow,
    wire_hash: String,
    remote: RemoteVersion,
) -> Result<RowOutcome, SyncError> {
    let synced = engine
        .db()
        .mark_synced_if_hash(row.id, row.file_hash.clone(), wire_hash.clone(), remote)
        .await?;
    if !synced {
        engine.db().reset_to_pending(row.id).await?;
        if remote.seq > 0 {
            engine
                .db()
                .record_committed_version(
                    row.sync_folder.clone(),
                    row.file_identity_id.clone(),
                    wire_hash,
                    remote,
                )
                .await?;
        }
    }
    Ok(RowOutcome {
        settled: synced,
        needs_reconcile: true,
    })
}

/// The tail every failed upload or announce shares: schedule the durable retry,
/// unless the row left `uploading` while the call was in flight (logged, not a
/// fault). `settled` either way; no reconcile.
async fn schedule_retry_or_report_gone(
    engine: &SyncEngine,
    row: &PendingRow,
    failure: Failure,
) -> Result<RowOutcome, SyncError> {
    if !engine.db().schedule_upload_retry(row.id, failure).await? {
        tracing::info!(
            path = %row.relative_path,
            "the row changed while its upload was in flight; no retry was scheduled"
        );
    }
    Ok(RowOutcome {
        settled: true,
        needs_reconcile: false,
    })
}

/// Settle a claimed row the relay refused because the folder it named is not
/// there (`parent_unknown`): the folder goes out again as a create, and this
/// row takes the durable retry behind it.
async fn settle_parent_unknown(
    engine: &SyncEngine,
    row: &PendingRow,
) -> Result<RowOutcome, SyncError> {
    let parent = match &row.parent {
        ParentRef::Dir { identity, .. } => identity.as_str(),
        ParentRef::Root | ParentRef::ByPath => "",
    };
    tracing::info!(
        path = %row.relative_path,
        parent = %parent,
        "the relay does not hold this entry's folder; sending the folder again"
    );
    if !parent.is_empty() {
        engine
            .db()
            .requeue_directory_create(row.sync_folder.clone(), parent.to_owned())
            .await?;
    }
    schedule_retry_or_report_gone(engine, row, upload_failure(&RelayError::ParentUnknown)).await
}

/// Settle a `pending_delete` row on its tombstone announce. Every answer
/// except `parent_unknown` drops the row (`superseded` lets the reconcile bring
/// the file back), but a folder row stays queued while more of its delete's list
/// is to come. A failure leaves it `pending_delete` for the wake or idle tick.
pub async fn settle_delete(
    engine: &SyncEngine,
    row: &PendingRow,
    answer: Result<&AnnounceResponse, &RelayError>,
) -> Result<RowOutcome, SyncError> {
    let resp = match answer {
        Ok(resp) => resp,
        Err(e) => {
            tracing::info!(path = %row.relative_path, error = %e, "delete announce failed, leaving pending_delete for retry");
            return Ok(RowOutcome::LEFT_QUEUED);
        }
    };
    if resp.status == AnnounceStatus::ParentUnknown {
        // A delete names no folder: nothing was written, so the row stays.
        tracing::warn!(path = %row.relative_path, identity = %row.file_identity_id, "delete answered parent_unknown, which a delete never names; leaving pending_delete");
        return Ok(RowOutcome::LEFT_QUEUED);
    }
    forget_sent_replaces(engine, row).await?;
    if let Some(list) = &row.deleted_under
        && let Some(outcome) = settle_listed_deletes(engine, row, list, resp).await?
    {
        return Ok(outcome);
    }
    match resp.status {
        AnnounceStatus::UnknownIdentity => tracing::warn!(
            path = %row.relative_path,
            identity = %row.file_identity_id,
            "delete announced for an identity the relay holds no row for; dropping the row (nothing there to delete, and no retry can reach it)"
        ),
        AnnounceStatus::Superseded => tracing::info!(
            path = %row.relative_path,
            identity = %row.file_identity_id,
            "delete dropped: the file changed on another device since this device last saw it; getting it back"
        ),
        AnnounceStatus::Announced
        | AnnounceStatus::AlreadyDeleted
        | AnnounceStatus::ParentUnknown => tracing::info!(
            path = %row.relative_path,
            status = resp.status.as_str(),
            change_seq = resp.change_seq,
            "delete announced"
        ),
    }
    let removed = engine.db().delete_if_pending_delete(row.id).await?;
    // The file came back while the delete was on its way: after an applied
    // delete it goes out again under a new identity.
    if !removed
        && resp.status != AnnounceStatus::Superseded
        && engine
            .db()
            .reissue_identity_after_delete(row.id, row.file_identity_id.clone())
            .await?
    {
        tracing::info!(
            path = %row.relative_path,
            identity = %row.file_identity_id,
            "file restored while its delete was sent; uploading it as a new file"
        );
    }
    Ok(RowOutcome {
        settled: true,
        needs_reconcile: true,
    })
}

/// Settle the rows a directory's delete listed, once the relay answered it.
/// Each leaves the queue, unless the relay read no list (`unknown_identity`,
/// `already_deleted`). Answers the part's outcome when more of the list
/// follows, and `None` when the directory's own delete settles next.
async fn settle_listed_deletes(
    engine: &SyncEngine,
    row: &PendingRow,
    list: &DeletedUnder,
    resp: &AnnounceResponse,
) -> Result<Option<RowOutcome>, SyncError> {
    if matches!(
        resp.status,
        AnnounceStatus::UnknownIdentity | AnnounceStatus::AlreadyDeleted
    ) {
        return Ok(None);
    }
    let kept = engine
        .db()
        .drop_listed_deletes(list.rows.iter().map(|listed| listed.id).collect())
        .await?;
    let restored = list
        .rows
        .iter()
        .filter(|listed| kept.contains(&listed.id))
        .filter(|listed| !resp.kept_under.contains(&listed.file_identity_id));
    for listed in restored {
        if engine
            .db()
            .reissue_identity_after_delete(listed.id, listed.file_identity_id.clone())
            .await?
        {
            tracing::info!(identity = %listed.file_identity_id, "file restored while its folder's delete was sent; uploading it as a new file");
        }
    }
    tracing::info!(
        path = %row.relative_path,
        status = resp.status.as_str(),
        listed = list.rows.len(),
        kept_under = resp.kept_under.len(),
        more_follows = list.more_follows,
        "folder delete sent the rows under it"
    );
    if list.more_follows {
        return Ok(Some(RowOutcome {
            settled: true,
            needs_reconcile: !resp.kept_under.is_empty(),
        }));
    }
    Ok(None)
}

/// Settle the retire of a replaced file no queued row named
/// ([`crate::sync::batch::AnnounceJob::retire`]): any answer forgets the entry
/// and asks for a reconcile; a failure keeps it for the next pass.
pub async fn settle_retire(
    engine: &SyncEngine,
    row: &PendingRow,
    answer: Result<&AnnounceResponse, &RelayError>,
) -> Result<RowOutcome, SyncError> {
    let resp = match answer {
        Ok(resp) => resp,
        Err(e) => {
            tracing::info!(path = %row.relative_path, identity = %row.file_identity_id, error = %e, "retiring a replaced file failed, keeping it for retry");
            return Ok(RowOutcome::LEFT_QUEUED);
        }
    };
    tracing::info!(
        path = %row.relative_path,
        identity = %row.file_identity_id,
        status = resp.status.as_str(),
        change_seq = resp.change_seq,
        "replaced file retired"
    );
    engine
        .db()
        .forget_replaced(row.sync_folder.clone(), vec![row.file_identity_id.clone()])
        .await?;
    Ok(RowOutcome {
        settled: true,
        needs_reconcile: true,
    })
}

/// Settle a claimed directory row on its metadata announce: `parent_unknown`
/// resends the parent folder, any other answer settles `synced`, and a failure
/// takes the durable retry. Only `announced` records the
/// relay's ordering; any other answer records `0`, so the next reconcile
/// applies the relay's path here.
pub async fn settle_dir(
    engine: &SyncEngine,
    row: &PendingRow,
    answer: Result<&AnnounceResponse, &RelayError>,
) -> Result<RowOutcome, SyncError> {
    let resp = match answer {
        Ok(resp) => resp,
        Err(e) => {
            tracing::info!(path = %row.relative_path, error = %e, "directory announce failed, scheduling retry");
            return schedule_retry_or_report_gone(engine, row, upload_failure(e)).await;
        }
    };
    if resp.status == AnnounceStatus::ParentUnknown {
        return settle_parent_unknown(engine, row).await;
    }
    if resp.status == AnnounceStatus::Announced {
        tracing::info!(path = %row.relative_path, status = resp.status.as_str(), change_seq = resp.change_seq, "directory announced");
        // The relay moved everything it held under the folder along with it,
        // so a rename below it that is still unsent now starts there.
        if !row.old_path.is_empty() && !resp.file_path.is_empty() {
            engine
                .db()
                .rebase_under_committed_rename(
                    row.sync_folder.clone(),
                    row.id,
                    resp.file_path.clone(),
                )
                .await?;
        }
    } else {
        tracing::info!(
            path = %row.relative_path,
            old_path = %row.old_path,
            status = resp.status.as_str(),
            held_change_seq = row.remote_seq,
            "directory announce did not land; the next reconcile applies the relay's path here"
        );
    }
    // A directory's empty hash matches the CAS.
    let held = if resp.status == AnnounceStatus::Announced {
        resp.change_seq
    } else {
        0
    };
    mark_synced_or_requeue(engine, row, String::new(), RemoteVersion::path_only(held)).await
}

/// What a file rename-only announce decided for its (claimed) row.
#[derive(Debug)]
pub enum RenameSettle {
    /// The row settled on the answer.
    Settled(Result<RowOutcome, SyncError>),
    /// The relay did not move its row: the move travels as a content upload
    /// carrying `old_path` in the same pass, and the row stays claimed for it.
    UploadContent,
}

/// Settle a claimed file row on its rename-only announce. `announced` settles
/// it at the new ordering; `superseded` settles it holding none, so the next
/// reconcile applies the winning path; `parent_unknown` resends the folder; a
/// retryable failure or a refused sign-in takes the durable retry; anything
/// else falls back to a content upload.
pub async fn settle_rename(
    engine: &SyncEngine,
    row: &PendingRow,
    wire_hash: &str,
    answer: Result<&AnnounceResponse, &RelayError>,
) -> RenameSettle {
    // An answer means the relay decided the files the move replaced, except
    // `parent_unknown`, which wrote nothing: they go out again with the move.
    if answer.is_ok_and(|resp| resp.status != AnnounceStatus::ParentUnknown)
        && let Err(e) = forget_sent_replaces(engine, row).await
    {
        return RenameSettle::Settled(Err(e));
    }
    match answer {
        Ok(resp) if resp.status == AnnounceStatus::ParentUnknown => {
            RenameSettle::Settled(settle_parent_unknown(engine, row).await)
        }
        Ok(resp) if resp.status == AnnounceStatus::Announced => {
            tracing::info!(
                path = %row.relative_path,
                old_path = %row.old_path,
                change_seq = resp.change_seq,
                "file rename announced"
            );
            RenameSettle::Settled(
                mark_synced_or_requeue(
                    engine,
                    row,
                    wire_hash.to_owned(),
                    RemoteVersion::path_only(resp.change_seq),
                )
                .await,
            )
        }
        Ok(resp) if resp.status == AnnounceStatus::Superseded => {
            tracing::info!(
                path = %row.relative_path,
                old_path = %row.old_path,
                held_change_seq = row.remote_seq,
                "file rename superseded: another device moved the file first; the reconcile applies its path here"
            );
            RenameSettle::Settled(
                mark_synced_or_requeue(
                    engine,
                    row,
                    wire_hash.to_owned(),
                    RemoteVersion::path_only(0),
                )
                .await,
            )
        }
        Ok(resp) => {
            tracing::info!(
                path = %row.relative_path,
                old_path = %row.old_path,
                status = resp.status.as_str(),
                held_change_seq = row.remote_seq,
                "file rename did not move the relay's row; uploading the content"
            );
            RenameSettle::UploadContent
        }
        // A refused sign-in would refuse the content upload too.
        Err(e) if e.is_retryable() || e.refuses_the_sign_in() => {
            tracing::info!(path = %row.relative_path, error = %e, "file rename announce failed, scheduling retry");
            RenameSettle::Settled(
                schedule_retry_or_report_gone(engine, row, upload_failure(e)).await,
            )
        }
        Err(e) => {
            tracing::info!(path = %row.relative_path, error = %e, "file rename announce refused; uploading the content");
            RenameSettle::UploadContent
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use syncden_ipc_contract::files::{FailReason, FileStatus};

    use super::*;

    /// An engine over a fresh ledger with folder `"f"` configured, plus the
    /// scratch dir to clean up.
    async fn engine() -> (SyncEngine, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("syncden-settle-{}", crate::test_scratch::unique()));
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let mut roots = HashMap::new();
        roots.insert("f".to_owned(), root);
        let (engine, wake_rx) = SyncEngine::new(
            db,
            None,
            roots,
            HashMap::new(),
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );
        std::mem::forget(wake_rx);
        (engine, dir)
    }

    /// Track `rel` as the watcher does (a `pending` row) and return its queue row.
    async fn queued(engine: &SyncEngine, rel: &str, hash: &str, is_dir: bool) -> PendingRow {
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                rel.to_owned(),
                hash.to_owned(),
                3,
                1,
                is_dir,
                None,
            )
            .await
            .unwrap();
        queue_row(engine, rel).await
    }

    async fn queue_row(engine: &SyncEngine, rel: &str) -> PendingRow {
        engine
            .db()
            .next_pending_batch(100, vec!["f".to_owned()])
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .expect("the row is queued")
    }

    /// The ledger's view of `rel`: `(status, remote_hash, remote_seq)`, or
    /// `None` once the row is gone.
    async fn ledger(engine: &SyncEngine, rel: &str) -> Option<(FileStatus, String, i64)> {
        engine
            .db()
            .list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .map(|r| (r.status, r.remote_hash, r.remote_seq))
    }

    async fn claim(engine: &SyncEngine, row: &PendingRow) {
        assert!(engine.db().mark_uploading(row.id).await.unwrap());
    }

    fn announced(change_seq: i64) -> AnnounceResponse {
        AnnounceResponse {
            status: AnnounceStatus::Announced,
            change_seq,
            file_path: String::new(),
            kept_under: Vec::new(),
        }
    }

    fn answered(status: AnnounceStatus) -> AnnounceResponse {
        AnnounceResponse {
            status,
            change_seq: 0,
            file_path: String::new(),
            kept_under: Vec::new(),
        }
    }

    fn finalized(change_seq: i64) -> UploadOutcome {
        UploadOutcome::Finalized {
            finalize: FinalizeUploadResponse {
                status: "completed".to_owned(),
                file_id: "file".to_owned(),
                file_size: 3,
                manifest_updated: true,
                change_seq,
                content_seq: change_seq,
            },
            wire_hash: "wire".to_owned(),
        }
    }

    /// A `pending_delete` row for `rel`: synced once, then deleted locally.
    async fn tombstone(engine: &SyncEngine, rel: &str) -> PendingRow {
        let row = queued(engine, rel, "h", false).await;
        claim(engine, &row).await;
        settle_upload(engine, &row, finalized(4)).await.unwrap();
        engine
            .db()
            .delete_watched("f".to_owned(), rel.to_owned())
            .await
            .unwrap();
        queue_row(engine, rel).await
    }

    #[tokio::test]
    async fn a_finalized_upload_settles_synced_with_the_relays_ordering() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.txt", "h", false).await;
        claim(&engine, &row).await;
        let outcome = settle_upload(&engine, &row, finalized(7)).await.unwrap();
        assert_eq!(
            outcome,
            RowOutcome {
                settled: true,
                needs_reconcile: true
            }
        );
        assert_eq!(
            ledger(&engine, "a.txt").await,
            Some((FileStatus::Synced, "wire".to_owned(), 7))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The rename expansion won the race against the young destination row's
    /// own announce: the row was claimed and in flight when the repoint parked
    /// it as a tombstone under a new row id. The relay committed the announce,
    /// so its ordering lands on the tombstone: the echo reads as already held,
    /// and the delete names the version the relay holds.
    #[tokio::test]
    async fn a_directory_announce_whose_row_was_displaced_records_its_ordering_on_the_tombstone() {
        let (engine, dir) = engine().await;
        let src = queued(&engine, "src", "", true).await;
        claim(&engine, &src).await;
        settle_dir(&engine, &src, Ok(&announced(10))).await.unwrap();
        let young = queued(&engine, "dst", "", true).await;
        claim(&engine, &young).await;
        engine
            .db()
            .rename_watched_dir("f".to_owned(), "src".to_owned(), "dst".to_owned(), 9, None)
            .await
            .unwrap();

        let outcome = settle_dir(&engine, &young, Ok(&announced(12)))
            .await
            .unwrap();

        assert!(!outcome.settled, "the claimed row is gone");
        assert_eq!(
            ledger(&engine, "src").await,
            Some((FileStatus::PendingDelete, String::new(), 12)),
            "the young identity's tombstone holds the ordering the relay committed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A directory renamed again while its first rename's announce was in
    /// flight: the relay committed the first rename, so the second one's
    /// announce must name that version as the one it builds on, or the relay
    /// answers `superseded` and the device moves the directory back.
    #[tokio::test]
    async fn a_directory_renamed_again_mid_announce_keeps_the_committed_ordering() {
        let (engine, dir) = engine().await;
        let src = queued(&engine, "src", "", true).await;
        claim(&engine, &src).await;
        settle_dir(&engine, &src, Ok(&announced(10))).await.unwrap();
        let db = engine.db();
        db.rename_watched_dir("f".to_owned(), "src".to_owned(), "mid".to_owned(), 9, None)
            .await
            .unwrap();
        let first = queue_row(&engine, "mid").await;
        claim(&engine, &first).await;
        db.rename_watched_dir(
            "f".to_owned(),
            "mid".to_owned(),
            "final".to_owned(),
            9,
            None,
        )
        .await
        .unwrap();

        let outcome = settle_dir(&engine, &first, Ok(&announced(12)))
            .await
            .unwrap();

        assert!(
            !outcome.settled,
            "the row holds the second rename, still unsent"
        );
        assert_eq!(
            ledger(&engine, "final").await,
            Some((FileStatus::Pending, String::new(), 12))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for a file the user deleted while its upload was in flight: the
    /// finalize's version is what the relay now holds, so the delete names it
    /// and the relay does not read it as displacing content this device never
    /// held.
    #[tokio::test]
    async fn an_upload_whose_file_was_deleted_mid_flight_records_its_ordering_on_the_tombstone() {
        let (engine, dir) = engine().await;
        let first = queued(&engine, "a.txt", "h1", false).await;
        claim(&engine, &first).await;
        settle_upload(&engine, &first, finalized(4)).await.unwrap();
        let edit = queued(&engine, "a.txt", "h2", false).await;
        claim(&engine, &edit).await;
        engine
            .db()
            .delete_watched("f".to_owned(), "a.txt".to_owned())
            .await
            .unwrap();

        let outcome = settle_upload(&engine, &edit, finalized(7)).await.unwrap();

        assert!(!outcome.settled);
        assert_eq!(
            ledger(&engine, "a.txt").await,
            Some((FileStatus::PendingDelete, "wire".to_owned(), 7))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_finalized_upload_of_stale_content_requeues_the_row() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.txt", "h", false).await;
        claim(&engine, &row).await;
        let mut stale = row.clone();
        stale.file_hash = "older".to_owned();
        let outcome = settle_upload(&engine, &stale, finalized(7)).await.unwrap();
        assert!(!outcome.settled);
        assert_eq!(
            ledger(&engine, "a.txt").await.map(|l| l.0),
            Some(FileStatus::Pending)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_failed_upload_schedules_the_durable_retry() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.txt", "h", false).await;
        claim(&engine, &row).await;
        let outcome =
            settle_upload_failure(&engine, &row, &RelayError::RetryableStatus { code: 503 })
                .await
                .unwrap();
        assert_eq!(
            outcome,
            RowOutcome {
                settled: true,
                needs_reconcile: false
            }
        );
        assert_eq!(
            ledger(&engine, "a.txt").await.map(|l| l.0),
            Some(FileStatus::ErrorUpload)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The `/api/files` view of `rel`: its status, retry schedule and failure.
    async fn listed(engine: &SyncEngine, rel: &str) -> crate::db::tracked_files::TrackedRow {
        engine
            .db()
            .list_tracked(None)
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .expect("the row is tracked")
    }

    #[tokio::test]
    async fn a_file_refused_as_too_large_is_parked_not_scheduled() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.iso", "h", false).await;
        claim(&engine, &row).await;
        let outcome = settle_upload_failure(&engine, &row, &RelayError::FileTooLarge)
            .await
            .unwrap();
        assert!(outcome.settled);
        let parked = listed(&engine, "a.iso").await;
        assert_eq!(parked.status, FileStatus::ErrorUpload);
        assert_eq!(parked.next_retry_at, 0, "no retry is scheduled");
        assert_eq!(
            parked.failure.map(|f| f.reason),
            Some(FailReason::FileTooLarge)
        );
        assert!(
            engine
                .db()
                .next_pending_batch(100, vec!["f".to_owned()])
                .await
                .unwrap()
                .is_empty(),
            "a parked row is out of the queue"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_full_storage_quota_schedules_the_retry_with_its_reason() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.txt", "h", false).await;
        claim(&engine, &row).await;
        settle_upload_failure(&engine, &row, &RelayError::StorageQuotaExceeded)
            .await
            .unwrap();
        let failed = listed(&engine, "a.txt").await;
        assert_eq!(failed.status, FileStatus::ErrorUpload);
        assert!(
            failed.next_retry_at > 0,
            "storage full stays on the backoff"
        );
        assert_eq!(
            failed.failure.map(|f| f.reason),
            Some(FailReason::StorageFull)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_over_the_known_limit_is_parked_before_any_claim() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.iso", "h", false).await;
        let limit = UploadLimit {
            max_file_size: 1,
            upgrade_raises: false,
        };
        settle_over_known_limit(&engine, &row, limit).await.unwrap();
        let parked = listed(&engine, "a.iso").await;
        assert_eq!(parked.status, FileStatus::ErrorUpload);
        assert_eq!(
            parked.failure.map(|f| f.reason),
            Some(FailReason::FileTooLarge)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A test engine whose relay last published a per-file limit of
    /// `max_file_size` bytes (the rows [`queued`] tracks are 3 bytes).
    async fn engine_knowing_limit(max_file_size: i64) -> (SyncEngine, std::path::PathBuf) {
        let (engine, dir) = engine().await;
        let relay_state = Arc::new(crate::relay_state::RelayState::new());
        relay_state.set_upload_limit(UploadLimit {
            max_file_size,
            upgrade_raises: false,
        });
        (engine.with_relay_state(relay_state), dir)
    }

    #[tokio::test]
    async fn a_too_large_refusal_the_known_limit_admits_takes_the_retry_as_relay_rejected() {
        let (engine, dir) = engine_knowing_limit(10).await;
        let row = queued(&engine, "a.iso", "h", false).await;
        claim(&engine, &row).await;
        let outcome = settle_upload_failure(&engine, &row, &RelayError::FileTooLarge)
            .await
            .unwrap();
        assert!(outcome.settled);
        let failed = listed(&engine, "a.iso").await;
        assert_eq!(failed.status, FileStatus::ErrorUpload);
        assert!(
            failed.next_retry_at > 0,
            "the refusal is retried on the backoff"
        );
        assert_eq!(
            failed.failure.map(|f| f.reason),
            Some(FailReason::RelayRejected)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_limit_raised_while_a_file_was_judged_queues_it_again() {
        let (engine, dir) = engine_knowing_limit(10).await;
        let row = queued(&engine, "a.iso", "h", false).await;
        let judged_against = UploadLimit {
            max_file_size: 1,
            upgrade_raises: true,
        };
        let outcome = settle_over_known_limit(&engine, &row, judged_against)
            .await
            .unwrap();
        assert_eq!(outcome, RowOutcome::LEFT_QUEUED);
        let queued_again = listed(&engine, "a.iso").await;
        assert_eq!(queued_again.status, FileStatus::Pending);
        assert_eq!(queued_again.failure, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_upload_abandoned_for_a_halt_requeues_the_row() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "a.txt", "h", false).await;
        claim(&engine, &row).await;
        let outcome = settle_upload(&engine, &row, UploadOutcome::AbortedHalted)
            .await
            .unwrap();
        assert_eq!(outcome, RowOutcome::LEFT_QUEUED);
        assert_eq!(
            ledger(&engine, "a.txt").await.map(|l| l.0),
            Some(FileStatus::Pending)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_announced_delete_drops_the_row() {
        let (engine, dir) = engine().await;
        let row = tombstone(&engine, "gone.txt").await;
        let outcome = settle_delete(&engine, &row, Ok(&announced(9)))
            .await
            .unwrap();
        assert!(outcome.settled && outcome.needs_reconcile);
        assert_eq!(ledger(&engine, "gone.txt").await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The relay kept the file because another device changed it after this
    /// one last saw it: the row goes, and the reconcile downloads the file back.
    #[tokio::test]
    async fn a_delete_answered_superseded_drops_the_row_to_get_the_file_back() {
        let (engine, dir) = engine().await;
        let row = tombstone(&engine, "gone.txt").await;
        let outcome = settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::Superseded)))
            .await
            .unwrap();
        assert!(outcome.settled && outcome.needs_reconcile);
        assert_eq!(ledger(&engine, "gone.txt").await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The file came back on disk while its delete was on the wire, as a
    /// restore from the trash: `rel`'s row, queued again, and its identity.
    async fn restore_during_delete(engine: &SyncEngine, rel: &str) -> String {
        let restored = engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                rel.to_owned(),
                "h".to_owned(),
                3,
                1,
                false,
                None,
            )
            .await
            .unwrap();
        assert_eq!(restored, crate::db::tracked_files::WatchedUpsert::Revived);
        identity_at(engine, rel).await
    }

    async fn identity_at(engine: &SyncEngine, rel: &str) -> String {
        engine
            .db()
            .list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .map(|r| r.file_identity_id)
            .expect("the row is kept")
    }

    /// A delete the relay applied tombstoned the identity, so a file restored
    /// meanwhile goes out as a new file, holding no ordering.
    #[tokio::test]
    async fn a_file_restored_while_its_delete_lands_is_reissued_as_a_new_file() {
        let (engine, dir) = engine().await;
        let row = tombstone(&engine, "back.txt").await;
        let identity = restore_during_delete(&engine, "back.txt").await;
        let outcome = settle_delete(&engine, &row, Ok(&announced(9)))
            .await
            .unwrap();
        assert!(outcome.settled && outcome.needs_reconcile);
        assert_ne!(identity_at(&engine, "back.txt").await, identity);
        assert_eq!(
            ledger(&engine, "back.txt").await,
            Some((FileStatus::Pending, String::new(), 0))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dropped delete left the file live on the relay under its identity,
    /// so a file restored meanwhile uploads under it.
    #[tokio::test]
    async fn a_file_restored_while_its_delete_is_dropped_keeps_its_identity() {
        let (engine, dir) = engine().await;
        let row = tombstone(&engine, "back.txt").await;
        let identity = restore_during_delete(&engine, "back.txt").await;
        settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::Superseded)))
            .await
            .unwrap();
        assert_eq!(identity_at(&engine, "back.txt").await, identity);
        assert_eq!(
            ledger(&engine, "back.txt").await.map(|l| l.0),
            Some(FileStatus::Pending)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_failed_delete_announce_stays_pending_delete() {
        let (engine, dir) = engine().await;
        let row = tombstone(&engine, "gone.txt").await;
        let outcome = settle_delete(
            &engine,
            &row,
            Err(&RelayError::RetryableStatus { code: 500 }),
        )
        .await
        .unwrap();
        assert_eq!(outcome, RowOutcome::LEFT_QUEUED);
        assert_eq!(
            ledger(&engine, "gone.txt").await.map(|l| l.0),
            Some(FileStatus::PendingDelete)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder `docs` holding `docs/a.txt`, both synced once and then deleted
    /// here: the folder's queued delete, listing the file.
    async fn deleted_folder(engine: &SyncEngine) -> PendingRow {
        let folder = queued(engine, "docs", "", true).await;
        claim(engine, &folder).await;
        settle_dir(engine, &folder, Ok(&announced(3)))
            .await
            .unwrap();
        tombstone(engine, "docs/a.txt").await;
        engine
            .db()
            .delete_watched("f".to_owned(), "docs".to_owned())
            .await
            .unwrap();
        let row = queue_row(engine, "docs").await;
        assert_eq!(
            row.deleted_under.as_ref().map(|list| list.rows.len()),
            Some(1),
            "the folder's delete lists the file"
        );
        row
    }

    #[tokio::test]
    async fn an_announced_folder_delete_drops_the_rows_it_listed() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        settle_delete(&engine, &row, Ok(&announced(9)))
            .await
            .unwrap();
        assert_eq!(ledger(&engine, "docs").await, None);
        assert_eq!(ledger(&engine, "docs/a.txt").await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_superseded_folder_delete_drops_the_rows_it_listed() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::Superseded)))
            .await
            .unwrap();
        assert_eq!(ledger(&engine, "docs").await, None);
        assert_eq!(
            ledger(&engine, "docs/a.txt").await,
            None,
            "the relay decided the file; the reconcile brings it back if it stayed"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_folder_delete_the_relay_has_no_row_for_leaves_its_rows_to_go_alone() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        settle_delete(
            &engine,
            &row,
            Ok(&answered(AnnounceStatus::UnknownIdentity)),
        )
        .await
        .unwrap();
        assert_eq!(ledger(&engine, "docs").await, None);
        assert_eq!(
            ledger(&engine, "docs/a.txt").await.map(|l| l.0),
            Some(FileStatus::PendingDelete)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_folder_delete_already_applied_leaves_its_rows_to_go_alone() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::AlreadyDeleted)))
            .await
            .unwrap();
        assert_eq!(ledger(&engine, "docs").await, None);
        assert_eq!(
            ledger(&engine, "docs/a.txt").await.map(|l| l.0),
            Some(FileStatus::PendingDelete)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_restored_while_its_folders_delete_took_it_is_reissued() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        let identity = restore_during_delete(&engine, "docs/a.txt").await;
        settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::Superseded)))
            .await
            .unwrap();
        assert_ne!(identity_at(&engine, "docs/a.txt").await, identity);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_restored_while_its_folders_delete_kept_it_keeps_its_identity() {
        let (engine, dir) = engine().await;
        let row = deleted_folder(&engine).await;
        let identity = restore_during_delete(&engine, "docs/a.txt").await;
        let mut resp = announced(9);
        resp.kept_under = vec![identity.clone()];
        settle_delete(&engine, &row, Ok(&resp)).await.unwrap();
        assert_eq!(identity_at(&engine, "docs/a.txt").await, identity);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_part_that_kept_a_listed_row_asks_for_the_reconcile() {
        let (engine, dir) = engine().await;
        let mut row = deleted_folder(&engine).await;
        let listed = row.deleted_under.as_mut().unwrap();
        listed.more_follows = true;
        let mut resp = answered(AnnounceStatus::Superseded);
        resp.kept_under = vec![listed.rows[0].file_identity_id.clone()];
        let outcome = settle_delete(&engine, &row, Ok(&resp)).await.unwrap();
        assert!(outcome.settled && outcome.needs_reconcile);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_part_of_a_folder_delete_keeps_the_folder_queued() {
        let (engine, dir) = engine().await;
        let mut row = deleted_folder(&engine).await;
        if let Some(list) = row.deleted_under.as_mut() {
            list.more_follows = true;
        }
        let outcome = settle_delete(&engine, &row, Ok(&answered(AnnounceStatus::Announced)))
            .await
            .unwrap();
        assert_eq!(
            outcome,
            RowOutcome {
                settled: true,
                needs_reconcile: false
            }
        );
        assert_eq!(
            ledger(&engine, "docs").await.map(|l| l.0),
            Some(FileStatus::PendingDelete)
        );
        assert_eq!(ledger(&engine, "docs/a.txt").await, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_announced_directory_settles_with_its_ordering() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "docs", "", true).await;
        claim(&engine, &row).await;
        settle_dir(&engine, &row, Ok(&announced(5))).await.unwrap();
        assert_eq!(
            ledger(&engine, "docs").await,
            Some((FileStatus::Synced, String::new(), 5))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_superseded_directory_settles_holding_no_ordering() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "docs", "", true).await;
        claim(&engine, &row).await;
        settle_dir(&engine, &row, Ok(&answered(AnnounceStatus::Superseded)))
            .await
            .unwrap();
        assert_eq!(
            ledger(&engine, "docs").await,
            Some((FileStatus::Synced, String::new(), 0))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Track `rel` and settle it as announced at ordering `seq`.
    async fn announced_dir(engine: &SyncEngine, rel: &str, seq: i64) {
        let row = queued(engine, rel, "", true).await;
        claim(engine, &row).await;
        settle_dir(engine, &row, Ok(&announced(seq))).await.unwrap();
    }

    /// A child the relay refused for its folder sends the folder again as a
    /// create, and takes the durable retry itself.
    async fn expect_parent_resent(engine: &SyncEngine, child: &str, outcome: RowOutcome) {
        assert_eq!(
            outcome,
            RowOutcome {
                settled: true,
                needs_reconcile: false
            }
        );
        assert_eq!(
            ledger(engine, "docs").await,
            Some((FileStatus::Pending, String::new(), 0)),
            "the folder goes out again as a create"
        );
        assert_eq!(
            ledger(engine, child).await.map(|(status, _, _)| status),
            Some(FileStatus::ErrorUpload)
        );
    }

    #[tokio::test]
    async fn a_directory_whose_folder_the_relay_lacks_sends_the_folder_again() {
        let (engine, dir) = engine().await;
        announced_dir(&engine, "docs", 4).await;
        let row = queued(&engine, "docs/sub", "", true).await;
        claim(&engine, &row).await;
        let outcome = settle_dir(&engine, &row, Ok(&answered(AnnounceStatus::ParentUnknown)))
            .await
            .unwrap();
        expect_parent_resent(&engine, "docs/sub", outcome).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_rename_whose_folder_the_relay_lacks_sends_the_folder_again() {
        let (engine, dir) = engine().await;
        announced_dir(&engine, "docs", 4).await;
        let row = queued(&engine, "docs/a.txt", "h", false).await;
        claim(&engine, &row).await;
        let settle = settle_rename(
            &engine,
            &row,
            "wire",
            Ok(&answered(AnnounceStatus::ParentUnknown)),
        )
        .await;
        assert!(
            matches!(settle, RenameSettle::Settled(Ok(_))),
            "a move whose folder is missing waits for it, got {settle:?}"
        );
        if let RenameSettle::Settled(Ok(outcome)) = settle {
            expect_parent_resent(&engine, "docs/a.txt", outcome).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_upload_whose_folder_the_relay_lacks_sends_the_folder_again() {
        let (engine, dir) = engine().await;
        announced_dir(&engine, "docs", 4).await;
        let row = queued(&engine, "docs/a.txt", "h", false).await;
        claim(&engine, &row).await;
        let outcome = settle_upload_failure(&engine, &row, &RelayError::ParentUnknown)
            .await
            .unwrap();
        expect_parent_resent(&engine, "docs/a.txt", outcome).await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_announced_file_rename_settles_at_the_new_ordering_with_the_same_content() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "moved.txt", "h", false).await;
        claim(&engine, &row).await;
        let settle = settle_rename(&engine, &row, "wire", Ok(&announced(11))).await;
        assert!(matches!(
            settle,
            RenameSettle::Settled(Ok(RowOutcome {
                settled: true,
                needs_reconcile: true
            }))
        ));
        assert_eq!(
            ledger(&engine, "moved.txt").await,
            Some((FileStatus::Synced, "wire".to_owned(), 11))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_superseded_file_rename_settles_holding_no_ordering() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "moved.txt", "h", false).await;
        claim(&engine, &row).await;
        let settle = settle_rename(
            &engine,
            &row,
            "wire",
            Ok(&answered(AnnounceStatus::Superseded)),
        )
        .await;
        assert!(
            matches!(
                settle,
                RenameSettle::Settled(Ok(RowOutcome {
                    settled: true,
                    needs_reconcile: true
                }))
            ),
            "the lost move is final and the reconcile applies the winner's path, got {settle:?}"
        );
        assert_eq!(
            ledger(&engine, "moved.txt").await,
            Some((FileStatus::Synced, "wire".to_owned(), 0))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_rename_of_an_unknown_identity_uploads_the_content() {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "moved.txt", "h", false).await;
        claim(&engine, &row).await;
        let settle = settle_rename(
            &engine,
            &row,
            "wire",
            Ok(&answered(AnnounceStatus::UnknownIdentity)),
        )
        .await;
        assert!(matches!(settle, RenameSettle::UploadContent));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file rename announce that failed with `failure` settles on the
    /// durable retry, not on a content upload.
    async fn assert_rename_retries_after(failure: RelayError) {
        let (engine, dir) = engine().await;
        let row = queued(&engine, "moved.txt", "h", false).await;
        claim(&engine, &row).await;
        let settle = settle_rename(&engine, &row, "wire", Err(&failure)).await;
        assert!(matches!(settle, RenameSettle::Settled(Ok(o)) if o.settled));
        assert_eq!(
            ledger(&engine, "moved.txt").await.map(|l| l.0),
            Some(FileStatus::ErrorUpload)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_file_rename_that_failed_retryably_schedules_the_durable_retry() {
        assert_rename_retries_after(RelayError::RetryableStatus { code: 502 }).await;
    }

    #[tokio::test]
    async fn a_file_rename_refused_as_unauthorized_schedules_the_durable_retry() {
        assert_rename_retries_after(RelayError::Unauthorized).await;
    }
}
