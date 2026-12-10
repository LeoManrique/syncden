//! The upload worker that drains the database queue, and its scheduler.
//!
//! The queue lives in the database: `next_pending_batch` and the
//! `next_retry_at` column drive it, a 60 s idle tick backs it up, and
//! [`SyncEngine::wake`] is only a lossy hint. On each wake the worker drains
//! batches back to back until a batch settles nothing, then starts one
//! follow-up reconcile per folder whose rows asked for one, without waiting
//! for it.

use std::collections::HashSet;
use std::time::Duration;

use futures_util::stream::StreamExt as _;
use tokio::sync::Semaphore;

use crate::db::replaced_identities::OrphanReplaced;
use crate::db::tracked_files::PendingRow;
use crate::relay::RelayClient;
use crate::relay::throttle::Budget;
use crate::sync::batch::{self, ContentJob};
use crate::sync::settle::{self, RowOutcome, RowReport};
use crate::sync::upload::{self, UploadParams};
use crate::sync::{SyncEngine, SyncError, WorkGuard};

/// The idle safety-net interval: the worker wakes at least this often even with
/// no hint, so a row that slipped past the lossy wake still drains.
const IDLE_INTERVAL: Duration = Duration::from_mins(1);

/// How many queue rows to claim per drain pass.
const BATCH_SIZE: i64 = 256;

/// How many chunked uploads of a drain pass run at once. The rows of a batch
/// are distinct paths, so their uploads are independent.
const UPLOAD_CONCURRENCY: usize = 8;

/// How many file uploads of a pass hold a relay upload session at once, kept
/// under the relay's per-account session cap (5 by default).
const UPLOAD_SESSION_CONCURRENCY: usize = 4;

/// Run the upload worker until the wake channel closes (every [`SyncEngine`]
/// handle dropped). It wakes on the hint or when the earliest retry is due,
/// at most 60 s apart.
pub async fn run_upload_worker(engine: SyncEngine, mut wake_rx: tokio::sync::mpsc::Receiver<()>) {
    // Drain once at boot: rows a previous run left queued have no wake hint.
    if engine.has_relay() {
        // Wait (bounded) for the settings bootstrap, so rows its ignore
        // patterns exclude are untracked before they can be uploaded.
        engine
            .settings()
            .wait_ready(crate::settings::BOOTSTRAP_GATE_TIMEOUT)
            .await;
        drain_until_quiet(&engine).await;
    }

    // With no relay client nothing uploads, but the wake channel is still drained.
    loop {
        let sleep_for = next_sleep(&engine).await;
        tokio::select! {
            recv = wake_rx.recv() => {
                if recv.is_none() {
                    return; // all handles dropped
                }
            }
            () = tokio::time::sleep(sleep_for) => {}
        }
        if engine.has_relay() {
            drain_until_quiet(&engine).await;
        }
    }
}

/// The floor under every computed sleep, so a zero sleep never spins the worker.
const MIN_SLEEP: Duration = Duration::from_millis(50);

/// The time until the earliest `next_retry_at` of a servable row, clamped
/// between [`MIN_SLEEP`] and [`IDLE_INTERVAL`]. The idle interval on a DB error.
async fn next_sleep(engine: &SyncEngine) -> Duration {
    let earliest = engine
        .db()
        .earliest_next_retry(engine.upload_served_folders())
        .await
        .unwrap_or(0);
    if earliest == 0 {
        return IDLE_INTERVAL;
    }
    let now = crate::db::time::now_utc_nanos();
    let until_due = Duration::from_nanos((earliest - now).max(0).unsigned_abs());
    until_due.clamp(MIN_SLEEP, IDLE_INTERVAL)
}

/// Drain batches ([`run_pass`]) until one settles nothing, then start one
/// follow-up reconcile per folder that asked for one. Every exit from the loop
/// is a `break`, so the follow-ups always start.
async fn drain_until_quiet(engine: &SyncEngine) {
    // Taken only once a pass has rows: an empty wake is no work.
    let mut work: Option<WorkGuard> = None;
    let mut to_reconcile: HashSet<String> = HashSet::new();
    let sessions = Semaphore::new(UPLOAD_SESSION_CONCURRENCY);
    loop {
        // The served folders are re-read per pass, so a pause or removal
        // mid-drain applies to the next batch.
        let batch = match engine
            .db()
            .next_pending_batch(BATCH_SIZE, engine.upload_served_folders())
            .await
        {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "upload worker: next_pending_batch failed");
                // Not retried here; the wake or idle tick brings the worker back.
                break;
            }
        };
        let orphans = match engine
            .db()
            .orphaned_replaced(BATCH_SIZE, engine.upload_served_folders())
            .await
        {
            Ok(o) => o,
            Err(e) => {
                tracing::warn!(error = %e, "upload worker: orphaned_replaced failed");
                break;
            }
        };
        if batch.is_empty() && orphans.is_empty() {
            break;
        }
        work.get_or_insert_with(|| engine.begin_work());
        let mut settled = 0usize;
        for report in run_pass(engine, &sessions, batch, orphans).await {
            match report.outcome {
                Ok(o) => {
                    if o.settled {
                        settled += 1;
                    }
                    if o.needs_reconcile {
                        to_reconcile.insert(report.sync_folder);
                    }
                }
                Err(e) => {
                    tracing::warn!(path = %report.relative_path, error = %e, "upload worker: row failed");
                }
            }
        }
        engine.emit_queue_stats().await;
        if settled == 0 {
            // No progress: stop instead of spinning; the wake or idle tick retries.
            break;
        }
    }
    for folder_id in to_reconcile {
        spawn_follow_up_reconcile(engine, folder_id);
    }
}

/// One pass over a batch: route its rows ([`batch::plan_pass`]), announce the
/// metadata rows and `orphans`, then upload one-block files in batches and
/// larger files on the chunked path. Every row of the batch gets a report.
async fn run_pass(
    engine: &SyncEngine,
    sessions: &Semaphore,
    rows: Vec<PendingRow>,
    orphans: Vec<OrphanReplaced>,
) -> Vec<RowReport> {
    let Some(relay) = engine.relay() else {
        return rows
            .iter()
            .map(|row| RowReport::new(row, Ok(RowOutcome::LEFT_QUEUED)))
            .collect();
    };
    let (rows, mut reports) = untrack_ignored_rows(engine, rows).await;
    let mut plan = batch::plan_pass(
        rows,
        engine.upload_limit(),
        |folder| engine.may_sync(folder),
        |row| {
            batch::current_wire_hash(
                row,
                engine.root_of(&row.sync_folder).as_deref(),
                engine.encryption(),
            )
        },
    );
    reports.extend(
        plan.halted
            .iter()
            .chain(&plan.waiting)
            .map(|row| RowReport::new(row, Ok(RowOutcome::LEFT_QUEUED))),
    );
    plan.announces
        .extend(orphans.into_iter().map(batch::AnnounceJob::retire));

    let (announced, moves_to_upload) =
        batch::announce_all(engine, &relay, std::mem::take(&mut plan.announces)).await;
    reports.extend(announced);
    for job in moves_to_upload {
        plan.route_content(job);
    }
    reports.extend(park_over_limit(engine, &plan).await);

    let ((staged, grown), chunked) = tokio::join!(
        batch::stage_all(engine, &relay, plan.staged),
        upload_chunked_all(engine, &relay, sessions, plan.chunked),
    );
    reports.extend(staged);
    reports.extend(chunked);
    reports.extend(upload_chunked_all(engine, &relay, sessions, grown).await);
    reports
}

/// Park every file of the pass that is over the per-file limit the relay last
/// published ([`batch::PassPlan::too_large`]): no relay call, no read.
async fn park_over_limit(engine: &SyncEngine, plan: &batch::PassPlan) -> Vec<RowReport> {
    let Some(limit) = plan.limit else {
        return Vec::new();
    };
    let mut reports = Vec::with_capacity(plan.too_large.len());
    for job in &plan.too_large {
        let outcome = settle::settle_over_known_limit(engine, &job.row, limit).await;
        reports.push(RowReport::new(&job.row, outcome));
    }
    reports
}

/// Take out of a pass every row whose path its folder's ignore patterns match
/// now, and untrack it (`ignored`) instead of sending it. Answers the rows left
/// to send and a report per untracked row. A row of a halted folder is left to
/// the plan, which keeps it queued.
async fn untrack_ignored_rows(
    engine: &SyncEngine,
    rows: Vec<PendingRow>,
) -> (Vec<PendingRow>, Vec<RowReport>) {
    let mut keep = Vec::with_capacity(rows.len());
    let mut reports = Vec::new();
    for row in rows {
        if !engine.is_ignored(&row.sync_folder, &row.relative_path, row.is_directory) {
            keep.push(row);
            continue;
        }
        let Some(_claim) = engine.claim_work(&row.sync_folder) else {
            keep.push(row);
            continue;
        };
        match engine
            .db()
            .mark_ignored(row.sync_folder.clone(), row.relative_path.clone())
            .await
        {
            Ok(()) => {
                tracing::info!(folder = %row.sync_folder, path = %row.relative_path, "upload worker: the folder's ignore patterns match a queued row; untracked instead of sent");
                reports.push(RowReport::new(&row, Ok(RowOutcome::UNTRACKED)));
            }
            Err(e) => {
                tracing::warn!(folder = %row.sync_folder, path = %row.relative_path, error = %e, "upload worker: untracking an ignored row failed; leaving it queued");
                reports.push(RowReport::new(&row, Ok(RowOutcome::LEFT_QUEUED)));
            }
        }
    }
    (keep, reports)
}

/// Upload files on the chunked path, [`UPLOAD_CONCURRENCY`] at a time on this
/// task, with sessions bounded by [`UPLOAD_SESSION_CONCURRENCY`].
async fn upload_chunked_all(
    engine: &SyncEngine,
    relay: &RelayClient,
    sessions: &Semaphore,
    jobs: Vec<ContentJob>,
) -> Vec<RowReport> {
    futures_util::stream::iter(jobs.into_iter().map(|job| async move {
        let outcome = upload_chunked(engine, relay, sessions, &job).await;
        RowReport::new(&job.row, outcome)
    }))
    .buffer_unordered(UPLOAD_CONCURRENCY)
    .collect()
    .await
}

/// Upload one file on the chunked path and settle its row.
async fn upload_chunked(
    engine: &SyncEngine,
    relay: &RelayClient,
    sessions: &Semaphore,
    job: &ContentJob,
) -> Result<RowOutcome, SyncError> {
    let row = &job.row;
    if !job.claimed {
        // Wait out a paused write budget before the claim, so the row reads as
        // queued meanwhile.
        relay.wait_open(&[Budget::Write]).await;
        // Re-read per row: the batch's folder snapshot may be stale.
        if !engine.may_sync(&row.sync_folder) {
            return Ok(RowOutcome::LEFT_QUEUED);
        }
    }
    // Take the session slot before the claim, so a waiting row reads as queued.
    let Ok(_session) = sessions.acquire().await else {
        return Ok(RowOutcome::LEFT_QUEUED);
    };
    // Compare-and-set to `uploading`; a lost race skips the row.
    if !job.claimed && !engine.db().mark_uploading(row.id).await? {
        return Ok(RowOutcome::LEFT_QUEUED);
    }
    let Some(root) = engine.root_of(&row.sync_folder) else {
        // No configured root: requeue rather than leave the row `uploading`.
        engine.db().reset_to_pending(row.id).await?;
        return Ok(RowOutcome::LEFT_QUEUED);
    };
    let abs = root.join(crate::sync::rel_to_native(&row.relative_path));

    let params = UploadParams {
        device_id: relay.device_id().to_owned(),
        folder_id: row.sync_folder.clone(),
        file_path: row.relative_path.clone(),
        old_path: row.old_path.clone(),
        event_type: row.event_type(),
        file_identity_id: row.file_identity_id.clone(),
        last_modified: crate::db::time::nanos_to_wire(row.last_modified),
        base_content_seq: row.remote_content_seq,
        replaces: batch::wire_replaces(row),
        parent_identity_id: row.parent.wire(),
        held_change_seq: row.remote_seq,
    };

    // Checked before the init, between blocks and before the finalize. It asks
    // `may_sync`, which also says no once the folder is removed.
    let halt = || !engine.may_sync(&row.sync_folder);
    let uploaded = match engine.folder_key(&row.sync_folder) {
        Ok(key) => upload::upload_file(relay, &abs, &params, key.as_ref(), Some(&halt)).await,
        Err(e) => Err(upload::read_failure(&abs, &std::io::Error::other(e))),
    };
    match uploaded {
        Ok(outcome) => settle::settle_upload(engine, row, outcome).await,
        Err(e) => settle::settle_upload_failure(engine, row, &e).await,
    }
}

/// Start a follow-up reconcile of the folder after a drain settled its rows,
/// without waiting for it. Errors are logged; the poll loop is the backstop.
fn spawn_follow_up_reconcile(engine: &SyncEngine, folder_id: String) {
    let engine = engine.clone();
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        if let Some(Err(e)) = engine.reconcile_folder(&folder_id).await {
            tracing::warn!(folder = %folder_id, error = %e, "follow-up reconcile failed");
        }
    });
}
