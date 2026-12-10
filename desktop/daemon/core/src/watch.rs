//! File watching: per-folder `notify` watchers, the mapping of raw OS events to
//! [`WatchEvent`], and the apply task that forwards them to the sync engine.
//!
//! Events are coalesced per `(folder, path)` within a settle window
//! ([`settle::SettleClass`]) and then applied one at a time, so a write burst
//! becomes one apply of the path's final state. Full scans run on triggers
//! (startup, reconnect, watcher overflow), and on a timer only for a folder
//! whose watcher could not be armed.

mod fault;
mod settle;
pub mod watcher;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Max times a Created/Modified event whose file was transiently unreadable is
/// re-queued before falling back to a folder rescan. With
/// [`hash_retry_backoff`] this spans about 17 s of retries.
const HASH_RETRY_MAX_ATTEMPTS: u32 = 12;

/// How long a settled event waits to be looked at again while one of the
/// engine's writes is still landing at its path.
const OWN_WRITE_RECHECK: Duration = Duration::from_millis(100);

/// Re-plan a folder whose reconcile left an entry alone while `key` was still
/// settling (see [`crate::sync::LocalPending`]). Spawned, so the apply loop
/// never waits on a relay round trip.
fn replan_deferred(engine: &SyncEngine, key: &PathKey) {
    let engine = engine.clone();
    let folder_id = key.0.clone();
    tracing::debug!(folder = %folder_id, path = %key.1, "watch: settled path had a deferred entry; re-planning the folder");
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        if let Some(Err(e)) = engine.reconcile_folder(&folder_id).await {
            tracing::debug!(folder = %folder_id, error = %e, "watch: re-plan after a deferred entry failed; the next trigger retries");
        }
    });
}

/// Backoff before re-attempting a transiently unreadable file's watcher event:
/// exponential from 100 ms, capped at 2 s.
fn hash_retry_backoff(attempt: u32) -> Duration {
    let ms = 100u64.saturating_mul(1u64 << attempt.min(5));
    Duration::from_millis(ms.min(2000))
}

/// The filesystem ID of a folder's root, when its filesystem keeps stable IDs.
fn root_file_id(root: &Path) -> Option<FileId> {
    Volume::of(root)?.file_id_at(root)
}

/// Whether the root a watch was armed on (`armed_on`) is still the node at the
/// root's path (`live`). Unknown on either side is not unchanged: without an
/// ID to compare, a nudge re-arms, since it may be a real swap.
fn root_is_unchanged(armed_on: Option<&FileId>, live: Option<&FileId>) -> bool {
    matches!((armed_on, live), (Some(armed_on), Some(live)) if live.names_same_node(armed_on))
}

/// Debounce before acting on a root-swap re-arm nudge from the parent sentinel,
/// so the burst of events one swap produces becomes one re-arm.
const REARM_DEBOUNCE: Duration = Duration::from_millis(400);

use notify::event::{CreateKind, ModifyKind};
use notify::{EventKind, RecommendedWatcher};

use syncden_ipc_contract::activity::FileEventType;
use syncden_ipc_contract::folders::{FolderWatchStatus, watch_status};

use crate::WatchMode;
use crate::config::folders::Folders;
use crate::db::tracked_files::{RescanUpsert, WatchedUpsert};
use crate::metrics::{
    ScanDeferReason, WatchApplyClass, WatchDropReason, WatchEventKind, WatchRescanReason,
};
use crate::scan::file_id::{FileId, Volume};
use crate::scan::{RootProblem, ScanReport};
use crate::sync::ignore_runtime::RetrackCause;
use crate::sync::{BusyProbe, DiskState, SyncEngine, WatchApply, WorkGuard, WorkInHand};
use crate::watch::settle::{PathKey, PendingEvent, Settle, SettleClass};

/// A watcher event. `rel` is forward-slashed under the watched folder root.
/// Every variant carries exactly one path: a rename is delivered as one
/// unpaired event per affected path (see [`WatchEvent::Renamed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    Created {
        folder_id: String,
        rel: String,
    },
    Modified {
        folder_id: String,
        rel: String,
    },
    Deleted {
        folder_id: String,
        rel: String,
    },
    /// One half of a rename, identified by disk existence of `rel` at apply
    /// time: present is the destination, gone is the source. No source path is
    /// carried, since not every backend can pair the two halves.
    Renamed {
        folder_id: String,
        rel: String,
    },
}

/// Typed errors at the watcher boundary. A per-folder build or arm failure is
/// logged and skipped.
#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    /// Constructing the `notify` watcher failed.
    #[error("build watcher: {0}")]
    Build(#[source] notify::Error),

    /// Arming the recursive watch on the folder root failed.
    #[error("watch folder: {0}")]
    Watch(#[source] notify::Error),

    /// Starting the thread that drains the watcher's events failed.
    #[error("start the watch drain: {0}")]
    Drain(#[source] std::io::Error),

    /// Test hook ([`fault`]): an `arm-fail-<folder_id>` marker in
    /// `SYNCDEN_E2E_WATCH_FAULT_DIR` forced this arm to fail.
    #[error("arm-fail marker present in SYNCDEN_E2E_WATCH_FAULT_DIR (e2e fault injection)")]
    E2eFault,
}

/// The raw-event class after mapping `EventKind`. Kinds that map to `None`
/// (metadata, access, other) are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RawKind {
    Created,
    Modified,
    Deleted,
    Renamed,
}

/// A watcher-driven rescan request: the folder to scan + reconcile and why,
/// counted as `syncden_watch_rescans_total{reason}` where the request is
/// consumed. The IPC layer's rescans (add, resume, `/sync`, an ignore edit)
/// call [`WatcherManager::spawn_prime`] directly and are not requests.
#[derive(Debug)]
pub(crate) struct RescanRequest {
    pub(crate) folder_id: String,
    pub(crate) reason: WatchRescanReason,
    /// The request is work in hand from its send until the prime it asks
    /// for has taken its own guard.
    pub(crate) work: WorkGuard,
}

/// The sending half of the rescan channel. Every request takes a work guard
/// as it is sent ([`crate::sync::WorkInHand`]), so the sync activity reads
/// busy until the consumer's prime takes over.
#[derive(Clone, Debug)]
pub(crate) struct RescanSender {
    tx: tokio::sync::mpsc::UnboundedSender<RescanRequest>,
    work: Arc<WorkInHand>,
}

impl RescanSender {
    pub(crate) fn new(
        tx: tokio::sync::mpsc::UnboundedSender<RescanRequest>,
        work: Arc<WorkInHand>,
    ) -> Self {
        Self { tx, work }
    }

    /// A sender whose requests go nowhere, for the muted-watcher test hook.
    fn discarding() -> Self {
        Self::new(discarding_sender(), Arc::new(WorkInHand::default()))
    }

    /// Ask for a rescan of `folder_id`. With the consumer gone (the daemon
    /// stopping) the request and its guard are dropped.
    pub(crate) fn send(&self, folder_id: String, reason: WatchRescanReason) {
        let _ = self.tx.send(RescanRequest {
            folder_id,
            reason,
            work: self.work.begin(),
        });
    }
}

/// Queue `ev` in `settle` under the class its path earns now.
///
/// Last-writer-wins per path: the newest event replaces an earlier pending one
/// and pushes the settle out. The echo of one of the engine's own writes is
/// queued too, but not published as a local change still settling.
async fn queue_event(engine: &SyncEngine, settle: &mut Settle, ev: WatchEvent) {
    let key = event_path_key(&ev);
    let vanished = is_disappearance(engine, &ev);
    let echo = is_own_echo(engine, &key);
    if echo {
        engine.counters().watch().inc_own_echo();
    }
    let now = tokio::time::Instant::now();
    let class = classify_settle(engine, settle, &key, now, vanished, echo).await;
    let due = if echo {
        settle.queue_unpublished(key.clone(), ev, class, now)
    } else {
        settle.queue(key.clone(), ev, class, now)
    };
    tracing::trace!(folder = %key.0, path = %key.1, ?class, echo, wait_ms = due.duration_since(now).as_millis(), "watch: queued event");
}

/// Paths of a folder a walk read while one of the engine's writes was in
/// flight there, or whose reading the ledger had moved past, and did not
/// write ([`SyncEngine::recheck`]): the apply task queues each as an event.
#[derive(Debug)]
pub(crate) struct Recheck {
    pub(crate) folder_id: String,
    pub(crate) paths: Vec<String>,
}

/// The `kind` label an accepted event counts under.
fn metric_kind(ev: &WatchEvent) -> WatchEventKind {
    match ev {
        WatchEvent::Created { .. } => WatchEventKind::Created,
        WatchEvent::Modified { .. } => WatchEventKind::Modified,
        WatchEvent::Deleted { .. } => WatchEventKind::Deleted,
        WatchEvent::Renamed { .. } => WatchEventKind::Renamed,
    }
}

/// The `class` label a settled event's apply counts under.
fn apply_class(class: SettleClass) -> WatchApplyClass {
    match class {
        SettleClass::Cold => WatchApplyClass::Cold,
        SettleClass::NewPath => WatchApplyClass::NewPath,
        SettleClass::Hot(_) => WatchApplyClass::Hot,
        SettleClass::Disappearance => WatchApplyClass::Disappearance,
    }
}

/// Build the watcher machinery (the channels and the apply, overflow, re-arm
/// and root-problem tasks) and return the [`WatcherManager`] that owns it. No
/// folder is armed here; see [`arm_and_scan_folders`].
///
/// Dropping the last manager reference stops delivery. `fault_dir` is the test
/// hook directory ([`fault`]). Must be called inside the runtime.
pub fn start_watchers(
    engine: &SyncEngine,
    fault_dir: Option<PathBuf>,
    mode: WatchMode,
) -> Arc<WatcherManager> {
    // The per-folder drains forward events here; one consumer applies them.
    let (event_tx, event_rx) = tokio::sync::mpsc::unbounded_channel::<WatchEvent>();
    // Overflow signals (need_rescan, watcher error): scan and reconcile the folder.
    let (overflow_raw_tx, mut overflow_rx) =
        tokio::sync::mpsc::unbounded_channel::<RescanRequest>();
    let overflow_tx = RescanSender::new(overflow_raw_tx, Arc::clone(engine.work_in_hand()));
    // Re-arm nudges: a root swap or a degraded folder's retry rebuilds the
    // folder's recursive watch and rescans it.
    let (rearm_tx, rearm_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    // Rechecks: paths a walk left to the engine's writes, judged by the apply
    // task like any event once those writes are done.
    let (recheck_tx, recheck_rx) = tokio::sync::mpsc::unbounded_channel::<Recheck>();

    // The apply task falls back to a rescan once its retries are exhausted.
    spawn_apply_task(engine.clone(), event_rx, recheck_rx, overflow_tx.clone());
    engine.set_recheck_sink(recheck_tx);

    // The engine's own rescan requests ([`SyncEngine::request_rescan`]).
    engine.set_rescan_sink(overflow_tx.clone());

    // Test hook: inert unless `SYNCDEN_E2E_WATCH_FAULT_DIR` is set.
    let faults: Option<Arc<Path>> = fault_dir.map(Arc::from);
    if let Some(dir) = &faults {
        tracing::warn!(dir = %dir.display(), "SYNCDEN_E2E_WATCH_FAULT_DIR is set: watcher fault injection is ACTIVE (test-only)");
        fault::spawn_request_poller(dir.clone(), overflow_tx.clone());
    }

    let manager = Arc::new(WatcherManager::new(
        event_tx,
        overflow_tx,
        rearm_tx,
        engine.bus().cloned(),
        engine.gates().clone(),
        faults,
        mode,
    ));

    // The overflow task: a folder that may have dropped events gets a prime.
    {
        let engine = engine.clone();
        let manager = manager.clone();
        tokio::spawn(async move {
            // Each request's guard is let go of once its prime holds one.
            while let Some(RescanRequest {
                folder_id,
                reason,
                work: _work,
            }) = overflow_rx.recv().await
            {
                engine.counters().watch().inc_rescan(reason);
                manager.spawn_prime(&engine, &folder_id);
            }
        });
    }

    // The re-arm task: see [`spawn_rearm_task`].
    spawn_rearm_task(engine.clone(), manager.clone(), rearm_rx);

    // The root-problem task: an unhealthy root holds its folder in the `error`
    // state. See [`WatcherManager::mark_root_unhealthy`].
    let (root_problem_tx, root_problem_rx) =
        tokio::sync::mpsc::unbounded_channel::<(String, RootProblem)>();
    engine.set_root_problem_sink(root_problem_tx);
    spawn_root_problem_task(engine.clone(), manager.clone(), root_problem_rx);

    manager
}

/// The boot's per-folder pass: arm each configured folder's watcher, then walk
/// it, so no change falls between the walk and the event stream. A held folder
/// (counted in [`ScanReport::held`]) is not walked. A paused folder, or one whose
/// arm a concurrent change superseded, is skipped. Returns the walk totals.
pub async fn arm_and_scan_folders(
    manager: &WatcherManager,
    engine: &SyncEngine,
    folders: &Folders,
) -> ScanReport {
    let mut report = ScanReport::default();
    for (folder_id, entry) in folders.sync_folders() {
        report.folders += 1;
        let root = PathBuf::from(&entry.path);
        let armed = manager.add_folder(engine, folder_id, root.clone()).await;
        match armed {
            Some(status) if status.status == watch_status::ERROR => {
                report.held += 1;
                continue;
            }
            Some(_) => {}
            None => continue,
        }
        heal_ignored_rows(engine, folder_id).await;
        // The folder is armed, so an overflow or a degraded folder's first
        // tick can already pull and apply a peer's change beside this walk.
        let busy = BusyProbe::of(Arc::clone(engine.own_writes()), folder_id);
        match crate::scan::scan_folder(
            engine.db(),
            folder_id,
            &root,
            &engine.effective_ignorer(folder_id),
            &busy,
        )
        .await
        {
            Ok(mut scan) => {
                report.add_folder(&scan);
                engine.counters().note_walk(scan.hashed, scan.reused);
                // A change made while the daemon was stopped was seen by no
                // watcher: the walk is what records it in the Activity feed.
                engine.emit_scan_file_events(folder_id, std::mem::take(&mut scan.changed));
                // A root that went away during the walk holds the folder here.
                if !settle_deletion_diff(engine, folder_id, scan.held, scan.spared, scan.busy) {
                    continue;
                }
                engine.note_folder_walked(folder_id).await;
                recheck_deferred(engine, folder_id, busy.deferred());
            }
            Err(e) => {
                tracing::warn!(folder = %folder_id, path = %entry.path, error = %e, "boot walk failed; continuing");
                report.errors += 1;
                // A folder awaiting its first reconcile needs a whole walk.
                if engine.awaits_first_reconcile(folder_id) {
                    manager.spawn_prime(engine, folder_id);
                }
            }
        }
        // Wake the upload worker for the rows this folder's walk just queued.
        engine.wake();
    }
    report
}

/// Bring a folder's ignored rows in line with its patterns before its boot
/// walk, both ways: untrack every tracked row the patterns match, and track
/// again every `ignored` row no pattern matches. An untrack reaches neither the
/// relay nor the other devices.
async fn heal_ignored_rows(engine: &SyncEngine, folder_id: &str) {
    let Some(_claim) = engine.claim_work(folder_id) else {
        return;
    };
    let untracked = engine.cleanup_ignored(folder_id).await;
    if untracked > 0 {
        tracing::info!(folder = %folder_id, untracked, "boot: untracked rows the folder's ignore patterns match");
    }
    engine
        .retrack_unignored(folder_id, None, RetrackCause::Boot)
        .await;
}

/// Settle a walk's deletion diff ([`crate::scan::DeletionDiff`]): count what it
/// deferred and, when its post-walk root check failed, hold the folder in the
/// `error` state. Returns `false` when the root went away during the walk
/// (nothing was tombstoned) and the caller must stop work on the folder.
fn settle_deletion_diff(
    engine: &SyncEngine,
    folder_id: &str,
    held: Option<RootProblem>,
    spared: u64,
    busy: u64,
) -> bool {
    if spared > 0 {
        engine
            .counters()
            .inc_deletions_deferred(ScanDeferReason::UnreadablePath);
    }
    if busy > 0 {
        engine
            .counters()
            .inc_deletions_deferred(ScanDeferReason::EngineWrite);
    }
    let Some(problem) = held else {
        return true;
    };
    engine
        .counters()
        .inc_deletions_deferred(ScanDeferReason::RootUnhealthy);
    engine.report_root_problem(folder_id, problem);
    false
}

/// Spawn the apply task: coalesce events per (folder, path) within their settle
/// window, then apply them one at a time, so two events for one path never race
/// the content-based rename recovery. Arrivals and apply outcomes are counted
/// in `engine.counters().watch()`; a halted folder's discard is not. The task
/// exits when every watcher is dropped.
fn spawn_apply_task(
    engine: SyncEngine,
    mut event_rx: tokio::sync::mpsc::UnboundedReceiver<WatchEvent>,
    mut recheck_rx: tokio::sync::mpsc::UnboundedReceiver<Recheck>,
    overflow_retry_tx: RescanSender,
) {
    // The paths waiting here are published to the engine so the reconcile
    // leaves them alone until their apply has landed (see `LocalPending`).
    let local_pending = engine.local_pending().clone();
    tokio::spawn(async move {
        let mut settle = Settle::new(local_pending);
        loop {
            let next_due = settle.next_due();
            let timer = async {
                match next_due {
                    Some(d) => tokio::time::sleep_until(d).await,
                    // Nothing pending: park until the next event arrives.
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                maybe = event_rx.recv() => {
                    let Some(ev) = maybe else { break }; // all watchers dropped
                    engine.counters().watch().inc_event(metric_kind(&ev));
                    queue_event(&engine, &mut settle, ev).await;
                }
                Some(Recheck { folder_id, paths }) = recheck_rx.recv() => {
                    // A path-only event, resolved by what the path holds at its settle.
                    for rel in paths {
                        engine.counters().watch().inc_recheck();
                        queue_event(&engine, &mut settle, WatchEvent::Renamed { folder_id: folder_id.clone(), rel }).await;
                    }
                }
                () = timer => {
                    // Apply every now-due event serially, in key order.
                    let fire = tokio::time::Instant::now();
                    for (key, p) in settle.take_due(fire) {
                        // One of the engine's own writes is still landing here:
                        // judge the event once the ledger records that write.
                        if engine.own_writes().in_flight(&key.0, &key.1) {
                            settle.requeue(key, PendingEvent { due: fire + OWN_WRITE_RECHECK, ..p });
                            continue;
                        }
                        let PendingEvent { ev, first_seen, class, attempts, .. } = p;
                        let counters = engine.counters().watch();
                        // Trust the disk, not the coalesced kind
                        // ([`coerce_to_disk_state`]).
                        let Some(ev) = coerce_to_disk_state(&engine, ev) else {
                            tracing::trace!(folder = %key.0, path = %key.1, "watch: dropped stale delete (path present at settle)");
                            counters.inc_dropped(WatchDropReason::StaleDelete);
                            if settle.finish(&key) {
                                replan_deferred(&engine, &key);
                            }
                            continue;
                        };
                        let upsert = matches!(ev, WatchEvent::Created { .. } | WatchEvent::Modified { .. });
                        tracing::trace!(folder = %key.0, path = %key.1, kind = ?metric_kind(&ev), ?class, "watch: applying coalesced event");
                        let outcome = apply_settled(&engine, ev).await;
                        // Each apply outcome counts as an apply or a drop.
                        match &outcome {
                            Some(WatchApply::Ignored) => counters.inc_dropped(WatchDropReason::Ignored),
                            Some(_) => counters.inc_apply(apply_class(class)),
                            None => {}
                        }
                        match outcome {
                            // Only a ledger change heats the path.
                            Some(WatchApply::Changed) => {
                                settle.note_applied(key.clone(), class, tokio::time::Instant::now());
                                // A write through one name of a hard-linked file
                                // changed its other names, which no event reports.
                                if upsert {
                                    for rel in engine.other_names_of(&key.0, &key.1).await {
                                        queue_event(&engine, &mut settle, WatchEvent::Modified { folder_id: key.0.clone(), rel }).await;
                                    }
                                }
                            }
                            // Unchanged, ignored, or discarded (root gone or folder halted).
                            Some(WatchApply::Unchanged | WatchApply::Ignored) | None => {}
                            // Transiently unreadable: re-queue with backoff, then
                            // fall back to a folder rescan.
                            Some(WatchApply::Retry(retry_ev)) => {
                                let next = attempts + 1;
                                if next >= HASH_RETRY_MAX_ATTEMPTS {
                                    tracing::warn!(folder = %key.0, path = %key.1, attempts = next, "watch: file still unreadable after retries; triggering folder rescan");
                                    overflow_retry_tx.send(key.0.clone(), WatchRescanReason::Unreadable);
                                } else {
                                    let due = tokio::time::Instant::now() + hash_retry_backoff(attempts);
                                    settle.requeue(key.clone(), PendingEvent { ev: retry_ev, due, first_seen, class, attempts: next });
                                }
                            }
                        }
                        // Re-plan the folder if a reconcile deferred this path.
                        if settle.finish(&key) {
                            replan_deferred(&engine, &key);
                        }
                    }
                }
            }
        }
    });
}

/// The runtime set of per-folder watchers, shared with the IPC layer so
/// add, remove, pause and resume change the live set. It owns the watch-status
/// state machine and is the only publisher of `folder:watch-status-changed`,
/// sent on transitions only. Its state lock is never held across an `.await`,
/// and watchers are built and stopped outside it.
pub struct WatcherManager {
    event_tx: tokio::sync::mpsc::UnboundedSender<WatchEvent>,
    overflow_tx: RescanSender,
    /// Sender the parent sentinels and degraded scans push folder IDs to when a
    /// re-arm is needed; drained by the debounced re-arm task.
    rearm_tx: tokio::sync::mpsc::UnboundedSender<String>,
    /// The live event bus the FSM publishes on; `None` when no bus is wired
    /// (tests), which keeps the transition bookkeeping but pushes nothing.
    bus: Option<Arc<crate::events::EventBus>>,
    /// Test hook: the `SYNCDEN_E2E_WATCH_FAULT_DIR` directory, read at every
    /// arm attempt; `None` unless set. See [`fault`].
    faults: Option<Arc<Path>>,
    /// What a folder becomes when its watch cannot arm: a periodic scan
    /// ([`WatchMode::Live`]) or nothing ([`WatchMode::OnDemand`]); or whether
    /// a watch is tried at all ([`WatchMode::Off`]).
    mode: WatchMode,
    state: Mutex<ManagerState>,
}

/// The mutable manager state behind the lock.
#[derive(Default)]
struct ManagerState {
    /// `folder_id` -> live watch handle (healthy watcher, or degraded scan task).
    watches: HashMap<String, FolderWatch>,
    /// `folder_id` -> root, retained so a paused folder re-arms on resume.
    roots: HashMap<String, PathBuf>,
    /// The engine's per-folder halt state and reconcile gates. The `paused`
    /// status reads the pause halt only: a folder being removed never reports it.
    gates: Arc<crate::sync::FolderGates>,
    /// `folder_id` -> monotonic arm generation, bumped by every watch-intent
    /// change. An `arm()` installs its watcher only if the generation it started
    /// under still matches, so a racing remove, pause or newer arm wins.
    generations: HashMap<String, u64>,
    /// `folder_id` -> the folder's prime (scan and reconcile) task, see
    /// [`WatcherManager::spawn_prime`]. Held so a remove aborts it and a request
    /// while one runs is coalesced into one follow-up pass.
    primes: HashMap<String, Prime>,
    /// `folder_id` -> the watch status last published for it, so only
    /// transitions are pushed. Cleared on remove.
    published: HashMap<String, WatchStatus>,
}

/// One folder's prime task plus the coalescing flag shared with it. A rescan
/// requested while the task runs sets `rerun`, which the task checks under the
/// same lock when a pass ends.
struct Prime {
    task: tokio::task::JoinHandle<()>,
    ctl: Arc<Mutex<PrimeCtl>>,
}

#[derive(Default)]
struct PrimeCtl {
    rerun: bool,
    finished: bool,
}

impl Prime {
    fn ctl(&self) -> std::sync::MutexGuard<'_, PrimeCtl> {
        self.ctl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl ManagerState {
    /// Bump and return a folder's arm generation, under the state lock.
    fn bump_generation(&mut self, folder_id: &str) -> u64 {
        let g = self.generations.entry(folder_id.to_owned()).or_insert(0);
        *g += 1;
        *g
    }

    /// The observable watch status of one folder: `paused` wins, else the
    /// installed watch's status, else a plain `error` (nothing armed).
    fn status_of(&self, folder_id: &str) -> WatchStatus {
        if self.gates.is_paused(folder_id) {
            return WatchStatus::plain(watch_status::PAUSED);
        }
        self.watches
            .get(folder_id)
            .map_or(WatchStatus::plain(watch_status::ERROR), FolderWatch::status)
    }

    /// Record a folder's current status as published and return it when it
    /// differs from the last published one. `None` for an unchanged status or
    /// a folder the manager does not know.
    fn take_transition(&mut self, folder_id: &str) -> Option<WatchStatus> {
        if !self.roots.contains_key(folder_id) {
            return None;
        }
        let now = self.status_of(folder_id);
        match self.published.insert(folder_id.to_owned(), now) {
            Some(before) if before == now => None,
            _ => Some(now),
        }
    }
}

/// One folder's live watch: a healthy `notify` watcher, a degraded
/// periodic-scan task, nothing, or the hold on an unhealthy root.
enum FolderWatch {
    /// A recursive watch on the root (`main`) plus a non-recursive sentinel on
    /// the root's parent that detects the root being replaced. `sentinel` is
    /// `None` when the root has no parent or the sentinel could not be armed.
    /// `root_id` is the root's filesystem ID read before the watch armed (`None`
    /// on a filesystem without stable IDs).
    Active {
        main: Arc<RecommendedWatcher>,
        sentinel: Option<RecommendedWatcher>,
        root_id: Option<FileId>,
    },
    Degraded(tokio::task::JoinHandle<()>),
    /// The watch could not arm under [`WatchMode::OnDemand`]. The folder is
    /// walked when the host asks ([`WatcherManager::spawn_prime`]), and the
    /// next arm tries the watch again.
    Unarmed,
    /// No watch was tried, because the host turned watching off
    /// ([`WatchMode::Off`]). The folder is walked when the host asks.
    Unwatched,
    /// The root is missing, not a directory, unreadable or empty with files
    /// tracked ([`crate::scan::root_health`]): nothing watches, scans or pulls.
    /// `probe` re-checks the root every [`ROOT_PROBE_INTERVAL`] and nudges a
    /// re-arm once it is healthy again.
    RootUnhealthy {
        problem: RootProblem,
        probe: tokio::task::JoinHandle<()>,
    },
}

impl FolderWatch {
    /// Stop this watch: `Active` watchers are dropped; a `Degraded` scan or a
    /// `RootUnhealthy` probe task is aborted.
    fn stop(self) {
        match self {
            FolderWatch::Active { main, sentinel, .. } => {
                drop(main);
                drop(sentinel);
            }
            FolderWatch::Degraded(handle) | FolderWatch::RootUnhealthy { probe: handle, .. } => {
                handle.abort();
            }
            FolderWatch::Unarmed | FolderWatch::Unwatched => {}
        }
    }

    /// The observable status of this handle.
    fn status(&self) -> WatchStatus {
        match self {
            FolderWatch::Active { .. } => WatchStatus::plain(watch_status::WATCHING),
            FolderWatch::Degraded(_) => WatchStatus::plain(watch_status::DEGRADED),
            FolderWatch::Unarmed => WatchStatus::plain(watch_status::UNARMED),
            FolderWatch::Unwatched => WatchStatus::plain(watch_status::ON_DEMAND),
            FolderWatch::RootUnhealthy { problem, .. } => WatchStatus {
                status: watch_status::ERROR,
                reason: Some(problem.reason()),
            },
        }
    }
}

/// A folder's observable watch status: the contract literal plus, for
/// `error`, the reason (one of the contract's `error_reason` literals).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchStatus {
    pub status: &'static str,
    pub reason: Option<&'static str>,
}

impl WatchStatus {
    const fn plain(status: &'static str) -> Self {
        Self {
            status,
            reason: None,
        }
    }

    /// The wire shape for one folder.
    #[must_use]
    pub fn into_contract(self, folder_id: String) -> FolderWatchStatus {
        FolderWatchStatus {
            folder_id,
            status: self.status.to_owned(),
            reason: self.reason.map(str::to_owned),
        }
    }
}

impl WatcherManager {
    /// Construct an empty manager owning the channel senders.
    fn new(
        event_tx: tokio::sync::mpsc::UnboundedSender<WatchEvent>,
        overflow_tx: RescanSender,
        rearm_tx: tokio::sync::mpsc::UnboundedSender<String>,
        bus: Option<Arc<crate::events::EventBus>>,
        gates: Arc<crate::sync::FolderGates>,
        faults: Option<Arc<Path>>,
        mode: WatchMode,
    ) -> Self {
        Self {
            event_tx,
            overflow_tx,
            rearm_tx,
            bus,
            faults,
            mode,
            state: Mutex::new(ManagerState {
                gates,
                ..ManagerState::default()
            }),
        }
    }

    /// Lock the state, recovering a poisoned guard (no panic).
    fn state(&self) -> std::sync::MutexGuard<'_, ManagerState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Push `folder:watch-status-changed` for a folder whose status moved
    /// since the last push (see [`ManagerState::take_transition`]); silent
    /// otherwise.
    fn publish_transition(&self, folder_id: &str) {
        let moved = self.state().take_transition(folder_id);
        if let Some(status) = moved {
            tracing::info!(folder = %folder_id, status = status.status, reason = status.reason.unwrap_or(""), "watch status changed");
            if let Some(bus) = &self.bus {
                bus.publish(
                    syncden_ipc_contract::events::EventKind::FolderWatchStatusChanged,
                    status.into_contract(folder_id.to_owned()),
                );
            }
        }
    }

    /// Whether `folder_id` is held for an unhealthy root right now.
    fn is_held(&self, folder_id: &str) -> bool {
        matches!(
            self.state().watches.get(folder_id),
            Some(FolderWatch::RootUnhealthy { .. })
        )
    }

    /// Hold a folder whose root a scan or a pull found unhealthy: replace its
    /// watch with the [`FolderWatch::RootUnhealthy`] probe and push the
    /// `error` transition. A no-op for an unknown or halted folder, and for a
    /// folder already held for the same reason.
    fn mark_root_unhealthy(&self, engine: &SyncEngine, folder_id: &str, problem: RootProblem) {
        let old = {
            let mut st = self.state();
            let Some(root) = st.roots.get(folder_id).cloned() else {
                return;
            };
            if st.gates.is_halted(folder_id) {
                return;
            }
            if let Some(FolderWatch::RootUnhealthy { problem: held, .. }) =
                st.watches.get(folder_id)
                && *held == problem
            {
                return;
            }
            st.bump_generation(folder_id);
            let probe = spawn_root_probe(
                engine.clone(),
                folder_id.to_owned(),
                root,
                self.rearm_tx.clone(),
            );
            st.watches.insert(
                folder_id.to_owned(),
                FolderWatch::RootUnhealthy { problem, probe },
            )
        };
        if let Some(w) = old {
            w.stop();
        }
        self.publish_transition(folder_id);
    }

    /// Add (or replace) a folder: store its root and arm it unless it is paused.
    ///
    /// Returns the status the arm installed, or `None` when nothing was armed
    /// (the folder is paused, or a concurrent change superseded the build).
    pub async fn add_folder(
        &self,
        engine: &SyncEngine,
        folder_id: &str,
        root: PathBuf,
    ) -> Option<WatchStatus> {
        {
            let mut st = self.state();
            st.roots.insert(folder_id.to_owned(), root.clone());
            if st.gates.is_paused(folder_id) {
                return None; // paused: keep the root but do not arm
            }
        }
        self.arm(engine, folder_id, root).await
    }

    /// Remove a folder from the watcher: stop its watch, drop its root and abort
    /// its prime. Any in-flight `arm()` for the folder discards its build. The
    /// folder's halt is left to the caller.
    pub fn remove_folder(&self, folder_id: &str) {
        let (watch, prime) = {
            let mut st = self.state();
            st.bump_generation(folder_id);
            st.roots.remove(folder_id);
            // No status push for a removed folder.
            st.published.remove(folder_id);
            (st.watches.remove(folder_id), st.primes.remove(folder_id))
        };
        if let Some(w) = watch {
            w.stop();
        }
        if let Some(p) = prime {
            p.task.abort();
        }
    }

    /// Prime a folder in the background: scan local files and reconcile (pull
    /// the manifest, download what is missing). One prime per folder runs at a
    /// time; a request while one runs schedules one follow-up pass. A folder the
    /// manager no longer knows gets no prime.
    pub fn spawn_prime(&self, engine: &SyncEngine, folder_id: &str) {
        let mut st = self.state();
        if !st.roots.contains_key(folder_id) {
            return;
        }
        if let Some(prime) = st.primes.get(folder_id) {
            let mut ctl = prime.ctl();
            if !ctl.finished && !prime.task.is_finished() {
                ctl.rerun = true;
                return;
            }
        }
        let ctl = Arc::new(Mutex::new(PrimeCtl::default()));
        // Work in hand from the request on, so the folder reads busy at once.
        let work = engine.begin_work();
        let task = tokio::spawn({
            let engine = engine.clone();
            let id = folder_id.to_owned();
            let ctl = ctl.clone();
            async move {
                let _work = work;
                loop {
                    handle_overflow(&engine, &id).await;
                    let mut c = ctl
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if c.rerun {
                        c.rerun = false;
                    } else {
                        c.finished = true;
                        break;
                    }
                }
            }
        });
        st.primes.insert(folder_id.to_owned(), Prime { task, ctl });
    }

    /// Pause a folder: stop its watcher but keep its root, mark it paused, and
    /// push the `paused` transition. Returns `false`, marking nothing, for a
    /// folder the manager does not know.
    pub fn pause_folder(&self, folder_id: &str) -> bool {
        // A running prime's current pass is left to finish.
        let watch = {
            let mut st = self.state();
            if !st.roots.contains_key(folder_id) {
                return false;
            }
            st.bump_generation(folder_id);
            st.gates.set_paused(folder_id, true);
            st.watches.remove(folder_id)
        };
        if let Some(w) = watch {
            w.stop();
        }
        self.publish_transition(folder_id);
        true
    }

    /// Resume a paused folder: clear the flag and re-arm from the stored root.
    /// Returns `false` when no root is known.
    pub async fn resume_folder(&self, engine: &SyncEngine, folder_id: &str) -> bool {
        let root = {
            let st = self.state();
            st.gates.set_paused(folder_id, false);
            st.roots.get(folder_id).cloned()
        };
        let Some(root) = root else {
            return false;
        };
        self.arm(engine, folder_id, root).await;
        true
    }

    /// Arm one folder (healthy watcher, or what the [`WatchMode`] gives a folder
    /// without one), replacing any existing watch.
    ///
    /// The watcher is built outside the lock and installed only if the folder's
    /// arm generation is unchanged and the folder is still present and unhalted;
    /// otherwise it is stopped and discarded. Returns the installed status, or
    /// `None` when the folder was halted or the build was superseded.
    async fn arm(
        &self,
        engine: &SyncEngine,
        folder_id: &str,
        root: PathBuf,
    ) -> Option<WatchStatus> {
        let generation = {
            let mut st = self.state();
            st.bump_generation(folder_id)
        };
        let armed = self.build_watch(engine, folder_id, &root).await?;
        let status = armed.status();
        let outcome = {
            let mut st = self.state();
            let current = st.generations.get(folder_id).copied() == Some(generation);
            let eligible =
                current && st.roots.contains_key(folder_id) && !st.gates.is_halted(folder_id);
            if eligible {
                Ok(st.watches.insert(folder_id.to_owned(), armed))
            } else {
                Err(armed)
            }
        };
        match outcome {
            Ok(old) => {
                if let Some(w) = old {
                    w.stop();
                }
                // Push the status the install produced, if it changed.
                self.publish_transition(folder_id);
                Some(status)
            }
            Err(discarded) => {
                tracing::debug!(folder = %folder_id, "arm superseded during build (folder removed/paused/re-armed); discarding stale watcher");
                discarded.stop();
                None
            }
        }
    }

    /// Build (but do not install) a folder's watch: the root health check first
    /// (an unhealthy root is held behind a probe), then the recursive watch and
    /// the parent sentinel. `None` when the folder was halted before the check.
    /// A watch that cannot arm falls back to [`Self::watch_without_events`]; a
    /// sentinel failure is not fatal.
    async fn build_watch(
        &self,
        engine: &SyncEngine,
        folder_id: &str,
        root: &Path,
    ) -> Option<FolderWatch> {
        // The health check may create the folder marker, so it takes the work
        // claim; the claim covers only the check.
        let health = {
            let Some(_claim) = engine.claim_work(folder_id) else {
                tracing::debug!(folder = %folder_id, "arm: folder halted; not building a watcher");
                return None;
            };
            crate::scan::root_health(engine.db(), folder_id, root).await
        };
        if let Err(problem) = health {
            tracing::error!(folder = %folder_id, path = %root.display(), reason = %problem, "folder root unhealthy; holding the folder until it is back");
            return Some(FolderWatch::RootUnhealthy {
                problem,
                probe: spawn_root_probe(
                    engine.clone(),
                    folder_id.to_owned(),
                    root.to_path_buf(),
                    self.rearm_tx.clone(),
                ),
            });
        }
        if self.mode == WatchMode::Off {
            tracing::info!(folder = %folder_id, path = %root.display(), "folder syncs when the host asks; no watcher by the host's choice");
            return Some(FolderWatch::Unwatched);
        }
        // Read before the watch arms: a root replaced in between then differs
        // from this ID, and its nudge re-arms onto the new one.
        let root_id = root_file_id(root);
        match start_folder_watch_with_retry(
            folder_id,
            root,
            &self.event_tx,
            &self.overflow_tx,
            self.faults.as_deref(),
        )
        .await
        {
            Ok(main) => {
                let sentinel = match watcher::spawn_parent_sentinel(
                    folder_id.to_owned(),
                    root.to_path_buf(),
                    self.rearm_tx.clone(),
                ) {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!(folder = %folder_id, error = %e, "parent sentinel watch unavailable; root-swap auto-recovery disabled for this folder");
                        None
                    }
                };
                tracing::info!(folder = %folder_id, path = %root.display(), sentinel = sentinel.is_some(), "watching folder");
                Some(FolderWatch::Active {
                    main,
                    sentinel,
                    root_id,
                })
            }
            Err(e) => Some(self.watch_without_events(engine, folder_id, root, &e)),
        }
    }

    /// What a folder gets when its watch could not arm: the degraded periodic
    /// scan under [`WatchMode::Live`] (which keeps retrying the arm), nothing
    /// under an on-demand host.
    fn watch_without_events(
        &self,
        engine: &SyncEngine,
        folder_id: &str,
        root: &Path,
        error: &WatchError,
    ) -> FolderWatch {
        match self.mode {
            WatchMode::Live => {
                tracing::error!(folder = %folder_id, path = %root.display(), error = %error, "folder watcher unavailable after retries; entering degraded periodic-scan mode");
                FolderWatch::Degraded(spawn_degraded_scan(
                    engine.clone(),
                    folder_id.to_owned(),
                    self.rearm_tx.clone(),
                ))
            }
            // `Off` never tries a watch, so it does not reach here.
            WatchMode::OnDemand | WatchMode::Off => {
                tracing::warn!(folder = %folder_id, path = %root.display(), error = %error, "folder watcher unavailable after retries; the folder syncs when the host asks");
                FolderWatch::Unarmed
            }
        }
    }

    /// Re-arm a folder whose root was replaced, which is retrying from degraded
    /// mode, or whose held root is back, then prime it. A no-op for a removed or
    /// halted folder, and for a watched folder whose root is still the node the
    /// watch was armed on.
    async fn try_rearm(&self, engine: &SyncEngine, folder_id: &str) {
        let (root, armed_on) = {
            let st = self.state();
            if st.gates.is_halted(folder_id) {
                return;
            }
            let Some(root) = st.roots.get(folder_id).cloned() else {
                return;
            };
            let armed_on = match st.watches.get(folder_id) {
                Some(FolderWatch::Active { root_id, .. }) => root_id.clone(),
                _ => None,
            };
            (root, armed_on)
        };
        if root_is_unchanged(armed_on.as_ref(), root_file_id(&root).as_ref()) {
            tracing::debug!(folder = %folder_id, path = %root.display(), "watch: root event for the watched root itself; nothing to re-arm");
            return;
        }
        tracing::info!(folder = %folder_id, path = %root.display(), "watch: root directory replaced or watch lost; re-arming + rescanning");
        // A held folder has nothing to rescan, and a degraded one rescans on
        // its own tick.
        if let Some(status) = self.arm(engine, folder_id, root).await
            && status.status != watch_status::ERROR
            && status.status != watch_status::DEGRADED
        {
            engine
                .counters()
                .watch()
                .inc_rescan(WatchRescanReason::Rearm);
            self.spawn_prime(engine, folder_id);
        }
    }

    /// The watch status for one folder (one of the contract's `watch_status`
    /// literals). A plain `error` means nothing is armed or the folder is unknown.
    #[must_use]
    pub fn status(&self, folder_id: &str) -> WatchStatus {
        self.state().status_of(folder_id)
    }

    /// Every known folder's status, sorted by folder ID (what
    /// `GET /api/folders/statuses` answers).
    #[must_use]
    pub fn all_statuses(&self) -> Vec<(String, WatchStatus)> {
        let st = self.state();
        let mut out: Vec<(String, WatchStatus)> = st
            .roots
            .keys()
            .map(|id| (id.clone(), st.status_of(id)))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }
}

/// How often a held folder ([`FolderWatch::RootUnhealthy`]) re-checks its root.
const ROOT_PROBE_INTERVAL: Duration = Duration::from_secs(5);

/// Spawn the probe behind a held folder: every [`ROOT_PROBE_INTERVAL`] run the
/// root health check, and nudge a re-arm once it passes.
fn spawn_root_probe(
    engine: SyncEngine,
    folder_id: String,
    root: PathBuf,
    rearm_tx: tokio::sync::mpsc::UnboundedSender<String>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = crate::timer::every(ROOT_PROBE_INTERVAL);
        tick.tick().await; // the first tick is immediate; the check just failed
        loop {
            tick.tick().await;
            // `root_health` may create the folder marker, so it takes the work
            // claim; a halted folder's probe skips the tick.
            let Some(_claim) = engine.claim_work(&folder_id) else {
                continue;
            };
            if crate::scan::root_health(engine.db(), &folder_id, &root)
                .await
                .is_ok()
            {
                tracing::info!(folder = %folder_id, path = %root.display(), "folder root is back; re-arming");
                let _ = rearm_tx.send(folder_id.clone());
            }
        }
    })
}

/// Spawn the consumer of the engine's root-problem reports
/// ([`SyncEngine::report_root_problem`]): each `(folder, problem)` a scan or a
/// pull ran into holds that folder ([`WatcherManager::mark_root_unhealthy`]).
/// The task exits when the engine's sink (and every sender) is dropped.
fn spawn_root_problem_task(
    engine: SyncEngine,
    manager: Arc<WatcherManager>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<(String, RootProblem)>,
) {
    tokio::spawn(async move {
        while let Some((folder_id, reported)) = rx.recv().await {
            // A folder already held needs no re-check: its probe owns recovery.
            if manager.is_held(&folder_id) {
                continue;
            }
            // Re-check before holding, so a stale report cannot tear down a
            // live watch; the fresh problem is what is held.
            let Some(root) = engine.root_of(&folder_id) else {
                continue;
            };
            // `root_health` may create the folder marker, so it takes the claim.
            let Some(_claim) = engine.claim_work(&folder_id) else {
                continue;
            };
            match crate::scan::root_health(engine.db(), &folder_id, &root).await {
                Err(problem) => manager.mark_root_unhealthy(&engine, &folder_id, problem),
                Ok(()) => {
                    tracing::debug!(folder = %folder_id, reason = %reported, "stale root-problem report: the root is healthy again");
                }
            }
        }
    });
}

/// How many times to attempt arming a folder watcher before falling back to
/// degraded periodic scanning, since an `FSEvents` stream start can fail
/// transiently.
const WATCH_START_ATTEMPTS: u32 = 5;

/// The degraded-mode rescan interval, used only when a folder's watcher could
/// not be armed.
const DEGRADED_SCAN_INTERVAL: Duration = Duration::from_secs(5);

/// A sender whose receiver is already dropped: every `send` fails and the
/// value is discarded. Only the muted-watcher test hook builds one.
fn discarding_sender<T>() -> tokio::sync::mpsc::UnboundedSender<T> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<T>();
    tx
}

/// One arm attempt: the arm-fail test hook first, then the `notify` arm.
fn arm_once(
    folder_id: &str,
    root: &Path,
    event_tx: &tokio::sync::mpsc::UnboundedSender<WatchEvent>,
    overflow_tx: &RescanSender,
    faults: Option<&Path>,
) -> Result<Arc<RecommendedWatcher>, WatchError> {
    if faults.is_some_and(|dir| fault::arm_fails(dir, folder_id)) {
        return Err(WatchError::E2eFault);
    }
    watcher::spawn_folder_watch(
        folder_id.to_owned(),
        root.to_path_buf(),
        event_tx.clone(),
        overflow_tx.clone(),
    )
}

/// Arm one folder watcher, retrying a start failure with a short backoff and a
/// fresh watcher each time. Returns the armed watcher, or the last error after
/// [`WATCH_START_ATTEMPTS`]. The arm-fail and mute test hooks ([`fault`]) apply
/// here.
async fn start_folder_watch_with_retry(
    folder_id: &str,
    root: &Path,
    event_tx: &tokio::sync::mpsc::UnboundedSender<WatchEvent>,
    overflow_tx: &RescanSender,
    faults: Option<&Path>,
) -> Result<Arc<RecommendedWatcher>, WatchError> {
    // Test hook: a muted folder arms a real watcher whose channels have no
    // receiver. The parent sentinel is armed separately and still delivers.
    let mut discarded_events = None;
    let mut discarded_overflow = None;
    if faults.is_some_and(|dir| fault::is_muted(dir, folder_id)) {
        tracing::warn!(folder = %folder_id, "e2e watch fault: muting this folder's watcher (its events are discarded)");
        discarded_events = Some(discarding_sender());
        discarded_overflow = Some(RescanSender::discarding());
    }
    let event_tx = discarded_events.as_ref().unwrap_or(event_tx);
    let overflow_tx = discarded_overflow.as_ref().unwrap_or(overflow_tx);
    let mut attempt = 1;
    loop {
        match arm_once(folder_id, root, event_tx, overflow_tx, faults) {
            Ok(w) => return Ok(w),
            Err(e) if attempt < WATCH_START_ATTEMPTS => {
                tracing::warn!(folder = %folder_id, attempt, error = %e, "watcher start failed; retrying after backoff");
                tokio::time::sleep(Duration::from_millis(100 * u64::from(attempt))).await;
                attempt += 1;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Spawn the degraded-mode periodic scan and reconcile for a folder whose
/// watcher could not be armed, every [`DEGRADED_SCAN_INTERVAL`] starting at
/// once. This is the only place a wall-clock scan is scheduled.
fn spawn_degraded_scan(
    engine: SyncEngine,
    folder_id: String,
    rearm_tx: tokio::sync::mpsc::UnboundedSender<String>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = crate::timer::every(DEGRADED_SCAN_INTERVAL);
        let mut first = true;
        loop {
            tick.tick().await;
            engine
                .counters()
                .watch()
                .inc_rescan(WatchRescanReason::DegradedTick);
            rescan_and_reconcile(&engine, &folder_id).await;
            // After the first scan, nudge a re-arm each tick so the folder can
            // upgrade back to a real watcher.
            if first {
                first = false;
            } else {
                let _ = rearm_tx.send(folder_id.clone());
            }
        }
    })
}

/// Spawn the debounced re-arm consumer: each nudged folder waits
/// [`REARM_DEBOUNCE`] after its latest nudge, then [`WatcherManager::try_rearm`]
/// runs. A pending re-arm holds no work guard. The task exits when the manager
/// is dropped.
fn spawn_rearm_task(
    engine: SyncEngine,
    manager: Arc<WatcherManager>,
    mut rearm_rx: tokio::sync::mpsc::UnboundedReceiver<String>,
) {
    tokio::spawn(async move {
        let mut pending: HashMap<String, tokio::time::Instant> = HashMap::new();
        loop {
            let next_due = pending.values().min().copied();
            let timer = async {
                match next_due {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                maybe = rearm_rx.recv() => {
                    let Some(folder_id) = maybe else { break }; // manager dropped
                    pending.insert(folder_id, tokio::time::Instant::now() + REARM_DEBOUNCE);
                }
                () = timer => {
                    let fire = tokio::time::Instant::now();
                    let due_keys: Vec<String> = pending
                        .iter()
                        .filter(|(_, d)| **d <= fire)
                        .map(|(k, _)| k.clone())
                        .collect();
                    for folder_id in due_keys {
                        pending.remove(&folder_id);
                        manager.try_rearm(&engine, &folder_id).await;
                    }
                }
            }
        }
    });
}

/// The per-path coalescing key: an event for a given `(folder, relative path)`
/// supersedes any earlier pending event for the same path (last-writer-wins).
fn event_path_key(ev: &WatchEvent) -> PathKey {
    match ev {
        WatchEvent::Created { folder_id, rel }
        | WatchEvent::Modified { folder_id, rel }
        | WatchEvent::Deleted { folder_id, rel }
        | WatchEvent::Renamed { folder_id, rel } => (folder_id.clone(), rel.clone()),
    }
}

/// Price an incoming event: a path gone from disk (`vanished`) is a
/// disappearance; a path applied within the hot window is hot; a path already
/// waiting as present keeps its class; an own echo is cold; otherwise the
/// ledger says whether the path is tracked (cold) or new. A ledger error prices
/// as cold.
async fn classify_settle(
    engine: &SyncEngine,
    settle: &Settle,
    key: &PathKey,
    now: tokio::time::Instant,
    vanished: bool,
    own_echo: bool,
) -> SettleClass {
    if vanished {
        return SettleClass::Disappearance;
    }
    if let Some(delay) = settle.hot_delay(key, now) {
        return SettleClass::Hot(delay);
    }
    if let Some(class) = settle.pending_presence(key) {
        return class;
    }
    // The engine's own write is (or is about to be) in the ledger: tracked.
    if own_echo {
        return SettleClass::Cold;
    }
    match engine
        .db()
        .has_tracked_row(key.0.clone(), key.1.clone())
        .await
    {
        Ok(true) => SettleClass::Cold,
        Ok(false) => SettleClass::NewPath,
        Err(e) => {
            tracing::debug!(folder = %key.0, path = %key.1, error = %e, "watch: ledger probe failed; pricing the event as a cold edit");
            SettleClass::Cold
        }
    }
}

/// Whether an event is a disappearance: its path is gone from disk (checked
/// case-exactly) when observed, whatever kind the backend tagged it with.
fn is_disappearance(engine: &SyncEngine, ev: &WatchEvent) -> bool {
    let (folder_id, rel) = match ev {
        WatchEvent::Created { folder_id, rel }
        | WatchEvent::Modified { folder_id, rel }
        | WatchEvent::Deleted { folder_id, rel }
        | WatchEvent::Renamed { folder_id, rel } => (folder_id, rel),
    };
    match engine.root_of(folder_id) {
        // Case-exact, so a case-only rename's from-half is a disappearance.
        Some(root) => !crate::sync::exists_case_exact(&root, rel),
        // No configured root: fall back to the kind (a Deleted is a disappearance).
        None => matches!(ev, WatchEvent::Deleted { .. }),
    }
}

/// Re-derive the operation from the disk at settle time, probing case-exactly
/// (see [`coerce_from_presence`]). `Renamed` and events of a folder with no
/// known root pass through. Returns `None` only for a dropped stale delete.
fn coerce_to_disk_state(engine: &SyncEngine, ev: WatchEvent) -> Option<WatchEvent> {
    let present = match &ev {
        WatchEvent::Created { folder_id, rel }
        | WatchEvent::Modified { folder_id, rel }
        | WatchEvent::Deleted { folder_id, rel } => match engine.root_of(folder_id) {
            Some(root) => crate::sync::exists_case_exact(&root, rel),
            None => return Some(ev),
        },
        WatchEvent::Renamed { .. } => return Some(ev),
    };
    coerce_from_presence(ev, present)
}

/// The pure decision behind [`coerce_to_disk_state`]: given whether the event's
/// path is `present` on disk now, return the event to apply, or `None` to drop it.
///
/// - `Deleted` and present: a stale delete, dropped.
/// - `Deleted` and gone: applied.
/// - `Created`/`Modified` and gone: coerced to `Deleted`.
/// - `Created`/`Modified` and present, and `Renamed`: applied unchanged.
fn coerce_from_presence(ev: WatchEvent, present: bool) -> Option<WatchEvent> {
    match &ev {
        WatchEvent::Deleted { .. } => {
            if present {
                None
            } else {
                Some(ev)
            }
        }
        WatchEvent::Created { folder_id, rel } | WatchEvent::Modified { folder_id, rel } => {
            if present {
                Some(ev)
            } else {
                Some(WatchEvent::Deleted {
                    folder_id: folder_id.clone(),
                    rel: rel.clone(),
                })
            }
        }
        WatchEvent::Renamed { .. } => Some(ev),
    }
}

/// Whether an arriving event is the echo of one of the daemon's own writes:
/// the path holds exactly what the engine's latest write there left (a
/// placed file's length and modification time, a directory, or nothing after
/// a removal). It only decides whether the path is published as a local change
/// still settling; the event is applied either way.
fn is_own_echo(engine: &SyncEngine, key: &PathKey) -> bool {
    let Some(root) = engine.root_of(&key.0) else {
        return false;
    };
    let now = DiskState::of(&root.join(crate::sync::rel_to_native(&key.1)));
    engine.own_writes().left(&key.0, &key.1, now)
}

/// Apply one settled event to the engine behind the halt and root presence
/// gates. Returns the engine's [`WatchApply`], or `None` when a gate discarded
/// the event (the folder is halted, or its root is unhealthy, which counts as an
/// `unhealthy_root` drop).
async fn apply_settled(engine: &SyncEngine, ev: WatchEvent) -> Option<WatchApply> {
    let (folder_id, rel) = match &ev {
        WatchEvent::Created { folder_id, rel }
        | WatchEvent::Modified { folder_id, rel }
        | WatchEvent::Deleted { folder_id, rel }
        | WatchEvent::Renamed { folder_id, rel } => (folder_id.as_str(), rel.as_str()),
    };
    // The halt gate: a paused or removed folder's event is dropped. The claim
    // is held across the whole apply.
    let Some(_claim) = engine.claim_work(folder_id) else {
        tracing::debug!(folder = %folder_id, path = %rel, "watcher event discarded: folder halted");
        return None;
    };
    // The root presence gate: once the root is gone, events are discarded and
    // the folder is held. Presence only: deleting the last file is a real delete.
    if let Some(root) = engine.root_of(folder_id)
        && let Err(problem) = crate::scan::root_present(&root)
    {
        tracing::debug!(folder = %folder_id, path = %rel, reason = %problem, "watcher event discarded: folder root unhealthy");
        engine
            .counters()
            .watch()
            .inc_dropped(WatchDropReason::UnhealthyRoot);
        engine.report_root_problem(folder_id, problem);
        return None;
    }
    Some(engine.apply_watch_event(ev).await)
}

/// Test hook: inert unless `SYNCDEN_E2E_RESCAN_WALK_HOLD_FILE` is set. Holds a
/// folder's rescan after its pre-walk health check and before the walk reads
/// the root (see [`crate::os::e2e_hold`]).
static RESCAN_WALK_HOLD: std::sync::LazyLock<crate::os::e2e_hold::HoldSeam> =
    std::sync::LazyLock::new(|| {
        crate::os::e2e_hold::HoldSeam::read(
            "SYNCDEN_E2E_RESCAN_WALK_HOLD_FILE",
            "SYNCDEN_E2E_RESCAN_WALK_HOLD_FILE is set: rescan-walk holding is ACTIVE (test-only)",
            "SYNCDEN_E2E_RESCAN_WALK_HOLD_FILE: holding a folder's rescan walk (test-only seam)",
        )
    });

/// Test hook: inert unless `SYNCDEN_E2E_RESCAN_WRITE_HOLD_FILE` is set. Holds a
/// folder's rescan between its walk and its writes (see
/// [`crate::os::e2e_hold`]).
static RESCAN_WRITE_HOLD: std::sync::LazyLock<crate::os::e2e_hold::HoldSeam> =
    std::sync::LazyLock::new(|| {
        crate::os::e2e_hold::HoldSeam::read(
            "SYNCDEN_E2E_RESCAN_WRITE_HOLD_FILE",
            "SYNCDEN_E2E_RESCAN_WRITE_HOLD_FILE is set: rescan-write holding is ACTIVE (test-only)",
            "SYNCDEN_E2E_RESCAN_WRITE_HOLD_FILE: holding a folder's rescan between its walk and its writes (test-only seam)",
        )
    });

/// Rescan a folder (walk, upsert, deletion diff) and then reconcile it: the
/// watcher-overflow trigger and the general "rescan this folder" primitive.
/// Holds a work guard for its whole run.
pub(crate) async fn handle_overflow(engine: &SyncEngine, folder_id: &str) {
    let _work = engine.begin_work();
    rescan_and_reconcile(engine, folder_id).await;
}

/// The walk and the pull of [`handle_overflow`], holding no work guard of its
/// own (the degraded tick runs it directly).
async fn rescan_and_reconcile(engine: &SyncEngine, folder_id: &str) {
    // A halted folder is skipped. Each half below also takes the work claim
    // around its own writes.
    if !engine.may_sync(folder_id) {
        tracing::debug!(folder = %folder_id, "folder is halted; skipping scan + reconcile");
        return;
    }
    tracing::info!(folder = %folder_id, "watcher overflow/error: triggering scan + reconcile");
    // The health gate first: an unhealthy root holds the folder and is not
    // walked. The deletion diff re-checks the root after the walk. Under a
    // claim, since the check may create the folder marker.
    if let Some(root) = engine.root_of(folder_id) {
        let health = {
            let Some(_claim) = engine.claim_work(folder_id) else {
                tracing::debug!(folder = %folder_id, "folder is halted; skipping scan + reconcile");
                return;
            };
            crate::scan::root_health(engine.db(), folder_id, &root).await
        };
        if let Err(problem) = health {
            engine.report_root_problem(folder_id, problem);
            return;
        }
    }
    // The scan side: walk the root with the folder's effective ignorer and
    // upsert each file.
    if let Some(root) = engine.root_of(folder_id) {
        let reading = read_folder(engine, folder_id, &root).await;
        // Test hook ([`RESCAN_WRITE_HOLD`]).
        RESCAN_WRITE_HOLD.hold(folder_id).await;
        if !write_rescan(engine, folder_id, &root, reading).await {
            return;
        }
        engine.note_folder_walked(folder_id).await;
    }
    // The pull side.
    if let Some(Err(e)) = engine.reconcile_folder(folder_id).await {
        tracing::warn!(folder = %folder_id, error = %e, "overflow reconcile failed");
    }
}

/// Pair the nodes a rescan's walk (`rows`) found moved, keeping their
/// identities as the boot scan does, and answer the moves' Activity changes
/// (none when the pairing failed, which leaves the moves to the diff).
async fn pair_rescanned_moves(
    engine: &SyncEngine,
    folder_id: &str,
    root: &Path,
    rows: &[crate::scan::scanner::ScanRow],
    stats: &crate::scan::scanner::WalkStats,
    busy: &BusyProbe,
) -> Vec<crate::db::ScanChange> {
    match crate::scan::pair_moved_nodes(
        engine.db(),
        folder_id,
        root,
        rows,
        &stats.blind,
        &engine.effective_ignorer(folder_id),
        busy,
    )
    .await
    {
        Ok(paired) => paired.changes,
        Err(e) => {
            tracing::warn!(folder = %folder_id, error = %e, "rescan: pairing moved nodes failed");
            Vec::new()
        }
    }
}

/// The walk half of a rescan: read the folder at `root` with its effective
/// ignorer, keeping the ignorer's epoch so the write half can tell a pattern
/// edit that landed meanwhile.
async fn read_folder(engine: &SyncEngine, folder_id: &str, root: &Path) -> WalkReading {
    let (ignorer, walked_epoch) = engine.effective_ignorer_with_epoch(folder_id);
    // Test hook ([`RESCAN_WALK_HOLD`]).
    RESCAN_WALK_HOLD.hold(folder_id).await;
    // The walk writes nothing, so it takes no claim ([`write_rescan`] does).
    // A row written after `observed_at` holds something newer than the walk read.
    let observed_at = crate::db::time::now_utc_nanos();
    let recorded = crate::scan::recorded_files(engine.db(), folder_id).await;
    let (rows, stats) =
        crate::scan::walk_restoring_recases(root, folder_id, &ignorer, &recorded, |rel| {
            engine.own_writes().in_flight(folder_id, rel)
        });
    engine.counters().note_walk(stats.hashed, stats.reused);
    WalkReading {
        rows,
        stats,
        observed_at,
        walked_epoch,
    }
}

/// What a rescan's walk read of a folder, for its write half.
struct WalkReading {
    rows: Vec<crate::scan::scanner::ScanRow>,
    stats: crate::scan::scanner::WalkStats,
    /// When the walk began: a row written after it holds something newer
    /// than the walk read.
    observed_at: i64,
    /// The epoch of the ignorer the walk pruned with.
    walked_epoch: u64,
}

/// The write half of a rescan, under the folder's work claim: pair moves,
/// upsert each row, feed the Activity feed and run the deletion diff. Returns
/// whether the rescan may go on to the pull (not when the folder was halted or
/// its root held). Paths left unwritten because of the engine's own writes, or
/// because a row is newer than the walk, are handed to the settle pipeline
/// ([`recheck_deferred`]).
async fn write_rescan(
    engine: &SyncEngine,
    folder_id: &str,
    root: &Path,
    reading: WalkReading,
) -> bool {
    let WalkReading {
        rows,
        stats,
        observed_at,
        walked_epoch,
    } = reading;
    let busy = BusyProbe::of(Arc::clone(engine.own_writes()), folder_id);
    // This walk's on-disk path set drives the deletion diff below, which
    // re-checks the disk per candidate.
    let on_disk: std::collections::HashSet<String> =
        rows.iter().map(|r| r.relative_path.clone()).collect();
    // Feed the Activity feed from what each upsert actually changed; a revived
    // tombstone feeds `created`, and unchanged rows emit nothing.
    let mut changes: Vec<crate::db::ScanChange> = Vec::new();
    // From here the pass writes. A halt raised during the walk refuses the claim.
    let Some(claim) = engine.claim_work(folder_id) else {
        tracing::debug!(folder = %folder_id, "rescan: folder halted during the walk; writing nothing");
        return false;
    };
    // Nodes moved while events were lost keep their identities.
    changes.extend(pair_rescanned_moves(engine, folder_id, root, &rows, &stats, &busy).await);
    let check = crate::scan::WalkCheck::new(root, &busy);
    for row in rows {
        // A halt raised meanwhile stops the writes at the row boundary.
        if engine.is_halted(folder_id) {
            tracing::debug!(folder = %folder_id, "rescan: folder halted mid-walk; stopping the upserts");
            // The rows already upserted still owe the feed their events.
            engine.drop_ignored_changes(folder_id, &mut changes);
            engine.emit_scan_file_events(folder_id, changes);
            return false;
        }
        let rel = row.relative_path.clone();
        let size = row.file_size;
        let is_directory = row.is_directory;
        let walked = check.row(&row);
        match engine
            .db()
            .upsert_rescanned(folder_id.to_owned(), row, observed_at, walked)
            .await
        {
            Ok(RescanUpsert::Applied(WatchedUpsert::Inserted | WatchedUpsert::Revived)) => {
                changes.push(crate::db::ScanChange {
                    relative_path: rel,
                    old_path: String::new(),
                    event_type: FileEventType::Created,
                    file_size: size,
                    is_directory,
                });
            }
            Ok(RescanUpsert::Applied(WatchedUpsert::Modified)) => {
                changes.push(crate::db::ScanChange {
                    relative_path: rel,
                    old_path: String::new(),
                    event_type: FileEventType::Modified,
                    file_size: size,
                    is_directory,
                });
            }
            Ok(RescanUpsert::Superseded) => busy.defer(&rel),
            Ok(
                RescanUpsert::Applied(WatchedUpsert::Unchanged)
                | RescanUpsert::Changed
                | RescanUpsert::Busy,
            )
            | Err(_) => {}
        }
    }
    engine
        .settle_stale_walk(folder_id, walked_epoch, &mut changes)
        .await;
    engine.emit_scan_file_events(folder_id, changes);
    // The shared deletion diff: vanished tracked rows flip to `pending_delete`,
    // and a root that went away mid-walk nominates nothing.
    match crate::scan::detect_deletions(
        engine.db(),
        folder_id,
        root,
        &on_disk,
        &stats.blind,
        &engine.effective_ignorer(folder_id),
        &busy,
    )
    .await
    {
        Ok(diff) => {
            engine.emit_scan_file_events(folder_id, diff.changes);
            if !settle_deletion_diff(engine, folder_id, diff.held, diff.spared, diff.busy) {
                return false;
            }
        }
        Err(e) => {
            tracing::warn!(folder = %folder_id, error = %e, "overflow deletion diff failed");
        }
    }
    // The line that says the walk's reading is in the ledger. External tests
    // depend on it.
    let deferred = busy.deferred();
    tracing::info!(
        folder = %folder_id,
        hashed = stats.hashed,
        reused = stats.reused,
        deferred = deferred.len(),
        "rescan: wrote the walk"
    );
    recheck_deferred(engine, folder_id, deferred);
    engine.wake();
    // Done writing: let the claim go before the pull, which takes its own gate.
    drop(claim);
    true
}

/// Hand the paths a walk of `folder_id` left unwritten (`deferred`) to the
/// settle pipeline ([`SyncEngine::recheck`]), so a change of the user's there
/// that no event reported is still seen, without walking the folder again.
fn recheck_deferred(engine: &SyncEngine, folder_id: &str, deferred: Vec<String>) {
    let Some(first) = deferred.first() else {
        return;
    };
    tracing::info!(folder = %folder_id, paths = deferred.len(), first = %first,
        "walk: left paths to the engine's writes in flight; rechecking them once those are done");
    engine.recheck(folder_id, deferred);
}

/// Map a raw `EventKind` to a [`RawKind`], or `None` to ignore it.
///
/// `Create` maps to `Created`, `Modify(Data | Any)` to `Modified`,
/// `Modify(Name)` to `Renamed` and `Remove` to `Deleted`. Metadata, access and
/// other kinds are ignored, so a metadata-only touch never enqueues an upload.
pub(crate) fn classify(kind: EventKind) -> Option<RawKind> {
    match kind {
        EventKind::Create(_) => Some(RawKind::Created),
        // Some backends emit a generic `Modify(Any)` for a write.
        EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Any) => Some(RawKind::Modified),
        EventKind::Modify(ModifyKind::Name(_)) => Some(RawKind::Renamed),
        EventKind::Remove(_) => Some(RawKind::Deleted),
        _ => None,
    }
}

/// Whether a Create event is for a directory, which also triggers a one-shot
/// listing of its subtree.
pub(crate) fn is_dir_create(kind: EventKind) -> bool {
    matches!(kind, EventKind::Create(CreateKind::Folder))
}

/// The path of `abs` relative to `root`, forward-slash separated; `None` if `abs`
/// is not under `root`.
pub(crate) fn relativize(root: &Path, abs: &Path) -> Option<String> {
    let rel = abs.strip_prefix(root).ok()?;
    let s = rel.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '/' {
        Some(s.into_owned())
    } else {
        Some(s.replace(std::path::MAIN_SEPARATOR, "/"))
    }
}

#[cfg(test)]
mod tests {
    use notify::event::{DataChange, MetadataKind, RemoveKind, RenameMode};
    use syncden_ipc_contract::files::FileStatus;

    use super::*;

    fn node(number: u8, birth_ns: i64) -> FileId {
        FileId::from_stored(vec![number], Some(birth_ns))
    }

    /// A root event about the node the watch is on (its own creation reaching
    /// the sentinel late) re-arms nothing.
    #[test]
    fn a_root_still_on_the_node_it_was_armed_on_is_unchanged() {
        assert!(root_is_unchanged(Some(&node(7, 100)), Some(&node(7, 100))));
    }

    #[test]
    fn a_root_replaced_by_another_directory_is_changed() {
        assert!(!root_is_unchanged(Some(&node(7, 100)), Some(&node(9, 300))));
    }

    /// A freed inode number handed to the directory that replaced the root is
    /// told apart by its later birth.
    #[test]
    fn a_root_replaced_on_a_reused_node_number_is_changed() {
        assert!(!root_is_unchanged(Some(&node(7, 100)), Some(&node(7, 300))));
    }

    /// A folder armed without an ID (a degraded or held folder, or a
    /// filesystem that keeps none) re-arms on every nudge.
    #[test]
    fn a_root_armed_without_an_id_is_never_unchanged() {
        assert!(!root_is_unchanged(None, Some(&node(7, 100))));
    }

    /// A root that cannot be read now may be gone or swapped: it re-arms.
    #[test]
    fn a_root_whose_id_cannot_be_read_now_is_never_unchanged() {
        assert!(!root_is_unchanged(Some(&node(7, 100)), None));
    }

    #[test]
    fn classify_maps_the_four_value_vocabulary() {
        assert_eq!(
            classify(EventKind::Create(CreateKind::File)),
            Some(RawKind::Created)
        );
        assert_eq!(
            classify(EventKind::Modify(ModifyKind::Data(DataChange::Content))),
            Some(RawKind::Modified)
        );
        assert_eq!(
            classify(EventKind::Modify(ModifyKind::Name(RenameMode::Any))),
            Some(RawKind::Renamed)
        );
        assert_eq!(
            classify(EventKind::Remove(RemoveKind::File)),
            Some(RawKind::Deleted)
        );
    }

    #[test]
    fn classify_ignores_metadata_and_access() {
        assert_eq!(
            classify(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any))),
            None
        );
        assert_eq!(
            classify(EventKind::Access(notify::event::AccessKind::Any)),
            None
        );
        assert_eq!(classify(EventKind::Other), None);
    }

    #[test]
    fn dir_create_is_detected() {
        assert!(is_dir_create(EventKind::Create(CreateKind::Folder)));
        assert!(!is_dir_create(EventKind::Create(CreateKind::File)));
    }

    #[test]
    fn relativize_strips_and_forward_slashes() {
        let root = Path::new("/data/sync");
        assert_eq!(
            relativize(root, Path::new("/data/sync/sub/a.txt")).as_deref(),
            Some("sub/a.txt")
        );
        assert_eq!(
            relativize(root, Path::new("/data/sync")).as_deref(),
            Some("")
        );
        assert_eq!(relativize(root, Path::new("/other/x")), None);
    }

    fn deleted(rel: &str) -> WatchEvent {
        WatchEvent::Deleted {
            folder_id: "f".to_owned(),
            rel: rel.to_owned(),
        }
    }

    fn modified(rel: &str) -> WatchEvent {
        WatchEvent::Modified {
            folder_id: "f".to_owned(),
            rel: rel.to_owned(),
        }
    }

    #[test]
    fn coerce_drops_a_delete_whose_path_reappeared() {
        // A buffered Deleted settles but the file is present again: dropped.
        assert_eq!(coerce_from_presence(deleted("userdata.dat"), true), None);
    }

    #[test]
    fn coerce_keeps_a_delete_whose_path_is_still_gone() {
        // A genuine deletion (path absent at settle) must still tombstone.
        assert_eq!(
            coerce_from_presence(deleted("gone.dat"), false),
            Some(deleted("gone.dat"))
        );
    }

    #[test]
    fn coerce_turns_a_vanished_modify_into_a_delete() {
        // A stale modify on a path that vanished in the window becomes a Deleted.
        assert_eq!(
            coerce_from_presence(modified("vanished.dat"), false),
            Some(deleted("vanished.dat"))
        );
    }

    #[test]
    fn coerce_passes_a_present_modify_through() {
        assert_eq!(
            coerce_from_presence(modified("live.dat"), true),
            Some(modified("live.dat"))
        );
    }

    /// A manager with no watcher tasks behind it, for the FSM bookkeeping.
    fn bare_manager(bus: Option<Arc<crate::events::EventBus>>) -> WatcherManager {
        bare_manager_with(bus, None, WatchMode::Live)
    }

    fn bare_manager_with(
        bus: Option<Arc<crate::events::EventBus>>,
        faults: Option<Arc<Path>>,
        mode: WatchMode,
    ) -> WatcherManager {
        let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
        let (overflow_tx, _overflow_rx) = tokio::sync::mpsc::unbounded_channel();
        let overflow_tx =
            RescanSender::new(overflow_tx, Arc::new(crate::sync::WorkInHand::default()));
        let (rearm_tx, _rearm_rx) = tokio::sync::mpsc::unbounded_channel();
        WatcherManager::new(
            event_tx,
            overflow_tx,
            rearm_tx,
            bus,
            Arc::new(crate::sync::FolderGates::default()),
            faults,
            mode,
        )
    }

    /// A fault directory whose marker makes every arm of `folder_id` fail.
    fn failing_arm_faults(tag: &str, folder_id: &str) -> Arc<Path> {
        let dir = temp_path(tag);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("arm-fail-{folder_id}")), b"").unwrap();
        Arc::from(dir)
    }

    /// Arm folder `a` on a fresh root under `mode` with the watch refusing to
    /// start, and return what the manager installed for it.
    async fn arm_with_a_failing_watch(tag: &str, mode: WatchMode) -> (WatcherManager, WatchStatus) {
        let root = temp_path(tag);
        std::fs::create_dir_all(&root).unwrap();
        let engine = engine_with_root("a", &root).await;
        let faults = failing_arm_faults(&format!("{tag}-faults"), "a");
        let manager = bare_manager_with(None, Some(faults), mode);
        manager.state().roots.insert("a".to_owned(), root.clone());
        let status = manager
            .arm(&engine, "a", root)
            .await
            .expect("the arm was not superseded");
        (manager, status)
    }

    /// Real time, about a second of start-retry backoff: a paused clock never
    /// advances while the ledger's blocking task is alive.
    #[tokio::test]
    async fn a_watch_that_cannot_arm_degrades_to_a_periodic_scan_when_live() {
        let (manager, status) = arm_with_a_failing_watch("live-fallback", WatchMode::Live).await;
        assert_eq!(status, WatchStatus::plain(watch_status::DEGRADED));
        let watch = manager.state().watches.remove("a").unwrap();
        assert!(matches!(watch, FolderWatch::Degraded(_)));
        watch.stop();
    }

    /// On demand, the same failure starts nothing: no scan tick, no re-arm
    /// retry. The folder is walked when the host asks.
    #[tokio::test]
    async fn a_watch_that_cannot_arm_is_left_unarmed_on_demand() {
        let (manager, status) =
            arm_with_a_failing_watch("on-demand-fallback", WatchMode::OnDemand).await;
        assert_eq!(status, WatchStatus::plain(watch_status::UNARMED));
        let watch = manager.state().watches.remove("a").unwrap();
        assert!(matches!(watch, FolderWatch::Unarmed));
    }

    /// With watching off, a healthy root gets no watch at all, not a failed
    /// one: the folder reports `on_demand` and nothing runs for it.
    #[tokio::test]
    async fn a_folder_is_left_unwatched_when_the_host_turns_watching_off() {
        let root = temp_path("watching-off");
        std::fs::create_dir_all(&root).unwrap();
        let engine = engine_with_root("a", &root).await;
        let manager = bare_manager_with(None, None, WatchMode::Off);
        manager.state().roots.insert("a".to_owned(), root.clone());
        let status = manager
            .arm(&engine, "a", root)
            .await
            .expect("the arm was not superseded");
        assert_eq!(status, WatchStatus::plain(watch_status::ON_DEMAND));
        let watch = manager.state().watches.remove("a").unwrap();
        assert!(matches!(watch, FolderWatch::Unwatched));
    }

    #[tokio::test]
    async fn transitions_are_taken_once_per_status_change() {
        let error = WatchStatus::plain(watch_status::ERROR);
        let mut st = ManagerState::default();
        assert_eq!(st.take_transition("unknown"), None, "not a folder");

        st.roots.insert("a".to_owned(), PathBuf::from("/a"));
        assert_eq!(st.status_of("a"), error, "nothing armed yet");
        assert_eq!(st.take_transition("a"), Some(error));
        assert_eq!(st.take_transition("a"), None, "unchanged: silent");

        let degraded = FolderWatch::Degraded(tokio::spawn(async {}));
        st.watches.insert("a".to_owned(), degraded);
        assert_eq!(
            st.take_transition("a"),
            Some(WatchStatus::plain(watch_status::DEGRADED))
        );
        assert_eq!(
            st.take_transition("a"),
            None,
            "a re-arm that fell back again is not a transition"
        );

        let held = FolderWatch::RootUnhealthy {
            problem: RootProblem::Missing,
            probe: tokio::spawn(async {}),
        };
        if let Some(w) = st.watches.insert("a".to_owned(), held) {
            w.stop();
        }
        let missing = WatchStatus {
            status: watch_status::ERROR,
            reason: Some(RootProblem::Missing.reason()),
        };
        assert_eq!(
            st.take_transition("a"),
            Some(missing),
            "a held root is an error with its reason"
        );
        assert_ne!(missing, error, "the reason is part of the transition");

        st.gates.set_paused("a", true);
        assert_eq!(
            st.status_of("a"),
            WatchStatus::plain(watch_status::PAUSED),
            "paused wins"
        );
        assert_eq!(
            st.take_transition("a"),
            Some(WatchStatus::plain(watch_status::PAUSED))
        );
        if let Some(w) = st.watches.remove("a") {
            w.stop();
        }
    }

    #[tokio::test]
    async fn a_path_holding_what_the_engine_placed_is_its_echo() {
        let root = temp_path("echo-placed");
        std::fs::create_dir_all(&root).unwrap();
        let engine = engine_with_root("a", &root).await;
        let key = ("a".to_owned(), "x.txt".to_owned());
        assert!(!is_own_echo(&engine, &key), "nothing written");

        std::fs::write(root.join("x.txt"), b"placed").unwrap();
        let placed = DiskState::of(&root.join("x.txt"));
        let write = engine.own_writes().begin("a", "x.txt", placed);
        assert!(is_own_echo(&engine, &key), "while the write lands");
        drop(write);
        assert!(is_own_echo(&engine, &key), "after it ended");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_save_after_the_engine_placed_a_file_is_not_its_echo() {
        let root = temp_path("echo-save");
        std::fs::create_dir_all(&root).unwrap();
        let engine = engine_with_root("a", &root).await;
        let key = ("a".to_owned(), "x.txt".to_owned());
        std::fs::write(root.join("x.txt"), b"placed").unwrap();
        drop(
            engine
                .own_writes()
                .begin("a", "x.txt", DiskState::of(&root.join("x.txt"))),
        );

        std::fs::write(root.join("x.txt"), b"the user's edit").unwrap();
        assert!(!is_own_echo(&engine, &key));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_path_the_engine_emptied_is_its_echo_until_a_file_is_put_back() {
        let root = temp_path("echo-removed");
        std::fs::create_dir_all(&root).unwrap();
        let engine = engine_with_root("a", &root).await;
        let key = ("a".to_owned(), "x.txt".to_owned());
        drop(engine.own_writes().begin("a", "x.txt", DiskState::Absent));
        assert!(is_own_echo(&engine, &key), "the trash move's echo");

        std::fs::write(root.join("x.txt"), b"put back").unwrap();
        assert!(!is_own_echo(&engine, &key), "the user's file");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A unique path under the temp dir for `tag`; the caller creates it, or
    /// leaves it missing for the root-hold tests.
    fn temp_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "syncden-watch-{tag}-{}",
            crate::test_scratch::unique()
        ))
    }

    /// A halted folder's rescan writes nothing, so a removal's purge is never
    /// followed by re-inserted rows from a background rescan.
    #[tokio::test]
    async fn a_halted_folders_rescan_writes_nothing() {
        let root = temp_path("halted-rescan");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("note.txt"), b"content the walk would track").unwrap();
        crate::scan::marker::create(&root).unwrap();
        let engine = engine_with_root("f", &root).await;

        // Unhalted, the same call tracks the file: the test's own control.
        handle_overflow(&engine, "f").await;
        let tracked = engine.db().list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(tracked.len(), 1, "the walk tracks the folder's file");

        // A second file plus the removing halt: nothing more is written, and
        // what the ledger holds is exactly what it held before.
        std::fs::write(root.join("after.txt"), b"written while removing").unwrap();
        engine.begin_removal("f");
        handle_overflow(&engine, "f").await;
        let after = engine.db().list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(
            after.len(),
            1,
            "a halted folder's rescan inserts no row: {after:?}"
        );
        assert_eq!(after[0].relative_path, "note.txt");

        std::fs::remove_dir_all(&root).ok();
    }

    /// A folder root holding a save and a ROM, with its marker, for the
    /// pattern-edit races below.
    fn rom_root(tag: &str) -> std::path::PathBuf {
        let root = temp_path(tag);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("slot1.sav"), b"save").unwrap();
        std::fs::write(root.join("rom.nds"), b"rom").unwrap();
        crate::scan::marker::create(&root).unwrap();
        root
    }

    fn ignoring(patterns: &[&str]) -> crate::scan::ignore::Ignorer {
        crate::scan::ignore::Ignorer::new(patterns)
    }

    async fn status_of(engine: &SyncEngine, path: &str) -> Option<FileStatus> {
        engine
            .db()
            .list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == path)
            .map(|r| r.status)
    }

    /// The walk read the ROM before the pattern existed,
    /// and the pattern's own untrack ran over a ledger the walk had not
    /// written yet. The walk's write half catches the edit up.
    #[tokio::test]
    async fn a_pattern_added_during_a_rescan_walk_leaves_no_row_it_matches_tracked() {
        let root = rom_root("pattern-added-mid-walk");
        let engine = engine_with_root("f", &root).await;

        let reading = read_folder(&engine, "f", &root).await;
        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));
        engine.cleanup_ignored("f").await;
        assert!(write_rescan(&engine, "f", &root, reading).await);

        assert_eq!(
            status_of(&engine, "rom.nds").await,
            Some(FileStatus::Ignored)
        );
        assert_eq!(
            status_of(&engine, "slot1.sav").await,
            Some(FileStatus::Pending)
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// The other direction: the walk pruned the ROM with the old pattern, and
    /// the pattern's removal re-tracked the row before the walk wrote. The ROM
    /// is absent from the walk's reading, yet it is on disk, so the deletion
    /// diff tombstones nothing.
    #[tokio::test]
    async fn a_pattern_removed_during_a_rescan_walk_tombstones_nothing() {
        let root = rom_root("pattern-removed-mid-walk");
        let engine = engine_with_root("f", &root).await;
        handle_overflow(&engine, "f").await;
        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));
        engine.cleanup_ignored("f").await;
        assert_eq!(
            status_of(&engine, "rom.nds").await,
            Some(FileStatus::Ignored)
        );

        let reading = read_folder(&engine, "f", &root).await;
        engine.set_ignorer("f".to_owned(), ignoring(&[]));
        engine
            .db()
            .restore_ignored_or_drop("f".to_owned(), "rom.nds".to_owned(), || true)
            .await
            .unwrap();
        assert!(write_rescan(&engine, "f", &root, reading).await);

        assert_eq!(
            status_of(&engine, "rom.nds").await,
            Some(FileStatus::Pending)
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// A walk whose ignorer did not move leaves the ledger's untracking to the
    /// edits: the row a pattern matches is left as it is.
    #[tokio::test]
    async fn a_rescan_whose_ignorer_did_not_move_runs_no_cleanup() {
        let root = rom_root("ignorer-unmoved");
        let engine = engine_with_root("f", &root).await;
        handle_overflow(&engine, "f").await;
        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));

        let reading = read_folder(&engine, "f", &root).await;
        assert!(write_rescan(&engine, "f", &root, reading).await);

        assert_eq!(
            status_of(&engine, "rom.nds").await,
            Some(FileStatus::Pending)
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// An engine with a real ledger and no relay, for the root-hold path.
    async fn engine_with_root(folder_id: &str, root: &Path) -> SyncEngine {
        engine_with_roots(&[(folder_id, root)]).await
    }

    /// The same, for the multi-folder boot pass.
    async fn engine_with_roots(folders: &[(&str, &Path)]) -> SyncEngine {
        let dir = temp_path("test");
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let mut roots = HashMap::new();
        for (folder_id, root) in folders {
            roots.insert((*folder_id).to_owned(), root.to_path_buf());
        }
        let (engine, _wake_rx) = SyncEngine::new(
            db,
            None,
            roots,
            HashMap::new(),
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );
        engine
    }

    #[tokio::test]
    async fn a_reported_root_problem_holds_the_folder_and_publishes_once() {
        let root = temp_path("hold");
        let engine = engine_with_root("a", &root).await;
        let bus = Arc::new(crate::events::EventBus::new());
        let mut sub = bus.subscribe();
        let manager = bare_manager(Some(bus.clone()));
        manager.state().roots.insert("a".to_owned(), root.clone());

        manager.mark_root_unhealthy(&engine, "ghost", RootProblem::Missing);
        manager.mark_root_unhealthy(&engine, "a", RootProblem::Missing);
        let ev = sub.recv().await.unwrap();
        let payload: FolderWatchStatus = serde_json::from_value(ev.payload.clone()).unwrap();
        assert_eq!(payload.folder_id, "a");
        assert_eq!(payload.status, watch_status::ERROR);
        assert_eq!(payload.reason.as_deref(), Some("root missing"));
        assert_eq!(
            manager.status("a"),
            WatchStatus {
                status: watch_status::ERROR,
                reason: Some(RootProblem::Missing.reason()),
            }
        );

        // The same report again is not a transition; a paused folder is left alone.
        manager.mark_root_unhealthy(&engine, "a", RootProblem::Missing);
        let quiet = tokio::time::timeout(Duration::from_millis(200), sub.recv()).await;
        assert!(quiet.is_err(), "no further event: {quiet:?}");
        manager.remove_folder("a");
    }

    #[tokio::test]
    async fn pause_publishes_the_transition_on_the_bus_once() {
        let bus = Arc::new(crate::events::EventBus::new());
        let mut sub = bus.subscribe();
        let manager = bare_manager(Some(bus.clone()));
        assert!(!manager.pause_folder("ghost"), "unknown folder: refused");

        manager
            .state()
            .roots
            .insert("a".to_owned(), PathBuf::from("/a"));
        assert!(manager.pause_folder("a"));
        let ev = sub.recv().await.unwrap();
        assert_eq!(
            ev.kind,
            syncden_ipc_contract::events::EventKind::FolderWatchStatusChanged
        );
        let payload: FolderWatchStatus = serde_json::from_value(ev.payload.clone()).unwrap();
        assert_eq!(payload.folder_id, "a");
        assert_eq!(payload.status, watch_status::PAUSED);

        // A second pause is not a transition, and a remove publishes nothing.
        assert!(manager.pause_folder("a"));
        manager.remove_folder("a");
        let quiet = tokio::time::timeout(Duration::from_millis(200), sub.recv()).await;
        assert!(quiet.is_err(), "no further event: {quiet:?}");
    }

    #[tokio::test]
    async fn the_boot_pass_arms_each_folder_before_it_walks_it() {
        // The arm's root-health check runs before the walk, so the missing
        // root's synced row survives and the healthy folder is still walked.
        let healthy = temp_path("boot-healthy");
        std::fs::create_dir_all(&healthy).unwrap();
        std::fs::write(healthy.join("kept.md"), b"kept").unwrap();
        let missing = temp_path("boot-missing"); // deliberately never created

        let engine = engine_with_roots(&[("small", &healthy), ("gone", &missing)]).await;

        // A synced row, which a walk of the missing root would tombstone.
        engine
            .db()
            .upsert_watched(
                "gone".to_owned(),
                "away.md".to_owned(),
                "h1".to_owned(),
                4,
                5,
                false,
                None,
            )
            .await
            .unwrap();
        let tracked = engine
            .db()
            .list_tracked(Some("gone".to_owned()))
            .await
            .unwrap();
        assert!(engine.db().mark_uploading(tracked[0].id).await.unwrap());
        assert!(
            engine
                .db()
                .mark_synced_if_hash(
                    tracked[0].id,
                    "h1".to_owned(),
                    "r1".to_owned(),
                    crate::db::tracked_files::RemoteVersion::content(1, 1)
                )
                .await
                .unwrap()
        );

        let manager = bare_manager(None);
        // The boot pass iterates folders in the config file's order.
        let folders: Folders = serde_norway::from_str(&format!(
            "sync_folders:\n  small:\n    path: {}\n  gone:\n    path: {}\n",
            healthy.display(),
            missing.display()
        ))
        .unwrap();
        assert_eq!(
            folders.sync_folders().keys().collect::<Vec<_>>(),
            vec!["small", "gone"]
        );

        let report = arm_and_scan_folders(&manager, &engine, &folders).await;

        assert_eq!(report.folders, 2);
        assert_eq!(report.held, 1, "the folder with the missing root is held");
        assert_eq!(report.new, 1, "the healthy folder was walked: kept.md");
        assert_eq!(report.deleted, 0, "no folder produced a tombstone");
        assert_eq!(
            manager.status("small"),
            WatchStatus::plain(watch_status::WATCHING),
            "a healthy folder ends the pass armed"
        );
        assert_eq!(
            manager.status("gone"),
            WatchStatus {
                status: watch_status::ERROR,
                reason: Some(RootProblem::Missing.reason()),
            },
            "a held folder ends the pass in `error` with its reason"
        );

        let held = engine
            .db()
            .list_tracked(Some("gone".to_owned()))
            .await
            .unwrap();
        assert_eq!(
            held[0].status,
            syncden_ipc_contract::files::FileStatus::Synced,
            "the held folder's row must be untouched: it was never walked"
        );

        manager.remove_folder("small");
        manager.remove_folder("gone");
        std::fs::remove_dir_all(&healthy).ok();
    }
}
