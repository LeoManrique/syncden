//! The reconcile scheduler: the relay poll loop and the reconciles each poll
//! answer earns. [`apply_poll_answer`] acts on one answer, and
//! [`debt::ReconcileDebt`] tracks which folders are still owed a pass.

mod debt;

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock;

use super::{BOOT_REGISTRATION_GRACE, BootRegistration};
use crate::config::folders::Folders;
use crate::relay::RelayClient;
use crate::sync::SyncEngine;
use debt::{FullPass, ReconcileDebt};

/// Run the reconciles one poll earned and bill each against the debt: every
/// live folder when `full` is set, otherwise the [`due_folders`]. Removed and
/// halted folders are skipped.
async fn reconcile_after_poll(
    engine: &SyncEngine,
    debt: &mut ReconcileDebt,
    full: Option<FullPass>,
    notified: &[String],
) {
    let folders = match full {
        Some(_) => engine.folder_ids(),
        None => due_folders(engine, debt, notified).await,
    };
    // One guard across all folders, so the gap between two passes never reads as idle.
    let _work = (!folders.is_empty()).then(|| engine.begin_work());
    for folder_id in folders {
        if engine.root_of(&folder_id).is_none() || engine.is_halted(&folder_id) {
            continue;
        }
        if full == Some(FullPass::SafetyNet) {
            // Debug per folder; the caller logs the sweep once at info.
            tracing::debug!(folder = %folder_id, "safety-net reconcile: re-planning this folder");
        }
        let outcome = run_reconcile(engine, &folder_id).await;
        debt.bill(&folder_id, outcome);
    }
}

/// The folders a non-full poll must reconcile: the notified ones, the owed ones
/// that have come due, the ones holding a due download retry, and the ones
/// whose uploads wait for their first reconcile, deduplicated. Folders waiting
/// for a first reconcile count only once the ignore patterns have loaded. The
/// poll tick is the download-retry timer.
async fn due_folders(
    engine: &SyncEngine,
    debt: &ReconcileDebt,
    notified: &[String],
) -> Vec<String> {
    let mut folders: Vec<String> = notified.to_vec();
    let add = |folder_id: String, folders: &mut Vec<String>| {
        if !folders.contains(&folder_id) {
            folders.push(folder_id);
        }
    };
    for folder_id in debt.take_due(tokio::time::Instant::now()) {
        add(folder_id, &mut folders);
    }
    if engine.settings().is_ready() {
        for folder_id in engine.folders_owed_a_first_reconcile() {
            if !debt.owes(&folder_id) {
                add(folder_id, &mut folders);
            }
        }
    }
    match engine.db().folders_with_due_download_retry().await {
        Ok(due) => {
            for folder_id in due {
                tracing::debug!(folder = %folder_id, "a download retry has come due; re-planning the folder");
                add(folder_id, &mut folders);
            }
        }
        Err(e) => {
            tracing::debug!(error = %e, "could not read the due download retries; the next poll re-reads");
        }
    }
    folders
}

/// Converge the ignore patterns the poll advertised: diff the `{scope: version}`
/// map against the local cache, pull any scope that moved, and re-tune the
/// affected folders. Runs on every poll, before any reconcile.
async fn converge_settings(
    engine: &SyncEngine,
    folders_handle: &Arc<RwLock<Folders>>,
    relay: &RelayClient,
    versions: &HashMap<String, i64>,
) {
    let changed = engine.settings().apply_versions(relay, versions).await;
    if !changed.is_empty() {
        crate::folder_ops::retune_after_settings_change(engine, folders_handle, &changed).await;
    }
}

/// The relay poll loop: every `poll_interval`, and on each reachability change,
/// poll `GET /api/v1/sync/tasks` and reconcile what the answer earned. The
/// first poll waits for the boot registration; while the network is down the
/// loop marks the relay offline and polls only once per
/// [`crate::netmon::VERIFY_WHILE_DOWN`]. A tick with no relay client is a no-op.
pub(super) fn spawn_poll_loop(
    engine: SyncEngine,
    folders_handle: Arc<RwLock<Folders>>,
    poll_interval: std::time::Duration,
    safety_net_interval: std::time::Duration,
    relay_state: Arc<crate::relay_state::RelayState>,
    mut reach_rx: tokio::sync::watch::Receiver<crate::netmon::Reachability>,
    boot_registration: BootRegistration,
) {
    use crate::netmon::Reachability;
    tokio::spawn(async move {
        // The interval is built after the wait, so its first tick polls at once.
        boot_registration.settled(BOOT_REGISTRATION_GRACE).await;
        let mut cursor = crate::poll_cursor::PollCursor::new();
        let mut tick = crate::timer::every(poll_interval);
        // Boot counts as an attempt, so the first verify poll while down is not immediate.
        let mut last_attempt = tokio::time::Instant::now();
        // A poll that succeeds while the probe says down keeps the loop polling.
        let mut last_poll_ok = false;
        let mut debt = ReconcileDebt::new(safety_net_interval);
        let mut prev_reach = *reach_rx.borrow_and_update();
        // If the monitor ever closes its channel, fall back to the timer alone.
        let mut reach_alive = true;
        loop {
            tokio::select! {
                _ = tick.tick() => {}
                changed = reach_rx.changed(), if reach_alive => {
                    if changed.is_err() {
                        reach_alive = false;
                        continue;
                    }
                }
            }
            let Some(relay) = engine.relay() else {
                continue;
            };
            let reach = *reach_rx.borrow_and_update();
            let came_back_up = prev_reach == Reachability::Down && reach == Reachability::Up;
            prev_reach = reach;
            if !crate::netmon::should_attempt(reach, last_attempt.elapsed(), last_poll_ok) {
                // No route: report the outage at once instead of waiting out a timeout.
                relay_state.mark_offline(
                    crate::relay_state::OfflineReason::Network,
                    crate::db::time::nanos_to_wire(crate::db::time::now_utc_nanos()),
                );
                continue;
            }
            if came_back_up {
                // The route just returned: drain queued uploads now.
                engine.wake();
            }
            last_attempt = tokio::time::Instant::now();
            match relay.poll_tasks(cursor.since()).await {
                Ok(resp) => {
                    last_poll_ok = true;
                    apply_poll_answer(
                        &engine,
                        &folders_handle,
                        &relay,
                        &relay_state,
                        &mut cursor,
                        &mut debt,
                        resp,
                    )
                    .await;
                }
                Err(e) => {
                    last_poll_ok = false;
                    debt.note_failure();
                    // A retryable failure reads as offline, a terminal one as an error.
                    match e.state_update() {
                        crate::relay_state::RelayStateUpdate::Offline(reason) => {
                            relay_state.mark_offline(
                                reason,
                                crate::db::time::nanos_to_wire(crate::db::time::now_utc_nanos()),
                            );
                        }
                        crate::relay_state::RelayStateUpdate::Error(info) => {
                            relay_state.mark_error(info);
                        }
                    }
                    tracing::debug!(error = %e, "poll /api/v1/sync/tasks failed; will retry next interval");
                }
            }
        }
    });
}

/// Act on one successful poll answer: the status surface, the cursor, the
/// settings versions, and the reconciles the answer earned.
async fn apply_poll_answer(
    engine: &SyncEngine,
    folders_handle: &Arc<RwLock<Folders>>,
    relay: &RelayClient,
    relay_state: &Arc<crate::relay_state::RelayState>,
    cursor: &mut crate::poll_cursor::PollCursor,
    debt: &mut ReconcileDebt,
    resp: crate::relay::wire::SyncNotificationsResponse,
) {
    relay_state.mark_connected(crate::db::time::nanos_to_wire(
        crate::db::time::now_utc_nanos(),
    ));
    relay_state.set_peer_count(resp.peer_count);
    if let Some(max_file_size) = resp.max_file_size {
        let limit = crate::relay_state::UploadLimit {
            max_file_size,
            upgrade_raises: resp.upgrade_raises_max_file_size,
        };
        learn_upload_limit(engine, relay_state, limit).await;
    }
    for n in &resp.notifications {
        tracing::debug!(
            id = n.id,
            folder = %n.folder_id,
            identity = %n.file_identity_id,
            created_at = %n.created_at,
            "poll notification"
        );
    }
    // Decided before the cursor moves; a reconnect and a reset share one full pass.
    let mut forced = debt.note_success();
    if resp.reset {
        tracing::warn!(
            stale_cursor = cursor.since(),
            resume_cursor = resp.next_since,
            "poll cursor reset by the relay: its notifications are past the retention window, reconciling every folder"
        );
        forced = true;
    }

    // The cursor always advances; a folder whose reconcile does not converge is owed by the debt.
    let to_reconcile = if resp.reset {
        cursor.reset(resp.next_since);
        Vec::new()
    } else {
        cursor.absorb(&resp.notifications, resp.next_since)
    };
    // A folder the relay emptied is reset before anything else is read against it.
    engine.check_generations(&resp.folder_generations).await;
    converge_settings(engine, folders_handle, relay, &resp.settings_versions).await;
    // All full-pass reasons share one pass, and a forced pass wins over the safety net.
    let full = if forced {
        Some(FullPass::Forced)
    } else if debt.safety_net_due(tokio::time::Instant::now()) {
        tracing::info!(
            folders = engine.folder_ids().len(),
            interval_secs = debt.safety_net_interval().as_secs(),
            "periodic safety-net reconcile: re-planning every folder"
        );
        Some(FullPass::SafetyNet)
    } else {
        None
    };
    if let Some(reason) = full {
        debt.note_full_pass(reason);
    }
    reconcile_after_poll(engine, debt, full, &to_reconcile).await;
}

/// Record the per-file limit a poll answer published. When it may admit more
/// than the previous limit, queue the parked files that fit now and wake the
/// upload worker.
async fn learn_upload_limit(
    engine: &SyncEngine,
    relay_state: &crate::relay_state::RelayState,
    limit: crate::relay_state::UploadLimit,
) {
    let before = relay_state.set_upload_limit(limit);
    if !limit.may_admit_more_than(before) {
        return;
    }
    match engine
        .db()
        .requeue_parked_that_fit(limit.max_file_size)
        .await
    {
        Ok(0) => {}
        Ok(requeued) => {
            tracing::info!(
                requeued,
                max_file_size = limit.max_file_size,
                "the relay's per-file limit admits parked files now; queued them"
            );
            engine.wake();
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not queue the parked files the new per-file limit admits");
        }
    }
}

/// The outcome of one scheduled reconcile, as [`ReconcileDebt`] reads it. The
/// error itself is logged where it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PassOutcome {
    /// Converged: every trigger for this folder is discharged.
    Clean,
    /// The folder is still behind.
    Behind(&'static str),
    /// Nothing ran (paused, no relay, not live, or coalesced into a pass
    /// already running): neither a discharge nor a debt.
    NotRun,
}

/// Run one reconcile pass for a folder, logging any error, and return its
/// outcome so the poll loop can owe the folder another pass.
pub(super) async fn run_reconcile(engine: &SyncEngine, folder_id: &str) -> PassOutcome {
    let Some(result) = engine.reconcile_folder(folder_id).await else {
        return PassOutcome::NotRun;
    };
    match result {
        Ok(crate::reconcile::Convergence::Converged) => PassOutcome::Clean,
        Ok(crate::reconcile::Convergence::GaveUp) => PassOutcome::Behind("work left unapplied"),
        // A halt stopped the convergence loop: a resume re-plans the folder,
        // and a removal has nothing left to plan.
        Ok(crate::reconcile::Convergence::Halted) => PassOutcome::NotRun,
        Err(e) => {
            tracing::warn!(folder = %folder_id, error = %e, "reconcile failed");
            PassOutcome::Behind("the reconcile failed")
        }
    }
}
