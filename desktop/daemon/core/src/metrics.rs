//! The daemon's Prometheus `/metrics` exposition (text format 0.0.4), served on
//! an optional localhost listener (`SYNCDEN_METRICS_ADDR`): the upload queue,
//! the engine's [`SyncCounters`] and the watcher's [`WatchCounters`]. Every
//! label is a bounded enum rendered from boot at zero. External tests depend on
//! the metric names.

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Router;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::get;
use syncden_ipc_contract::folders::watch_status;
use tokio::net::TcpListener;

use crate::db::DbHandle;
use crate::watch::WatcherManager;

/// The `kind` label of `syncden_watch_events_total`: the mapped kind of an
/// event the watcher handed to the settle pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEventKind {
    Created,
    Modified,
    Deleted,
    Renamed,
}

impl WatchEventKind {
    /// How many label values there are (the counter vector's width).
    pub const COUNT: usize = 4;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] =
        [Self::Created, Self::Modified, Self::Deleted, Self::Renamed];

    /// The label value.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }
}

/// The `reason` label of `syncden_watch_events_dropped_total`: why an accepted
/// event never reached the ledger. Each accepted event counts once, as one
/// apply or one drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchDropReason {
    /// The path matches an ignore pattern, including the daemon's own
    /// `.syncden.*.tmp` download temps.
    Ignored,
    /// The folder's root was gone when the event settled; the folder is held
    /// and the rescan after the root returns re-derives the state.
    UnhealthyRoot,
    /// A delete whose path was present again at settle (a delete-then-recreate
    /// inside the window).
    StaleDelete,
}

impl WatchDropReason {
    /// How many label values there are (the counter vector's width).
    pub const COUNT: usize = 3;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] = [Self::Ignored, Self::UnhealthyRoot, Self::StaleDelete];

    /// The label value.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Ignored => "ignored",
            Self::UnhealthyRoot => "unhealthy_root",
            Self::StaleDelete => "stale_delete",
        }
    }
}

/// The `class` label of `syncden_watch_applies_total`: the settle class
/// (`watch::settle::SettleClass`) of an event handed to the engine after its
/// window. The series counts apply attempts, retries included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchApplyClass {
    Cold,
    NewPath,
    Hot,
    Disappearance,
}

impl WatchApplyClass {
    /// How many label values there are (the counter vector's width).
    pub const COUNT: usize = 4;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] =
        [Self::Cold, Self::NewPath, Self::Hot, Self::Disappearance];

    /// The label value.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::NewPath => "new_path",
            Self::Hot => "hot",
            Self::Disappearance => "disappearance",
        }
    }
}

/// The `reason` label of `syncden_watch_rescans_total`: what made the watcher
/// trigger a folder rescan, counted at the trigger. Rescans the IPC layer
/// requests are not counted here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchRescanReason {
    /// The backend reported dropped events (`Event::need_rescan()`).
    Overflow,
    /// The backend delivered a hard error item.
    WatcherError,
    /// A file stayed unreadable through every apply retry.
    Unreadable,
    /// A re-arm: the parent sentinel saw the root replaced, a held root came
    /// back, or a degraded folder's retry armed a live watch again.
    Rearm,
    /// A degraded folder's periodic tick (the only wall-clock scan).
    DegradedTick,
    /// A directory rename the expansion could not resolve (an ambiguous or
    /// unreadable destination). The expansion writes nothing, and the rescan
    /// re-tracks the destination.
    DirRenameUnresolved,
}

impl WatchRescanReason {
    /// How many label values there are (the counter vector's width).
    pub const COUNT: usize = 6;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Overflow,
        Self::WatcherError,
        Self::Unreadable,
        Self::Rearm,
        Self::DegradedTick,
        Self::DirRenameUnresolved,
    ];

    /// The label value.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Overflow => "overflow",
            Self::WatcherError => "watcher_error",
            Self::Unreadable => "unreadable",
            Self::Rearm => "rearm",
            Self::DegradedTick => "degraded_tick",
            Self::DirRenameUnresolved => "dir_rename_unresolved",
        }
    }
}

/// The `reason` label of `syncden_scan_deletions_deferred_total`: why one
/// subtractive deletion diff ([`crate::scan::detect_deletions`]) declined to
/// derive deletions. One increment per diff, not per row; each value is a
/// safety action, not an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanDeferReason {
    /// The post-walk root health re-check failed, so no row was nominated and
    /// the folder is held in the `error` state.
    RootUnhealthy,
    /// The walk could not list some directory, or could not classify some
    /// entry, so the rows under that path were not nominated. The next walk
    /// that can read them derives their deletion.
    UnreadablePath,
    /// One of the engine's writes was in flight at a vanished row's path, so
    /// the row was not tombstoned; the path is rechecked once the write is
    /// done ([`crate::sync::SyncEngine::recheck`]).
    EngineWrite,
}

impl ScanDeferReason {
    /// How many label values there are (the counter vector's width).
    pub const COUNT: usize = 3;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] =
        [Self::RootUnhealthy, Self::UnreadablePath, Self::EngineWrite];

    /// The label value.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::RootUnhealthy => "root_unhealthy",
            Self::UnreadablePath => "unreadable_path",
            Self::EngineWrite => "engine_write",
        }
    }
}

/// The `status` label of the `syncden_watch_folders` gauge: the folder watch
/// states, rendered with the IPC contract's `watch_status` literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchFolderStatus {
    Watching,
    Degraded,
    Unarmed,
    OnDemand,
    Error,
    Paused,
}

impl WatchFolderStatus {
    /// How many label values there are (the gauge vector's width).
    pub const COUNT: usize = 6;
    /// Every label value, in rendering order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::Watching,
        Self::Degraded,
        Self::Unarmed,
        Self::OnDemand,
        Self::Error,
        Self::Paused,
    ];

    /// The label value: the contract literal.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Watching => watch_status::WATCHING,
            Self::Degraded => watch_status::DEGRADED,
            Self::Unarmed => watch_status::UNARMED,
            Self::OnDemand => watch_status::ON_DEMAND,
            Self::Error => watch_status::ERROR,
            Self::Paused => watch_status::PAUSED,
        }
    }
}

/// One counter per label value of a bounded label, indexed by the enum's
/// declaration order (`enum as usize`).
#[derive(Debug)]
struct CounterVec<const N: usize>([AtomicU64; N]);

impl<const N: usize> Default for CounterVec<N> {
    fn default() -> Self {
        Self(std::array::from_fn(|_| AtomicU64::new(0)))
    }
}

impl<const N: usize> CounterVec<N> {
    fn inc(&self, index: usize) {
        self.0[index].fetch_add(1, Ordering::Relaxed);
    }

    fn load(&self) -> [u64; N] {
        std::array::from_fn(|i| self.0[i].load(Ordering::Relaxed))
    }
}

/// The watcher's process-cumulative footprint, incremented at the pipeline's
/// decision sites and held inside [`SyncCounters`]. All monotonic.
#[derive(Debug, Default)]
pub struct WatchCounters {
    events: CounterVec<{ WatchEventKind::COUNT }>,
    own_echoes: AtomicU64,
    rechecks: AtomicU64,
    dropped: CounterVec<{ WatchDropReason::COUNT }>,
    applies: CounterVec<{ WatchApplyClass::COUNT }>,
    rescans: CounterVec<{ WatchRescanReason::COUNT }>,
}

impl WatchCounters {
    /// An event of `kind` entered the settle pipeline.
    pub fn inc_event(&self, kind: WatchEventKind) {
        self.events.inc(kind as usize);
    }

    /// An arriving event found its path holding what one of the daemon's own
    /// writes left there (it is still applied at its settle).
    pub fn inc_own_echo(&self) {
        self.own_echoes.fetch_add(1, Ordering::Relaxed);
    }

    /// A path a walk left to one of the engine's writes entered the settle
    /// pipeline, to be judged once that write is done.
    pub fn inc_recheck(&self) {
        self.rechecks.fetch_add(1, Ordering::Relaxed);
    }

    /// An accepted event was discarded for `reason`.
    pub fn inc_dropped(&self, reason: WatchDropReason) {
        self.dropped.inc(reason as usize);
    }

    /// A settled event of `class` was handed to the engine.
    pub fn inc_apply(&self, class: WatchApplyClass) {
        self.applies.inc(class as usize);
    }

    /// The watcher triggered a folder rescan for `reason`.
    pub fn inc_rescan(&self, reason: WatchRescanReason) {
        self.rescans.inc(reason as usize);
    }

    /// A point-in-time copy of every series, for rendering and tests.
    #[must_use]
    pub fn snapshot(&self) -> WatchSnapshot {
        WatchSnapshot {
            events: self.events.load(),
            own_echoes: self.own_echoes.load(Ordering::Relaxed),
            rechecks: self.rechecks.load(Ordering::Relaxed),
            dropped: self.dropped.load(),
            applies: self.applies.load(),
            rescans: self.rescans.load(),
        }
    }
}

/// The watcher counters at one instant, indexed like the label enums' `ALL`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WatchSnapshot {
    pub events: [u64; WatchEventKind::COUNT],
    pub own_echoes: u64,
    pub rechecks: u64,
    pub dropped: [u64; WatchDropReason::COUNT],
    pub applies: [u64; WatchApplyClass::COUNT],
    pub rescans: [u64; WatchRescanReason::COUNT],
}

/// The process-cumulative "no wasted work" counters, shared (`Arc`) between the
/// sync engine (which increments them at the decision sites) and the `/metrics`
/// handler (which reads them on each scrape). All monotonic; never reset.
#[derive(Debug, Default)]
pub struct SyncCounters {
    skipped_same_hash: AtomicU64,
    conflict_copies_created: AtomicU64,
    aborted_local_diverged: AtomicU64,
    tombstones_blocked: AtomicU64,
    reconcile_unconverged: AtomicU64,
    files_hashed: AtomicU64,
    files_reused: AtomicU64,
    deletions_deferred: CounterVec<{ ScanDeferReason::COUNT }>,
    watch: WatchCounters,
}

impl SyncCounters {
    /// A fresh zeroed counter set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A reconcile action was short-circuited because the local disk already
    /// holds the relay's version (hash-equal skip, no download dispatched).
    pub fn inc_skipped_same_hash(&self) {
        self.skipped_same_hash.fetch_add(1, Ordering::Relaxed);
    }

    /// A local file was preserved as a conflict copy beside it before being
    /// overwritten (the mid-download pre-rename guard).
    pub fn inc_conflict_copies_created(&self) {
        self.conflict_copies_created.fetch_add(1, Ordering::Relaxed);
    }

    /// A download was refused because the file at its destination holds content
    /// the ledger does not describe; the bytes were re-tracked for upload.
    pub fn inc_aborted_local_diverged(&self) {
        self.aborted_local_diverged.fetch_add(1, Ordering::Relaxed);
    }

    /// A peer's tombstone could not be applied because disposing of the local
    /// copy failed, so the ledger row was kept and the delete will be planned
    /// again.
    pub fn inc_tombstone_blocked(&self) {
        self.tombstones_blocked.fetch_add(1, Ordering::Relaxed);
    }

    /// A `reconcile_folder` call ran out of passes with work still unapplied
    /// (`Convergence::GaveUp`); the poll loop owes the folder another pass.
    pub fn inc_reconcile_unconverged(&self) {
        self.reconcile_unconverged.fetch_add(1, Ordering::Relaxed);
    }

    /// A folder walk read `hashed` files to hash them and took `reused` as
    /// unchanged from the stat the ledger recorded, unread
    /// ([`crate::scan::scanner::RecordedFile::vouches_for`]).
    pub fn note_walk(&self, hashed: u64, reused: u64) {
        self.files_hashed.fetch_add(hashed, Ordering::Relaxed);
        self.files_reused.fetch_add(reused, Ordering::Relaxed);
    }

    /// The process-cumulative hash-equal-skip count: the `sync_skipped_same_hash`
    /// field of `GET /api/stats`.
    #[must_use]
    pub fn skipped_same_hash(&self) -> u64 {
        self.skipped_same_hash.load(Ordering::Relaxed)
    }

    /// The process-cumulative conflict-copy count: the
    /// `sync_conflict_copies_created` field of `GET /api/stats`.
    #[must_use]
    pub fn conflict_copies_created(&self) -> u64 {
        self.conflict_copies_created.load(Ordering::Relaxed)
    }

    /// The process-cumulative refused-download count: the
    /// `sync_aborted_local_diverged` field of `GET /api/stats`.
    #[must_use]
    pub fn aborted_local_diverged(&self) -> u64 {
        self.aborted_local_diverged.load(Ordering::Relaxed)
    }

    /// The process-cumulative blocked-tombstone count, for tests.
    #[cfg(test)]
    #[must_use]
    pub fn tombstones_blocked(&self) -> u64 {
        self.tombstones_blocked.load(Ordering::Relaxed)
    }

    /// The process-cumulative non-converged-reconcile count, for tests.
    #[cfg(test)]
    #[must_use]
    pub fn reconcile_unconverged(&self) -> u64 {
        self.reconcile_unconverged.load(Ordering::Relaxed)
    }

    /// One subtractive deletion diff declined to derive deletions for `reason`
    /// ([`crate::scan::detect_deletions`]'s post-walk guards).
    pub fn inc_deletions_deferred(&self, reason: ScanDeferReason) {
        self.deletions_deferred.inc(reason as usize);
    }

    /// The watcher's counters.
    #[must_use]
    pub fn watch(&self) -> &WatchCounters {
        &self.watch
    }
}

/// The shared state of the `/metrics` handler: the DB handle, the engine
/// counters and the watcher manager (`None` when no engine runs).
#[derive(Clone)]
pub struct MetricsState {
    db: Option<DbHandle>,
    counters: Arc<SyncCounters>,
    watches: Option<Arc<WatcherManager>>,
}

impl MetricsState {
    /// Build the metrics state from the (optional) DB handle, the shared
    /// counters and the (optional) watcher manager.
    #[must_use]
    pub fn new(
        db: Option<DbHandle>,
        counters: Arc<SyncCounters>,
        watches: Option<Arc<WatcherManager>>,
    ) -> Self {
        Self {
            db,
            counters,
            watches,
        }
    }
}

/// Count folders per watch status. Every folder lands in exactly one slot of
/// [`WatchFolderStatus::ALL`].
#[must_use]
pub fn folders_by_status(statuses: &[&str]) -> [i64; WatchFolderStatus::COUNT] {
    std::array::from_fn(|i| {
        let slot = WatchFolderStatus::ALL[i].label();
        i64::try_from(statuses.iter().filter(|s| **s == slot).count()).unwrap_or(i64::MAX)
    })
}

/// A point-in-time rendering input: the monotonic counters plus the queue-depth
/// gauges read from the DB. Pure data so [`render`] is unit-testable with no I/O.
#[derive(Debug, Default, Clone, Copy)]
pub struct Snapshot {
    pub skipped_same_hash: u64,
    pub conflict_copies_created: u64,
    /// `syncden_sync_aborted_local_diverged_total`.
    pub aborted_local_diverged: u64,
    /// `syncden_sync_tombstones_blocked_total`.
    pub tombstones_blocked: u64,
    /// `syncden_reconcile_unconverged_total`.
    pub reconcile_unconverged: u64,
    /// `syncden_scan_files_hashed_total`.
    pub files_hashed: u64,
    /// `syncden_scan_files_reused_total`.
    pub files_reused: u64,
    /// `syncden_scan_deletions_deferred_total{reason}`, indexed like
    /// [`ScanDeferReason::ALL`].
    pub deletions_deferred: [u64; ScanDeferReason::COUNT],
    /// The `syncden_watch_*` counters.
    pub watch: WatchSnapshot,
    /// `syncden_watch_folders{status}`, indexed like [`WatchFolderStatus::ALL`].
    pub watch_folders: [i64; WatchFolderStatus::COUNT],
    /// `syncden_pending_uploads{state="pending"}` = `pending` + `pending_delete`.
    pub pending: i64,
    /// `syncden_pending_uploads{state="uploading"}` = `uploading`.
    pub uploading: i64,
    /// `syncden_pending_uploads{state="retrying"}` = `error_upload` (in backoff).
    pub retrying: i64,
    /// `syncden_too_large_uploads` = the `error_upload` rows parked as over the
    /// per-file limit. Kept out of the queue gauge: they wait for a larger
    /// limit or a change to the file, not for the queue to drain.
    pub too_large: i64,
    /// `syncden_tracked_files{status="synced"}`.
    pub tracked_synced: i64,
    /// `syncden_tracked_files{status="pending"}` = every non-synced, non-error row.
    pub tracked_pending: i64,
    /// `syncden_tracked_files{status="error"}` = the three error states.
    pub tracked_error: i64,
    /// `syncden_db_file_bytes`: the main `SQLite` file size.
    pub db_bytes: u64,
    /// `syncden_wal_bytes`: the WAL sidecar size.
    pub wal_bytes: u64,
    /// `syncden_file_events_rows`: the audit-ring row count.
    pub file_events_rows: i64,
}

/// Build the `/metrics` router.
pub fn router(state: MetricsState) -> Router {
    Router::new()
        .route("/metrics", get(handler))
        .with_state(state)
}

/// Bind the TCP listener on `addr` and serve `/metrics` until `shutdown` fires.
/// A bind failure logs and returns; it never aborts the daemon.
pub async fn serve(addr: &str, state: MetricsState, shutdown: Arc<crate::shutdown::Shutdown>) {
    let listener = match TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(addr = %addr, error = %e, "could not bind metrics listener; /metrics disabled");
            return;
        }
    };
    tracing::info!(addr = %addr, "metrics listener bound");
    let app = router(state);
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
        })
        .await;
    if let Err(e) = result {
        tracing::warn!(error = %e, "metrics listener stopped with error");
    }
}

/// `GET /metrics`: build a [`Snapshot`] from the counters and the DB, then
/// render it. A DB read failure (or no DB) yields zero gauges, not a 500.
async fn handler(State(state): State<MetricsState>) -> impl IntoResponse {
    let counts = match state.db.as_ref() {
        Some(db) => db.status_counts().await.unwrap_or_default(),
        None => crate::db::tracked_files::StatusCounts::default(),
    };
    let storage = match state.db.as_ref() {
        Some(db) => db.storage_stats().await.unwrap_or_default(),
        None => crate::db::StorageStats::default(),
    };
    let statuses = state
        .watches
        .as_ref()
        .map(|m| m.all_statuses())
        .unwrap_or_default();
    let statuses: Vec<&str> = statuses.iter().map(|(_, s)| s.status).collect();
    let snap = Snapshot {
        skipped_same_hash: state.counters.skipped_same_hash.load(Ordering::Relaxed),
        conflict_copies_created: state
            .counters
            .conflict_copies_created
            .load(Ordering::Relaxed),
        aborted_local_diverged: state
            .counters
            .aborted_local_diverged
            .load(Ordering::Relaxed),
        tombstones_blocked: state.counters.tombstones_blocked.load(Ordering::Relaxed),
        reconcile_unconverged: state.counters.reconcile_unconverged.load(Ordering::Relaxed),
        files_hashed: state.counters.files_hashed.load(Ordering::Relaxed),
        files_reused: state.counters.files_reused.load(Ordering::Relaxed),
        deletions_deferred: state.counters.deletions_deferred.load(),
        watch: state.counters.watch.snapshot(),
        watch_folders: folders_by_status(&statuses),
        pending: counts.pending + counts.pending_delete,
        uploading: counts.uploading,
        retrying: counts.error_upload,
        too_large: counts.too_large,
        tracked_synced: counts.synced,
        tracked_pending: counts.pending
            + counts.pending_delete
            + counts.uploading
            + counts.downloading,
        tracked_error: counts.error_upload
            + counts.too_large
            + counts.error_download
            + counts.error_save,
        db_bytes: storage.db_bytes,
        wal_bytes: storage.wal_bytes,
        file_events_rows: storage.file_events_rows,
    };
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        render(&snap),
    )
}

/// Render the Prometheus text exposition for a [`Snapshot`]. Pure; unit-tested.
#[must_use]
pub fn render(snap: &Snapshot) -> String {
    let mut out = String::new();
    emit_counter(
        &mut out,
        "syncden_sync_skipped_same_hash_total",
        "Reconcile actions short-circuited because the relay's version matched the local hash (no wasted re-download).",
        snap.skipped_same_hash,
    );
    emit_counter(
        &mut out,
        "syncden_sync_conflict_copies_created_total",
        "Files preserved as a conflict copy beside them before being overwritten (mid-download guard).",
        snap.conflict_copies_created,
    );
    emit_counter(
        &mut out,
        "syncden_sync_aborted_local_diverged_total",
        "Downloads refused because the destination held content the ledger did not describe (the bytes were re-tracked for upload, not overwritten).",
        snap.aborted_local_diverged,
    );
    emit_counter(
        &mut out,
        "syncden_sync_tombstones_blocked_total",
        "Peer tombstones whose local disposal failed, so the ledger row was kept and the delete stays planned.",
        snap.tombstones_blocked,
    );
    emit_counter(
        &mut out,
        "syncden_reconcile_unconverged_total",
        "Reconcile calls that ran out of passes with work still unapplied, so the folder is owed another pass.",
        snap.reconcile_unconverged,
    );
    emit_counter(
        &mut out,
        "syncden_scan_files_hashed_total",
        "Files a folder walk read to hash them.",
        snap.files_hashed,
    );
    emit_counter(
        &mut out,
        "syncden_scan_files_reused_total",
        "Files a folder walk took as unchanged from the stat the ledger recorded, without reading them.",
        snap.files_reused,
    );
    emit_labeled_counter(
        &mut out,
        "syncden_scan_deletions_deferred_total",
        "Subtractive deletion diffs that declined to derive deletions, per reason.",
        "reason",
        &labeled(
            &ScanDeferReason::ALL,
            ScanDeferReason::label,
            &snap.deletions_deferred,
        ),
    );
    render_ledger(&mut out, snap);
    render_watch(&mut out, snap);
    out
}

/// The ledger's state: the upload queue, the tracked files by status, and the
/// database's footprint.
fn render_ledger(out: &mut String, snap: &Snapshot) {
    emit_gauge(
        out,
        "syncden_pending_uploads",
        "Upload queue depth by state.",
        "state",
        &[
            ("pending", snap.pending),
            ("uploading", snap.uploading),
            ("retrying", snap.retrying),
        ],
    );
    emit_scalar_gauge(
        out,
        "syncden_too_large_uploads",
        "Files held back because they are larger than the relay's per-file limit.",
        snap.too_large,
    );
    emit_gauge(
        out,
        "syncden_tracked_files",
        "Tracked files by status.",
        "status",
        &[
            ("synced", snap.tracked_synced),
            ("pending", snap.tracked_pending),
            ("error", snap.tracked_error),
        ],
    );
    // Capacity gauges.
    emit_scalar_gauge(
        out,
        "syncden_db_file_bytes",
        "Size of the daemon's SQLite database file in bytes.",
        snap.db_bytes,
    );
    emit_scalar_gauge(
        out,
        "syncden_wal_bytes",
        "Size of the SQLite write-ahead-log sidecar in bytes.",
        snap.wal_bytes,
    );
    emit_scalar_gauge(
        out,
        "syncden_file_events_rows",
        "Rows in the file_events audit ring.",
        snap.file_events_rows,
    );
}

/// The watcher's footprint: what the OS backend delivered and what the
/// pipeline made of it. Every label value renders from boot (at zero).
fn render_watch(out: &mut String, snap: &Snapshot) {
    emit_labeled_counter(
        out,
        "syncden_watch_events_total",
        "Watcher events accepted into the settle pipeline, per raw kind.",
        "kind",
        &labeled(
            &WatchEventKind::ALL,
            WatchEventKind::label,
            &snap.watch.events,
        ),
    );
    emit_counter(
        out,
        "syncden_watch_own_echoes_total",
        "Accepted watcher events whose path held what the daemon's own write left there; each is still applied at its settle.",
        snap.watch.own_echoes,
    );
    emit_counter(
        out,
        "syncden_watch_rechecks_total",
        "Paths a rescan or boot walk left to the daemon's own writes in flight there, queued to the settle pipeline to be judged once those writes are done.",
        snap.watch.rechecks,
    );
    emit_labeled_counter(
        out,
        "syncden_watch_events_dropped_total",
        "Accepted watcher events discarded before the ledger, per reason.",
        "reason",
        &labeled(
            &WatchDropReason::ALL,
            WatchDropReason::label,
            &snap.watch.dropped,
        ),
    );
    emit_labeled_counter(
        out,
        "syncden_watch_applies_total",
        "Settled watcher events handed to the engine, per settle class.",
        "class",
        &labeled(
            &WatchApplyClass::ALL,
            WatchApplyClass::label,
            &snap.watch.applies,
        ),
    );
    emit_labeled_counter(
        out,
        "syncden_watch_rescans_total",
        "Folder rescans the watcher triggered, per reason.",
        "reason",
        &labeled(
            &WatchRescanReason::ALL,
            WatchRescanReason::label,
            &snap.watch.rescans,
        ),
    );
    emit_gauge(
        out,
        "syncden_watch_folders",
        "Configured folders by watch status.",
        "status",
        &labeled(
            &WatchFolderStatus::ALL,
            WatchFolderStatus::label,
            &snap.watch_folders,
        ),
    );
}

/// Pair each label value with its sample, in the enum's rendering order.
fn labeled<L: Copy, V: Copy, const N: usize>(
    values: &[L; N],
    label: fn(L) -> &'static str,
    samples: &[V; N],
) -> [(&'static str, V); N] {
    std::array::from_fn(|i| (label(values[i]), samples[i]))
}

/// Emit a single-sample counter (`# HELP`/`# TYPE` + one value line).
fn emit_counter(out: &mut String, name: &str, help: &str, value: u64) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    let _ = writeln!(out, "{name} {value}");
}

/// Emit a labeled counter: one `# HELP`/`# TYPE` then one line per
/// `(label, value)` sample sharing the `label_key`.
fn emit_labeled_counter(
    out: &mut String,
    name: &str,
    help: &str,
    label_key: &str,
    samples: &[(&str, u64)],
) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} counter");
    for (label_value, value) in samples {
        let _ = writeln!(out, "{name}{{{label_key}=\"{label_value}\"}} {value}");
    }
}

/// Emit a single-sample, unlabeled gauge. `value` is any `Display` integer so
/// u64 byte counts and i64 row counts share one helper without lossy casts.
fn emit_scalar_gauge(out: &mut String, name: &str, help: &str, value: impl std::fmt::Display) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} gauge");
    let _ = writeln!(out, "{name} {value}");
}

/// Emit a labeled gauge: one `# HELP`/`# TYPE` then one line per `(label, value)`
/// sample sharing the `label_key`.
fn emit_gauge(out: &mut String, name: &str, help: &str, label_key: &str, samples: &[(&str, i64)]) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} gauge");
    for (label_value, value) in samples {
        let _ = writeln!(out, "{name}{{{label_key}=\"{label_value}\"}} {value}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_emits_all_contract_metric_names() {
        let snap = Snapshot {
            skipped_same_hash: 3,
            conflict_copies_created: 1,
            aborted_local_diverged: 5,
            tombstones_blocked: 2,
            reconcile_unconverged: 6,
            files_hashed: 7,
            files_reused: 8,
            pending: 2,
            uploading: 1,
            retrying: 4,
            too_large: 9,
            ..Snapshot::default()
        };
        let text = render(&snap);
        assert!(
            text.contains("syncden_sync_skipped_same_hash_total 3"),
            "{text}"
        );
        assert!(
            text.contains("syncden_sync_conflict_copies_created_total 1"),
            "{text}"
        );
        assert!(
            text.contains("syncden_sync_aborted_local_diverged_total 5"),
            "{text}"
        );
        assert!(
            text.contains("syncden_sync_tombstones_blocked_total 2"),
            "{text}"
        );
        assert!(
            text.contains("syncden_reconcile_unconverged_total 6"),
            "{text}"
        );
        assert!(text.contains("syncden_scan_files_hashed_total 7"), "{text}");
        assert!(text.contains("syncden_scan_files_reused_total 8"), "{text}");
        // The pending_uploads gauge carries the state label and sums to 7.
        assert!(
            text.contains("syncden_pending_uploads{state=\"pending\"} 2"),
            "{text}"
        );
        assert!(
            text.contains("syncden_pending_uploads{state=\"uploading\"} 1"),
            "{text}"
        );
        assert!(
            text.contains("syncden_pending_uploads{state=\"retrying\"} 4"),
            "{text}"
        );
        assert!(
            text.contains("# TYPE syncden_pending_uploads gauge"),
            "{text}"
        );
        // Parked files have their own gauge, outside the queue's states.
        assert!(text.contains("syncden_too_large_uploads 9"), "{text}");
    }

    #[test]
    fn counters_increment_independently() {
        let c = SyncCounters::new();
        c.inc_skipped_same_hash();
        c.inc_skipped_same_hash();
        c.inc_conflict_copies_created();
        c.inc_aborted_local_diverged();
        c.inc_tombstone_blocked();
        c.inc_reconcile_unconverged();
        c.note_walk(3, 4);
        assert_eq!(c.skipped_same_hash.load(Ordering::Relaxed), 2);
        assert_eq!(c.conflict_copies_created.load(Ordering::Relaxed), 1);
        assert_eq!(c.aborted_local_diverged(), 1);
        assert_eq!(c.tombstones_blocked(), 1);
        assert_eq!(c.reconcile_unconverged(), 1);
        assert_eq!(c.files_hashed.load(Ordering::Relaxed), 3);
        assert_eq!(c.files_reused.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn watch_counters_render_every_label_from_zero() {
        // A fresh set renders every label value at zero (no missing sample
        // before the first increment) and the gauge renders every status.
        let text = render(&Snapshot::default());
        for kind in WatchEventKind::ALL {
            let line = format!("syncden_watch_events_total{{kind=\"{}\"}} 0", kind.label());
            assert!(text.contains(&line), "{line}\n{text}");
        }
        for reason in WatchDropReason::ALL {
            let line = format!(
                "syncden_watch_events_dropped_total{{reason=\"{}\"}} 0",
                reason.label()
            );
            assert!(text.contains(&line), "{line}\n{text}");
        }
        for class in WatchApplyClass::ALL {
            let line = format!(
                "syncden_watch_applies_total{{class=\"{}\"}} 0",
                class.label()
            );
            assert!(text.contains(&line), "{line}\n{text}");
        }
        for reason in WatchRescanReason::ALL {
            let line = format!(
                "syncden_watch_rescans_total{{reason=\"{}\"}} 0",
                reason.label()
            );
            assert!(text.contains(&line), "{line}\n{text}");
        }
        for status in WatchFolderStatus::ALL {
            let line = format!("syncden_watch_folders{{status=\"{}\"}} 0", status.label());
            assert!(text.contains(&line), "{line}\n{text}");
        }
        assert!(
            text.contains("# TYPE syncden_watch_events_total counter"),
            "{text}"
        );
        assert!(
            text.contains("# TYPE syncden_watch_folders gauge"),
            "{text}"
        );
    }

    #[test]
    fn watch_counters_increment_per_label() {
        let c = SyncCounters::new();
        c.watch().inc_event(WatchEventKind::Created);
        c.watch().inc_event(WatchEventKind::Created);
        c.watch().inc_event(WatchEventKind::Renamed);
        c.watch().inc_own_echo();
        c.watch().inc_recheck();
        c.watch().inc_dropped(WatchDropReason::StaleDelete);
        c.watch().inc_apply(WatchApplyClass::NewPath);
        c.watch().inc_apply(WatchApplyClass::Disappearance);
        c.watch().inc_rescan(WatchRescanReason::Rearm);
        let snap = c.watch().snapshot();
        assert_eq!(snap.events, [2, 0, 0, 1]);
        assert_eq!(snap.own_echoes, 1);
        assert_eq!(snap.dropped, [0, 0, 1]);
        assert_eq!(snap.applies, [0, 1, 0, 1]);
        assert_eq!(snap.rescans, [0, 0, 0, 1, 0, 0]);

        let text = render(&Snapshot {
            watch: snap,
            ..Snapshot::default()
        });
        assert!(
            text.contains("syncden_watch_events_total{kind=\"created\"} 2"),
            "{text}"
        );
        assert!(text.contains("syncden_watch_own_echoes_total 1"), "{text}");
        assert!(text.contains("syncden_watch_rechecks_total 1"), "{text}");
        assert!(
            text.contains("syncden_watch_events_dropped_total{reason=\"stale_delete\"} 1"),
            "{text}"
        );
        assert!(
            text.contains("syncden_watch_applies_total{class=\"disappearance\"} 1"),
            "{text}"
        );
        assert!(
            text.contains("syncden_watch_rescans_total{reason=\"rearm\"} 1"),
            "{text}"
        );
    }

    /// A status with no label would be a folder the gauge never counts.
    #[test]
    fn the_folder_gauge_has_a_label_for_every_contract_status() {
        let labels: Vec<&str> = WatchFolderStatus::ALL.iter().map(|s| s.label()).collect();
        for status in watch_status::ALL {
            assert!(labels.contains(&status), "{status} has no gauge label");
        }
        assert_eq!(labels.len(), watch_status::ALL.len());
    }

    #[test]
    fn folders_are_counted_per_contract_status() {
        let statuses = [
            watch_status::WATCHING,
            watch_status::WATCHING,
            watch_status::PAUSED,
            watch_status::ERROR,
            watch_status::UNARMED,
            watch_status::ON_DEMAND,
        ];
        let counts = folders_by_status(&statuses);
        assert_eq!(counts, [2, 0, 1, 1, 1, 1]);
        assert_eq!(
            usize::try_from(counts.iter().sum::<i64>()).unwrap(),
            statuses.len(),
            "every folder lands in exactly one slot"
        );
        let text = render(&Snapshot {
            watch_folders: counts,
            ..Snapshot::default()
        });
        assert!(
            text.contains("syncden_watch_folders{status=\"watching\"} 2"),
            "{text}"
        );
        assert!(
            text.contains("syncden_watch_folders{status=\"degraded\"} 0"),
            "{text}"
        );
    }

    #[test]
    fn render_emits_capacity_gauges() {
        let snap = Snapshot {
            db_bytes: 4096,
            wal_bytes: 32768,
            file_events_rows: 12,
            ..Snapshot::default()
        };
        let text = render(&snap);
        assert!(
            text.contains("# TYPE syncden_db_file_bytes gauge"),
            "{text}"
        );
        assert!(text.contains("syncden_db_file_bytes 4096"), "{text}");
        assert!(text.contains("syncden_wal_bytes 32768"), "{text}");
        assert!(text.contains("syncden_file_events_rows 12"), "{text}");
    }
}
