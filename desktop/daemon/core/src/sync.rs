//! The sync-engine root: the clonable [`SyncEngine`] handle shared by the
//! watcher tasks, the upload worker, the poll loop and the reconcile and
//! download paths. The upload queue lives in the database: `next_pending_batch`
//! and the `next_retry_at` column drive it, and [`SyncEngine::wake`] is only a
//! lossy hint. The engine's own writes come back through the watcher and are
//! judged by content against the ledger, so their echo changes nothing
//! ([`own_writes`]).

pub mod batch;
pub mod conflict;
pub mod download;
pub mod engine;
pub mod failure;
pub(crate) mod folder_generations;
pub(crate) mod folder_leaves;
pub(crate) mod ignore_runtime;
pub mod local_pending;
pub mod own_writes;
pub mod recase;
pub mod settle;
pub mod upload;
pub mod work_in_hand;

pub use local_pending::LocalPending;
pub use own_writes::{BusyProbe, DiskState, OwnWrite, OwnWrites};
pub use work_in_hand::{WorkGuard, WorkInHand};

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use syncden_ipc_contract::activity::{FileEventInfo, FileEventType};
use syncden_ipc_contract::events::EventKind;

use self::ignore_runtime::{RetrackCause, WatchGate};
use crate::db::DbHandle;
use crate::db::tracked_files::node_was_placed;
use crate::relay::RelayClient;
use crate::scan::file_id::{self, FileId, Stat, Volume};
use crate::watch::WatchEvent;

/// How often the engine's cleanup task forgets the writes that ended long ago
/// ([`OwnWrites::cleanup`]).
pub(crate) const CLEANUP_EVERY: Duration = Duration::from_secs(10);

/// How long work waits for the engine's writes in flight at the paths it
/// needs ([`SyncEngine::after_own_writes`]).
const OWN_WRITES_WAIT: Duration = Duration::from_mins(1);

/// Typed errors at the sync-engine boundary. The worker and poll loops log
/// every variant and continue.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    /// A DB operation through the writer boundary failed.
    #[error("sync db: {0}")]
    Db(#[from] crate::db::DbError),

    /// A relay call failed.
    #[error("sync relay: {0}")]
    Relay(#[from] crate::relay::RelayError),
}

/// Publish `queue:stats-changed` with both queues' depth from the ledger.
/// Best-effort: a DB error skips the push.
pub(crate) async fn publish_queue_stats(db: &DbHandle, bus: &crate::events::EventBus) {
    match db.status_counts().await {
        Ok(counts) => {
            bus.publish(
                EventKind::QueueStatsChanged,
                crate::ipc::stats::queue_stats_from(&counts),
            );
        }
        Err(e) => {
            tracing::debug!(error = %e, "queue:stats-changed skipped: status counts failed");
        }
    }
}

/// The watcher FSM's sink for `(folder_id, problem)` root-problem reports
/// (see [`SyncEngine::report_root_problem`]).
pub(crate) type RootProblemSink =
    tokio::sync::mpsc::UnboundedSender<(String, crate::scan::RootProblem)>;

/// The watcher's rescan channel as the engine sees it (see
/// [`SyncEngine::request_rescan`]), shared with the watcher's own rescan
/// requests so all of them are coalesced together.
pub(crate) type RescanSink = crate::watch::RescanSender;

/// The watcher's recheck channel as the engine sees it (see
/// [`SyncEngine::recheck`]): into the apply task, beside the backend's events.
pub(crate) type RecheckSink = tokio::sync::mpsc::UnboundedSender<crate::watch::Recheck>;

/// The clonable sync-engine handle. Cloning is cheap (an `Arc` + handle clones)
/// and is threaded into the watcher tasks, the upload worker, the poll loop, and
/// the reconcile/download paths.
#[derive(Clone)]
pub struct SyncEngine {
    db: DbHandle,
    /// `None` when offline or logged out: nothing uploads or downloads. Behind
    /// a `RwLock` so a login, logout or relay URL change can swap the client at
    /// runtime; [`SyncEngine::relay`] clones it out.
    relay: Arc<RwLock<Option<RelayClient>>>,
    own_writes: Arc<OwnWrites>,
    /// `folder_id` to absolute folder root. Behind a `RwLock` so folders can be
    /// added and removed at runtime; reads clone the root out and never hold
    /// the guard across an await.
    roots: Arc<RwLock<HashMap<String, PathBuf>>>,
    /// `folder_id` to the effective ignorer (global, system and per-folder
    /// patterns) and the epoch it was installed at. Applied to every watcher
    /// event, so the daemon never tracks an ignored path such as its own
    /// `.syncden.*.tmp` download temp files.
    ignorers: Arc<RwLock<HashMap<String, ignore_runtime::FolderIgnorer>>>,
    /// Where every installed ignorer takes its epoch from.
    ignorer_epochs: Arc<ignore_runtime::IgnorerEpochs>,
    /// The vault key for encrypted folders, or `None` when the peer runs
    /// unencrypted. When `Some`, uploads encrypt each block and downloads
    /// decrypt it, so the relay only stores ciphertext.
    encryption: Option<crate::crypto::VaultKey>,
    /// A lossy 1-buffered wake hint for the upload worker (`try_send`, dropped if
    /// full). Correctness rests on the DB query; this only reduces latency.
    wake: tokio::sync::mpsc::Sender<()>,
    /// The shared "no wasted work" counters, incremented at the reconcile /
    /// download decision sites and read by the `/metrics` handler.
    counters: Arc<crate::metrics::SyncCounters>,
    /// The paths whose watcher event is still waiting in its settle window
    /// ([`LocalPending`]): the watcher's apply task maintains it, and the
    /// reconcile leaves those paths alone until the ledger has caught up.
    local_pending: Arc<LocalPending>,
    /// The sync work in hand ([`WorkInHand`]): what the activity signal reads
    /// busy on.
    work: Arc<WorkInHand>,
    /// Serializes directory-rename reconciliation so two near-simultaneous
    /// directory events cannot interleave and leave a child half-moved.
    dir_reconcile_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes announcing the folder set to the relay
    /// ([`SyncEngine::announce_folders`]), so the relay always ends on the
    /// newest set.
    announce_lock: Arc<tokio::sync::Mutex<()>>,
    /// The folder leave being sent ([`SyncEngine::deliver_leaves`]), which a
    /// re-add of its folder cancels and waits for.
    leaves_in_flight: Arc<folder_leaves::LeaveInFlight>,
    /// The folders added at runtime that no announce the relay accepted has
    /// carried yet ([`SyncEngine::mark_unannounced`]).
    unannounced: Arc<Mutex<HashSet<String>>>,
    /// The live event bus for `GET /api/events` (SSE) and the recent-events
    /// ring, or `None` when no IPC layer is wired. Publishing is non-blocking
    /// and never affects sync control flow.
    bus: Option<Arc<crate::events::EventBus>>,
    /// The watcher FSM's sink for the root problems a scan or a pull runs into
    /// (`(folder_id, problem)`), installed by `watch::start_watchers`. `None`
    /// before the watchers start: a report is then only logged.
    root_problem_tx: Arc<Mutex<Option<RootProblemSink>>>,
    /// The watcher's rescan channel, installed by `watch::start_watchers` so a
    /// directory rename the expansion cannot resolve ends in a prompt folder
    /// rescan rather than in silence ([`SyncEngine::request_rescan`]). `None`
    /// before the watchers start (tests): the request is then only logged.
    rescan_tx: Arc<Mutex<Option<RescanSink>>>,
    /// The watcher's recheck channel, installed by `watch::start_watchers` so
    /// a walk hands the paths it left to the engine's writes to the settle
    /// pipeline ([`SyncEngine::recheck`]). `None` before the watchers start
    /// (tests): the paths are then only logged.
    recheck_tx: Arc<Mutex<Option<RecheckSink>>>,
    /// The task that resets a folder the relay emptied, installed by
    /// `folder_ops::spawn_folder_resets` ([`SyncEngine::request_reset`]).
    /// `None` before it starts (tests): a request is then only logged.
    reset_tx: Arc<Mutex<Option<folder_generations::ResetSink>>>,
    /// The relay-owned settings store (cross-device ignore patterns), shared
    /// with the poll loop. Its snapshot feeds the ignorer composition.
    settings: Arc<crate::settings::SettingsStore>,
    /// The relay connection-state holder, read here for the per-file limit the
    /// relay last published ([`SyncEngine::upload_limit`]), shared with the
    /// poll loop through [`SyncEngine::with_relay_state`].
    relay_state: Arc<crate::relay_state::RelayState>,
    /// The per-folder pause flags + reconcile gates (shared with the watcher
    /// manager, which reads the pause flag for its `paused` status).
    gates: Arc<FolderGates>,
}

impl SyncEngine {
    /// Construct the engine. Returns the engine plus the wake receiver the
    /// upload worker drains (split so the worker owns the single receiver). The
    /// `counters` are shared (`Arc`) with the `/metrics` listener so the engine's
    /// increments are observable on scrape.
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "the engine's collaborators (db/relay/roots/ignorers/counters/encryption/bus/settings) are threaded in from the boot seam"
    )]
    pub fn new(
        db: DbHandle,
        relay: Option<RelayClient>,
        roots: HashMap<String, PathBuf>,
        ignorers: HashMap<String, crate::scan::ignore::Ignorer>,
        counters: Arc<crate::metrics::SyncCounters>,
        encryption: Option<crate::crypto::VaultKey>,
        bus: Option<Arc<crate::events::EventBus>>,
        settings: Arc<crate::settings::SettingsStore>,
    ) -> (Self, tokio::sync::mpsc::Receiver<()>) {
        let (wake_tx, wake_rx) = tokio::sync::mpsc::channel(1);
        let work = Arc::new(WorkInHand::default());
        let ignorer_epochs = Arc::new(ignore_runtime::IgnorerEpochs::default());
        let ignorers = ignorers
            .into_iter()
            .map(|(id, ignorer)| (id, ignorer_epochs.install(ignorer)))
            .collect();
        let engine = Self {
            db,
            relay: Arc::new(RwLock::new(relay)),
            own_writes: Arc::default(),
            roots: Arc::new(RwLock::new(roots)),
            ignorers: Arc::new(RwLock::new(ignorers)),
            ignorer_epochs,
            encryption,
            wake: wake_tx,
            counters,
            local_pending: Arc::new(LocalPending::new(Arc::clone(&work))),
            work,
            dir_reconcile_lock: Arc::new(tokio::sync::Mutex::new(())),
            announce_lock: Arc::new(tokio::sync::Mutex::new(())),
            leaves_in_flight: Arc::default(),
            unannounced: Arc::default(),
            bus,
            root_problem_tx: Arc::new(Mutex::new(None)),
            rescan_tx: Arc::new(Mutex::new(None)),
            recheck_tx: Arc::new(Mutex::new(None)),
            reset_tx: Arc::new(Mutex::new(None)),
            settings,
            relay_state: Arc::new(crate::relay_state::RelayState::new()),
            gates: Arc::new(FolderGates::default()),
        };
        (engine, wake_rx)
    }

    /// Share `relay_state`, the holder the poll loop writes, so the upload
    /// queue judges files by the limit the relay last published. Called once,
    /// right after [`SyncEngine::new`] and before the engine is cloned.
    #[must_use]
    pub fn with_relay_state(mut self, relay_state: Arc<crate::relay_state::RelayState>) -> Self {
        self.relay_state = relay_state;
        self
    }

    /// The per-file limit the relay last published for this account; `None`
    /// until a poll answer has carried one.
    #[must_use]
    pub fn upload_limit(&self) -> Option<crate::relay_state::UploadLimit> {
        self.relay_state.upload_limit()
    }

    /// Install the watcher FSM's root-problem sink (see
    /// [`SyncEngine::report_root_problem`]).
    pub(crate) fn set_root_problem_sink(&self, tx: RootProblemSink) {
        *self
            .root_problem_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    }

    /// A scan or a pull found the folder's root unhealthy
    /// ([`crate::scan::root_health`]): hand it to the watcher FSM, which holds
    /// the folder in the `error` state (no watch, no scan, no pull) and probes
    /// the root until it is back.
    pub(crate) fn report_root_problem(&self, folder_id: &str, problem: crate::scan::RootProblem) {
        // The FSM logs the hold once, on the transition; a report per dropped
        // event or skipped pass stays at debug.
        tracing::debug!(folder = %folder_id, reason = %problem, "folder root unhealthy; reporting to the watcher FSM");
        let sink = self
            .root_problem_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tx) = sink.as_ref() {
            let _ = tx.send((folder_id.to_owned(), problem));
        }
    }

    /// Install the watcher's rescan channel (see [`Self::request_rescan`]).
    pub(crate) fn set_rescan_sink(&self, tx: RescanSink) {
        *self
            .rescan_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    }

    /// Install the watcher's recheck channel (see [`Self::recheck`]).
    pub(crate) fn set_recheck_sink(&self, tx: RecheckSink) {
        *self
            .recheck_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);
    }

    /// Hand `paths` of `folder_id` to the watcher's settle pipeline as if an
    /// event had arrived for each, so a change there that no event reported is
    /// still recorded without walking the folder again.
    pub(crate) fn recheck(&self, folder_id: &str, paths: Vec<String>) {
        let sink = self
            .recheck_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match sink.as_ref() {
            Some(tx) => {
                let _ = tx.send(crate::watch::Recheck {
                    folder_id: folder_id.to_owned(),
                    paths,
                });
            }
            None => {
                tracing::debug!(folder = %folder_id, paths = paths.len(), "recheck requested before the watchers started; nothing to hand it to");
            }
        }
    }

    /// Ask the watcher for a folder rescan ([`crate::watch::handle_overflow`]).
    /// Fire-and-forget on the watcher's channel: the request is counted under
    /// `reason` and coalesced with any others for the folder.
    pub(crate) fn request_rescan(
        &self,
        folder_id: &str,
        reason: crate::metrics::WatchRescanReason,
    ) {
        let sink = self
            .rescan_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tx) = sink.as_ref() {
            tx.send(folder_id.to_owned(), reason);
        }
    }

    /// Reconcile one folder (pull its manifest and converge) with this
    /// engine's collaborators. `None` when there is no relay, the folder is not
    /// live or is halted, or a running pass took the request over. An unhealthy
    /// root is reported to the watcher FSM and returned as the error.
    pub(crate) async fn reconcile_folder(
        &self,
        folder_id: &str,
    ) -> Option<Result<crate::reconcile::Convergence, crate::reconcile::ReconcileError>> {
        if self.is_halted(folder_id) {
            return None;
        }
        // In hand for the whole claim, reruns included.
        let _work = self.begin_work();
        // One pass at a time per folder: a trigger that finds a pass running
        // records a rerun and returns; the holder runs it before releasing.
        let gate = self.gates.gate_for(folder_id);
        let Some(mut claim) = gate.try_claim() else {
            if gate.halt_reason().is_none() {
                tracing::debug!(folder = %folder_id, "reconcile already running; one more pass queued");
            }
            // The holder runs the queued pass and reports its own outcome.
            return None;
        };
        loop {
            if self.is_halted(folder_id) {
                return None;
            }
            let result = self.run_reconcile_pass(folder_id).await?;
            if result.is_err() {
                return Some(result);
            }
            match claim.finish() {
                Some(again) => claim = again,
                None => return Some(result),
            }
            tracing::debug!(folder = %folder_id, "reconcile: running the pass queued during the last one");
        }
    }

    /// One reconcile call with this engine's collaborators (see
    /// [`Self::reconcile_folder`], which gates it).
    async fn run_reconcile_pass(
        &self,
        folder_id: &str,
    ) -> Option<Result<crate::reconcile::Convergence, crate::reconcile::ReconcileError>> {
        let relay = self.relay()?;
        let root = self.root_of(folder_id)?;
        let ignorer = self.effective_ignorer(folder_id);
        let ctx = crate::reconcile::ReconcileCtx::new(
            &self.db,
            &relay,
            self.own_writes(),
            self.counters(),
            self.encryption(),
            &ignorer,
            self.bus.as_deref(),
        )
        .with_gates(&self.gates)
        .with_local_pending(&self.local_pending)
        .with_upload_wake(&self.wake);
        let result = crate::reconcile::reconcile_folder(folder_id, &root, &ctx).await;
        match &result {
            Err(crate::reconcile::ReconcileError::RootUnhealthy(problem)) => {
                self.report_root_problem(folder_id, *problem);
            }
            Err(crate::reconcile::ReconcileError::GenerationChanged { generation, .. }) => {
                self.request_reset(folder_id, *generation);
            }
            _ => {}
        }
        Some(result)
    }

    /// Publish an event to the live bus; a no-op when no bus is wired.
    /// Non-blocking: a full subscriber buffer drops the event.
    pub(crate) fn emit(&self, kind: EventKind, payload: impl serde::Serialize) {
        if let Some(bus) = &self.bus {
            bus.publish(kind, payload);
        }
    }

    /// The live event bus, for a collaborator that publishes on its own (the
    /// watcher FSM pushes `folder:watch-status-changed`); `None` when no bus is
    /// wired.
    pub(crate) fn bus(&self) -> Option<&Arc<crate::events::EventBus>> {
        self.bus.as_ref()
    }

    /// Emit `queue:stats-changed` ([`publish_queue_stats`]); a no-op when no
    /// bus is wired. Call after any transition that changes a queue's depth.
    pub(crate) async fn emit_queue_stats(&self) {
        if let Some(bus) = &self.bus {
            publish_queue_stats(&self.db, bus).await;
        }
    }

    /// Record and live-emit `file:event`s for a batch of changes a walk found,
    /// persisting the batch in one writer call. A create waits for the
    /// folder's first reconcile ([`Self::defers_local_activity`]). No-op when
    /// no bus is wired or nothing is left to record.
    pub(crate) fn emit_scan_file_events(
        &self,
        folder_id: &str,
        changes: Vec<crate::db::ScanChange>,
    ) {
        let events: Vec<crate::db::file_events::NewFileEvent> = changes
            .into_iter()
            .filter(|change| !self.defers_local_activity(folder_id, change.event_type))
            .map(|change| crate::db::file_events::NewFileEvent {
                event_id: uuid::Uuid::new_v4().to_string(),
                relative_path: change.relative_path,
                old_path: change.old_path,
                sync_folder: folder_id.to_owned(),
                event_type: change.event_type,
                file_size: change.file_size,
                is_directory: change.is_directory,
                from_device: String::new(),
            })
            .collect();
        if self.bus.is_none() || events.is_empty() {
            return;
        }
        for ev in &events {
            self.emit(EventKind::FileEvent, file_event_payload(ev));
        }
        let db = self.db.clone();
        let engine = self.clone();
        let folder_id = folder_id.to_owned();
        tokio::spawn(async move {
            // Claimed inside the task, so a folder torn down before the insert
            // gets no feed row after its purge.
            let Some(_claim) = engine.claim_work(&folder_id) else {
                return;
            };
            if let Err(e) = db.record_events(events).await {
                tracing::debug!(error = %e, "record scan file_events failed (non-fatal)");
            }
        });
    }

    /// Walk the folder `folder_id` at `root` with its effective ignorer,
    /// reading only the files the ledger cannot vouch for, and count what the
    /// walk read ([`crate::metrics::SyncCounters::note_walk`]).
    async fn walk_folder(
        &self,
        folder_id: &str,
        root: &std::path::Path,
    ) -> (
        Vec<crate::scan::scanner::ScanRow>,
        crate::scan::scanner::WalkStats,
    ) {
        let ignorer = self.effective_ignorer(folder_id);
        let recorded = crate::scan::recorded_files(&self.db, folder_id).await;
        let (rows, stats) = crate::scan::scanner::walk(root, &ignorer, &recorded);
        self.counters.note_walk(stats.hashed, stats.reused);
        (rows, stats)
    }

    /// The DB writer handle.
    #[must_use]
    pub fn db(&self) -> &DbHandle {
        &self.db
    }

    /// The shared settings store (cross-device ignore-pattern sync).
    #[must_use]
    pub fn settings(&self) -> &Arc<crate::settings::SettingsStore> {
        &self.settings
    }

    /// The current relay client, or `None` when offline or logged out. Cloned
    /// out of the lock, so callers never hold it across an await.
    #[must_use]
    pub fn relay(&self) -> Option<RelayClient> {
        self.relay
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether a relay client is currently installed (a cheap existence check that
    /// avoids cloning the client just to test for `Some`).
    #[must_use]
    pub fn has_relay(&self) -> bool {
        self.relay
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Swap the installed relay client: a sign-in installs a freshly-authed
    /// client. The write lock is held only for the O(1) store, never across an
    /// await.
    fn swap_relay(&self, client: Option<RelayClient>) {
        *self
            .relay
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = client;
    }

    /// Uninstall the relay client when `signed_out()` holds, deciding under
    /// the client's lock so a sign-in that lands meanwhile keeps its client.
    /// Returns whether a client was uninstalled.
    pub(crate) fn uninstall_relay_if(&self, signed_out: impl FnOnce() -> bool) -> bool {
        let mut relay = self
            .relay
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if relay.is_none() || !signed_out() {
            return false;
        }
        *relay = None;
        true
    }

    /// Activate sync after a login: install the freshly authed client and wake
    /// the upload worker so queued uploads drain at once.
    pub(crate) fn activate_relay(&self, client: RelayClient) {
        self.swap_relay(Some(client));
        self.wake();
    }

    /// The vault key for encrypted folders, or `None` when running unencrypted.
    /// The upload/download paths consult this to encrypt/decrypt block content.
    #[must_use]
    pub fn encryption(&self) -> Option<&crate::crypto::VaultKey> {
        self.encryption.as_ref()
    }

    /// The key `folder_id`'s blocks are sealed under, or `None` when running
    /// unencrypted.
    ///
    /// # Errors
    /// [`crate::crypto::CryptoError::KeyDerivation`] if the key cannot be derived.
    pub fn folder_key(
        &self,
        folder_id: &str,
    ) -> Result<Option<crate::crypto::FolderKey>, crate::crypto::CryptoError> {
        self.encryption
            .as_ref()
            .map(|key| key.folder_key(folder_id))
            .transpose()
    }

    /// The engine's writes to its folders, in flight and just ended.
    #[must_use]
    pub fn own_writes(&self) -> &Arc<OwnWrites> {
        &self.own_writes
    }

    /// Run `then` once none of the engine's writes is in flight at `paths` of
    /// `folder_id`. A write outliving [`OWN_WRITES_WAIT`] is not waited for any
    /// longer: `then` runs anyway.
    pub(crate) fn after_own_writes(
        &self,
        folder_id: &str,
        paths: Vec<String>,
        then: impl FnOnce(&SyncEngine) + Send + 'static,
    ) {
        let engine = self.clone();
        let folder_id = folder_id.to_owned();
        let work = self.begin_work();
        tokio::spawn(async move {
            let _work = work;
            if !engine
                .own_writes
                .until_idle(&folder_id, &paths, OWN_WRITES_WAIT)
                .await
            {
                tracing::warn!(folder = %folder_id, first = %paths[0], wait_secs = OWN_WRITES_WAIT.as_secs(),
                    "an engine write is still in flight at a path work was waiting on; going ahead");
            }
            then(&engine);
        });
    }

    /// The shared "no wasted work" counters (reconcile/download increment them).
    #[must_use]
    pub fn counters(&self) -> &Arc<crate::metrics::SyncCounters> {
        &self.counters
    }

    /// The paths whose watcher event is still waiting to be applied (the
    /// watcher's apply task keeps it current; the reconcile defers them).
    #[must_use]
    pub fn local_pending(&self) -> &Arc<LocalPending> {
        &self.local_pending
    }

    /// The sync work in hand, read by the activity signal.
    #[must_use]
    pub fn work_in_hand(&self) -> &Arc<WorkInHand> {
        &self.work
    }

    /// Take a guard for work being requested or started now (see
    /// [`WorkInHand`]): taken before any spawn and moved into the task.
    #[must_use = "the work is in hand only while the guard is held"]
    pub fn begin_work(&self) -> WorkGuard {
        self.work.begin()
    }

    /// The absolute root of a folder, if configured. Returns an owned `PathBuf`
    /// (cloned out of the `RwLock`, guard dropped) so callers hold no lock across
    /// their subsequent awaits.
    #[must_use]
    pub fn root_of(&self, folder_id: &str) -> Option<PathBuf> {
        self.roots.read().ok()?.get(folder_id).cloned()
    }

    /// The shared pause flags + reconcile gates (the watcher manager holds a
    /// clone so its `paused` status and the engine's gates never disagree).
    #[must_use]
    pub fn gates(&self) -> &Arc<FolderGates> {
        &self.gates
    }

    /// Whether the folder's work is halted for any reason ([`Halt`]).
    #[must_use]
    pub fn is_halted(&self, folder_id: &str) -> bool {
        self.gates.is_halted(folder_id)
    }

    /// Why the folder's work is halted, if it is.
    #[must_use]
    pub fn halt_reason(&self, folder_id: &str) -> Option<Halt> {
        self.gates.halt_reason(folder_id)
    }

    /// Whether the folder's work may still continue at all: not halted, and
    /// still configured. A task that can outlive a teardown asks this rather
    /// than [`Self::is_halted`].
    #[must_use]
    pub fn may_sync(&self, folder_id: &str) -> bool {
        !self.is_halted(folder_id) && self.root_of(folder_id).is_some()
    }

    /// Flip the pause flag (`folder_ops` sets it before stopping the watcher
    /// and clears it before the resume's catch-up prime).
    pub fn set_paused(&self, folder_id: &str, paused: bool) -> bool {
        self.gates.set_paused(folder_id, paused)
    }

    /// Raise the removing halt, the first step of a folder teardown, and
    /// answer the halt it replaced ([`FolderGates::begin_removal`]).
    pub fn begin_removal(&self, folder_id: &str) -> Option<Halt> {
        self.gates.begin_removal(folder_id)
    }

    /// The folders the upload worker serves: every folder with a runtime root,
    /// less the ones [`FolderGates::upload_excluded_folders`] leaves out.
    #[must_use]
    pub fn upload_served_folders(&self) -> Vec<String> {
        // Roots first: an add holds the folder before it publishes its root.
        let roots: Vec<String> = self
            .roots
            .read()
            .map(|roots| roots.keys().cloned().collect())
            .unwrap_or_default();
        let excluded = self.gates.upload_excluded_folders();
        roots
            .into_iter()
            .filter(|id| !excluded.contains(id))
            .collect()
    }

    /// Whether the upload worker could send a row now: it has a relay and the
    /// batch it would claim is not empty. A DB failure reads as nothing
    /// sendable.
    pub async fn has_sendable_upload(&self) -> bool {
        if !self.has_relay() {
            return false;
        }
        match self
            .db
            .next_pending_batch(1, self.upload_served_folders())
            .await
        {
            Ok(rows) => !rows.is_empty(),
            Err(e) => {
                tracing::warn!(error = %e, "could not read the upload queue for the activity signal");
                false
            }
        }
    }

    /// Hold the folder's uploads until its first reconcile has adopted what
    /// its disk already holds. The boot does it for every folder not yet
    /// reconciled, before the upload worker starts; an added folder is held
    /// by [`Self::insert_runtime`].
    pub(crate) fn hold_uploads_until_reconciled(&self, folder_id: &str) {
        self.gates.hold_uploads_until_reconciled(folder_id);
    }

    /// Whether the folder's uploads wait for its first reconcile.
    #[must_use]
    pub(crate) fn awaits_first_reconcile(&self, folder_id: &str) -> bool {
        self.gates.awaits_first_reconcile(folder_id)
    }

    /// The folders whose uploads wait only for a reconcile pass to lift their
    /// hold ([`FolderGates::walked_folders_awaiting_first_reconcile`]).
    #[must_use]
    pub(crate) fn folders_owed_a_first_reconcile(&self) -> Vec<String> {
        self.gates.walked_folders_awaiting_first_reconcile()
    }

    /// Record that a whole walk of the folder has been written to the ledger
    /// ([`FolderGates::note_folder_walked`]). A held folder with no unsent local
    /// create has nothing for its first reconcile to adopt, so its uploads
    /// start at once.
    pub(crate) async fn note_folder_walked(&self, folder_id: &str) {
        self.gates.note_folder_walked(folder_id);
        let Some(epoch) = self.gates.walked_hold(folder_id) else {
            return;
        };
        if self.is_halted(folder_id) {
            return;
        }
        match self
            .db()
            .mark_first_reconciled_if_nothing_to_adopt(folder_id.to_owned())
            .await
        {
            Ok(true) => {
                if self.gates.lift_upload_hold(folder_id, epoch) {
                    tracing::info!(folder = %folder_id, "walk: the folder holds nothing to adopt; its uploads start");
                    self.wake();
                }
            }
            Ok(false) => {}
            Err(e) => {
                tracing::debug!(folder = %folder_id, error = %e, "could not read the folder's unsent creates; its first reconcile lifts the hold");
            }
        }
    }

    /// Whether a local change's Activity row waits for the folder's first
    /// reconcile. Only a create does: the first reconcile adopts the files
    /// the relay already holds, and records a create for each file it leaves
    /// to upload ([`crate::db::tracked_files::unsent_creates`]).
    pub(crate) fn defers_local_activity(&self, folder_id: &str, event_type: FileEventType) -> bool {
        event_type == FileEventType::Created && self.gates.awaits_first_reconcile(folder_id)
    }

    /// Claim this folder as a writer of its rows for as long as the returned
    /// claim lives; `None` when the folder is halted or no longer configured.
    /// See [`WorkClaim`].
    #[must_use]
    pub fn claim_work(&self, folder_id: &str) -> Option<WorkClaim> {
        let claim = self.gates.try_claim_work(folder_id)?;
        // A folder no longer configured refuses, releasing the claim unused.
        self.root_of(folder_id)?;
        Some(claim)
    }

    // --- Runtime folder-set mutators (IPC-driven, via `folder_ops`). ---

    /// Insert a folder's runtime root and effective ignorer (the engine side of
    /// `POST /api/folders`). The ignorer takes a fresh epoch.
    pub(crate) fn insert_runtime(
        &self,
        folder_id: String,
        root: PathBuf,
        ignorer: crate::scan::ignore::Ignorer,
    ) {
        // A fresh folder starts with no halt left from an earlier removal.
        self.gates.forget(&folder_id);
        // Hold its uploads for its first reconcile before its root is known.
        self.gates.hold_uploads_until_reconciled(&folder_id);
        if let Ok(mut m) = self.roots.write() {
            m.insert(folder_id.clone(), root);
        }
        if let Ok(mut m) = self.ignorers.write() {
            m.insert(folder_id, self.ignorer_epochs.install(ignorer));
        }
    }

    /// Drop a folder's runtime root and ignorer (`DELETE /api/folders/{id}`).
    /// Called by the teardown after its wait, so no later reconcile pass can
    /// resolve a root for the folder.
    pub(crate) fn remove_runtime(&self, folder_id: &str) {
        if let Ok(mut m) = self.roots.write() {
            m.remove(folder_id);
        }
        if let Ok(mut m) = self.ignorers.write() {
            m.remove(folder_id);
        }
        self.gates.forget(folder_id);
    }

    /// The current runtime folder-ID set (the relay re-announce subscription).
    #[must_use]
    pub(crate) fn folder_ids(&self) -> Vec<String> {
        self.roots
            .read()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Tell the relay this device's live folder set (`POST /api/v1/devices`).
    /// One announce runs at a time, pending folder leaves go first
    /// ([`Self::deliver_leaves`]), and a folder the relay accepts for the first
    /// time is reconciled ([`Self::mark_unannounced`]). `Ok` when no relay
    /// client is installed.
    ///
    /// # Errors
    /// The register's [`crate::relay::RelayError`] once its retries are spent.
    pub async fn announce_folders(&self) -> Result<(), crate::relay::RelayError> {
        let joined = {
            let _turn = self.announce_lock.lock().await;
            let Some(relay) = self.relay() else {
                return Ok(());
            };
            self.deliver_leaves_in_turn(&relay).await;
            let device_id = relay.device_id().to_owned();
            let folder_ids = self.folder_ids();
            crate::relay::register_on_boot(&relay, &device_id, folder_ids.clone()).await?;
            self.take_unannounced(&folder_ids)
        };
        for folder_id in joined {
            if let Some(Err(e)) = self.reconcile_folder(&folder_id).await {
                tracing::warn!(folder = %folder_id, error = %e, "reconcile after the relay accepted the folder failed; the next pass catches up");
            }
        }
        Ok(())
    }

    /// Record a folder added at runtime, so the first announce the relay
    /// accepts with it reconciles it ([`Self::announce_folders`]).
    pub(crate) fn mark_unannounced(&self, folder_id: &str) {
        self.unannounced
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(folder_id.to_owned());
    }

    /// The recorded folders an accepted announce of `announced` carried, now
    /// forgotten. A recorded folder it did not carry stays recorded while it
    /// is configured (added after the announce read its set) and is forgotten
    /// once it is not (removed before any announce carried it).
    fn take_unannounced(&self, announced: &[String]) -> Vec<String> {
        let mut pending = self
            .unannounced
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let joined: Vec<String> = pending
            .iter()
            .filter(|id| announced.contains(id))
            .cloned()
            .collect();
        pending.retain(|id| !announced.contains(id) && self.root_of(id).is_some());
        joined
    }

    /// Fire the lossy wake hint at the upload worker (`try_send`; a full buffer
    /// is a no-op) and nudge the activity signal.
    pub fn wake(&self) {
        let _ = self.wake.try_send(());
        self.work.nudge();
    }

    /// Apply one settled watcher event: upsert the tracked row through the
    /// writer boundary, then wake the upload worker. The echo of the engine's
    /// own write changes nothing: the row already holds those bytes.
    pub async fn apply_watch_event(&self, ev: WatchEvent) -> WatchApply {
        // Ignore-filter every event path, so an ignored path such as our own
        // `.syncden.*.tmp` download temp never enters the ledger.
        let (folder_id, rel) = match &ev {
            WatchEvent::Created { folder_id, rel }
            | WatchEvent::Modified { folder_id, rel }
            | WatchEvent::Deleted { folder_id, rel }
            | WatchEvent::Renamed { folder_id, rel } => (folder_id.as_str(), rel.as_str()),
        };
        let disk = self
            .root_of(folder_id)
            .and_then(|root| std::fs::symlink_metadata(root.join(rel_to_native(rel))).ok());
        // The epoch first, then the gate: a pattern edit landing while this
        // event hashes and writes is caught up once its row is in the ledger.
        let gated_epoch = self.ignorer_epoch(folder_id);
        let gate = self.watch_gate(folder_id, rel, disk.as_ref()).await;
        if gate == WatchGate::Skip {
            tracing::trace!(folder = %folder_id, path = %rel, "watcher event ignored (ignore pattern)");
            return WatchApply::Ignored;
        }
        // A path gone with a directory above it is carried by that directory's
        // move, while a live row is left under the directory.
        if disk.is_none()
            && let Some(ancestor) = self
                .root_of(folder_id)
                .and_then(|root| vanished_ancestor(&root, rel))
            && self
                .db
                .has_live_rows_under_prefix(folder_id.to_owned(), ancestor.clone())
                .await
                .unwrap_or(false)
            && self.try_expand_directory_event(folder_id, &ancestor).await
        {
            return self.finish_expansion(folder_id, gated_epoch).await;
        }
        // A directory rename can arrive as one event with no per-child events,
        // so expand the directory case to per-child renames by identity first.
        if matches!(
            &ev,
            WatchEvent::Created { .. } | WatchEvent::Deleted { .. } | WatchEvent::Renamed { .. }
        ) && self.try_expand_directory_event(folder_id, rel).await
        {
            return self.finish_expansion(folder_id, gated_epoch).await;
        }
        // A directory the patterns skip moved or deleted nothing tracked, and
        // is never a row of its own.
        if gate == WatchGate::ExpandOnly {
            tracing::trace!(folder = %folder_id, path = %rel, "watcher event ignored (a skipped directory with nothing tracked under it)");
            return WatchApply::Ignored;
        }

        // Only an upsert can be transiently unappliable: `RetryTransient` hands
        // the event back for a backoff retry, with no wake and no file event.
        let outcome = match &ev {
            WatchEvent::Created { folder_id, rel } | WatchEvent::Modified { folder_id, rel } => {
                self.apply_upsert(folder_id, rel).await
            }
            WatchEvent::Deleted { folder_id, rel } => self.apply_delete(folder_id, rel).await,
            WatchEvent::Renamed { folder_id, rel } => self.apply_rename(folder_id, rel).await,
        };
        let change = match outcome {
            Err(e) => {
                tracing::warn!(error = %e, "apply watcher event failed");
                return WatchApply::Unchanged;
            }
            Ok(ApplyOutcome::RetryTransient) => return WatchApply::Retry(ev),
            // Nothing changed: no wake, no feed row, no depth push.
            Ok(ApplyOutcome::Skipped) => return WatchApply::Unchanged,
            Ok(ApplyOutcome::Done(change)) => change,
        };
        if self
            .settle_stale_event(folder_id, rel, change.is_directory, gated_epoch)
            .await
        {
            // The row it queued left the queue again.
            self.emit_queue_stats().await;
            return WatchApply::Ignored;
        }
        self.wake();
        self.note_local_file_event(&ev, change);
        self.emit_queue_stats().await;
        WatchApply::Changed
    }

    /// The end of a watcher event a directory expansion resolved. The
    /// expansion walked the folder with the ignorer of its own moment, so a
    /// pattern edit since `gated_epoch` is caught up over the whole folder
    /// ([`Self::cleanup_ignored`]) before anything it moved is sent.
    async fn finish_expansion(&self, folder_id: &str, gated_epoch: u64) -> WatchApply {
        if self.ignorer_moved_since(folder_id, gated_epoch) {
            self.cleanup_ignored(folder_id).await;
        }
        self.wake();
        self.emit_queue_stats().await;
        WatchApply::Changed
    }

    /// Record and publish a `file:event` for a just-applied local watcher
    /// change (the activity feed); skipped when no bus is wired. The DB insert
    /// is fire-and-forget, so it adds no latency to the watcher path. Remote
    /// changes are recorded through [`record_and_publish_file_event`].
    fn note_local_file_event(&self, ev: &WatchEvent, change: LocalChange) {
        if self.bus.is_none() {
            return;
        }
        let (folder_id, rel) = match ev {
            WatchEvent::Created { folder_id, rel }
            | WatchEvent::Modified { folder_id, rel }
            | WatchEvent::Deleted { folder_id, rel }
            | WatchEvent::Renamed { folder_id, rel } => (folder_id, rel),
        };
        if self.defers_local_activity(folder_id, change.event_type) {
            return;
        }
        // Kind and type come from the apply, the size from disk (0 for a
        // directory or a gone path).
        let file_size = if change.is_directory {
            0
        } else {
            self.root_of(folder_id)
                .and_then(|root| std::fs::metadata(root.join(rel_to_native(rel))).ok())
                .map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX))
        };
        let new_ev = crate::db::file_events::NewFileEvent {
            event_id: uuid::Uuid::new_v4().to_string(),
            relative_path: rel.clone(),
            old_path: change.old_path.unwrap_or_default(),
            sync_folder: folder_id.clone(),
            event_type: change.event_type,
            file_size,
            is_directory: change.is_directory,
            from_device: String::new(),
        };
        // Live event: immediate, non-blocking.
        self.emit(EventKind::FileEvent, file_event_payload(&new_ev));
        // Durable ring: off the apply path so the watcher never waits on the DB.
        let db = self.db.clone();
        let engine = self.clone();
        let folder = folder_id.clone();
        tokio::spawn(async move {
            // Claimed inside the task (see `emit_scan_file_events`): the task
            // is the dispatcher, so it is the task a teardown must wait for.
            let Some(_claim) = engine.claim_work(&folder) else {
                return;
            };
            if let Err(e) = db.record_event(new_ev).await {
                tracing::debug!(error = %e, "record file_event failed (non-fatal)");
            }
        });
    }

    /// Expand a directory-level rename or delete into per-child renames by
    /// identity (or tombstones). Returns `true` if the event was a directory
    /// case the expansion handled, so the per-file paths must not also run.
    async fn try_expand_directory_event(&self, folder_id: &str, old_prefix: &str) -> bool {
        let Some(root) = self.root_of(folder_id) else {
            return false;
        };
        // A directory trigger needs tracked rows strictly under `old_prefix/`.
        match self
            .db
            .has_rows_under_prefix(folder_id.to_owned(), old_prefix.to_owned())
            .await
        {
            Ok(true) => {}
            Ok(false) => return false,
            Err(e) => {
                tracing::warn!(folder = %folder_id, prefix = %old_prefix, error = %e, "dir-rename expand: has_rows_under_prefix failed");
                return false;
            }
        }
        // The old directory must be gone from disk. Case-exact: a case-only
        // rename leaves a case variant answering the plain probe.
        if exists_case_exact(&root, old_prefix) {
            return false;
        }

        // `true` whatever the expansion concluded: an unresolved destination
        // must not fall through to `apply_rename`, which would tombstone it.
        let fate = self
            .reconcile_directory_prefix(folder_id, &root, old_prefix)
            .await;
        self.note_directory_fate(folder_id, old_prefix, &fate);
        true
    }

    /// Record the Activity row of what an expansion did with the directory at
    /// `old_prefix` ([`DirectoryFate::activity`]). The callers that move a
    /// directory by its file ID record their own row instead.
    fn note_directory_fate(&self, folder_id: &str, old_prefix: &str, fate: &DirectoryFate) {
        let Some((rel, change)) = fate.activity(old_prefix) else {
            return;
        };
        let folder_id = folder_id.to_owned();
        let ev = if change.event_type == FileEventType::Deleted {
            WatchEvent::Deleted { folder_id, rel }
        } else {
            WatchEvent::Renamed { folder_id, rel }
        };
        self.note_local_file_event(&ev, change);
    }

    /// Rewrite a vanished directory subtree `old_prefix/` to its new on-disk
    /// prefix, preserving identity; the destination is resolved from the
    /// visible children ([`resolve_move_destination`]). No destination
    /// tombstones the subtree; an ambiguous one writes nothing and rescans the
    /// folder. Answers what became of the directory ([`DirectoryFate`]).
    async fn reconcile_directory_prefix(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        old_prefix: &str,
    ) -> DirectoryFate {
        let _guard = self.dir_reconcile_lock.lock().await;

        // Walk with the effective ignorer, so an ignored file never votes.
        let (disk, walked) = self.walk_folder(folder_id, root).await;
        // A directory the walk could not see into is not known to be gone.
        if walked.blind.covers(old_prefix) {
            tracing::warn!(folder = %folder_id, prefix = %old_prefix, "dir-rename expand: the walk could not see where the directory was; leaving its rows in place");
            return DirectoryFate::Unresolved;
        }
        // `list_folder_nodes` carries the plaintext hash the resolution matches.
        let tracked = match self.db.list_folder_nodes(folder_id.to_owned()).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(folder = %folder_id, error = %e, "dir-rename expand: list_folder_nodes failed");
                return DirectoryFate::Unresolved;
            }
        };
        let prefix_slash = format!("{old_prefix}/");
        let children = subtree_children(&tracked, &prefix_slash);
        // The directory's own node, found again by its file ID: where it went,
        // whatever its contents say, and the only evidence an empty one has.
        let identified = tracked
            .iter()
            .find(|r| r.relative_path == old_prefix && r.is_directory)
            .and_then(|r| r.file_id.as_ref())
            .and_then(|id| find_moved_directory(&disk, old_prefix, id));
        if children.is_empty() && identified.is_none() {
            return DirectoryFate::Unresolved;
        }

        let tracked_paths: std::collections::HashSet<&str> =
            tracked.iter().map(|r| r.relative_path.as_str()).collect();
        // Where the subtree went, and how strong the evidence is.
        let destination = identified.map_or_else(
            || resolve_move_destination(&disk, &tracked_paths, old_prefix, &children),
            |prefix| MoveDestination::Moved {
                prefix,
                evidence: Evidence::Identified,
            },
        );
        let (new_prefix, evidence) = match destination {
            MoveDestination::Moved { prefix, evidence } => (Some(prefix), evidence),
            MoveDestination::Deleted => (None, Evidence::Proved),
            MoveDestination::Ambiguous(tied) => {
                self.rescan_ambiguous_rename(folder_id, old_prefix, &tied, children.len());
                return DirectoryFate::Unresolved;
            }
        };

        let dir_row = tracked.iter().find(|r| r.relative_path == old_prefix);
        let dir_outcome = self
            .move_expanded_directory(
                folder_id,
                root,
                old_prefix,
                dir_row,
                new_prefix.as_deref(),
                evidence,
            )
            .await;
        let write = ChildWrite::under(dir_row, new_prefix.as_deref(), dir_outcome);
        let nodes = NodeIndex::new(&disk, &tracked);
        let tally = self
            .move_subtree_children(
                folder_id,
                root,
                &prefix_slash,
                new_prefix.as_deref(),
                evidence,
                write,
                &children,
                &nodes,
            )
            .await;
        if write == ChildWrite::CarriedByFolder
            && let Some(np) = &new_prefix
        {
            self.carry_ignored_rows(folder_id, root, &prefix_slash, np, &tracked)
                .await;
        }
        // The four counts sum to `children`; `dir` is the directory row's own.
        tracing::info!(
            folder = %folder_id,
            old_prefix = %old_prefix,
            new_prefix = ?new_prefix,
            evidence = %evidence.as_str(),
            children = children.len(),
            moved = tally.moved,
            adopted = tally.adopted,
            tombstoned = tally.tombstoned,
            blocked = tally.blocked,
            dir = %dir_outcome.as_str(),
            "expanded directory rename"
        );
        if tally.blocked > 0 || dir_outcome == ChildOutcome::Blocked {
            // No further event comes for a row the expansion could not place.
            self.request_rescan(
                folder_id,
                crate::metrics::WatchRescanReason::DirRenameUnresolved,
            );
        }
        DirectoryFate::of(new_prefix, &tally, dir_outcome)
    }

    /// Move the renamed or deleted directory itself (`old_prefix`, row
    /// `dir_row`) before its children, so they know whether its rename carries
    /// them. A directory the patterns skip is never moved or deleted itself.
    async fn move_expanded_directory(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        old_prefix: &str,
        dir_row: Option<&crate::db::tracked_files::LedgerNode>,
        new_prefix: Option<&str>,
        evidence: Evidence,
    ) -> ChildOutcome {
        if dir_row.map_or_else(
            || self.verdict(folder_id, old_prefix, true).is_ignored(),
            |r| r.status == syncden_ipc_contract::files::FileStatus::Ignored,
        ) {
            return ChildOutcome::Untracked;
        }
        match new_prefix {
            // It moved: a path-only repoint by identity, displacing any young
            // row the watcher already tracked at the destination.
            Some(np) if !np.is_empty() && !self.verdict(folder_id, np, true).is_ignored() => {
                self.move_dir_child(
                    folder_id,
                    root,
                    old_prefix,
                    np,
                    evidence,
                    ChildWrite::OwnRename,
                )
                .await
            }
            // Deleted, moved to the folder root, or moved under a skipped
            // directory: the directory itself left what syncs, so tombstone it.
            _ => {
                self.tombstone_row(folder_id, old_prefix, "dir itself")
                    .await
            }
        }
    }

    /// Apply the resolved destination to every tracked child of the vanished
    /// subtree (a path-only repoint, or a tombstone when there is no
    /// destination or the new path is skipped) and answer what happened to
    /// each. `write` says whether the directory's rename carries a child.
    #[expect(
        clippy::too_many_arguments,
        reason = "the expansion's one resolved answer, passed down whole"
    )]
    async fn move_subtree_children(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        prefix_slash: &str,
        new_prefix: Option<&str>,
        evidence: Evidence,
        write: ChildWrite,
        children: &[&crate::db::tracked_files::LedgerNode],
        nodes: &NodeIndex<'_>,
    ) -> ChildTally {
        let mut tally = ChildTally::default();
        for child in children {
            let suffix = child
                .relative_path
                .strip_prefix(prefix_slash)
                .unwrap_or(&child.relative_path);
            let new_rel = new_prefix.map(|np| {
                if np.is_empty() {
                    suffix.to_owned()
                } else {
                    format!("{np}/{suffix}")
                }
            });
            let evidence = match nodes.child_node(child, new_rel.as_deref()) {
                ChildNode::Here => Evidence::Identified,
                ChildNode::Unknown => evidence,
                ChildNode::Elsewhere(at) => {
                    tracing::debug!(folder = %folder_id, path = %child.relative_path, at = %at, "dir-rename expand: the child's own node is elsewhere; leaving it for its own event");
                    tally.record(ChildOutcome::Blocked);
                    continue;
                }
                ChildNode::Stranger => {
                    tracing::warn!(folder = %folder_id, path = %child.relative_path, to = ?new_rel, "dir-rename expand: the child's new path holds a node another row recorded; leaving the row in place");
                    tally.record(ChildOutcome::Blocked);
                    continue;
                }
            };
            // A child moved to a path the patterns skip left what syncs, as a
            // file renamed into an ignored name does: it goes like a deleted one.
            let Some(new_rel) = new_rel.filter(|rel| {
                !self
                    .verdict(folder_id, rel, child.is_directory)
                    .is_ignored()
            }) else {
                tally.record(
                    self.tombstone_row(folder_id, &child.relative_path, "child")
                        .await,
                );
                continue;
            };
            let outcome = if child.is_directory {
                self.move_dir_child(
                    folder_id,
                    root,
                    &child.relative_path,
                    &new_rel,
                    evidence,
                    write,
                )
                .await
            } else {
                self.move_child(
                    folder_id,
                    root,
                    &child.relative_path,
                    &new_rel,
                    &child.file_hash,
                    evidence,
                    write,
                )
                .await
            };
            tally.record(outcome);
        }
        tally
    }

    /// Carry the ignored rows under a directory its rename carries, path only.
    /// A row whose new path another row holds stays. Rows no pattern matches
    /// at the new prefix are then tracked again.
    async fn carry_ignored_rows(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        prefix_slash: &str,
        new_prefix: &str,
        tracked: &[crate::db::tracked_files::LedgerNode],
    ) {
        let ignored = tracked.iter().filter(|r| {
            r.status == syncden_ipc_contract::files::FileStatus::Ignored
                && r.relative_path.starts_with(prefix_slash)
        });
        for row in ignored {
            let suffix = &row.relative_path[prefix_slash.len()..];
            let new_rel = format!("{new_prefix}/{suffix}");
            let new_abs = root.join(rel_to_native(&new_rel));
            let file_id = Volume::of(root).and_then(|v| v.file_id_at(&new_abs));
            match self
                .db
                .repoint_carried_child(
                    folder_id.to_owned(),
                    row.relative_path.clone(),
                    new_rel.clone(),
                    None,
                    file_id,
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    tracing::debug!(folder = %folder_id, from = %row.relative_path, to = %new_rel, "dir-rename expand: an ignored row's new path is taken; leaving it in place");
                }
                Err(e) => {
                    tracing::warn!(folder = %folder_id, from = %row.relative_path, to = %new_rel, error = %e, "dir-rename expand: carrying an ignored row failed");
                }
            }
        }
        self.retrack_unignored(folder_id, Some(new_prefix), RetrackCause::FolderRenamed)
            .await;
    }

    /// A vanished subtree whose destination two prefixes claim equally well:
    /// write nothing and request a folder rescan, since either guess could
    /// delete the user's files on every peer.
    fn rescan_ambiguous_rename(
        &self,
        folder_id: &str,
        old_prefix: &str,
        tied: &[String],
        children: usize,
    ) {
        tracing::warn!(
            folder = %folder_id,
            old_prefix = %old_prefix,
            tied = %tied.join(", "),
            children,
            "dir-rename expand: the vanished directory's destination is ambiguous; leaving every row in place and rescanning the folder"
        );
        self.request_rescan(
            folder_id,
            crate::metrics::WatchRescanReason::DirRenameUnresolved,
        );
    }

    /// Tombstone one row of an expanded subtree through the net-zero op
    /// (`delete_watched`), so a row the relay never saw is dropped and an
    /// announced one flips to `pending_delete`. `what` names the row's part in
    /// the tree for the failure log.
    async fn tombstone_row(&self, folder_id: &str, rel: &str, what: &str) -> ChildOutcome {
        if let Err(e) = self
            .db
            .delete_watched(folder_id.to_owned(), rel.to_owned())
            .await
        {
            tracing::warn!(folder = %folder_id, path = %rel, what = %what, error = %e, "dir-rename expand: delete_watched failed");
            return ChildOutcome::Blocked;
        }
        ChildOutcome::Tombstoned
    }

    /// Move one file child row `old_rel -> new_rel` preserving identity, after
    /// re-probing the destination. Matching bytes are a move; under an
    /// [`Evidence::Proved`] prefix different bytes are adopted and an empty
    /// destination tombstones the row; anything else is refused. A child its
    /// directory's rename carries
    /// ([`ChildWrite::CarriedByFolder`]) is repointed by path alone.
    #[expect(
        clippy::too_many_arguments,
        reason = "one child's move as the expansion resolved it, passed down whole"
    )]
    async fn move_child(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        old_rel: &str,
        new_rel: &str,
        expect_hash: &str,
        evidence: Evidence,
        write: ChildWrite,
    ) -> ChildOutcome {
        if new_rel == old_rel {
            return ChildOutcome::Moved;
        }
        let new_abs = root.join(rel_to_native(new_rel));
        let (hash, size, mtime) = match probe_destination(&new_abs, false) {
            Destination::Present { hash, size, mtime } => (hash, size, mtime),
            Destination::Absent => {
                return self
                    .absent_destination(folder_id, old_rel, new_rel, evidence, false)
                    .await;
            }
            Destination::Unusable(why) => {
                tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, reason = %why, "dir-rename expand: the moved file's destination cannot be read as a file; leaving the row in place");
                return ChildOutcome::Blocked;
            }
        };
        let outcome = if hash == expect_hash {
            ChildOutcome::Moved
        } else if evidence.is_proof() {
            ChildOutcome::Adopted
        } else {
            tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, "dir-rename expand: the destination holds different bytes and the prefix is not proved by content; leaving the row in place");
            return ChildOutcome::Blocked;
        };
        let file_id = Volume::of(root).and_then(|v| v.file_id_at(&new_abs));
        if write == ChildWrite::CarriedByFolder {
            let edit = (outcome == ChildOutcome::Adopted).then(|| (hash.clone(), size, mtime));
            match self
                .db
                .repoint_carried_child(
                    folder_id.to_owned(),
                    old_rel.to_owned(),
                    new_rel.to_owned(),
                    edit,
                    file_id.clone(),
                )
                .await
            {
                Ok(true) => {
                    tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, outcome = outcome.as_str(), "dir-rename expand: carried child with its directory");
                    return outcome;
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, error = %e, "dir-rename expand: repoint_carried_child failed");
                    return ChildOutcome::Blocked;
                }
            }
        }
        if let Err(e) = self
            .db
            .rename_watched(
                folder_id.to_owned(),
                old_rel.to_owned(),
                new_rel.to_owned(),
                hash,
                size,
                mtime,
                file_id,
            )
            .await
        {
            tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, error = %e, "dir-rename expand: rename_watched failed");
            return ChildOutcome::Blocked;
        }
        tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, outcome = outcome.as_str(), "dir-rename expand: moved child by identity");
        outcome
    }

    /// Move one directory row `old_rel -> new_rel` preserving identity, as
    /// [`Self::move_child`] does a file: a directory at the destination is a
    /// move, anything else there is refused and the row stays. No row at
    /// `old_rel` answers `Blocked`.
    async fn move_dir_child(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        old_rel: &str,
        new_rel: &str,
        evidence: Evidence,
        write: ChildWrite,
    ) -> ChildOutcome {
        if new_rel == old_rel {
            return ChildOutcome::Moved;
        }
        let new_abs = root.join(rel_to_native(new_rel));
        let mtime = match probe_destination(&new_abs, true) {
            Destination::Present { mtime, .. } => mtime,
            Destination::Absent => {
                return self
                    .absent_destination(folder_id, old_rel, new_rel, evidence, true)
                    .await;
            }
            Destination::Unusable(why) => {
                tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, reason = %why, "dir-rename expand: the moved directory's destination is not a directory; leaving the row in place");
                return ChildOutcome::Blocked;
            }
        };
        let file_id = Volume::of(root).and_then(|v| v.file_id_at(&new_abs));
        if write == ChildWrite::CarriedByFolder {
            match self
                .db
                .repoint_carried_child(
                    folder_id.to_owned(),
                    old_rel.to_owned(),
                    new_rel.to_owned(),
                    None,
                    file_id.clone(),
                )
                .await
            {
                Ok(true) => {
                    tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, "dir-rename expand: carried dir with its parent");
                    return ChildOutcome::Moved;
                }
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, error = %e, "dir-rename expand: repoint_carried_child failed");
                    return ChildOutcome::Blocked;
                }
            }
        }
        match self
            .db
            .rename_watched_dir(
                folder_id.to_owned(),
                old_rel.to_owned(),
                new_rel.to_owned(),
                mtime,
                file_id,
            )
            .await
        {
            Ok(crate::db::tracked_files::DirRepoint::NoSource) => {
                tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, "dir-rename expand: no row holds the moved dir");
                ChildOutcome::Blocked
            }
            // Info level: this repoint leaves a second identity to retract.
            Ok(outcome @ crate::db::tracked_files::DirRepoint::MovedTombstoningYoungRow) => {
                tracing::info!(folder = %folder_id, from = %old_rel, to = %new_rel, outcome = outcome.as_str(), "dir-rename expand: moved dir by identity");
                ChildOutcome::Moved
            }
            Ok(outcome) => {
                tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, outcome = outcome.as_str(), "dir-rename expand: moved dir by identity");
                ChildOutcome::Moved
            }
            Err(e) => {
                tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, error = %e, "dir-rename expand: rename_watched_dir failed");
                ChildOutcome::Blocked
            }
        }
    }

    /// The answer for a node whose place in the moved tree is empty: under a
    /// proved destination it is tombstoned, otherwise the row stays and the
    /// answer is `Blocked`.
    async fn absent_destination(
        &self,
        folder_id: &str,
        old_rel: &str,
        new_rel: &str,
        evidence: Evidence,
        is_dir: bool,
    ) -> ChildOutcome {
        if evidence.is_proof() {
            tracing::debug!(folder = %folder_id, from = %old_rel, to = %new_rel, is_dir, "dir-rename expand: the moved tree does not hold this node; tombstoning it");
            return self
                .tombstone_row(folder_id, old_rel, "vanished child")
                .await;
        }
        tracing::warn!(folder = %folder_id, from = %old_rel, to = %new_rel, is_dir, "dir-rename expand: destination not on disk and the prefix is not proved by content; leaving the row in place");
        ChildOutcome::Blocked
    }

    /// A directory at `rel`: track it as an entity of its own (empty hash, zero
    /// size), so an empty directory reaches peers too. A directory the ledger
    /// holds elsewhere and that moved here ([`Self::moved_source`]) moves with
    /// its identity instead.
    async fn apply_directory_upsert(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        rel: &str,
        meta: &std::fs::Metadata,
        file_id: Option<FileId>,
    ) -> Result<ApplyOutcome, SyncError> {
        self.move_directory_moved_in(folder_id, root, rel).await?;
        let known = self
            .db
            .has_tracked_row(folder_id.to_owned(), rel.to_owned())
            .await?;
        let outcome = if !known
            && let Some(source) = self
                .moved_source(folder_id, root, rel, file_id.as_ref(), true)
                .await?
            && self.move_directory(folder_id, root, &source, rel).await
        {
            ApplyOutcome::Done(LocalChange {
                is_directory: true,
                ..LocalChange::renamed_from(source)
            })
        } else {
            let mtime = meta
                .modified()
                .map_or(0, crate::db::time::system_time_to_nanos);
            let transition = self
                .db
                .upsert_watched(
                    folder_id.to_owned(),
                    rel.to_owned(),
                    String::new(),
                    0,
                    mtime,
                    true,
                    file_id,
                )
                .await?;
            outcome_of(transition, true)
        };
        Ok(outcome)
    }

    /// Move the tracked directory `source` to `rel`, where its node now is,
    /// keeping its identity: with the directory-rename expansion when rows are
    /// tracked under it (they move with it), as one repoint when it is empty.
    /// Answers whether the directory's row now names `rel`.
    async fn move_directory(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        source: &str,
        rel: &str,
    ) -> bool {
        let populated = self
            .db
            .has_rows_under_prefix(folder_id.to_owned(), source.to_owned())
            .await
            .unwrap_or(false);
        let moved = if populated {
            self.reconcile_directory_prefix(folder_id, root, source)
                .await
                .moved()
        } else {
            self.move_dir_child(
                folder_id,
                root,
                source,
                rel,
                Evidence::Identified,
                ChildWrite::OwnRename,
            )
            .await
                == ChildOutcome::Moved
        };
        if moved {
            tracing::debug!(folder = %folder_id, from = %source, to = %rel, "watcher: directory moved by file id, identity kept");
        }
        moved
    }

    /// Move the tracked directory a node at `rel` came in with, before the node
    /// is paired on its own, so the directory's move still carries it. Applied
    /// as the directory's own event would be (feed row and upload wake). Only
    /// by file ID.
    async fn move_directory_moved_in(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        rel: &str,
    ) -> Result<(), SyncError> {
        let Some(volume) = Volume::of(root) else {
            return Ok(());
        };
        // A node the ledger holds, or one whose own directory it holds, came
        // in with no directory still to pair.
        let Some((parent, _)) = rel.rsplit_once('/') else {
            return Ok(());
        };
        for path in [rel, parent] {
            if self
                .db
                .has_tracked_row(folder_id.to_owned(), path.to_owned())
                .await?
            {
                return Ok(());
            }
        }
        for (end, _) in rel.match_indices('/') {
            let destination = &rel[..end];
            if self
                .db
                .has_tracked_row(folder_id.to_owned(), destination.to_owned())
                .await?
            {
                continue;
            }
            let abs = root.join(rel_to_native(destination));
            let Ok(Stat { meta, file_id, .. }) = file_id::lstat(Some(volume), &abs) else {
                return Ok(());
            };
            if !meta.is_dir() {
                return Ok(());
            }
            if let Some(source) = self
                .moved_source(folder_id, root, destination, file_id.as_ref(), true)
                .await?
                && self
                    .move_directory(folder_id, root, &source, destination)
                    .await
            {
                self.wake();
                self.note_local_file_event(
                    &WatchEvent::Renamed {
                        folder_id: folder_id.to_owned(),
                        rel: destination.to_owned(),
                    },
                    LocalChange {
                        is_directory: true,
                        ..LocalChange::renamed_from(source)
                    },
                );
                return Ok(());
            }
        }
        Ok(())
    }

    /// The tracked row a node that appeared at `rel` was moved from: the one
    /// row of the same kind that recorded the same node
    /// ([`FileId::names_same_node`]), was placed on this disk
    /// ([`node_was_placed`]) and whose own path is gone. `None` when no row or
    /// more than one row qualifies.
    async fn moved_source(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        rel: &str,
        file_id: Option<&FileId>,
        is_dir: bool,
    ) -> Result<Option<String>, SyncError> {
        let Some(live) = file_id else {
            return Ok(None);
        };
        let rows = self
            .db
            .rows_holding_file_id(folder_id.to_owned(), live.number().to_vec(), rel.to_owned())
            .await?;
        let mut sources = rows.into_iter().filter(|row| {
            row.is_directory == is_dir
                && node_was_placed(row.status, row.is_directory, &row.file_hash)
                && live.names_same_node(&row.file_id)
                && !exists_case_exact(root, &row.relative_path)
        });
        let first = sources.next();
        if sources.next().is_some() {
            tracing::debug!(folder = %folder_id, path = %rel, "watcher: more than one row recorded this node; not pairing by file id");
            return Ok(None);
        }
        Ok(first.map(|row| row.relative_path))
    }

    /// Whether the row at `rel` records the length and modification time the
    /// engine's own write left there: that write's settle then already recorded
    /// these bytes, and the file is not read again. Never for a whole-second
    /// mtime, where the bytes decide.
    async fn echo_recorded(
        &self,
        folder_id: &str,
        rel: &str,
        size: i64,
        mtime: i64,
    ) -> Result<bool, SyncError> {
        if mtime % 1_000_000_000 == 0 {
            return Ok(false);
        }
        Ok(self
            .db
            .holds_file_stat(folder_id.to_owned(), rel.to_owned(), size, mtime)
            .await?)
    }

    /// The row a file appearing at `rel` was renamed from, if any: the path
    /// whose row keeps its identity, with the file's current bytes as the
    /// rename's content. Matched by file ID first (only when the ledger holds
    /// nothing at `rel`), then by content with the source path gone from disk.
    async fn rename_source(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        rel: &str,
        hash: &str,
        file_id: Option<&FileId>,
    ) -> Result<Option<String>, SyncError> {
        if !self
            .db
            .has_tracked_row(folder_id.to_owned(), rel.to_owned())
            .await?
            && let Some(src_rel) = self
                .moved_source(folder_id, root, rel, file_id, false)
                .await?
        {
            tracing::debug!(folder = %folder_id, from = %src_rel, to = %rel, "watcher: detected rename by file id, preserving identity");
            return Ok(Some(src_rel));
        }
        let Some((src_rel, _identity)) = self
            .db
            .find_rename_source(folder_id.to_owned(), rel.to_owned(), hash.to_owned())
            .await?
        else {
            return Ok(None);
        };
        // Case-exact: a plain lstat of a case-only rename's source finds the
        // destination itself.
        if exists_case_exact(root, &src_rel) {
            return Ok(None);
        }
        tracing::debug!(folder = %folder_id, from = %src_rel, to = %rel, "watcher: detected rename by content, preserving identity");
        Ok(Some(src_rel))
    }

    /// The other tracked names of the hard-linked file at `rel`: the live rows
    /// that recorded its node and whose paths still name it. Empty for a file
    /// with one name, and on a volume that keeps no file IDs.
    pub(crate) async fn other_names_of(&self, folder_id: &str, rel: &str) -> Vec<String> {
        let Some(root) = self.root_of(folder_id) else {
            return Vec::new();
        };
        let abs = root.join(rel_to_native(rel));
        let Ok(Stat {
            meta,
            file_id: Some(live),
            links,
        }) = file_id::lstat(Volume::of(&root), &abs)
        else {
            return Vec::new();
        };
        if links < 2 || !meta.is_file() {
            return Vec::new();
        }
        let rows = match self
            .db
            .rows_holding_file_id(folder_id.to_owned(), live.number().to_vec(), rel.to_owned())
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(folder = %folder_id, path = %rel, error = %e, "watcher: could not read the other names of a hard-linked file");
                return Vec::new();
            }
        };
        rows.into_iter()
            .filter(|row| {
                !row.is_directory
                    && !matches!(
                        row.status,
                        syncden_ipc_contract::files::FileStatus::PendingDelete
                            | syncden_ipc_contract::files::FileStatus::Ignored
                    )
                    && live.names_same_node(&row.file_id)
                    && exists_case_exact(&root, &row.relative_path)
                    && crate::os::rename::names_one_node(
                        &abs,
                        &root.join(rel_to_native(&row.relative_path)),
                    )
            })
            .map(|row| row.relative_path)
            .collect()
    }

    /// Upsert a created/modified path: lstat-first read, hash from disk, upsert
    /// through the writer boundary marking it pending.
    async fn apply_upsert(&self, folder_id: &str, rel: &str) -> Result<ApplyOutcome, SyncError> {
        let Some(root) = self.root_of(folder_id) else {
            return Ok(ApplyOutcome::Skipped);
        };
        let abs = root.join(rel_to_native(rel));
        let volume = Volume::of(&root);
        // Lstat-first: skip symlinks + a vanished file (a create then delete).
        // `Err` => gone already; a follow-up delete event will converge it.
        let Ok(Stat { meta, file_id, .. }) = file_id::lstat(volume, &abs) else {
            return Ok(ApplyOutcome::Skipped);
        };
        if meta.file_type().is_symlink() {
            return Ok(ApplyOutcome::Skipped); // symlinks are not synced (scanner skips them too)
        }
        if meta.is_dir() {
            return self
                .apply_directory_upsert(folder_id, &root, rel, &meta, file_id)
                .await;
        }
        if !meta.is_file() {
            return Ok(ApplyOutcome::Skipped); // sockets, fifos and devices are not syncable content
        }
        let size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        let mtime = meta
            .modified()
            .map_or(0, crate::db::time::system_time_to_nanos);
        // The engine's own echo: the path holds exactly the length and
        // modification time its latest write there left.
        let own_echo = self
            .own_writes
            .left(folder_id, rel, DiskState::from_metadata(&meta));
        if own_echo && self.echo_recorded(folder_id, rel, size, mtime).await? {
            tracing::trace!(folder = %folder_id, path = %rel, "watcher upsert unchanged (the engine's own write, recorded)");
            return Ok(ApplyOutcome::Skipped);
        }
        let hash = match crate::scan::hash::hash_file(&abs) {
            Ok(h) => h,
            // Transiently unreadable (locked by the writing app): retry, not drop.
            Err(e) if is_transient_read_error(&e) => {
                tracing::debug!(folder = %folder_id, path = %rel, error = %e, "watcher: file temporarily unreadable (locked); scheduling retry");
                return Ok(ApplyOutcome::RetryTransient);
            }
            Err(e) => {
                tracing::warn!(path = %rel, error = %e, "watcher: hash failed");
                return Ok(ApplyOutcome::Skipped);
            }
        };
        let file_id = volume.and_then(|v| v.still_at(&abs, file_id));
        // The engine's echo whose row holds these bytes is unchanged. Asked before
        // the rename recoveries, so no other row is taken for its source.
        if own_echo
            && self
                .db
                .holds_content(folder_id.to_owned(), rel.to_owned(), hash.clone(), size)
                .await?
        {
            tracing::trace!(folder = %folder_id, path = %rel, "watcher upsert unchanged (the row holds these bytes)");
            return Ok(ApplyOutcome::Skipped);
        }

        // The node at `rel` then settles as any tracked path's change does.
        self.move_directory_moved_in(folder_id, &root, rel).await?;

        if let Some(src_rel) = self
            .rename_source(folder_id, &root, rel, &hash, file_id.as_ref())
            .await?
        {
            self.db
                .rename_watched(
                    folder_id.to_owned(),
                    src_rel.clone(),
                    rel.to_owned(),
                    hash,
                    size,
                    mtime,
                    file_id,
                )
                .await?;
            return Ok(ApplyOutcome::Done(LocalChange::renamed_from(src_rel)));
        }

        // Rename-then-edit recovery: an edited file under a renamed directory
        // keeps the moved child's identity.
        if self
            .try_adopt_renamed_dir_child(folder_id, &root, rel)
            .await
        {
            // The moved child kept its identity and changed content: an edit.
            return Ok(ApplyOutcome::Done(LocalChange::new(
                FileEventType::Modified,
                false,
            )));
        }

        let transition = self
            .db
            .upsert_watched(
                folder_id.to_owned(),
                rel.to_owned(),
                hash,
                size,
                mtime,
                false,
                file_id,
            )
            .await?;
        Ok(outcome_of(transition, false))
    }

    /// If `rel` is the destination of a vanished directory subtree (a tracked
    /// row at `old_prefix/suffix` whose `old_prefix` is gone from disk), run the
    /// directory-rename expansion for that prefix. Returns whether a destination
    /// was resolved; on `false`, also when `rel` is already tracked, the caller
    /// upserts `rel` as usual.
    async fn try_adopt_renamed_dir_child(
        &self,
        folder_id: &str,
        root: &std::path::Path,
        rel: &str,
    ) -> bool {
        let Ok(tracked) = self.db.list_folder_nodes(folder_id.to_owned()).await else {
            return false;
        };
        // Find the vanished tracked row sharing the longest path suffix with
        // `rel` whose implied old directory prefix is gone from disk.
        let mut best: Option<(usize, String)> = None; // (shared segments, old_prefix)
        for row in &tracked {
            if row.relative_path == rel {
                return false; // already tracked at this path, not a fresh child
            }
            let n = shared_suffix_segments(&row.relative_path, rel);
            // A strict sub-path suffix, so an old prefix exists to expand.
            let row_segments = row.relative_path.split('/').count();
            if n == 0 || n >= row_segments {
                continue;
            }
            // old_prefix = row.relative_path with the last `n` shared segments removed.
            let Some(old_prefix) = strip_last_segments(&row.relative_path, n) else {
                continue;
            };
            // The old directory must be gone from disk, case-exactly.
            if exists_case_exact(root, &old_prefix) {
                continue;
            }
            if best.as_ref().is_none_or(|(bn, _)| n > *bn) {
                best = Some((n, old_prefix));
            }
        }
        let Some((_, old_prefix)) = best else {
            return false;
        };
        let fate = self
            .reconcile_directory_prefix(folder_id, root, &old_prefix)
            .await;
        self.note_directory_fate(folder_id, &old_prefix, &fate);
        fate.moved()
    }

    /// Apply a watcher delete through `delete_watched`: a row that never
    /// reached the relay is dropped, a synced one flips to `pending_delete`.
    /// A path recreated since the event is skipped.
    async fn apply_delete(&self, folder_id: &str, rel: &str) -> Result<ApplyOutcome, SyncError> {
        if let Some(root) = self.root_of(folder_id) {
            // Case-exact, so a case-only rename still tombstones the old casing.
            if exists_case_exact(&root, rel) {
                tracing::trace!(folder = %folder_id, path = %rel, "watcher delete skipped (path recreated)");
                return Ok(ApplyOutcome::Skipped);
            }
        }
        // A delete of a path the ledger never held (a mirrored delete's late
        // echo, an untracked scratch file) or already tombstoned changes nothing.
        Ok(self
            .db
            .delete_watched(folder_id.to_owned(), rel.to_owned())
            .await?
            .map_or(ApplyOutcome::Skipped, |is_directory| {
                ApplyOutcome::Done(LocalChange::new(FileEventType::Deleted, is_directory))
            }))
    }

    /// Apply a watcher rename event, which carries no source path. A path that
    /// exists is the "to" half and goes through the create path's rename
    /// recoveries; a path that is gone is the "from" half and is deleted.
    async fn apply_rename(&self, folder_id: &str, rel: &str) -> Result<ApplyOutcome, SyncError> {
        let Some(root) = self.root_of(folder_id) else {
            return Ok(ApplyOutcome::Skipped);
        };

        // The "from" half. Case-exact: after a case-only rename the old casing
        // is gone even though a plain probe still finds the renamed file.
        if !exists_case_exact(&root, rel) {
            let dropped = self
                .db
                .delete_watched(folder_id.to_owned(), rel.to_owned())
                .await?;
            // A deletion at this path; the to-half records the rename.
            return Ok(dropped.map_or(ApplyOutcome::Skipped, |is_directory| {
                ApplyOutcome::Done(LocalChange::new(FileEventType::Deleted, is_directory))
            }));
        }

        // The "to" half: the create path runs the rename-source recoveries.
        self.apply_upsert(folder_id, rel).await
    }
}

/// How well a resolved destination prefix is evidenced. `Proved`: a child's
/// recorded bytes were found under it. `Identified`: the directory's own node
/// was found there by file ID. `Inferred`: only a node of the right name and
/// kind is there, which proves nothing about any single child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Evidence {
    Proved,
    Identified,
    Inferred,
}

impl Evidence {
    /// The spelling for the expansion's summary line.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Proved => "content",
            Self::Identified => "file_id",
            Self::Inferred => "names",
        }
    }

    /// Whether the destination is the moved tree itself, so a child holding
    /// other bytes there is that child edited and a child missing there is
    /// gone.
    const fn is_proof(self) -> bool {
        matches!(self, Self::Proved | Self::Identified)
    }
}

/// Where a vanished subtree went.
#[derive(Debug, Clone, PartialEq, Eq)]
enum MoveDestination {
    /// It moved to `prefix` (the empty string = the folder root).
    Moved { prefix: String, evidence: Evidence },
    /// Two or more prefixes are equally well evidenced, sorted.
    Ambiguous(Vec<String>),
    /// No child's basename is anywhere outside `old_prefix/`: the directory was
    /// deleted, not moved.
    Deleted,
}

/// The rows under `prefix_slash` that move or die with the tree: neither
/// tombstones nor ignored rows.
fn subtree_children<'a>(
    tracked: &'a [crate::db::tracked_files::LedgerNode],
    prefix_slash: &str,
) -> Vec<&'a crate::db::tracked_files::LedgerNode> {
    tracked
        .iter()
        .filter(|r| {
            r.relative_path.starts_with(prefix_slash)
                && !matches!(
                    r.status,
                    syncden_ipc_contract::files::FileStatus::PendingDelete
                        | syncden_ipc_contract::files::FileStatus::Ignored
                )
        })
        .collect()
}

/// The path the directory that was at `old_prefix` is at now: the one walked
/// directory, outside the vanished subtree, holding the node its row recorded
/// (`id`). `None` when the walk holds none, or more than one.
fn find_moved_directory(
    disk: &[crate::scan::scanner::ScanRow],
    old_prefix: &str,
    id: &FileId,
) -> Option<String> {
    let old_prefix_slash = format!("{old_prefix}/");
    let mut found = disk.iter().filter(|row| {
        row.is_directory
            && row.relative_path != old_prefix
            && !row.relative_path.starts_with(&old_prefix_slash)
            && row
                .file_id
                .as_ref()
                .is_some_and(|live| live.names_same_node(id))
    });
    let first = found.next()?;
    found.next().is_none().then(|| first.relative_path.clone())
}

/// What a child of an expanded subtree is, asked of the file IDs
/// ([`NodeIndex::child_node`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ChildNode {
    /// Its own node is at its new path: this child, moved, whatever it holds.
    Here,
    /// Its own node is at this other path: it went somewhere else.
    Elsewhere(String),
    /// Its new path holds a node another row recorded: someone else's file.
    Stranger,
    /// The IDs say nothing (none recorded, or its node is gone): the prefix's
    /// evidence decides.
    Unknown,
}

/// The walk's nodes and the ledger's rows, indexed by the node number each
/// file ID holds, so every child of an expansion is checked in constant time.
struct NodeIndex<'a> {
    on_disk: HashMap<&'a [u8], Vec<&'a crate::scan::scanner::ScanRow>>,
    at_path: HashMap<&'a str, &'a crate::scan::scanner::ScanRow>,
    recorded: HashMap<&'a [u8], Vec<&'a crate::db::tracked_files::LedgerNode>>,
}

impl<'a> NodeIndex<'a> {
    fn new(
        disk: &'a [crate::scan::scanner::ScanRow],
        tracked: &'a [crate::db::tracked_files::LedgerNode],
    ) -> Self {
        let mut on_disk: HashMap<&[u8], Vec<_>> = HashMap::new();
        let mut at_path = HashMap::new();
        for row in disk {
            if let Some(id) = &row.file_id {
                on_disk.entry(id.number()).or_default().push(row);
                at_path.insert(row.relative_path.as_str(), row);
            }
        }
        let mut recorded: HashMap<&[u8], Vec<_>> = HashMap::new();
        for node in tracked {
            if let Some(id) = &node.file_id {
                recorded.entry(id.number()).or_default().push(node);
            }
        }
        Self {
            on_disk,
            at_path,
            recorded,
        }
    }

    /// What `child` is, given the path `new_rel` the expansion would move it
    /// to (`None` for a deleted subtree). A hard-linked file's node is at each
    /// of its names: it is `Here` when one of them is `new_rel`, and
    /// `Elsewhere` only when its one name is another path.
    fn child_node(
        &self,
        child: &crate::db::tracked_files::LedgerNode,
        new_rel: Option<&str>,
    ) -> ChildNode {
        if let Some(stored) = &child.file_id {
            let found: Vec<_> = self
                .on_disk
                .get(stored.number())
                .into_iter()
                .flatten()
                .filter(|row| {
                    row.is_directory == child.is_directory
                        && row
                            .file_id
                            .as_ref()
                            .is_some_and(|live| live.names_same_node(stored))
                })
                .collect();
            if found
                .iter()
                .any(|row| Some(row.relative_path.as_str()) == new_rel)
            {
                return ChildNode::Here;
            }
            if let [row] = found.as_slice() {
                return ChildNode::Elsewhere(row.relative_path.clone());
            }
        }
        let stranger = new_rel
            .and_then(|rel| self.at_path.get(rel))
            .and_then(|row| row.file_id.as_ref())
            .is_some_and(|live| {
                self.recorded
                    .get(live.number())
                    .into_iter()
                    .flatten()
                    .any(|node| {
                        node.relative_path != child.relative_path
                            && node
                                .file_id
                                .as_ref()
                                .is_some_and(|stored| live.names_same_node(stored))
                    })
            });
        if stranger {
            ChildNode::Stranger
        } else {
            ChildNode::Unknown
        }
    }
}

/// The outermost directory above `rel` that is gone from disk, if its parent
/// is: the directory whose move or delete took `rel` with it. `None` when the
/// parent is still there (or `rel` is at the root).
fn vanished_ancestor(root: &std::path::Path, rel: &str) -> Option<String> {
    let mut outermost = None;
    let mut current = rel;
    while let Some((parent, _)) = current.rsplit_once('/') {
        if exists_case_exact(root, parent) {
            break;
        }
        outermost = Some(parent.to_owned());
        current = parent;
    }
    outermost
}

/// Resolve where the vanished subtree `old_prefix/` went, from its `children`
/// and the current `disk` rows. Each untracked disk path ending in a child's
/// suffix votes for its prefix, by matching content first and by bare
/// existence only when no content matched. The winner needs strictly more votes
/// than every other prefix; a tie is [`MoveDestination::Ambiguous`].
fn resolve_move_destination(
    disk: &[crate::scan::scanner::ScanRow],
    tracked_paths: &std::collections::HashSet<&str>,
    old_prefix: &str,
    children: &[&crate::db::tracked_files::LedgerNode],
) -> MoveDestination {
    let old_prefix_slash = format!("{old_prefix}/");
    let mut by_content: HashMap<String, usize> = HashMap::new();
    let mut by_existence: HashMap<String, usize> = HashMap::new();
    for child in children {
        let Some(suffix) = child.relative_path.strip_prefix(&old_prefix_slash) else {
            continue;
        };
        let suffix_tail = format!("/{suffix}");
        for r in disk {
            if r.relative_path.starts_with(&old_prefix_slash)
                || tracked_paths.contains(r.relative_path.as_str())
                || r.is_directory != child.is_directory
            {
                continue;
            }
            let candidate = if r.relative_path == suffix {
                Some(String::new())
            } else {
                r.relative_path
                    .strip_suffix(&suffix_tail)
                    .map(ToOwned::to_owned)
            };
            let Some(np) = candidate else { continue };
            // An empty hash (a directory, or a row that never held content)
            // votes by existence.
            if !child.file_hash.is_empty() && r.file_hash == child.file_hash {
                *by_content.entry(np).or_insert(0) += 1;
            } else {
                *by_existence.entry(np).or_insert(0) += 1;
            }
        }
    }
    for (votes, evidence) in [
        (&by_content, Evidence::Proved),
        (&by_existence, Evidence::Inferred),
    ] {
        match strict_max_prefix(votes) {
            Some(Ok(prefix)) => return MoveDestination::Moved { prefix, evidence },
            Some(Err(tied)) => return MoveDestination::Ambiguous(tied),
            None => {}
        }
    }
    MoveDestination::Deleted
}

/// The one prefix with strictly more votes than every other (`Some(Ok)`), or the
/// sorted prefixes that tied for the maximum (`Some(Err)`). `None` when nothing
/// voted at all.
fn strict_max_prefix(votes: &HashMap<String, usize>) -> Option<Result<String, Vec<String>>> {
    let best = votes.values().copied().max()?;
    let mut top: Vec<String> = votes
        .iter()
        .filter(|(_, n)| **n == best)
        .map(|(prefix, _)| prefix.clone())
        .collect();
    if top.len() == 1 {
        return Some(Ok(top.remove(0)));
    }
    top.sort();
    Some(Err(top))
}

/// What the expansion did with one row of a moved subtree. Every row ends in
/// exactly one of these, and the summary line counts them all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildOutcome {
    /// The destination holds exactly what the ledger recorded: a path-only
    /// repoint, identity and content unchanged.
    Moved,
    /// The destination holds this child under different bytes (renamed, then
    /// edited). The identity moves and adopts them.
    Adopted,
    /// The moved tree does not hold this node, so it is tombstoned.
    Tombstoned,
    /// Nothing could be concluded. The row is left where it is and the folder
    /// is rescanned.
    Blocked,
    /// The node is not this expansion's to write: a directory the patterns
    /// skip, which has no row or one this device stopped syncing.
    Untracked,
}

impl ChildOutcome {
    /// The spelling for the per-child log line.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::Adopted => "adopted",
            Self::Tombstoned => "tombstoned",
            Self::Blocked => "blocked",
            Self::Untracked => "untracked",
        }
    }
}

/// How the expansion writes a moved row under the directory it expands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChildWrite {
    /// The directory's own rename moves everything under it, so the row
    /// follows by path alone and queues only an edit made on the way.
    CarriedByFolder,
    /// The row is renamed on its own, queued as a rename announce.
    OwnRename,
}

impl ChildWrite {
    /// How the rows under a directory are written once its own row (`dir`)
    /// had `dir_outcome` towards `new_prefix`: carried by the folder only when
    /// it moved to a non-root prefix and
    /// [`LedgerNode::carries_what_is_under_it`] holds.
    ///
    /// [`LedgerNode::carries_what_is_under_it`]: crate::db::tracked_files::LedgerNode::carries_what_is_under_it
    fn under(
        dir: Option<&crate::db::tracked_files::LedgerNode>,
        new_prefix: Option<&str>,
        dir_outcome: ChildOutcome,
    ) -> Self {
        let carries =
            dir.is_some_and(crate::db::tracked_files::LedgerNode::carries_what_is_under_it);
        match (new_prefix, dir_outcome) {
            (Some(np), ChildOutcome::Moved) if !np.is_empty() && carries => Self::CarriedByFolder,
            _ => Self::OwnRename,
        }
    }
}

/// The per-outcome counts of one expansion, for its summary line.
#[derive(Debug, Default, Clone, Copy)]
struct ChildTally {
    moved: usize,
    adopted: usize,
    tombstoned: usize,
    blocked: usize,
}

impl ChildTally {
    fn record(&mut self, outcome: ChildOutcome) {
        let slot = match outcome {
            ChildOutcome::Moved => &mut self.moved,
            ChildOutcome::Adopted => &mut self.adopted,
            ChildOutcome::Tombstoned => &mut self.tombstoned,
            ChildOutcome::Blocked => &mut self.blocked,
            ChildOutcome::Untracked => return,
        };
        *slot += 1;
    }
}

/// What a directory-rename expansion
/// ([`SyncEngine::reconcile_directory_prefix`]) concluded for the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DirectoryFate {
    /// Nothing was written: the walk could not see where the directory was,
    /// nothing was tracked under it, or its destination was ambiguous (the
    /// rescan it asked for settles it).
    Unresolved,
    /// Its rows were rewritten under `to`. `changed` is whether any of them,
    /// or the directory's own row, moved rather than staying blocked.
    Moved { to: String, changed: bool },
    /// It is gone. `changed` is whether any of its rows, or its own row,
    /// came to a tombstone rather than staying blocked.
    Deleted { changed: bool },
}

impl DirectoryFate {
    /// The fate of a directory whose destination was resolved to `new_prefix`
    /// (`None` = deleted), from what its children (`tally`) and its own row
    /// (`dir_outcome`) came to.
    fn of(new_prefix: Option<String>, tally: &ChildTally, dir_outcome: ChildOutcome) -> Self {
        match new_prefix {
            Some(to) => Self::Moved {
                changed: tally.moved + tally.adopted > 0
                    || matches!(dir_outcome, ChildOutcome::Moved | ChildOutcome::Adopted),
                to,
            },
            None => Self::Deleted {
                changed: tally.tombstoned > 0 || dir_outcome == ChildOutcome::Tombstoned,
            },
        }
    }

    /// Whether a destination was resolved and the rows were rewritten.
    const fn moved(&self) -> bool {
        matches!(self, Self::Moved { .. })
    }

    /// The Activity row for the directory that was at `old_prefix`: one row
    /// for the whole tree, as a directory moved by its file ID records, and
    /// none when nothing was written. A tree emptied into the folder root
    /// leaves no directory to rename: the directory itself is deleted.
    fn activity(&self, old_prefix: &str) -> Option<(String, LocalChange)> {
        match self {
            Self::Moved { to, changed: true } if !to.is_empty() => Some((
                to.clone(),
                LocalChange {
                    is_directory: true,
                    ..LocalChange::renamed_from(old_prefix.to_owned())
                },
            )),
            Self::Moved { changed: true, .. } | Self::Deleted { changed: true } => Some((
                old_prefix.to_owned(),
                LocalChange::new(FileEventType::Deleted, true),
            )),
            _ => None,
        }
    }
}

/// What sits at a moved node's destination, in terms of the node's own kind.
enum Destination {
    /// The path is definitively free (`NotFound`).
    Absent,
    /// A node of the wanted kind is there. `hash`/`size` are empty/zero for a
    /// directory, which has no content.
    Present { hash: String, size: i64, mtime: i64 },
    /// Something else is there, or the path could not be read or hashed. The
    /// reason, for the log.
    Unusable(&'static str),
}

/// Probe a moved node's destination: it must be a real, non-symlink node of the
/// wanted kind, and a file's content hash comes back with it. A read error other
/// than `NotFound` is unusable, never absent.
fn probe_destination(new_abs: &std::path::Path, want_dir: bool) -> Destination {
    let meta = match std::fs::symlink_metadata(new_abs) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Destination::Absent,
        Err(_) => return Destination::Unusable("unreadable"),
    };
    if meta.file_type().is_symlink() {
        return Destination::Unusable("a symlink");
    }
    let mtime = meta
        .modified()
        .map_or(0, crate::db::time::system_time_to_nanos);
    if want_dir {
        if !meta.is_dir() {
            return Destination::Unusable("not a directory");
        }
        return Destination::Present {
            hash: String::new(),
            size: 0,
            mtime,
        };
    }
    if !meta.is_file() {
        return Destination::Unusable("not a regular file");
    }
    match crate::scan::hash::hash_file(new_abs) {
        Ok(hash) => Destination::Present {
            hash,
            size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
            mtime,
        },
        Err(_) => Destination::Unusable("unhashable"),
    }
}

/// The number of trailing path segments `a` and `b` share (forward-slash paths).
/// `old_dir/sub/x.txt` and `new_dir/sub/x.txt` share 2 (`sub`, `x.txt`); a bare
/// `x.txt` vs `dir/x.txt` shares 1. Zero means no common suffix. The segment
/// boundary prevents `note.txt` matching `mynote.txt`.
fn shared_suffix_segments(a: &str, b: &str) -> usize {
    let mut count = 0;
    let mut ai = a.rsplit('/');
    let mut bi = b.rsplit('/');
    loop {
        match (ai.next(), bi.next()) {
            (Some(x), Some(y)) if x == y => count += 1,
            _ => break,
        }
    }
    count
}

/// Remove the last `n` path segments from `path` (forward-slash), returning the
/// remaining prefix; `None` when `path` has `n` or fewer segments (no prefix
/// remains). `strip_last_segments("old_dir/sub/x.txt", 1) == Some("old_dir/sub")`.
fn strip_last_segments(path: &str, n: usize) -> Option<String> {
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() <= n {
        return None;
    }
    Some(segments[..segments.len() - n].join("/"))
}

/// Convert a forward-slash relative path to the native separator for joining
/// onto a folder root. Shared by the engine's upload path.
pub(crate) fn rel_to_native(rel: &str) -> PathBuf {
    if std::path::MAIN_SEPARATOR == '/' {
        PathBuf::from(rel)
    } else {
        PathBuf::from(rel.replace('/', std::path::MAIN_SEPARATOR_STR))
    }
}

/// Why a folder's work is halted. A pause is reversible and reported to the
/// user; a removal is followed by the folder's teardown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    /// `POST /api/folders/{id}/pause`: quiet by request. Cleared by the resume,
    /// and the one halt the `paused` watch status reports.
    Paused,
    /// `DELETE /api/folders/{id}` is tearing the folder down. Never reported
    /// as `paused`; cleared by [`FolderGates::forget`], or by
    /// [`FolderGates::restore_halt`] when the removal did not happen.
    Removing,
}

/// The per-folder halt state and reconcile gates, shared by the engine and the
/// watcher manager. A halted folder is not watched, walked, pulled or uploaded;
/// the halt and the work claim share one mutex per folder ([`FolderGate`]).
/// It also tracks the folders whose uploads wait for their first reconcile
/// ([`crate::db::reconciled_folders`]).
#[derive(Default)]
pub struct FolderGates {
    gates: Mutex<HashMap<String, Arc<FolderGate>>>,
    awaiting_first_reconcile: Mutex<HashMap<String, UploadHold>>,
    /// The epoch the next hold takes.
    next_hold_epoch: std::sync::atomic::AtomicU64,
}

/// One folder's wait for its first reconcile.
#[derive(Debug, Clone, Copy)]
struct UploadHold {
    /// Which hold this is: a folder removed and added again while a pass of
    /// its earlier self still runs is held anew, and that pass must not lift
    /// the new hold before the new walk is written.
    epoch: u64,
    /// Whether a whole walk of the folder has been written since the hold.
    walked: bool,
}

impl FolderGates {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<FolderGate>>> {
        self.gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The folder's gate without creating one, so reads never populate the map.
    fn gate(&self, folder_id: &str) -> Option<Arc<FolderGate>> {
        self.map().get(folder_id).map(Arc::clone)
    }

    /// Why the folder's work is halted, if it is.
    #[must_use]
    pub fn halt_reason(&self, folder_id: &str) -> Option<Halt> {
        self.gate(folder_id).and_then(|g| g.halt_reason())
    }

    /// Whether the folder's work is halted for any reason.
    #[must_use]
    pub fn is_halted(&self, folder_id: &str) -> bool {
        self.halt_reason(folder_id).is_some()
    }

    /// Whether the folder is paused specifically (quiet by request,
    /// reversible). A folder being removed is halted but never paused.
    #[must_use]
    pub fn is_paused(&self, folder_id: &str) -> bool {
        self.halt_reason(folder_id) == Some(Halt::Paused)
    }

    /// Raise or clear the pause halt; returns whether this call changed it.
    /// Neither direction touches a removal.
    pub fn set_paused(&self, folder_id: &str, paused: bool) -> bool {
        if paused {
            let gate = self.gate_for(folder_id);
            let prev = gate.set_halt(Some(Halt::Paused));
            prev != Some(Halt::Paused) && gate.halt_reason() == Some(Halt::Paused)
        } else {
            let Some(gate) = self.gate(folder_id) else {
                return false;
            };
            if gate.halt_reason() != Some(Halt::Paused) {
                return false;
            }
            gate.set_halt(None);
            true
        }
    }

    /// Put the halt back to what it was before a removal that did not happen.
    /// Only the caller that raised the halt restores it. The same gate is kept,
    /// and its entry goes only when no halt and no holder is left.
    pub fn restore_halt(&self, folder_id: &str, halt: Option<Halt>) {
        let mut map = self.map();
        let Some(gate) = map.get(folder_id) else {
            return;
        };
        gate.force_halt(halt);
        if halt.is_none() && gate.is_idle() {
            map.remove(folder_id);
        }
    }

    /// Raise the removing halt: from this instant no new work takes the
    /// folder, and running work is what [`FolderGate::wait_idle`] waits for.
    /// Answers the halt it replaced.
    pub fn begin_removal(&self, folder_id: &str) -> Option<Halt> {
        self.gate_for(folder_id).set_halt(Some(Halt::Removing))
    }

    /// The halted folder ids: a paused folder's rows and a removing folder's
    /// rows, which the upload worker leaves in the queue untouched.
    #[must_use]
    pub fn halted_folders(&self) -> Vec<String> {
        self.map()
            .iter()
            .filter(|(_, gate)| gate.halt_reason().is_some())
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn awaiting(&self) -> std::sync::MutexGuard<'_, HashMap<String, UploadHold>> {
        self.awaiting_first_reconcile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Hold the folder's uploads until its first reconcile has adopted what
    /// its disk already holds.
    pub fn hold_uploads_until_reconciled(&self, folder_id: &str) {
        let epoch = self
            .next_hold_epoch
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.awaiting().insert(
            folder_id.to_owned(),
            UploadHold {
                epoch,
                walked: false,
            },
        );
    }

    /// Record that a whole walk of the folder has been written to the ledger:
    /// a reconcile pass that begins after this sees every file the folder's
    /// disk held as a local create, so it may lift the folder's upload hold.
    pub fn note_folder_walked(&self, folder_id: &str) {
        if let Some(hold) = self.awaiting().get_mut(folder_id) {
            hold.walked = true;
        }
    }

    /// Whether the folder's uploads wait for its first reconcile.
    #[must_use]
    pub fn awaits_first_reconcile(&self, folder_id: &str) -> bool {
        self.awaiting().contains_key(folder_id)
    }

    /// The epoch of the folder's upload hold when a whole walk of it has been
    /// written: a pass that begins now may lift that hold, and only that one
    /// ([`Self::lift_upload_hold`]).
    #[must_use]
    pub fn walked_hold(&self, folder_id: &str) -> Option<u64> {
        self.awaiting()
            .get(folder_id)
            .filter(|hold| hold.walked)
            .map(|hold| hold.epoch)
    }

    /// Whether the folder's uploads still wait under the hold `epoch` names.
    #[must_use]
    pub fn holds_uploads(&self, folder_id: &str, epoch: u64) -> bool {
        self.awaiting()
            .get(folder_id)
            .is_some_and(|hold| hold.epoch == epoch)
    }

    /// The folders a pass may lift the upload hold of: held, with a whole
    /// walk written.
    #[must_use]
    pub fn walked_folders_awaiting_first_reconcile(&self) -> Vec<String> {
        self.awaiting()
            .iter()
            .filter(|(_, hold)| hold.walked)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Let the folder's uploads go: its first reconcile has adopted what the
    /// relay already held. Lifts only the hold `epoch` names, and answers
    /// whether it did.
    pub fn lift_upload_hold(&self, folder_id: &str, epoch: u64) -> bool {
        let mut awaiting = self.awaiting();
        if awaiting
            .get(folder_id)
            .is_some_and(|hold| hold.epoch == epoch)
        {
            awaiting.remove(folder_id);
            return true;
        }
        false
    }

    /// The folders the upload worker leaves out of the ones it serves
    /// ([`SyncEngine::upload_served_folders`]): the halted ones, and the ones
    /// whose first reconcile has not yet adopted what their disk held.
    #[must_use]
    pub fn upload_excluded_folders(&self) -> Vec<String> {
        let mut excluded = self.halted_folders();
        excluded.extend(
            self.awaiting()
                .keys()
                .filter(|id| !excluded.contains(id))
                .cloned()
                .collect::<Vec<_>>(),
        );
        excluded
    }

    /// Drop everything known about a folder: its halt, its gate and its upload
    /// hold. Called by [`SyncEngine::remove_runtime`] after the teardown's wait,
    /// and by [`SyncEngine::insert_runtime`] so a re-added folder starts clean.
    pub fn forget(&self, folder_id: &str) {
        self.map().remove(folder_id);
        self.awaiting().remove(folder_id);
    }

    /// The folder's reconcile gate (created on first use).
    #[must_use]
    pub fn gate_for(&self, folder_id: &str) -> Arc<FolderGate> {
        Arc::clone(self.map().entry(folder_id.to_owned()).or_default())
    }

    /// Claim the folder as a writer of its ledger and feed rows; `None` when
    /// the folder is halted. See [`WorkClaim`].
    #[must_use]
    pub fn try_claim_work(&self, folder_id: &str) -> Option<WorkClaim> {
        FolderGate::try_claim_work(&self.gate_for(folder_id))
    }
}

/// One folder's gate: its halt state, its "one reconcile pass at a time"
/// claim ([`PassClaim`]), and the count of tasks writing its rows
/// ([`WorkClaim`]). Both claims are refused once a halt is up and release on
/// drop, so [`Self::wait_idle`] is a barrier for the folder's writes.
#[derive(Default)]
pub struct FolderGate {
    state: Mutex<GateState>,
    /// Notified whenever the gate becomes idle, so a teardown can await the
    /// release instead of polling for it.
    idle: tokio::sync::Notify,
}

/// The gate's state behind its lock.
#[derive(Default)]
struct GateState {
    /// Why this folder's work is halted, if it is (see [`Halt`]).
    halt: Option<Halt>,
    /// A reconcile pass holds the gate.
    running: bool,
    /// A trigger arrived while a pass ran; the holder runs once more.
    rerun: bool,
    /// How many tasks hold a [`WorkClaim`] on the folder.
    workers: u32,
}

impl GateState {
    /// Nothing holds the gate: no pass, no writer.
    fn idle(&self) -> bool {
        !self.running && self.workers == 0
    }
}

impl FolderGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Why the folder's work is halted, if it is.
    #[must_use]
    pub fn halt_reason(&self) -> Option<Halt> {
        self.lock().halt
    }

    /// Set or clear the halt, answering what it was. It never overwrites a
    /// [`Halt::Removing`].
    fn set_halt(&self, halt: Option<Halt>) -> Option<Halt> {
        let mut st = self.lock();
        if st.halt == Some(Halt::Removing) {
            return Some(Halt::Removing);
        }
        std::mem::replace(&mut st.halt, halt)
    }

    /// Overwrite the halt unconditionally, a [`Halt::Removing`] included, for a
    /// removal that did not happen ([`FolderGates::restore_halt`]).
    fn force_halt(&self, halt: Option<Halt>) {
        self.lock().halt = halt;
    }

    /// Claim the gate for a pass, or record a rerun request when one is
    /// running. `None`, with no rerun recorded, for a halted folder.
    pub fn try_claim(&self) -> Option<PassClaim<'_>> {
        let mut st = self.lock();
        if st.halt.is_some() {
            return None;
        }
        if st.running {
            st.rerun = true;
            return None;
        }
        st.running = true;
        Some(PassClaim {
            gate: self,
            held: true,
        })
    }

    /// Claim the folder as a writer of its ledger and feed rows; `None` when
    /// the folder is halted. Owns an `Arc` of the gate, so a claim can move
    /// into a spawned task.
    #[must_use]
    pub fn try_claim_work(gate: &Arc<Self>) -> Option<WorkClaim> {
        let mut st = gate.lock();
        if st.halt.is_some() {
            return None;
        }
        st.workers += 1;
        drop(st);
        Some(WorkClaim {
            gate: Arc::clone(gate),
        })
    }

    /// What is holding the gate right now, for the teardown's one log line;
    /// `None` when nothing is (the wait then returns without logging).
    #[must_use]
    pub fn busy_with(&self) -> Option<&'static str> {
        let st = self.lock();
        match (st.running, st.workers > 0) {
            (true, true) => Some("a reconcile pass and a folder writer"),
            (true, false) => Some("a reconcile pass"),
            (false, true) => Some("a folder writer"),
            (false, false) => None,
        }
    }

    /// Await the gate becoming idle: no pass holds it and no task is writing
    /// the folder's rows. Returns at once when it already is.
    ///
    /// Raise the halt first, or new claims keep the gate busy.
    pub async fn wait_idle(&self) {
        loop {
            let notified = self.idle.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if self.lock().idle() {
                return;
            }
            notified.await;
        }
    }

    /// Wake a teardown waiting in [`Self::wait_idle`] when the last holder let
    /// go. Called under no lock (the notify has its own).
    fn wake_if_idle(&self) {
        if self.lock().idle() {
            self.idle.notify_waiters();
        }
    }

    /// Whether nothing holds the gate: no pass, no writer. Read by
    /// [`FolderGates::restore_halt`] before it drops a gate's map entry.
    fn is_idle(&self) -> bool {
        self.lock().idle()
    }

    #[cfg(test)]
    fn rerun_requested(&self) -> bool {
        self.lock().rerun
    }
}

/// A held reconcile gate. Dropping it releases the gate and discards any rerun
/// request.
pub struct PassClaim<'a> {
    gate: &'a FolderGate,
    held: bool,
}

impl PassClaim<'_> {
    /// End one completed pass: when a trigger arrived meanwhile its request
    /// is consumed and the claim stays held for one more pass (`Some`);
    /// otherwise the gate is released (`None`). Atomic with
    /// [`FolderGate::try_claim`].
    #[must_use]
    pub fn finish(mut self) -> Option<Self> {
        {
            let mut st = self.gate.lock();
            if st.rerun {
                st.rerun = false;
                return Some(self);
            }
            st.running = false;
            self.held = false;
        }
        self.gate.wake_if_idle();
        None
    }
}

impl Drop for PassClaim<'_> {
    fn drop(&mut self) {
        if self.held {
            {
                let mut st = self.gate.lock();
                st.running = false;
                st.rerun = false;
            }
            self.gate.wake_if_idle();
        }
    }
}

/// A held writer claim on one folder: taken by every task that dispatches a
/// `tracked_files` or `file_events` write for the folder, so a teardown's
/// [`FolderGate::wait_idle`] knows when the last of them has let go. Shared
/// (any number at once) and released on drop, cancellation included.
pub struct WorkClaim {
    gate: Arc<FolderGate>,
}

impl Drop for WorkClaim {
    fn drop(&mut self) {
        {
            let mut st = self.gate.lock();
            st.workers = st.workers.saturating_sub(1);
        }
        self.gate.wake_if_idle();
    }
}

/// The disposition of an applied watcher event: `Done` when the ledger changed,
/// `Skipped` when nothing changed (no wake, no `file:event`), `RetryTransient`
/// when the file was momentarily unreadable and the event must be retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ApplyOutcome {
    /// The ledger changed; the change says what the activity feed shows.
    Done(LocalChange),
    Skipped,
    RetryTransient,
}

/// What [`SyncEngine::apply_watch_event`] did with a settled event: `Changed`
/// (the ledger changed), `Unchanged`, `Ignored` (discarded at the ignore gate)
/// or `Retry` (transiently unreadable; re-queue with backoff).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WatchApply {
    Changed,
    Unchanged,
    Ignored,
    Retry(WatchEvent),
}

/// What a `Done` apply recorded in the ledger: the activity feed's row. The
/// kind follows the ledger transition, never the coalesced event kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalChange {
    pub event_type: FileEventType,
    /// The ledger's kind for the row (a deleted path cannot be stat'ed, so
    /// disk is not the source).
    pub is_directory: bool,
    /// The source path of a `renamed` row.
    pub old_path: Option<String>,
}

impl LocalChange {
    fn new(event_type: FileEventType, is_directory: bool) -> Self {
        Self {
            event_type,
            is_directory,
            old_path: None,
        }
    }

    fn renamed_from(old_path: String) -> Self {
        Self {
            event_type: FileEventType::Renamed,
            is_directory: false,
            old_path: Some(old_path),
        }
    }
}

/// Whether a file-read error is transient: the file is momentarily locked by
/// the app writing it (`PermissionDenied`, or Windows sharing and lock
/// violations 32 and 33). `NotFound` is not transient.
fn is_transient_read_error(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33))
}

/// Whether `rel` exists under `root` with exactly this on-disk name,
/// byte-for-byte per component. Use it instead of a plain lstat wherever a
/// case-only rename must read as the old path being gone.
pub(crate) fn exists_case_exact(root: &std::path::Path, rel: &str) -> bool {
    if std::fs::symlink_metadata(root.join(rel_to_native(rel))).is_err() {
        return false; // gone under any casing
    }
    let mut dir = root.to_path_buf();
    for component in rel.split('/') {
        let Ok(mut entries) = std::fs::read_dir(&dir) else {
            return false;
        };
        if !entries.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy() == component)) {
            return false;
        }
        dir.push(component);
    }
    true
}

/// Map a watcher upsert's ledger transition to the apply outcome: an unchanged
/// row is `Skipped`.
fn outcome_of(
    transition: crate::db::tracked_files::WatchedUpsert,
    is_directory: bool,
) -> ApplyOutcome {
    use crate::db::tracked_files::WatchedUpsert;
    match transition {
        WatchedUpsert::Unchanged => ApplyOutcome::Skipped,
        // A revived tombstone is a re-create: the file was gone, now it is back.
        WatchedUpsert::Inserted | WatchedUpsert::Revived => {
            ApplyOutcome::Done(LocalChange::new(FileEventType::Created, is_directory))
        }
        WatchedUpsert::Modified => {
            ApplyOutcome::Done(LocalChange::new(FileEventType::Modified, is_directory))
        }
    }
}

/// Record a remotely applied change in the durable ring, then publish it live
/// (`from_device` names the peer). The insert is awaited first, so a client
/// reading `GET /api/events/recent` on the live frame finds the row. No-op
/// when no bus is wired.
pub(crate) async fn record_and_publish_file_event(
    db: &DbHandle,
    bus: Option<&crate::events::EventBus>,
    ev: crate::db::file_events::NewFileEvent,
) {
    let Some(bus) = bus else { return };
    if let Err(e) = db.record_event(ev.clone()).await {
        tracing::debug!(error = %e, "record remote file_event failed (non-fatal)");
    }
    bus.publish(EventKind::FileEvent, file_event_payload(&ev));
}

/// Record a batch of Activity rows in one writer call and publish each live,
/// as [`record_and_publish_file_event`] does one. No-op when no bus is wired
/// or the batch is empty.
pub(crate) async fn record_and_publish_file_events(
    db: &DbHandle,
    bus: Option<&crate::events::EventBus>,
    events: Vec<crate::db::file_events::NewFileEvent>,
) {
    let Some(bus) = bus else { return };
    if events.is_empty() {
        return;
    }
    for ev in &events {
        bus.publish(EventKind::FileEvent, file_event_payload(ev));
    }
    if let Err(e) = db.record_events(events).await {
        tracing::debug!(error = %e, "record file_events failed (non-fatal)");
    }
}

/// The live `file:event` payload for a just-recorded event: the contract's
/// [`FileEventInfo`] without the ring `id`, stamped `created_at` now
/// (`RFC3339Nano` UTC).
pub(crate) fn file_event_payload(ev: &crate::db::file_events::NewFileEvent) -> FileEventInfo {
    FileEventInfo {
        id: None,
        event_id: ev.event_id.clone(),
        relative_path: ev.relative_path.clone(),
        old_path: crate::ipc::non_empty(ev.old_path.clone()),
        sync_folder: ev.sync_folder.clone(),
        event_type: ev.event_type,
        file_size: ev.file_size,
        is_directory: ev.is_directory,
        from_device: crate::ipc::non_empty(ev.from_device.clone()),
        created_at: crate::db::time::nanos_to_wire(crate::db::time::now_utc_nanos()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reconcile gate admits one pass per folder: a second claim while
    /// one runs is refused and recorded as a rerun, which keeps the holder's
    /// claim for exactly one more pass; folders do not share a gate;
    /// forgetting a folder drops its flag.
    #[test]
    fn folder_gate_serializes_passes_and_records_a_rerun() {
        let gates = FolderGates::default();
        let a = gates.gate_for("a");
        let held = a.try_claim().expect("first claim");
        assert!(a.try_claim().is_none(), "a second claim is refused");
        assert!(a.rerun_requested(), "the refused claim queued a rerun");
        let held = held
            .finish()
            .expect("the rerun keeps the claim for one more pass");
        assert!(!a.rerun_requested(), "the rerun is consumed once");
        assert!(
            gates.gate_for("b").try_claim().is_some(),
            "folders do not share a gate"
        );
        assert!(
            held.finish().is_none(),
            "no rerun requested: the pass releases the gate"
        );
        assert!(a.try_claim().is_some(), "released after the pass");

        assert!(!gates.is_paused("a"));
        assert!(gates.set_paused("a", true));
        assert!(!gates.set_paused("a", true), "already paused: unchanged");
        assert_eq!(gates.halted_folders(), vec!["a".to_owned()]);
        gates.forget("a");
        assert!(!gates.is_paused("a"));
        assert!(gates.halted_folders().is_empty());
    }

    /// A folder being removed is halted everywhere the work is gated, and
    /// paused nowhere.
    #[test]
    fn a_removal_halts_the_folder_without_ever_pausing_it() {
        let gates = FolderGates::default();
        gates.begin_removal("gone");
        assert!(gates.is_halted("gone"), "a removal halts the folder's work");
        assert!(
            !gates.is_paused("gone"),
            "a removing folder must never report paused"
        );
        assert_eq!(gates.halt_reason("gone"), Some(Halt::Removing));
        assert_eq!(gates.halted_folders(), vec!["gone".to_owned()]);

        // A resume racing the teardown does not bring the folder back.
        assert!(
            !gates.set_paused("gone", false),
            "clearing a pause that is not there changes nothing"
        );
        assert_eq!(
            gates.halt_reason("gone"),
            Some(Halt::Removing),
            "a resume must not lift a removal"
        );

        // A pause is the reversible one, and the removal wins over it.
        gates.set_paused("quiet", true);
        assert_eq!(gates.halt_reason("quiet"), Some(Halt::Paused));
        gates.begin_removal("quiet");
        assert_eq!(gates.halt_reason("quiet"), Some(Halt::Removing));

        // Reading a halt never invents one, and the folder's own add clears it.
        assert!(!gates.is_halted("never-touched"));
        assert!(gates.halted_folders().len() == 2, "no phantom entries");
        gates.forget("gone");
        assert!(!gates.is_halted("gone"));
    }

    /// A pause landing on a folder mid-teardown does not downgrade the removal
    /// halt, and the resume after it does not clear it.
    #[test]
    fn a_pause_cannot_downgrade_a_removal() {
        let gates = FolderGates::default();
        gates.begin_removal("f");

        assert!(
            !gates.set_paused("f", true),
            "the pause does not take, and the answer says so"
        );
        assert_eq!(
            gates.halt_reason("f"),
            Some(Halt::Removing),
            "a pause must not downgrade a removal"
        );
        assert!(!gates.is_paused("f"), "and no surface reports it paused");

        assert!(
            !gates.set_paused("f", false),
            "the resume finds no pause to lift"
        );
        assert_eq!(
            gates.halt_reason("f"),
            Some(Halt::Removing),
            "a pause + resume pair must not lift a removal either"
        );
        assert!(
            gates.try_claim_work("f").is_none(),
            "so the barrier still refuses every writer"
        );

        // Only a failed removal's restore may lift a removal in place.
        gates.restore_halt("f", Some(Halt::Paused));
        assert_eq!(gates.halt_reason("f"), Some(Halt::Paused));
        assert!(
            gates.is_paused("f"),
            "a refused remove leaves a pause a pause"
        );
    }

    /// Only the request that took the folder out of the config owns its halt;
    /// a second, refused `DELETE` for the same id never touches it.
    #[test]
    fn only_the_owner_of_a_removal_can_lift_its_halt() {
        let gates = FolderGates::default();

        // The owner (it won the config lock): halt up, now waiting on the gate.
        let prior = gates.halt_reason("f");
        gates.begin_removal("f");
        let gate = gates.gate_for("f");

        // A concurrent `DELETE` for the same id takes the config's "not found"
        // branch and returns without touching the halt.
        assert_eq!(
            gates.halt_reason("f"),
            Some(Halt::Removing),
            "the owner's halt survives a concurrent refusal"
        );
        assert!(
            Arc::ptr_eq(&gate, &gates.gate_for("f")),
            "and so does the very gate it is waiting on"
        );

        // The owner's failure path restores the prior halt and drops the idle entry.
        gates.restore_halt("f", prior);
        assert_eq!(gates.halt_reason("f"), None);
        assert!(
            gates.halted_folders().is_empty(),
            "a remove that never happened leaves no phantom halt"
        );

        // A pause under the removal is restored as a pause, and a folder being
        // removed cannot be paused in the first place.
        gates.set_paused("q", true);
        let prior_q = gates.halt_reason("q");
        gates.begin_removal("q");
        assert!(
            !gates.set_paused("q", true),
            "a folder being removed does not become paused"
        );
        gates.restore_halt("q", prior_q);
        assert_eq!(gates.halt_reason("q"), Some(Halt::Paused));
    }

    /// A folder whose uploads wait for its first reconcile is left out of the
    /// upload batch beside the halted ones, until the hold lifts; only a walk
    /// written while it waits lets a pass lift it.
    #[test]
    fn a_held_folder_is_left_out_of_uploads_until_its_hold_lifts() {
        let gates = FolderGates::default();
        gates.hold_uploads_until_reconciled("new");
        assert_eq!(gates.upload_excluded_folders(), vec!["new".to_owned()]);
        assert!(!gates.is_halted("new"), "the hold is no halt");
        assert_eq!(gates.walked_hold("new"), None);
        assert!(gates.walked_folders_awaiting_first_reconcile().is_empty());
        gates.note_folder_walked("new");
        let epoch = gates.walked_hold("new").expect("a walked hold");
        assert!(gates.holds_uploads("new", epoch));
        assert_eq!(
            gates.walked_folders_awaiting_first_reconcile(),
            vec!["new".to_owned()]
        );
        gates.set_paused("paused", true);
        let mut excluded = gates.upload_excluded_folders();
        excluded.sort();
        assert_eq!(excluded, vec!["new".to_owned(), "paused".to_owned()]);
        assert!(gates.lift_upload_hold("new", epoch));
        assert!(!gates.lift_upload_hold("new", epoch), "a hold lifts once");
        assert_eq!(gates.upload_excluded_folders(), vec!["paused".to_owned()]);
        gates.note_folder_walked("never-held");
        assert!(!gates.awaits_first_reconcile("never-held"));
    }

    /// A folder removed and added again while a pass of its earlier self
    /// runs is held anew, and that pass cannot lift the new hold.
    #[test]
    fn a_pass_lifts_only_the_hold_it_saw() {
        let gates = FolderGates::default();
        gates.hold_uploads_until_reconciled("f");
        gates.note_folder_walked("f");
        let earlier = gates.walked_hold("f").expect("a walked hold");
        gates.forget("f");
        gates.hold_uploads_until_reconciled("f");
        assert!(!gates.holds_uploads("f", earlier));
        assert!(
            !gates.lift_upload_hold("f", earlier),
            "the earlier pass leaves the new hold"
        );
        assert!(gates.awaits_first_reconcile("f"));
        assert_eq!(
            gates.walked_hold("f"),
            None,
            "the new hold waits for its own walk"
        );
    }

    /// Forgetting a folder drops its upload hold with its halt.
    #[test]
    fn forgetting_a_folder_drops_its_upload_hold() {
        let gates = FolderGates::default();
        gates.hold_uploads_until_reconciled("gone");
        gates.forget("gone");
        assert!(!gates.awaits_first_reconcile("gone"));
        assert!(gates.upload_excluded_folders().is_empty());
    }

    /// A halted folder admits no new work: neither a reconcile pass nor a
    /// writer claim, and a refused pass records no rerun.
    #[test]
    fn a_halted_folder_admits_no_pass_and_no_writer() {
        let gates = FolderGates::default();
        let gate = gates.gate_for("f");
        gates.begin_removal("f");
        assert!(gate.try_claim().is_none(), "no pass for a halted folder");
        assert!(!gate.rerun_requested(), "and no rerun queued for one");
        assert!(
            gates.try_claim_work("f").is_none(),
            "no writer for a halted folder"
        );
        // The pause halt refuses exactly the same way.
        gates.forget("f");
        gates.set_paused("f", true);
        let gate = gates.gate_for("f");
        assert!(gate.try_claim().is_none());
        assert!(gates.try_claim_work("f").is_none());
        // Lifting the pause admits work again.
        gates.set_paused("f", false);
        assert!(gates.try_claim_work("f").is_some());
        assert!(gate.try_claim().is_some());
    }

    /// `wait_idle` returns at once when nothing holds the folder, and otherwise
    /// only after the last holder (pass or writer) lets go.
    #[tokio::test]
    async fn wait_idle_returns_only_once_every_holder_let_go() {
        let gates = Arc::new(FolderGates::default());
        let gate = gates.gate_for("f");
        assert_eq!(gate.busy_with(), None, "nothing running: no wait, no log");
        gate.wait_idle().await; // returns at once

        let pass = gate.try_claim().expect("claim");
        let writer = gates.try_claim_work("f").expect("writer claim");
        assert_eq!(
            gate.busy_with(),
            Some("a reconcile pass and a folder writer")
        );
        gates.begin_removal("f");

        let waiter = {
            let gate = Arc::clone(&gate);
            tokio::spawn(async move { gate.wait_idle().await })
        };
        // Neither holder alone releases the barrier.
        drop(pass);
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "the writer still holds the folder");
        assert_eq!(gate.busy_with(), Some("a folder writer"));
        drop(writer);
        waiter
            .await
            .expect("the wait returns once the last holder let go");
        assert_eq!(gate.busy_with(), None);
    }

    /// A dropped claim releases the gate and discards its rerun; a claim
    /// `finish` released never releases a newer holder's claim.
    #[test]
    fn folder_gate_release_is_exact() {
        let gates = FolderGates::default();
        let a = gates.gate_for("a");
        let held = a.try_claim().expect("claim");
        assert!(a.try_claim().is_none());
        drop(held);
        assert!(!a.rerun_requested(), "an abandoned pass drops its rerun");
        let next = a.try_claim().expect("released by the drop");
        assert!(next.finish().is_none(), "released by finish");
        let newer = a.try_claim().expect("claimable again");
        assert!(a.try_claim().is_none(), "the newer holder still holds");
        drop(newer);
        assert!(a.try_claim().is_some());
    }

    /// The claim, the rerun check and the release are one critical section:
    /// under contention no two claims are ever live at once, and the gate is
    /// released once every thread is done.
    #[test]
    fn folder_gate_admits_one_claim_under_contention() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let gate = FolderGate::default();
        let live = AtomicUsize::new(0);
        let overlapped = AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..500 {
                        let Some(mut claim) = gate.try_claim() else {
                            continue;
                        };
                        loop {
                            if live.fetch_add(1, Ordering::SeqCst) != 0 {
                                overlapped.store(true, Ordering::SeqCst);
                            }
                            std::thread::yield_now();
                            live.fetch_sub(1, Ordering::SeqCst);
                            match claim.finish() {
                                Some(again) => claim = again,
                                None => break,
                            }
                        }
                    }
                });
            }
        });
        assert!(!overlapped.load(Ordering::SeqCst), "two passes overlapped");
        assert!(
            gate.try_claim().is_some(),
            "released once every thread is done"
        );
        assert!(!gate.rerun_requested());
    }

    /// `may_sync` reads "no" at every step of a teardown: the halt answers
    /// before the runtime is dropped, the missing root after.
    #[tokio::test]
    async fn may_sync_says_no_across_every_step_of_a_teardown() {
        let (engine, dir, _root) = engine_with_root("may-sync").await;
        assert!(engine.may_sync("f"), "a configured, unhalted folder syncs");

        engine.begin_removal("f");
        assert!(!engine.may_sync("f"), "the halt is up: no new work");
        assert!(
            engine.root_of("f").is_some(),
            "the root is still resolvable"
        );

        engine.remove_runtime("f");
        assert_eq!(
            engine.halt_reason("f"),
            None,
            "the teardown forgets the halt with the folder"
        );
        assert!(
            !engine.may_sync("f"),
            "and the dropped runtime root is what answers from here on"
        );

        // A folder that never existed is not syncable either, so a stale row
        // of a purged folder cannot revive its upload.
        assert!(!engine.may_sync("never-configured"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The upload worker serves the folders the daemon syncs, less the held
    /// ones: a folder with a runtime root is served until it is held.
    #[tokio::test]
    async fn a_synced_folder_is_served_until_it_is_held() {
        let (engine, dir, _root) = engine_with_root("served").await;
        assert_eq!(engine.upload_served_folders(), vec!["f".to_owned()]);
        engine.hold_uploads_until_reconciled("f");
        assert!(engine.upload_served_folders().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A row queued for a folder the daemon does not sync (its ledger left by
    /// a boot prune that failed) is never claimed.
    #[tokio::test]
    async fn a_row_of_a_folder_not_synced_is_not_served() {
        let (engine, dir, _root) = engine_with_root("not-synced").await;
        engine
            .db()
            .upsert_watched(
                "dropped".to_owned(),
                "left.txt".to_owned(),
                "h".to_owned(),
                1,
                1,
                false,
                None,
            )
            .await
            .unwrap();
        let batch = engine
            .db()
            .next_pending_batch(10, engine.upload_served_folders())
            .await
            .unwrap();
        assert!(batch.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// With no relay to send to, a queued row is not sendable.
    #[tokio::test]
    async fn nothing_is_sendable_without_a_relay() {
        let (engine, dir, _root) = engine_with_root("no-relay").await;
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                "queued.txt".to_owned(),
                "h".to_owned(),
                1,
                1,
                false,
                None,
            )
            .await
            .unwrap();
        assert!(!engine.has_sendable_upload().await);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The engine's writer claim answers membership as well as the halt, so it
    /// is refused once the teardown has forgotten the folder.
    #[tokio::test]
    async fn a_claim_is_refused_once_the_folder_is_gone() {
        let (engine, dir, _root) = engine_with_root("claim-membership").await;
        assert!(
            engine.claim_work("f").is_some(),
            "a configured, unhalted folder admits a writer"
        );

        engine.begin_removal("f");
        assert!(
            engine.claim_work("f").is_none(),
            "the halt refuses one while the teardown waits"
        );

        engine.remove_runtime("f");
        assert_eq!(
            engine.halt_reason("f"),
            None,
            "the halt left with the folder"
        );
        assert!(
            engine.claim_work("f").is_none(),
            "and the missing root refuses one from here on, so the purge stays the last writer"
        );
        assert!(
            engine.claim_work("never-configured").is_none(),
            "an unconfigured folder is never claimable"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A walked file at `rel` holding the bytes whose hash is `hash`.
    fn disk_file(rel: &str, hash: &str) -> crate::scan::scanner::ScanRow {
        crate::scan::scanner::ScanRow {
            relative_path: rel.to_owned(),
            file_hash: hash.to_owned(),
            file_size: 1,
            mtime_nanos: 1,
            is_directory: false,
            file_id: None,
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// A walked file whose bytes are the ones every `child()` row records, so a
    /// candidate built with it is content-verified.
    fn disk_row(rel: &str) -> crate::scan::scanner::ScanRow {
        disk_file(rel, "h")
    }

    /// A walked directory at `rel` (no content, as the scanner emits it).
    fn disk_dir(rel: &str) -> crate::scan::scanner::ScanRow {
        crate::scan::scanner::ScanRow {
            relative_path: rel.to_owned(),
            file_hash: String::new(),
            file_size: 0,
            mtime_nanos: 1,
            is_directory: true,
            file_id: None,
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// A tracked file child recording content hash `h`.
    fn child(rel: &str) -> crate::db::tracked_files::LedgerNode {
        crate::db::tracked_files::LedgerNode {
            relative_path: rel.to_owned(),
            file_hash: "h".to_owned(),
            is_directory: false,
            status: syncden_ipc_contract::files::FileStatus::Synced,
            file_id: None,
            remote_seq: 1,
        }
    }

    /// A tracked directory child: no content at all.
    fn dir_child(rel: &str) -> crate::db::tracked_files::LedgerNode {
        crate::db::tracked_files::LedgerNode {
            relative_path: rel.to_owned(),
            file_hash: String::new(),
            is_directory: true,
            status: syncden_ipc_contract::files::FileStatus::Synced,
            file_id: None,
            remote_seq: 1,
        }
    }

    /// The resolved prefix, or `None` for anything that is not one destination.
    fn resolved(d: &MoveDestination) -> Option<&str> {
        match d {
            MoveDestination::Moved { prefix, .. } => Some(prefix.as_str()),
            _ => None,
        }
    }

    #[test]
    fn exists_case_exact_distinguishes_casings() {
        let root = std::env::temp_dir().join(format!(
            "syncden-case-test-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(root.join("Sub")).unwrap();
        std::fs::write(root.join("Sub").join("CaseFile.txt"), b"x").unwrap();

        assert!(exists_case_exact(&root, "Sub/CaseFile.txt"));
        // A case variant does not count as present, even where a plain lstat
        // of it would succeed.
        assert!(!exists_case_exact(&root, "Sub/casefile.txt"));
        assert!(!exists_case_exact(&root, "sub/CaseFile.txt"));
        assert!(!exists_case_exact(&root, "Sub/missing.txt"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn is_transient_read_error_classifies_locks_not_absence() {
        use std::io::{Error, ErrorKind};
        // A writing app holding the file exclusively means retry, not drop.
        assert!(
            is_transient_read_error(&Error::from_raw_os_error(32)),
            "Windows ERROR_SHARING_VIOLATION is a lock -> transient"
        );
        assert!(
            is_transient_read_error(&Error::from_raw_os_error(33)),
            "Windows ERROR_LOCK_VIOLATION is a lock -> transient"
        );
        assert!(
            is_transient_read_error(&Error::from(ErrorKind::PermissionDenied)),
            "POSIX EACCES / Windows ACCESS_DENIED (mid-write perms) -> transient"
        );
        // A vanished file is not transient: a delete event converges it.
        assert!(
            !is_transient_read_error(&Error::from(ErrorKind::NotFound)),
            "NotFound is a real disappearance, not a lock"
        );
        assert!(
            !is_transient_read_error(&Error::from_raw_os_error(2)),
            "ENOENT / ERROR_FILE_NOT_FOUND is not a lock"
        );
        assert!(
            !is_transient_read_error(&Error::from(ErrorKind::Other)),
            "an unrelated I/O error is not a lock"
        );
    }

    #[test]
    fn shared_suffix_segments_counts_trailing_path_segments() {
        assert_eq!(
            shared_suffix_segments("old_dir/sub/x.txt", "new_dir/sub/x.txt"),
            2
        );
        assert_eq!(shared_suffix_segments("old_dir/x.txt", "new_dir/x.txt"), 1);
        assert_eq!(shared_suffix_segments("a/x.txt", "x.txt"), 1);
        assert_eq!(shared_suffix_segments("dir/note.txt", "dir/mynote.txt"), 0);
        assert_eq!(shared_suffix_segments("a.txt", "b.txt"), 0);
    }

    #[test]
    fn strip_last_segments_removes_trailing_segments() {
        assert_eq!(
            strip_last_segments("old_dir/sub/x.txt", 1).as_deref(),
            Some("old_dir/sub")
        );
        assert_eq!(
            strip_last_segments("old_dir/sub/x.txt", 2).as_deref(),
            Some("old_dir")
        );
        assert_eq!(
            strip_last_segments("old_dir/x.txt", 1).as_deref(),
            Some("old_dir")
        );
        // Removing all (or more) segments leaves no prefix.
        assert_eq!(strip_last_segments("x.txt", 1), None);
        assert_eq!(strip_last_segments("a/b", 2), None);
    }

    #[test]
    fn resolve_move_destination_finds_destination_dir_from_siblings() {
        // old_dir -> new_dir: every child's own bytes are found under new_dir.
        let disk = [
            disk_row("new_dir/todo.txt"),
            disk_row("new_dir/notes.txt"),
            disk_row("new_dir/sub/deep.txt"),
        ];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [
            child("old_dir/todo.txt"),
            child("old_dir/notes.txt"),
            child("old_dir/sub/deep.txt"),
        ];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Moved {
                prefix: "new_dir".to_owned(),
                evidence: Evidence::Proved,
            }
        );
    }

    #[test]
    fn resolve_move_destination_handles_move_to_folder_root() {
        // old_dir -> the folder root: children land at their bare suffixes.
        let disk = [disk_row("todo.txt"), disk_row("sub/deep.txt")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("old_dir/todo.txt"), child("old_dir/sub/deep.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolved(&resolve_move_destination(&disk, &tracked, "old_dir", &refs)),
            Some("")
        );
    }

    #[test]
    fn resolve_move_destination_resolves_whole_subtree_from_one_visible_sibling() {
        // Only one child's destination is visible yet; one content match is a
        // strict maximum, so the whole subtree resolves to that prefix.
        let disk = [disk_row("new_dir/todo.txt")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [
            child("old_dir/todo.txt"),
            child("old_dir/notes.txt"),
            child("old_dir/sub/deep.txt"),
        ];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Moved {
                prefix: "new_dir".to_owned(),
                evidence: Evidence::Proved,
            }
        );
    }

    #[test]
    fn resolve_move_destination_deleted_when_subtree_is_nowhere_on_disk() {
        // Nothing on disk shares the children's suffixes: a delete, not an
        // ambiguity.
        let disk = [disk_row("unrelated/other.txt")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("old_dir/todo.txt"), child("old_dir/notes.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Deleted
        );
    }

    #[test]
    fn resolve_move_destination_ignores_already_tracked_destination() {
        // The only same-suffix disk path is already tracked, so it is not a
        // destination; with no other candidate it is a delete.
        let disk = [disk_row("keep/todo.txt")];
        let tracked: std::collections::HashSet<&str> = ["keep/todo.txt"].into_iter().collect();
        let kids = [child("old_dir/todo.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Deleted
        );
    }

    #[test]
    fn resolve_move_destination_ignores_a_same_name_file_with_other_bytes() {
        // A one-child directory with an untracked same-name intruder holding
        // other bytes: the intruder casts no vote.
        let disk = [
            disk_file("archive/q3.txt", "h"),
            disk_file("inbox/q3.txt", "intruder"),
        ];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("reports/q3.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "reports", &refs),
            MoveDestination::Moved {
                prefix: "archive".to_owned(),
                evidence: Evidence::Proved,
            }
        );
    }

    #[test]
    fn resolve_move_destination_needs_a_strict_maximum() {
        // Two prefixes with one content vote each: no strict maximum, so no
        // destination.
        let disk = [
            disk_file("archive/q3.txt", "h"),
            disk_file("backup/q3.txt", "h"),
        ];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("reports/q3.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "reports", &refs),
            MoveDestination::Ambiguous(vec!["archive".to_owned(), "backup".to_owned()])
        );
    }

    #[test]
    fn resolve_move_destination_is_the_same_answer_on_every_run() {
        // The tie names the same prefixes in the same order on every run.
        let disk = [
            disk_file("b_dst/q3.txt", "h"),
            disk_file("a_dst/q3.txt", "h"),
            disk_file("c_dst/q3.txt", "h"),
        ];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("reports/q3.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        for _ in 0..64 {
            assert_eq!(
                resolve_move_destination(&disk, &tracked, "reports", &refs),
                MoveDestination::Ambiguous(vec![
                    "a_dst".to_owned(),
                    "b_dst".to_owned(),
                    "c_dst".to_owned(),
                ])
            );
        }
    }

    #[test]
    fn resolve_move_destination_content_outvotes_more_numerous_names() {
        // Two same-name candidates with other bytes lose to one content match:
        // the tiers never mix.
        let disk = [
            disk_file("archive/todo.txt", "h"),
            disk_file("inbox/todo.txt", "intruder"),
            disk_file("inbox/notes.txt", "intruder"),
        ];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("old_dir/todo.txt"), child("old_dir/notes.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Moved {
                prefix: "archive".to_owned(),
                evidence: Evidence::Proved,
            }
        );
    }

    #[test]
    fn resolve_move_destination_resolves_a_directory_only_subtree_by_existence() {
        // A directory holding only empty subdirectories has nothing to hash,
        // so the existence tier decides and the evidence is `Inferred`.
        let disk = [disk_dir("dst/empty"), disk_dir("dst/other")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [dir_child("src/empty"), dir_child("src/other")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "src", &refs),
            MoveDestination::Moved {
                prefix: "dst".to_owned(),
                evidence: Evidence::Inferred,
            }
        );
    }

    #[test]
    fn resolve_move_destination_infers_a_rename_then_edit_of_the_only_child() {
        // One file child, edited before the expansion ran: the destination still
        // resolves, by name only.
        let disk = [disk_file("new_dir/notes.txt", "edited")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [child("old_dir/notes.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "old_dir", &refs),
            MoveDestination::Moved {
                prefix: "new_dir".to_owned(),
                evidence: Evidence::Inferred,
            }
        );
    }

    #[test]
    fn resolve_move_destination_never_crosses_node_kinds() {
        // Each child's destination holds the other kind, so neither votes and
        // the subtree reads as deleted.
        let disk = [disk_file("dst/empty", "h"), disk_dir("dst/keep.txt")];
        let tracked: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let kids = [dir_child("src/empty"), child("src/keep.txt")];
        let refs: Vec<&_> = kids.iter().collect();
        assert_eq!(
            resolve_move_destination(&disk, &tracked, "src", &refs),
            MoveDestination::Deleted
        );
    }

    fn node_id(number: u64) -> FileId {
        FileId::from_stored(number.to_be_bytes().to_vec(), Some(100))
    }

    fn disk_dir_with_id(rel: &str, number: u64) -> crate::scan::scanner::ScanRow {
        crate::scan::scanner::ScanRow {
            file_id: Some(node_id(number)),
            ..disk_dir(rel)
        }
    }

    #[test]
    fn find_moved_directory_finds_the_one_directory_holding_the_node() {
        let disk = [
            disk_dir_with_id("other", 2),
            disk_dir_with_id("renamed", 1),
            disk_file("renamed.txt", "h"),
        ];
        assert_eq!(
            find_moved_directory(&disk, "src", &node_id(1)),
            Some("renamed".to_owned())
        );
    }

    #[test]
    fn find_moved_directory_ignores_the_vanished_subtree_and_a_tie() {
        // A node under the old prefix cannot be where the prefix went.
        let inside = [disk_dir_with_id("src/deep", 1)];
        assert_eq!(find_moved_directory(&inside, "src", &node_id(1)), None);
        // Two directories claiming one node: an answer the walk cannot give.
        let tied = [disk_dir_with_id("a", 1), disk_dir_with_id("b", 1)];
        assert_eq!(find_moved_directory(&tied, "src", &node_id(1)), None);
    }

    fn disk_file_with_id(rel: &str, number: u64) -> crate::scan::scanner::ScanRow {
        crate::scan::scanner::ScanRow {
            file_id: Some(node_id(number)),
            ..disk_file(rel, "other bytes")
        }
    }

    fn child_with_id(rel: &str, number: u64) -> crate::db::tracked_files::LedgerNode {
        crate::db::tracked_files::LedgerNode {
            file_id: Some(node_id(number)),
            ..child(rel)
        }
    }

    #[test]
    fn a_child_whose_node_is_at_its_new_path_is_here() {
        let disk = [disk_file_with_id("dst/a.txt", 1)];
        let tracked = [child_with_id("src/a.txt", 1)];
        let nodes = NodeIndex::new(&disk, &tracked);
        assert_eq!(
            nodes.child_node(&tracked[0], Some("dst/a.txt")),
            ChildNode::Here
        );
    }

    #[test]
    fn hard_linked_children_of_a_moved_directory_are_each_here() {
        // src/a.txt and src/b.txt are two names of one node, moved as one tree.
        let disk = [
            disk_file_with_id("dst/a.txt", 1),
            disk_file_with_id("dst/b.txt", 1),
        ];
        let tracked = [child_with_id("src/a.txt", 1), child_with_id("src/b.txt", 1)];
        let nodes = NodeIndex::new(&disk, &tracked);
        for (child, to) in tracked.iter().zip(["dst/a.txt", "dst/b.txt"]) {
            assert_eq!(nodes.child_node(child, Some(to)), ChildNode::Here);
        }
        // Neither of two names is the one a child went to.
        assert_eq!(nodes.child_node(&tracked[0], None), ChildNode::Unknown);
    }

    #[test]
    fn a_child_whose_node_went_elsewhere_is_left_to_its_own_event() {
        let disk = [
            disk_file_with_id("a.txt", 1),
            disk_file_with_id("dst/a.txt", 2),
        ];
        let tracked = [child_with_id("src/a.txt", 1)];
        let nodes = NodeIndex::new(&disk, &tracked);
        assert_eq!(
            nodes.child_node(&tracked[0], Some("dst/a.txt")),
            ChildNode::Elsewhere("a.txt".to_owned())
        );
        assert_eq!(
            nodes.child_node(&tracked[0], None),
            ChildNode::Elsewhere("a.txt".to_owned()),
            "a child of a deleted tree that lives on elsewhere is not tombstoned"
        );
    }

    #[test]
    fn a_node_another_row_recorded_at_the_childs_new_path_is_a_stranger() {
        let disk = [disk_file_with_id("dst/a.txt", 2)];
        let tracked = [child_with_id("src/a.txt", 1), child_with_id("y.txt", 2)];
        let nodes = NodeIndex::new(&disk, &tracked);
        assert_eq!(
            nodes.child_node(&tracked[0], Some("dst/a.txt")),
            ChildNode::Stranger
        );
    }

    #[test]
    fn a_child_the_ids_say_nothing_about_is_left_to_the_prefix() {
        // Its node is gone (an atomic save replaced it), and the node at its
        // new path is one no row recorded.
        let disk = [disk_file_with_id("dst/a.txt", 3)];
        let tracked = [child_with_id("src/a.txt", 1), child("src/b.txt")];
        let nodes = NodeIndex::new(&disk, &tracked);
        assert_eq!(
            nodes.child_node(&tracked[0], Some("dst/a.txt")),
            ChildNode::Unknown
        );
        assert_eq!(
            nodes.child_node(&tracked[1], Some("dst/b.txt")),
            ChildNode::Unknown
        );
    }

    #[test]
    fn vanished_ancestor_is_the_outermost_directory_gone_from_disk() {
        let root = std::env::temp_dir().join(format!(
            "syncden-vanished-ancestor-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(root.join("kept")).unwrap();
        assert_eq!(
            vanished_ancestor(&root, "gone/deeper/a.txt"),
            Some("gone".to_owned())
        );
        assert_eq!(
            vanished_ancestor(&root, "kept/gone/a.txt"),
            Some("kept/gone".to_owned())
        );
        assert_eq!(vanished_ancestor(&root, "kept/a.txt"), None);
        assert_eq!(vanished_ancestor(&root, "a.txt"), None);
    }

    #[test]
    fn probe_destination_tells_absence_from_the_wrong_kind() {
        let root = std::env::temp_dir().join(format!(
            "syncden-probe-test-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(root.join("a_dir")).unwrap();
        std::fs::write(root.join("a_file.txt"), b"bytes").unwrap();

        // A file wanted where a file is: present, with its hash.
        let probe = probe_destination(&root.join("a_file.txt"), false);
        assert!(
            matches!(&probe, Destination::Present { size: 5, .. }),
            "a regular file must probe as present, carrying its size"
        );
        if let Destination::Present { hash, .. } = &probe {
            assert_eq!(
                *hash,
                crate::scan::hash::hash_file(&root.join("a_file.txt")).unwrap(),
                "and its content hash, which is what makes the move decidable"
            );
        }
        // A directory wanted where a directory is: present, no content.
        assert!(matches!(
            probe_destination(&root.join("a_dir"), true),
            Destination::Present { size: 0, .. }
        ));
        // Each kind at the other's path is unusable, never absence.
        assert!(matches!(
            probe_destination(&root.join("a_dir"), false),
            Destination::Unusable(_)
        ));
        assert!(matches!(
            probe_destination(&root.join("a_file.txt"), true),
            Destination::Unusable(_)
        ));
        // And a path that really holds nothing is absence, for both kinds.
        assert!(matches!(
            probe_destination(&root.join("missing"), false),
            Destination::Absent
        ));
        assert!(matches!(
            probe_destination(&root.join("missing"), true),
            Destination::Absent
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A triggered walk (overflow rescan, directory-rename resolution) uses the
    /// folder's effective ignorer: global, system and per-folder patterns.
    #[tokio::test]
    async fn effective_ignorer_uses_per_folder_patterns_with_system_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "syncden-eng-test-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;

        // "docs" carries a user pattern (`*.log`) layered on the system patterns;
        // "media" has none. "absent" is not in the map at all.
        let mut ignorers = HashMap::new();
        ignorers.insert(
            "docs".to_owned(),
            crate::scan::ignore::Ignorer::effective(
                &[],
                &crate::scan::ignore::FolderRules::skipping(vec!["*.log".to_owned()]),
            ),
        );
        let (engine, _wake_rx) = SyncEngine::new(
            db,
            None,
            HashMap::new(),
            ignorers,
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );

        // Configured folder: prunes the user pattern and the system temp; keeps
        // an ordinary file.
        let docs = engine.effective_ignorer("docs");
        assert!(
            docs.is_ignored_path("debug.log", false),
            "user *.log pruned"
        );
        assert!(
            docs.is_ignored_path(".syncden.abc.tmp", false),
            "system temp pruned"
        );
        assert!(
            !docs.is_ignored_path("keep.txt", false),
            "ordinary file kept"
        );

        // Unconfigured folder: system patterns only, so the temp is pruned but
        // another folder's user pattern does not leak in.
        let absent = engine.effective_ignorer("absent");
        assert!(
            absent.is_ignored_path(".syncden.abc.tmp", false),
            "system temp pruned on fallback"
        );
        assert!(
            !absent.is_ignored_path("debug.log", false),
            "no user pattern leaks into the fallback"
        );

        std::fs::remove_dir_all(&dir).ok();
    }
    /// An engine over a real folder root (`"f"`) and a fresh ledger, for the
    /// directory-rename expansion tests. Answers the scratch dir to clean up.
    async fn engine_with_root(tag: &str) -> (SyncEngine, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "syncden-expand-{tag}-{}",
            crate::test_scratch::unique()
        ));
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let mut roots = HashMap::new();
        roots.insert("f".to_owned(), root.clone());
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
        // Keep the wake receiver alive, as production does.
        std::mem::forget(wake_rx);
        (engine, dir, root)
    }

    /// Write `rel` on disk without tracking it.
    fn write_disk(root: &std::path::Path, rel: &str, content: &str) {
        let abs = root.join(rel_to_native(rel));
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, content).unwrap();
    }

    /// Write `rel` on disk and record it in the ledger the way a scan does, so
    /// the row carries the file's own plaintext hash.
    async fn track_disk_file(engine: &SyncEngine, root: &std::path::Path, rel: &str, body: &str) {
        write_disk(root, rel, body);
        let abs = root.join(rel_to_native(rel));
        let hash = crate::scan::hash::hash_file(&abs).unwrap();
        engine
            .db
            .scan_upsert_batch_at_rest(
                "f".to_owned(),
                vec![crate::scan::scanner::ScanRow {
                    relative_path: rel.to_owned(),
                    file_hash: hash,
                    file_size: i64::try_from(body.len()).unwrap(),
                    mtime_nanos: 1,
                    is_directory: false,
                    file_id: None,
                    ctime_nanos: 0,
                    reused: false,
                }],
            )
            .await
            .unwrap();
    }

    /// Record a directory row for `rel` the way the watcher does.
    async fn track_dir(engine: &SyncEngine, rel: &str) {
        engine
            .db
            .scan_upsert_batch_at_rest(
                "f".to_owned(),
                vec![crate::scan::scanner::ScanRow {
                    relative_path: rel.to_owned(),
                    file_hash: String::new(),
                    file_size: 0,
                    mtime_nanos: 1,
                    is_directory: true,
                    file_id: None,
                    ctime_nanos: 0,
                    reused: false,
                }],
            )
            .await
            .unwrap();
    }

    /// The ledger row at `rel`, if any.
    async fn row_at(engine: &SyncEngine, rel: &str) -> Option<crate::db::tracked_files::LocalRow> {
        engine
            .db
            .list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
    }

    /// The plaintext hash the ledger records for `rel`.
    async fn hash_at(engine: &SyncEngine, rel: &str) -> Option<String> {
        engine
            .db
            .content_at_path("f".to_owned(), rel.to_owned())
            .await
            .unwrap()
            .map(|c| c.file_hash)
    }

    /// A one-child directory is renamed while an untracked same-name file with
    /// other bytes sits elsewhere: the moved identity lands on its own bytes at
    /// the real destination, never on the intruder.
    #[tokio::test]
    async fn expansion_moves_the_subtree_onto_its_own_content_not_a_same_name_intruder() {
        let (engine, dir, root) = engine_with_root("intruder").await;
        track_disk_file(&engine, &root, "reports/q3.txt", "REAL").await;
        track_dir(&engine, "reports").await;
        let identity = row_at(&engine, "reports/q3.txt")
            .await
            .unwrap()
            .file_identity_id;
        // The intruder: same basename, other bytes, still untracked.
        write_disk(&root, "inbox/q3.txt", "INTRUDER");
        std::fs::rename(root.join("reports"), root.join("archive")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "reports")
                .await
                .moved(),
            "the destination is resolvable from the child's own bytes"
        );

        let moved = row_at(&engine, "archive/q3.txt")
            .await
            .expect("the child moved to the real destination");
        assert_eq!(moved.file_identity_id, identity, "and it kept its identity");
        assert!(
            row_at(&engine, "reports/q3.txt").await.is_none(),
            "the old path is vacated"
        );
        assert!(
            row_at(&engine, "inbox/q3.txt").await.is_none(),
            "and no row was ever pointed at the intruder"
        );
        // The directory itself moved too, by identity.
        assert!(row_at(&engine, "archive").await.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Two content-identical same-name candidates under two prefixes: the
    /// expansion writes nothing (no repoint, no tombstone) and requests a
    /// folder rescan under its own reason.
    #[tokio::test]
    async fn an_ambiguous_destination_writes_nothing_and_asks_for_a_rescan() {
        let (engine, dir, root) = engine_with_root("ambiguous").await;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<crate::watch::RescanRequest>();
        engine.set_rescan_sink(crate::watch::RescanSender::new(
            tx,
            Arc::clone(engine.work_in_hand()),
        ));
        track_disk_file(&engine, &root, "reports/q3.txt", "SAME").await;
        track_dir(&engine, "reports").await;
        // A byte-identical copy being written elsewhere, still untracked.
        write_disk(&root, "backup/q3.txt", "SAME");
        std::fs::rename(root.join("reports"), root.join("archive")).unwrap();

        assert!(
            !engine
                .reconcile_directory_prefix("f", &root, "reports")
                .await
                .moved(),
            "an ambiguous destination is not a resolution"
        );

        assert!(
            row_at(&engine, "reports/q3.txt").await.is_some(),
            "the row stays where it is: no repoint"
        );
        assert_eq!(
            row_at(&engine, "reports/q3.txt").await.unwrap().status,
            syncden_ipc_contract::files::FileStatus::Pending,
            "and no tombstone — a delete here would reach every peer"
        );
        assert!(
            row_at(&engine, "archive/q3.txt").await.is_none(),
            "nor was anything placed at either candidate"
        );
        assert!(row_at(&engine, "backup/q3.txt").await.is_none());
        let req = rx.try_recv().expect("a rescan was requested");
        assert_eq!(req.folder_id, "f");
        assert_eq!(
            req.reason,
            crate::metrics::WatchRescanReason::DirRenameUnresolved
        );
        assert!(
            engine.work_in_hand().is_busy(),
            "the requested rescan is work in hand until it is taken"
        );
        drop(req);
        assert!(!engine.work_in_hand().is_busy());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `move_child` repoints the identity onto different bytes only under a
    /// prefix proved by content, whatever the vote saw.
    #[tokio::test]
    async fn move_child_refuses_foreign_bytes_under_an_inferred_prefix() {
        let (engine, dir, root) = engine_with_root("foreign").await;
        track_disk_file(&engine, &root, "src/a.txt", "MINE").await;
        let recorded = hash_at(&engine, "src/a.txt").await.unwrap();
        write_disk(&root, "dst/a.txt", "SOMEONE ELSE'S");

        assert_eq!(
            engine
                .move_child(
                    "f",
                    &root,
                    "src/a.txt",
                    "dst/a.txt",
                    &recorded,
                    Evidence::Inferred,
                    ChildWrite::OwnRename
                )
                .await,
            ChildOutcome::Blocked,
            "a name is not enough to publish a stranger's bytes under this identity"
        );
        assert!(row_at(&engine, "src/a.txt").await.is_some());
        assert!(row_at(&engine, "dst/a.txt").await.is_none());

        // Under a content-proved prefix the same mismatch is the child's own
        // edit, adopted on one identity with the rename.
        assert_eq!(
            engine
                .move_child(
                    "f",
                    &root,
                    "src/a.txt",
                    "dst/a.txt",
                    &recorded,
                    Evidence::Proved,
                    ChildWrite::OwnRename
                )
                .await,
            ChildOutcome::Adopted
        );
        assert!(row_at(&engine, "src/a.txt").await.is_none());
        assert_eq!(
            hash_at(&engine, "dst/a.txt").await.unwrap(),
            crate::scan::hash::hash_file(&root.join("dst").join("a.txt")).unwrap(),
            "the moved row records the bytes that are actually there"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A pure move: the destination holds exactly the recorded bytes, so the row
    /// is repointed under either evidence.
    #[tokio::test]
    async fn move_child_moves_matching_bytes_whatever_the_evidence() {
        let (engine, dir, root) = engine_with_root("matching").await;
        track_disk_file(&engine, &root, "src/a.txt", "MINE").await;
        let recorded = hash_at(&engine, "src/a.txt").await.unwrap();
        write_disk(&root, "dst/a.txt", "MINE");

        assert_eq!(
            engine
                .move_child(
                    "f",
                    &root,
                    "src/a.txt",
                    "dst/a.txt",
                    &recorded,
                    Evidence::Inferred,
                    ChildWrite::OwnRename
                )
                .await,
            ChildOutcome::Moved
        );
        assert!(row_at(&engine, "dst/a.txt").await.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A child whose place in the moved tree is empty is tombstoned under a
    /// proved destination and left alone under an inferred one.
    #[tokio::test]
    async fn a_child_missing_from_the_moved_tree_tombstones_only_on_proof() {
        let (engine, dir, root) = engine_with_root("missing").await;
        track_disk_file(&engine, &root, "src/a.txt", "MINE").await;
        let recorded = hash_at(&engine, "src/a.txt").await.unwrap();
        std::fs::create_dir_all(root.join("dst")).unwrap();

        assert_eq!(
            engine
                .move_child(
                    "f",
                    &root,
                    "src/a.txt",
                    "dst/a.txt",
                    &recorded,
                    Evidence::Inferred,
                    ChildWrite::OwnRename
                )
                .await,
            ChildOutcome::Blocked
        );
        assert!(
            row_at(&engine, "src/a.txt").await.is_some(),
            "left in place, and the expansion rescans the folder for it"
        );

        assert_eq!(
            engine
                .move_child(
                    "f",
                    &root,
                    "src/a.txt",
                    "dst/a.txt",
                    &recorded,
                    Evidence::Proved,
                    ChildWrite::OwnRename
                )
                .await,
            ChildOutcome::Tombstoned
        );
        // The row never reached the relay, so it is dropped outright.
        assert!(row_at(&engine, "src/a.txt").await.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A directory child moves when a directory is at the destination, is
    /// refused when a file is, and is tombstoned at an empty place only on
    /// proof.
    #[tokio::test]
    async fn move_dir_child_follows_the_same_rule_with_existence_as_its_content() {
        let (engine, dir, root) = engine_with_root("dirchild").await;
        track_dir(&engine, "src/sub").await;
        std::fs::create_dir_all(root.join("dst").join("sub")).unwrap();
        assert_eq!(
            engine
                .move_dir_child(
                    "f",
                    &root,
                    "src/sub",
                    "dst/sub",
                    Evidence::Inferred,
                    ChildWrite::OwnRename,
                )
                .await,
            ChildOutcome::Moved,
            "a real directory at the destination IS a directory's content answer"
        );
        assert!(row_at(&engine, "dst/sub").await.is_some());

        // A file occupying the destination path: refused, row left in place.
        track_dir(&engine, "src/other").await;
        write_disk(&root, "dst/other", "a file, not a directory");
        assert_eq!(
            engine
                .move_dir_child(
                    "f",
                    &root,
                    "src/other",
                    "dst/other",
                    Evidence::Proved,
                    ChildWrite::OwnRename,
                )
                .await,
            ChildOutcome::Blocked
        );
        assert!(row_at(&engine, "src/other").await.is_some());

        // Nothing there at all: gone under proof, left alone otherwise.
        track_dir(&engine, "src/empty").await;
        assert_eq!(
            engine
                .move_dir_child(
                    "f",
                    &root,
                    "src/empty",
                    "dst/empty",
                    Evidence::Inferred,
                    ChildWrite::OwnRename,
                )
                .await,
            ChildOutcome::Blocked
        );
        assert_eq!(
            engine
                .move_dir_child(
                    "f",
                    &root,
                    "src/empty",
                    "dst/empty",
                    Evidence::Proved,
                    ChildWrite::OwnRename,
                )
                .await,
            ChildOutcome::Tombstoned
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Settle every queued row as the relay's version `seq`, the way a
    /// committed send does.
    async fn settle_queued(engine: &SyncEngine, seq: i64) {
        use crate::db::tracked_files::RemoteVersion;
        for row in engine
            .db
            .next_pending_batch(100, vec!["f".to_owned()])
            .await
            .unwrap()
        {
            assert!(engine.db.mark_uploading(row.id).await.unwrap());
            assert!(
                engine
                    .db
                    .mark_synced_if_hash(
                        row.id,
                        row.file_hash.clone(),
                        row.file_hash,
                        RemoteVersion::content(seq, seq),
                    )
                    .await
                    .unwrap()
            );
        }
    }

    /// The paths the next send would claim.
    async fn queued_paths(engine: &SyncEngine) -> Vec<String> {
        engine
            .db
            .next_pending_batch(100, vec!["f".to_owned()])
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.relative_path)
            .collect()
    }

    /// A folder move is one write: the folder's own row takes the rename, and
    /// the rows under it follow by path alone, keeping their identity, status
    /// and `old_path`, so nothing but the folder is queued.
    #[tokio::test]
    async fn a_folder_move_queues_only_the_folder_and_carries_the_rows_under_it() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry").await;
        track_disk_file(&engine, &root, "proj/sub/a.txt", "A").await;
        track_dir(&engine, "proj").await;
        track_dir(&engine, "proj/sub").await;
        settle_queued(&engine, 5).await;
        let file = row_at(&engine, "proj/sub/a.txt").await.unwrap();
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        let folder = row_at(&engine, "work").await.unwrap();
        assert_eq!(folder.status, FileStatus::Pending);
        assert_eq!(folder.old_path, "proj");
        for rel in ["work/sub", "work/sub/a.txt"] {
            let row = row_at(&engine, rel).await.expect("carried to the new path");
            assert_eq!(row.status, FileStatus::Synced, "{rel} is not queued");
            assert_eq!(row.old_path, "", "{rel} announces no rename of its own");
        }
        let carried = row_at(&engine, "work/sub/a.txt").await.unwrap();
        assert_eq!(carried.file_identity_id, file.file_identity_id);
        assert_eq!(carried.remote_seq, file.remote_seq);
        assert_eq!(queued_paths(&engine).await, ["work"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A file edited on the way is carried like the rest and queued as a
    /// content change of its own identity, never as a rename.
    #[tokio::test]
    async fn a_file_edited_during_its_folders_move_queues_only_its_content() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry-edit").await;
        track_disk_file(&engine, &root, "proj/a.txt", "A").await;
        track_disk_file(&engine, &root, "proj/b.txt", "B").await;
        track_dir(&engine, "proj").await;
        settle_queued(&engine, 5).await;
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();
        write_disk(&root, "work/a.txt", "A, EDITED");

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        let edited = row_at(&engine, "work/a.txt").await.unwrap();
        assert_eq!(edited.status, FileStatus::Pending);
        assert_eq!(edited.old_path, "", "a content change, not a rename");
        assert_eq!(
            hash_at(&engine, "work/a.txt").await.unwrap(),
            crate::scan::hash::hash_file(&root.join("work").join("a.txt")).unwrap()
        );
        assert_eq!(
            row_at(&engine, "work/b.txt").await.unwrap().status,
            FileStatus::Synced
        );
        let mut queued = queued_paths(&engine).await;
        queued.sort();
        assert_eq!(queued, ["work", "work/a.txt"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The relay's move of the folder moves a path this device ignores along
    /// with the rest, and so did the disk: its row follows, still ignored.
    #[tokio::test]
    async fn an_ignored_row_follows_its_folders_move() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry-ignored").await;
        track_disk_file(&engine, &root, "proj/a.txt", "A").await;
        track_disk_file(&engine, &root, "proj/skip.log", "LOG").await;
        track_dir(&engine, "proj").await;
        settle_queued(&engine, 5).await;
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["*.log"]),
        );
        engine
            .db
            .mark_ignored("f".to_owned(), "proj/skip.log".to_owned())
            .await
            .unwrap();
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        assert!(row_at(&engine, "proj/skip.log").await.is_none());
        assert_eq!(
            row_at(&engine, "work/skip.log").await.unwrap().status,
            FileStatus::Ignored
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A pattern anchored to the folder's old name matches nothing at its new
    /// one: the carried row syncs again.
    #[tokio::test]
    async fn an_ignored_row_its_folders_move_carries_out_of_its_pattern_syncs_again() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry-ignored-out").await;
        track_disk_file(&engine, &root, "proj/a.txt", "A").await;
        track_disk_file(&engine, &root, "proj/skip.log", "LOG").await;
        track_dir(&engine, "proj").await;
        settle_queued(&engine, 5).await;
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["proj/skip.log"]),
        );
        engine
            .db
            .mark_ignored("f".to_owned(), "proj/skip.log".to_owned())
            .await
            .unwrap();
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        assert!(row_at(&engine, "proj/skip.log").await.is_none());
        assert_eq!(
            row_at(&engine, "work/skip.log").await.unwrap().status,
            FileStatus::Synced
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A directory the ledger holds no row for cannot carry anything: each
    /// row under it is renamed on its own.
    #[tokio::test]
    async fn rows_under_a_directory_with_no_row_are_renamed_on_their_own() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry-none").await;
        track_disk_file(&engine, &root, "proj/a.txt", "A").await;
        settle_queued(&engine, 5).await;
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        let row = row_at(&engine, "work/a.txt").await.unwrap();
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.old_path, "proj/a.txt");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The folder's ignorer as the saves-only allow-list.
    fn saves_only(engine: &SyncEngine) {
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["*", "!*.sav"]),
        );
    }

    /// Under a directory `*` skips, a save a later `!` line brings back is
    /// tracked; the directory and the ROM beside it are not.
    #[tokio::test]
    async fn watch_event_under_a_descended_directory_is_tracked() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("descended-create").await;
        saves_only(&engine);
        write_disk(&root, "Game/slot.sav", "SAVE");
        write_disk(&root, "Game/rom.nds", "ROM");

        assert_eq!(
            engine.apply_watch_event(created("Game")).await,
            WatchApply::Ignored
        );
        assert_eq!(
            engine.apply_watch_event(created("Game/slot.sav")).await,
            WatchApply::Changed
        );
        assert_eq!(
            engine.apply_watch_event(created("Game/rom.nds")).await,
            WatchApply::Ignored
        );

        assert_eq!(
            row_at(&engine, "Game/slot.sav").await.unwrap().status,
            FileStatus::Pending
        );
        assert!(row_at(&engine, "Game").await.is_none());
        assert!(row_at(&engine, "Game/rom.nds").await.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A directory `*` skips is renamed as one event at a skipped path, and
    /// still moves the save under it, by a rename of its own.
    #[tokio::test]
    async fn rename_of_a_descended_directory_moves_its_tracked_files() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("descended-rename").await;
        saves_only(&engine);
        track_disk_file(&engine, &root, "Pokemon/black.sav", "SAVE").await;
        settle_queued(&engine, 5).await;
        write_disk(&root, "Pokemon/black.nds", "ROM");
        std::fs::rename(root.join("Pokemon"), root.join("Pocket")).unwrap();

        assert_eq!(
            engine.apply_watch_event(deleted("Pokemon")).await,
            WatchApply::Changed
        );

        assert!(row_at(&engine, "Pokemon/black.sav").await.is_none());
        let moved = row_at(&engine, "Pocket/black.sav").await.unwrap();
        assert_eq!(moved.status, FileStatus::Pending);
        assert_eq!(moved.old_path, "Pokemon/black.sav");
        assert!(row_at(&engine, "Pocket").await.is_none());
        assert!(row_at(&engine, "Pocket/black.nds").await.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An included directory renamed to a name the patterns skip leaves what
    /// syncs: the directory and the file now skipped go as deletes, and the
    /// save a later `!` line keeps moves by a rename of its own.
    #[tokio::test]
    async fn renaming_a_directory_into_a_skipped_name_moves_only_what_still_syncs() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("rename-into-skipped").await;
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["build/", "!*.sav"]),
        );
        track_disk_file(&engine, &root, "src/x.sav", "SAVE").await;
        track_disk_file(&engine, &root, "src/a.txt", "TEXT").await;
        track_dir(&engine, "src").await;
        settle_queued(&engine, 5).await;
        std::fs::rename(root.join("src"), root.join("build")).unwrap();

        engine.reconcile_directory_prefix("f", &root, "src").await;

        let moved = row_at(&engine, "build/x.sav").await.unwrap();
        assert_eq!(moved.status, FileStatus::Pending);
        assert_eq!(moved.old_path, "src/x.sav");
        assert_eq!(
            row_at(&engine, "src/a.txt").await.unwrap().status,
            FileStatus::PendingDelete
        );
        assert_eq!(
            row_at(&engine, "src").await.unwrap().status,
            FileStatus::PendingDelete
        );
        assert!(row_at(&engine, "build").await.is_none());
        assert!(row_at(&engine, "build/a.txt").await.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A directory that is gone is judged as the directory its row says it
    /// was: `*` skips the name as a file, but `!*/` brings it back as a
    /// directory, so its delete reaches the rows under it.
    #[tokio::test]
    async fn gone_included_directory_is_not_priced_as_an_ignored_file() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("gone-included-dir").await;
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["*", "!*/", "!*.txt"]),
        );
        track_dir(&engine, "docs").await;
        track_disk_file(&engine, &root, "docs/a.txt", "A").await;
        settle_queued(&engine, 5).await;
        std::fs::remove_dir_all(root.join("docs")).unwrap();

        assert_eq!(
            engine.apply_watch_event(deleted("docs")).await,
            WatchApply::Changed
        );

        assert_eq!(
            row_at(&engine, "docs/a.txt").await.unwrap().status,
            FileStatus::PendingDelete
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A directory whose create the relay never committed carries nothing,
    /// even though its own row moves: the files under it reached the relay
    /// placed by path, so its rename (a create there) would not move them, and
    /// each is renamed on its own.
    #[tokio::test]
    async fn rows_under_a_directory_the_relay_has_not_committed_are_renamed_on_their_own() {
        use syncden_ipc_contract::files::FileStatus;
        let (engine, dir, root) = engine_with_root("carry-uncommitted").await;
        track_disk_file(&engine, &root, "proj/a.txt", "A").await;
        settle_queued(&engine, 5).await;
        track_dir(&engine, "proj").await;
        std::fs::rename(root.join("proj"), root.join("work")).unwrap();

        assert!(
            engine
                .reconcile_directory_prefix("f", &root, "proj")
                .await
                .moved()
        );

        assert!(row_at(&engine, "work").await.is_some(), "the folder moved");
        let row = row_at(&engine, "work/a.txt").await.unwrap();
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.old_path, "proj/a.txt");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn created(rel: &str) -> WatchEvent {
        WatchEvent::Created {
            folder_id: "f".to_owned(),
            rel: rel.to_owned(),
        }
    }

    fn deleted(rel: &str) -> WatchEvent {
        WatchEvent::Deleted {
            folder_id: "f".to_owned(),
            rel: rel.to_owned(),
        }
    }

    /// A file an earlier download placed at `rel` (`body`), whose fetch of a
    /// newer version is now in flight: the row reads `downloading` while it
    /// still records the placed bytes, and their node when `with_file_id`
    /// holds. Returns the identity, or `None` when a file ID was asked for and
    /// the temp dir's filesystem records none (the caller then skips).
    async fn placed_then_refetching(
        engine: &SyncEngine,
        root: &std::path::Path,
        rel: &str,
        body: &str,
        with_file_id: bool,
    ) -> Option<String> {
        use crate::db::tracked_files::{DownloadClaim, RemoteVersion};
        write_disk(root, rel, body);
        let abs = root.join(rel_to_native(rel));
        let file_id = if with_file_id {
            Some(Volume::of(root).and_then(|v| v.file_id_at(&abs))?)
        } else {
            None
        };
        let hash = crate::scan::hash::hash_file(&abs).unwrap();
        let identity = "placed-identity".to_owned();
        assert!(matches!(
            claim_download(engine, rel, &identity).await,
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            engine
                .db
                .mark_synced_preserving_newer(
                    "f".to_owned(),
                    rel.to_owned(),
                    identity.clone(),
                    hash.clone(),
                    hash,
                    RemoteVersion::content(5, 5),
                    i64::try_from(body.len()).unwrap(),
                    1,
                    file_id,
                )
                .await
                .unwrap()
        );
        assert!(matches!(
            claim_download(engine, rel, &identity).await,
            DownloadClaim::Claimed { .. }
        ));
        Some(identity)
    }

    /// Claim `rel` for a fetch of `identity`, as the reconcile does before it
    /// downloads.
    async fn claim_download(
        engine: &SyncEngine,
        rel: &str,
        identity: &str,
    ) -> crate::db::tracked_files::DownloadClaim {
        engine
            .db
            .begin_download("f".to_owned(), rel.to_owned(), identity.to_owned())
            .await
            .unwrap()
    }

    /// Assert the row that was at `from` now sits at `to` under `identity`,
    /// queued as a rename of `from`, and that nothing is left at `from`.
    async fn assert_renamed(engine: &SyncEngine, from: &str, to: &str, identity: &str) {
        let moved = row_at(engine, to).await.expect("a row at the destination");
        assert_eq!(
            moved.file_identity_id, identity,
            "the move kept the identity"
        );
        assert_eq!(moved.old_path, from, "queued as a rename of the source");
        assert_eq!(
            moved.status,
            syncden_ipc_contract::files::FileStatus::Pending
        );
        assert!(
            row_at(engine, from).await.is_none(),
            "nothing is left at the source to announce a delete for"
        );
    }

    /// A file moved and then edited while a fetch of its newer version is in
    /// flight keeps its identity, paired by file ID while the row still reads
    /// `downloading`. The source's own delete then finds no row to tombstone.
    #[tokio::test]
    async fn a_file_moved_mid_download_keeps_its_identity_by_file_id() {
        let (engine, dir, root) = engine_with_root("moved-mid-fetch-id").await;
        let Some(identity) =
            placed_then_refetching(&engine, &root, "dir1/big.bin", "v1", true).await
        else {
            std::fs::remove_dir_all(&dir).ok();
            return;
        };
        std::fs::create_dir_all(root.join("dir2")).unwrap();
        std::fs::rename(root.join("dir1/big.bin"), root.join("dir2/big.bin")).unwrap();
        std::fs::write(root.join("dir2/big.bin"), "v1 edited after the move").unwrap();

        assert_eq!(
            engine.apply_watch_event(created("dir2/big.bin")).await,
            WatchApply::Changed
        );
        assert_eq!(
            engine.apply_watch_event(deleted("dir1/big.bin")).await,
            WatchApply::Unchanged
        );

        assert_renamed(&engine, "dir1/big.bin", "dir2/big.bin", &identity).await;
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The same move where no file ID was recorded (a filesystem without
    /// stable IDs): the bytes at the destination are the ones the
    /// `downloading` row records, and its path is gone, so it is a rename.
    #[tokio::test]
    async fn a_file_moved_mid_download_keeps_its_identity_by_content() {
        let (engine, dir, root) = engine_with_root("moved-mid-fetch-content").await;
        let identity = placed_then_refetching(&engine, &root, "dir1/big.bin", "v1", false)
            .await
            .unwrap();
        std::fs::create_dir_all(root.join("dir2")).unwrap();
        std::fs::rename(root.join("dir1/big.bin"), root.join("dir2/big.bin")).unwrap();

        assert_eq!(
            engine.apply_watch_event(created("dir2/big.bin")).await,
            WatchApply::Changed
        );
        assert_eq!(
            engine.apply_watch_event(deleted("dir1/big.bin")).await,
            WatchApply::Unchanged
        );

        assert_renamed(&engine, "dir1/big.bin", "dir2/big.bin", &identity).await;
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A renamed directory's node settles before the directory's own event:
    /// the directory moves with it, as a whole, by its file ID, rather than
    /// the node pairing alone and leaving the directory to follow bare. The
    /// directory's own event and the source's delete then change nothing.
    #[tokio::test]
    async fn a_node_settling_before_its_moved_directory_moves_the_directory() {
        let (engine, dir, root) = engine_with_root("node-before-its-dir").await;
        let Some(volume) = Volume::of(&root) else {
            std::fs::remove_dir_all(&dir).ok();
            return;
        };
        write_disk(&root, "reports/q3.txt", "REAL");
        let mut rows = Vec::new();
        for (rel, is_directory) in [("reports", true), ("reports/q3.txt", false)] {
            let abs = root.join(rel_to_native(rel));
            rows.push(crate::scan::scanner::ScanRow {
                relative_path: rel.to_owned(),
                file_hash: if is_directory {
                    String::new()
                } else {
                    crate::scan::hash::hash_file(&abs).unwrap()
                },
                file_size: if is_directory { 0 } else { 4 },
                mtime_nanos: 1,
                is_directory,
                file_id: volume.file_id_at(&abs),
                ctime_nanos: 0,
                reused: false,
            });
        }
        engine
            .db
            .scan_upsert_batch_at_rest("f".to_owned(), rows)
            .await
            .unwrap();
        let dir_identity = row_at(&engine, "reports").await.unwrap().file_identity_id;
        let file_identity = row_at(&engine, "reports/q3.txt")
            .await
            .unwrap()
            .file_identity_id;
        std::fs::rename(root.join("reports"), root.join("archive")).unwrap();

        assert_eq!(
            engine.apply_watch_event(created("archive/q3.txt")).await,
            WatchApply::Unchanged,
            "the node itself holds no change of its own once its directory moved"
        );
        let moved_dir = row_at(&engine, "archive")
            .await
            .expect("the directory moved with its first node to settle");
        assert_eq!(moved_dir.file_identity_id, dir_identity);
        assert_eq!(
            row_at(&engine, "archive/q3.txt")
                .await
                .expect("the node moved with it")
                .file_identity_id,
            file_identity
        );
        assert!(row_at(&engine, "reports").await.is_none());

        assert_eq!(
            engine
                .apply_watch_event(WatchEvent::Renamed {
                    folder_id: "f".to_owned(),
                    rel: "archive".to_owned(),
                })
                .await,
            WatchApply::Unchanged
        );
        assert_eq!(
            engine.apply_watch_event(deleted("reports")).await,
            WatchApply::Unchanged
        );
        assert_eq!(
            row_at(&engine, "archive").await.unwrap().file_identity_id,
            dir_identity
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A subdirectory of a moved directory can settle first too: it moves its
    /// directory, and every node inside, before it would be paired alone.
    #[tokio::test]
    async fn a_subdirectory_settling_before_its_moved_directory_moves_the_directory() {
        let (engine, dir, root) = engine_with_root("subdir-before-its-dir").await;
        let Some(volume) = Volume::of(&root) else {
            std::fs::remove_dir_all(&dir).ok();
            return;
        };
        write_disk(&root, "reports/2025/q3.txt", "REAL");
        let mut rows = Vec::new();
        for (rel, is_directory) in [
            ("reports", true),
            ("reports/2025", true),
            ("reports/2025/q3.txt", false),
        ] {
            let abs = root.join(rel_to_native(rel));
            rows.push(crate::scan::scanner::ScanRow {
                relative_path: rel.to_owned(),
                file_hash: if is_directory {
                    String::new()
                } else {
                    crate::scan::hash::hash_file(&abs).unwrap()
                },
                file_size: if is_directory { 0 } else { 4 },
                mtime_nanos: 1,
                is_directory,
                file_id: volume.file_id_at(&abs),
                ctime_nanos: 0,
                reused: false,
            });
        }
        engine
            .db
            .scan_upsert_batch_at_rest("f".to_owned(), rows)
            .await
            .unwrap();
        let dir_identity = row_at(&engine, "reports").await.unwrap().file_identity_id;
        let sub_identity = row_at(&engine, "reports/2025")
            .await
            .unwrap()
            .file_identity_id;
        std::fs::rename(root.join("reports"), root.join("archive")).unwrap();

        assert_eq!(
            engine.apply_watch_event(created("archive/2025")).await,
            WatchApply::Unchanged,
            "the subdirectory holds no change of its own once its directory moved"
        );
        assert_eq!(
            row_at(&engine, "archive")
                .await
                .expect("the directory moved with its subdirectory")
                .file_identity_id,
            dir_identity
        );
        assert_eq!(
            row_at(&engine, "archive/2025")
                .await
                .expect("the subdirectory moved with it")
                .file_identity_id,
            sub_identity
        );
        assert!(row_at(&engine, "archive/2025/q3.txt").await.is_some());
        assert!(row_at(&engine, "reports").await.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A first fetch holds no bytes on this disk, so a new file turning up
    /// elsewhere is never that fetch moved: it takes an identity of its own.
    #[tokio::test]
    async fn a_new_file_is_not_a_first_fetch_moved() {
        let (engine, dir, root) = engine_with_root("first-fetch-source").await;
        engine
            .db
            .begin_download(
                "f".to_owned(),
                "a.txt".to_owned(),
                "remote-identity".to_owned(),
            )
            .await
            .unwrap();
        write_disk(&root, "b.txt", "a new file");

        assert_eq!(
            engine.apply_watch_event(created("b.txt")).await,
            WatchApply::Changed
        );

        let fresh = row_at(&engine, "b.txt")
            .await
            .expect("the new file is tracked");
        assert_ne!(fresh.file_identity_id, "remote-identity");
        assert!(fresh.old_path.is_empty(), "a create, not a rename");
        assert_eq!(
            row_at(&engine, "a.txt").await.map(|r| r.status),
            Some(syncden_ipc_contract::files::FileStatus::Downloading)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A disappearance at a first fetch's path is not the user deleting it:
    /// nothing of it was ever there, so the fetch keeps the row.
    #[tokio::test]
    async fn a_delete_at_a_first_fetchs_path_is_not_a_local_deletion() {
        let (engine, dir, _root) = engine_with_root("first-fetch-delete").await;
        engine
            .db
            .begin_download(
                "f".to_owned(),
                "a.txt".to_owned(),
                "remote-identity".to_owned(),
            )
            .await
            .unwrap();

        assert_eq!(
            engine.apply_watch_event(deleted("a.txt")).await,
            WatchApply::Unchanged
        );

        assert_eq!(
            row_at(&engine, "a.txt").await.map(|r| r.status),
            Some(syncden_ipc_contract::files::FileStatus::Downloading)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_moved_directory_is_one_rename_from_its_old_path() {
        let fate = DirectoryFate::Moved {
            to: "papers".to_owned(),
            changed: true,
        };
        assert_eq!(
            fate.activity("docs"),
            Some((
                "papers".to_owned(),
                LocalChange {
                    event_type: FileEventType::Renamed,
                    is_directory: true,
                    old_path: Some("docs".to_owned()),
                }
            ))
        );
    }

    #[test]
    fn a_deleted_directory_is_one_delete() {
        let fate = DirectoryFate::Deleted { changed: true };
        assert_eq!(
            fate.activity("docs"),
            Some((
                "docs".to_owned(),
                LocalChange::new(FileEventType::Deleted, true)
            ))
        );
    }

    #[test]
    fn an_expansion_that_wrote_nothing_records_nothing() {
        let blocked_move = DirectoryFate::Moved {
            to: "papers".to_owned(),
            changed: false,
        };
        assert_eq!(blocked_move.activity("docs"), None);
        assert_eq!(
            DirectoryFate::Deleted { changed: false }.activity("docs"),
            None
        );
        assert_eq!(DirectoryFate::Unresolved.activity("docs"), None);
    }

    #[test]
    fn a_directory_emptied_into_the_folder_root_is_one_delete() {
        let fate = DirectoryFate::Moved {
            to: String::new(),
            changed: true,
        };
        assert_eq!(
            fate.activity("docs"),
            Some((
                "docs".to_owned(),
                LocalChange::new(FileEventType::Deleted, true)
            ))
        );
    }

    /// An accepted announce hands back the recorded folders it carried, once:
    /// the next announce of the same set reconciles nothing again.
    #[tokio::test]
    async fn an_accepted_announce_takes_the_recorded_folders_it_carried() {
        let (engine, dir, _root) = engine_with_root("announce-carried").await;
        engine.mark_unannounced("f");

        assert_eq!(
            engine.take_unannounced(&["f".to_owned()]),
            vec!["f".to_owned()]
        );
        assert!(engine.take_unannounced(&["f".to_owned()]).is_empty());

        std::fs::remove_dir_all(&dir).ok();
    }

    /// A recorded folder the announce did not carry stays recorded while it
    /// is configured, and is forgotten once it is not.
    #[tokio::test]
    async fn a_folder_the_announce_missed_stays_recorded_only_while_configured() {
        let (engine, dir, _root) = engine_with_root("announce-missed").await;
        engine.mark_unannounced("f");
        engine.mark_unannounced("removed");

        assert!(engine.take_unannounced(&[]).is_empty());
        assert_eq!(
            engine.take_unannounced(&["f".to_owned(), "removed".to_owned()]),
            vec!["f".to_owned()]
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
