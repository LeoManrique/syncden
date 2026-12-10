//! The convergent reconcile: for one folder, diff the full relay manifest
//! against the local tracked rows, keyed on `file_identity_id` (not path), and
//! apply exactly one [`SyncAction`] per entry. The manifest is the source of
//! truth, and deletes arrive as `is_deleted` tombstones.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::stream::StreamExt as _;

use crate::crypto::VaultKey;
use crate::db::DbHandle;
use crate::db::folder_generations::GenerationCheck;
use crate::db::tracked_files::{
    DownloadClaim, FileStatusExt as _, HeldVersion, LocalRow, RemoteVersion, StaleRow,
    WatchedUpsert, rebase_under_longest_prefix,
};
use crate::events::EventBus;
use crate::relay::RelayClient;
use crate::relay::wire::ManifestEntry;
use crate::scan::Ignorer;
use crate::scan::file_id::{self, FileId, Stat, Volume};
use crate::sync::download::{self, DownloadTarget};
use crate::sync::recase::{CaseAlias, case_alias, recase};
use crate::sync::{DiskState, OwnWrites, rel_to_native};
use syncden_ipc_contract::activity::FileEventType;
use syncden_ipc_contract::files::FileStatus;

/// Typed errors at the reconcile boundary.
#[derive(Debug, thiserror::Error)]
pub enum ReconcileError {
    /// A relay call (manifest paging or a download) failed.
    #[error("reconcile relay: {0}")]
    Relay(#[from] crate::relay::RelayError),

    /// A DB op through the writer boundary failed.
    #[error("reconcile db: {0}")]
    Db(#[from] crate::db::DbError),

    /// A sync (download) op failed.
    #[error("reconcile sync: {0}")]
    Sync(#[from] crate::sync::SyncError),

    /// The folder's root is unhealthy ([`crate::scan::root_health`]): nothing
    /// was pulled.
    #[error("folder root unhealthy: {0}")]
    RootUnhealthy(crate::scan::RootProblem),

    /// The relay holds the folder at another generation than the one this
    /// device's records of it describe ([`crate::db::folder_generations`]):
    /// it emptied the folder since. Nothing was applied from its manifest;
    /// the folder is reset to `generation`.
    #[error(
        "the relay emptied the folder since this device recorded it (held generation {held:?}, relay generation {generation}); the folder is reset"
    )]
    GenerationChanged {
        /// The generation recorded, if any.
        held: Option<i64>,
        /// The relay's generation.
        generation: i64,
    },
}

/// What one [`reconcile_folder`] call settled on, so its caller knows whether
/// the trigger that asked for it is discharged. Only [`Self::Converged`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convergence {
    /// The last pass found nothing left to apply: the folder matches the
    /// manifest. A fetch waiting on its own durable retry schedule counts as
    /// converged.
    Converged,
    /// The loop gave up with work still unapplied ([`MAX_STALE_PASSES`]
    /// consecutive no-progress passes, or [`MAX_RECONCILE_PASSES`] in all)
    /// without an error to report.
    GaveUp,
    /// A halt ([`crate::sync::Halt`]) stopped the loop between two passes.
    /// Not a failure: a resume re-plans the folder itself.
    Halted,
}

/// The single action a reconcile picks for one manifest identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncAction {
    /// Fetch this live manifest entry (a new identity, or a content change).
    /// `stale_path` is the identity's prior local path when the path also
    /// moved, whose file and row are removed. `had_local` is whether the
    /// identity already had a local row (`modified`) or is new here (`created`).
    Download {
        stale_path: Option<String>,
        had_local: bool,
    },
    /// Same identity and content at a different manifest path: move the local
    /// file from `from` to the manifest path without a download.
    RenameLocal { from: String },
    /// A rename, or a directory this device does not hold, whose path holds
    /// another identity's unsent local change: not applied in this pass.
    /// `occupant_deleted` says this same plan tombstones every such occupant.
    AwaitsLocalChangeAtPath { occupant_deleted: bool },
    /// A file new to this device whose path already holds its bytes, `synced`
    /// under `occupant`, an identity this same plan deletes: the row is handed
    /// to the entry's identity and the file stays. Falls back to a download if
    /// the file or row changed since.
    AdoptOverOccupant { occupant: String },
    /// A newer live entry at a synced path for an identity this device holds
    /// only in an `ignored` row elsewhere: the ignored row lets go of the
    /// identity ([`crate::db::tracked_files::detach_ignored`]) and the entry
    /// downloads as new. The ignored file is never touched.
    DetachIgnored,
    /// Remove this identity locally (a manifest tombstone with a local file).
    DeleteLocal,
    /// A tombstone whose local row holds an unsent change (an edit or a move)
    /// the delete never saw: the file stays, and the change's settle re-plans.
    DeleteAwaitsLocalChange,
    /// A row already holds this entry's bytes at its path, either `synced` at an
    /// older version or `error_download`: it records the entry's version and
    /// settles `synced`.
    HoldVersion,
    /// Already converged: nothing to do.
    Skip,
}

/// The manifest page size to request (the relay caps it; this is a hint).
const MANIFEST_PAGE_LIMIT: i64 = 500;

/// The hard cap on convergence passes in one `reconcile_folder` call.
const MAX_RECONCILE_PASSES: u32 = 12;

/// How many consecutive passes may make no progress while a download is still
/// failing before this call gives up (the next trigger retries).
const MAX_STALE_PASSES: u32 = 3;

/// Bounded concurrency for a reconcile pass's downloads, kept within reqwest's
/// per-host idle pool (16) so a full catch-up batch never re-handshakes.
const DOWNLOAD_CONCURRENCY: usize = 8;

/// What one `apply_download` did, so the convergence loop knows whether to
/// retry it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadOutcome {
    /// The file is now `synced` (fetched + placed, or a hash-equal adopt).
    Progressed,
    /// The fetch failed and the row is `error_download`: retry it.
    Failed,
    /// The file is `synced`, but under the spelling its volume kept for the
    /// old path, since recasing it failed: the next pass plans the rename by
    /// case again.
    PlacedUnrecased,
    /// Nothing to do this pass (a queued local edit won, or the entry has no
    /// downloadable version yet): not retried in-loop.
    NoOp,
}

impl DownloadOutcome {
    /// What this outcome says of its pass, as `(progressed, failed)`: a fetch
    /// that placed the file made progress, one that failed left the folder
    /// unconverged, and a file placed under its old spelling did both.
    fn marks(self) -> (bool, bool) {
        match self {
            Self::Progressed => (true, false),
            Self::Failed => (false, true),
            Self::PlacedUnrecased => (true, true),
            Self::NoOp => (false, false),
        }
    }
}

/// What one `apply_delete_local` did with a tombstone, so the convergence loop
/// knows whether the folder converged. The ledger row is dropped only when the
/// local copy is gone; otherwise it stays so the delete can be retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TombstoneOutcome {
    /// The local copy is gone (disposed of here, already absent, or this device
    /// never held the identity) and the row is consumed.
    Applied,
    /// Disposing of the local file failed: the file and its row were kept.
    /// Counted as a failure of the pass, so the loop re-attempts it.
    Blocked,
    /// A tombstoned directory that is not empty yet: the row was kept and the
    /// `rmdir` waits for a later trigger. Not a failure of the pass.
    DeferredDir,
    /// The file holds a local change the delete never saw, or became ignored
    /// since the plan: the file and its row were kept. Not a failure.
    KeptLocalChange,
}

/// What one `apply_rename_local` did, so a move that could not be made
/// reports the pass as not converged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameOutcome {
    /// The node is at the manifest path and the row was repointed.
    Applied,
    /// The move could not be made; the row was left where it is. Counted as a
    /// failure of the pass, like a failed download or a blocked disposal.
    Blocked,
}

/// The download-queue depth push is coalesced to one per this interval while a
/// pass drives its fetches, plus one final push per pass.
const QUEUE_STATS_MIN_INTERVAL: Duration = Duration::from_secs(1);

/// The collaborators one [`reconcile_folder`] call borrows. A manifest entry
/// whose path the ignorer matches is dropped before planning, so an ignored
/// path is never downloaded, renamed or deleted locally.
pub struct ReconcileCtx<'a> {
    db: &'a DbHandle,
    relay: &'a RelayClient,
    /// The engine's writes to its folders: every disk mutation a pass makes
    /// runs inside one, until the ledger records what it left.
    own_writes: &'a OwnWrites,
    counters: &'a crate::metrics::SyncCounters,
    encryption: Option<&'a VaultKey>,
    ignorer: &'a Ignorer,
    bus: Option<&'a EventBus>,
    /// The per-folder halt state ([`crate::sync::FolderGates`]): a pause or a
    /// removal stops this call between passes, applies and fetch blocks.
    /// `None` (tests) never halts.
    gates: Option<&'a crate::sync::FolderGates>,
    /// The paths whose watcher event is still settling
    /// ([`crate::sync::LocalPending`]): their manifest entries wait for a later
    /// pass. `None` (tests) defers nothing.
    local_pending: Option<&'a crate::sync::LocalPending>,
    /// The upload worker's lossy wake hint ([`crate::sync::SyncEngine::wake`]),
    /// so a re-tracked local change uploads at once. `None` only costs latency.
    upload_wake: Option<&'a tokio::sync::mpsc::Sender<()>>,
    /// When `queue:stats-changed` was last pushed from this call
    /// ([`QUEUE_STATS_MIN_INTERVAL`]).
    stats_pushed_at: Mutex<Option<Instant>>,
}

impl<'a> ReconcileCtx<'a> {
    /// Borrow the collaborators for one reconcile call.
    #[must_use]
    pub fn new(
        db: &'a DbHandle,
        relay: &'a RelayClient,
        own_writes: &'a OwnWrites,
        counters: &'a crate::metrics::SyncCounters,
        encryption: Option<&'a VaultKey>,
        ignorer: &'a Ignorer,
        bus: Option<&'a EventBus>,
    ) -> Self {
        Self {
            db,
            relay,
            own_writes,
            counters,
            encryption,
            ignorer,
            bus,
            gates: None,
            local_pending: None,
            upload_wake: None,
            stats_pushed_at: Mutex::new(None),
        }
    }

    /// Wire the halt state so a pause or a removal stops this call mid-way.
    #[must_use]
    pub fn with_gates(mut self, gates: &'a crate::sync::FolderGates) -> Self {
        self.gates = Some(gates);
        self
    }

    /// Wire the watcher's pending paths so this call leaves them for later.
    #[must_use]
    pub fn with_local_pending(mut self, pending: &'a crate::sync::LocalPending) -> Self {
        self.local_pending = Some(pending);
        self
    }

    /// Wire the upload worker's wake hint so a re-tracked local edit drains now.
    #[must_use]
    pub fn with_upload_wake(mut self, wake: &'a tokio::sync::mpsc::Sender<()>) -> Self {
        self.upload_wake = Some(wake);
        self
    }

    /// Fire the upload worker's lossy wake hint (a full buffer is a no-op).
    fn wake_uploads(&self) {
        if let Some(wake) = self.upload_wake {
            let _ = wake.try_send(());
        }
    }

    /// Whether the folder's work was halted (paused or removed, see
    /// [`crate::sync::Halt`]) since this call began.
    fn is_halted(&self, folder_id: &str) -> bool {
        self.gates.is_some_and(|g| g.is_halted(folder_id))
    }

    /// Why the folder's work is halted, for the log line that reports it.
    fn halt_reason(&self, folder_id: &str) -> Option<crate::sync::Halt> {
        self.gates.and_then(|g| g.halt_reason(folder_id))
    }

    /// Push `queue:stats-changed` at most once per [`QUEUE_STATS_MIN_INTERVAL`]
    /// unless `force` (the end of a pass). Safe to call from concurrent fetches.
    async fn push_queue_stats(&self, force: bool) {
        let Some(bus) = self.bus else { return };
        {
            let mut pushed_at = self
                .stats_pushed_at
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let due = force || pushed_at.is_none_or(|at| at.elapsed() >= QUEUE_STATS_MIN_INTERVAL);
            if !due {
                return;
            }
            *pushed_at = Some(Instant::now());
        }
        crate::sync::publish_queue_stats(self.db, bus).await;
    }

    /// Record and publish a `created` activity row for each local create the
    /// folder's first reconcile left to upload ([`release_held_uploads`]),
    /// leaving out any path the folder's patterns ignore.
    async fn record_local_creates(
        &self,
        folder_id: &str,
        creates: Vec<crate::db::tracked_files::UnsentCreate>,
    ) {
        let events = creates
            .into_iter()
            .filter(|create| {
                !self
                    .ignorer
                    .is_ignored_path(&create.relative_path, create.is_directory)
            })
            .map(|create| crate::db::file_events::NewFileEvent {
                event_id: uuid::Uuid::new_v4().to_string(),
                relative_path: create.relative_path,
                old_path: String::new(),
                sync_folder: folder_id.to_owned(),
                event_type: FileEventType::Created,
                file_size: create.file_size,
                is_directory: create.is_directory,
                from_device: String::new(),
            })
            .collect();
        crate::sync::record_and_publish_file_events(self.db, self.bus, events).await;
    }

    /// Record and publish the activity row for one change this pass applied
    /// from a peer, attributed to the entry's `updated_by_device`. Call it only
    /// for a change that actually landed.
    async fn record_remote_change(
        &self,
        folder_id: &str,
        entry: &ManifestEntry,
        relative_path: &str,
        old_path: &str,
        event_type: FileEventType,
        file_size: i64,
    ) {
        if entry.updated_by_device.is_empty() {
            // The relay always stamps the author; an empty one would render as a
            // local edit, so make the gap visible rather than silent.
            tracing::warn!(path = %relative_path, "reconcile: manifest entry has no updated_by_device; activity row will read as local");
        } else if entry.updated_by_device == self.relay.device_id() {
            // Legitimate on a relay rename rescue or a dedup tombstone, so a trace only.
            tracing::debug!(
                path = %relative_path,
                change_seq = entry.change_seq,
                "reconcile: applied a manifest entry stamped with this device's id"
            );
        }
        crate::sync::record_and_publish_file_event(
            self.db,
            self.bus,
            crate::db::file_events::NewFileEvent {
                event_id: uuid::Uuid::new_v4().to_string(),
                relative_path: relative_path.to_owned(),
                old_path: old_path.to_owned(),
                sync_folder: folder_id.to_owned(),
                event_type,
                file_size,
                is_directory: entry.is_dir,
                from_device: entry.updated_by_device.clone(),
            },
        )
        .await;
    }
}

/// Reconcile one folder until it converges: page the full manifest, diff by
/// identity against the local rows, and apply each action (download live entries,
/// rename/delete as the manifest dictates). A pass that reports a failure is
/// re-run, bounded by [`MAX_RECONCILE_PASSES`] and [`MAX_STALE_PASSES`].
pub async fn reconcile_folder(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
) -> Result<Convergence, ReconcileError> {
    let mut passes = 0u32;
    let mut stale = 0u32;
    loop {
        // Checked before `root_health`, which would recreate a removed folder's marker.
        if let Some(halt) = ctx.halt_reason(folder_id) {
            tracing::info!(folder = %folder_id, ?halt, "reconcile: folder halted; stopping mid-convergence");
            return Ok(Convergence::Halted);
        }
        // Re-checked per pass: an unhealthy root is never recreated or filled.
        crate::scan::root_health(ctx.db, folder_id, root)
            .await
            .map_err(ReconcileError::RootUnhealthy)?;
        let (progressed, failed) = reconcile_pass(folder_id, root, ctx).await?;
        passes += 1;
        if !failed {
            return Ok(Convergence::Converged);
        }
        // Keep going while downloads progress; cap the passes that make none.
        if progressed {
            stale = 0;
        } else {
            stale += 1;
        }
        if stale >= MAX_STALE_PASSES || passes >= MAX_RECONCILE_PASSES {
            ctx.counters.inc_reconcile_unconverged();
            tracing::warn!(
                folder = %folder_id,
                passes,
                stale,
                "reconcile gave up with work still unapplied; the folder needs another pass"
            );
            return Ok(Convergence::GaveUp);
        }
    }
}

/// One reconcile pass: page the manifest, diff, apply each action. Returns
/// `(progressed, failed)`: `progressed` is download progress alone, and
/// `failed` means this pass did not converge the folder.
async fn reconcile_pass(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
) -> Result<(bool, bool), ReconcileError> {
    // Read before the local rows: only a pass that sees a whole walk's rows
    // may lift the folder's upload hold, and only the hold it saw (see
    // `release_held_uploads`).
    let walked_hold = ctx.gates.and_then(|g| g.walked_hold(folder_id));
    // Read before the manifest and again after the local rows (see `skip_replaced`).
    let mut replaced = ctx.db.replaced_in_folder(folder_id.to_owned()).await?;
    let served = fetch_full_manifest(ctx.relay, folder_id).await?;
    // A halt that landed while the manifest paged: apply nothing from it.
    if ctx.is_halted(folder_id) {
        return Ok((false, false));
    }
    check_generation(ctx, folder_id, served.generation).await?;
    let manifest = served.entries;
    // An ignored path is not synced on this device in either direction.
    let manifest = gate_ignored_entries(manifest, ctx.ignorer);
    let local = ctx.db.list_in_folder(folder_id.to_owned()).await?;
    // An entry whose path still has a watcher event settling waits for a later pass.
    let manifest = defer_locally_pending(manifest, folder_id, ctx.local_pending, &local);
    // Read again after the rows: a rename landing between the two reads leaves
    // the file it replaced in the older row list, never in neither.
    replaced.extend(ctx.db.replaced_in_folder(folder_id.to_owned()).await?);
    let manifest = skip_replaced(manifest, &replaced);

    let plan = plan_actions(&manifest, &local, crate::db::time::now_utc_nanos());

    // Phase 1: apply the local structural actions serially, in an order that
    // matters (renames, then adopts, then deletes, then downloads onto local
    // creates), and collect the other downloads for the concurrent phase.
    let local_creates: HashSet<&str> = local
        .iter()
        .filter(|row| row.holds_only_an_unsent_create())
        .map(|row| row.relative_path.as_str())
        .collect();
    let mut onto_local_creates = Vec::new();
    let mut downloads = Vec::new();
    let mut adopts = Vec::new();
    let mut deletes = Vec::new();
    let mut holds = Vec::new();
    // A blocked rename, or an entry due once this plan's deletes free its path.
    let mut path_blocked = false;
    for (entry, action) in plan {
        match action {
            SyncAction::Download {
                stale_path: None,
                had_local,
            } if local_creates.contains(entry.file_path.as_str()) => {
                onto_local_creates.push((entry, None, had_local));
            }
            SyncAction::Download {
                stale_path,
                had_local,
            } => downloads.push((entry, stale_path, had_local)),
            SyncAction::RenameLocal { from } => {
                if ctx.is_halted(folder_id) {
                    return Ok((false, false));
                }
                match apply_rename_local(folder_id, root, ctx, &from, &entry).await? {
                    RenameOutcome::Applied => {}
                    RenameOutcome::Blocked => path_blocked = true,
                }
            }
            SyncAction::AwaitsLocalChangeAtPath { occupant_deleted } => {
                path_blocked |= defer_to_local_change(folder_id, ctx, &entry, occupant_deleted);
            }
            SyncAction::AdoptOverOccupant { occupant } => adopts.push((entry, occupant)),
            SyncAction::DetachIgnored => {
                if ctx.is_halted(folder_id) {
                    return Ok((false, false));
                }
                if !detach_ignored(folder_id, ctx, &entry).await? {
                    path_blocked = true;
                } else if local_creates.contains(entry.file_path.as_str()) {
                    onto_local_creates.push((entry, None, false));
                } else {
                    downloads.push((entry, None, false));
                }
            }
            SyncAction::DeleteLocal => deletes.push(entry),
            SyncAction::DeleteAwaitsLocalChange => {
                tracing::info!(folder = %folder_id, path = %entry.file_path, identity = %entry.file_identity_id,
                    "peer delete waits for an unsent local change");
            }
            SyncAction::HoldVersion => holds.push(HeldVersion {
                remote: RemoteVersion::content(entry.change_seq, entry.content_seq),
                identity: entry.file_identity_id,
                remote_hash: entry.file_hash,
            }),
            SyncAction::Skip => {}
        }
    }
    record_held_versions(folder_id, ctx, holds).await?;
    let Some(fetches) = apply_adopts(folder_id, root, ctx, adopts).await? else {
        return Ok((false, false));
    };
    downloads.extend(fetches.into_iter().map(|entry| (entry, None, false)));
    let Some(delete_blocked) = apply_deletes(folder_id, root, ctx, deletes).await? else {
        return Ok((false, false));
    };
    // A local create that already holds the relay's bytes is adopted, not fetched.
    let (adopted, adopt_failed) = apply_fetches(folder_id, root, ctx, onto_local_creates).await?;
    if let Some(epoch) = walked_hold {
        release_held_uploads(folder_id, ctx, epoch).await?;
    }

    let (downloaded, download_failed) = apply_fetches(folder_id, root, ctx, downloads).await?;
    Ok((
        adopted || downloaded,
        delete_blocked || path_blocked || adopt_failed || download_failed,
    ))
}

/// Phase 2 of a pass: apply the downloads with bounded concurrency
/// ([`DOWNLOAD_CONCURRENCY`]) on this task, and answer `(progressed, failed)`.
/// Every fetch runs to completion before an error is returned.
async fn apply_fetches(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    downloads: Vec<(ManifestEntry, Option<String>, bool)>,
) -> Result<(bool, bool), ReconcileError> {
    let any_download = !downloads.is_empty();
    let outcomes: Vec<Result<DownloadOutcome, ReconcileError>> =
        futures_util::stream::iter(downloads.into_iter().map(
            |(entry, stale_path, had_local)| async move {
                apply_download(
                    folder_id,
                    root,
                    ctx,
                    &entry,
                    stale_path.as_deref(),
                    had_local,
                )
                .await
            },
        ))
        .buffer_unordered(DOWNLOAD_CONCURRENCY)
        .collect()
        .await;
    if any_download {
        // The final depth of this pass's download queue, whatever the
        // coalescing left unpushed.
        ctx.push_queue_stats(true).await;
    }
    let mut progressed = false;
    let mut failed = false;
    for outcome in outcomes {
        let (made, missed) = outcome?.marks();
        progressed |= made;
        failed |= missed;
    }
    Ok((progressed, failed))
}

/// Let the folder's uploads go once its first reconcile has adopted what its
/// disk already held ([`crate::db::reconciled_folders`]), and record the creates
/// left to upload in the Activity feed. Only for a pass that began after a whole
/// walk of the folder; `epoch` names the upload hold that pass saw.
async fn release_held_uploads(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    epoch: u64,
) -> Result<(), ReconcileError> {
    let Some(gates) = ctx.gates else {
        return Ok(());
    };
    if !gates.holds_uploads(folder_id, epoch) || ctx.is_halted(folder_id) {
        return Ok(());
    }
    let creates = ctx.db.mark_first_reconciled(folder_id.to_owned()).await?;
    if !gates.lift_upload_hold(folder_id, epoch) {
        return Ok(());
    }
    ctx.wake_uploads();
    tracing::info!(
        folder = %folder_id,
        to_upload = creates.len(),
        "reconcile: the folder's first pass adopted what the relay already held; its uploads start"
    );
    ctx.record_local_creates(folder_id, creates).await;
    Ok(())
}

/// Apply [`SyncAction::DetachIgnored`]: every ignored row of the entry's
/// identity lets go of it, so the entry downloads as a file new to this device
/// (or onto the row of the identity that is not ignored). Answers whether one
/// did; when none is left `ignored`, the next pass plans the entry again.
async fn detach_ignored(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<bool, ReconcileError> {
    let detached = ctx
        .db
        .detach_ignored(folder_id.to_owned(), entry.file_identity_id.clone())
        .await?;
    if detached {
        tracing::info!(folder = %folder_id, path = %entry.file_path, identity = %entry.file_identity_id,
            "a peer changed a file this device ignores elsewhere; the ignored copy keeps its path and the peer's file downloads beside it");
    }
    Ok(detached)
}

/// Apply this pass's [`SyncAction::AdoptOverOccupant`]s, and answer the entries
/// that fall back to a download, or `None` when a halt stopped them.
async fn apply_adopts(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    adopts: Vec<(ManifestEntry, String)>,
) -> Result<Option<Vec<ManifestEntry>>, ReconcileError> {
    let mut fetches = Vec::new();
    for (entry, occupant) in adopts {
        if ctx.is_halted(folder_id) {
            return Ok(None);
        }
        if !adopt_over_occupant(folder_id, root, ctx, &entry, &occupant).await? {
            fetches.push(entry);
        }
    }
    Ok(Some(fetches))
}

/// Apply this pass's tombstones, and report whether a disposal was blocked, or
/// `None` when a halt stopped them. Tombstones apply deepest first, so a
/// directory's children go before the directory.
async fn apply_deletes(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    mut deletes: Vec<ManifestEntry>,
) -> Result<Option<bool>, ReconcileError> {
    deletes.sort_by_key(|e| std::cmp::Reverse(delete_depth_key(e)));
    let mut blocked = false;
    for entry in deletes {
        if ctx.is_halted(folder_id) {
            return Ok(None);
        }
        match apply_delete_local(folder_id, root, ctx, &entry).await? {
            TombstoneOutcome::Blocked => blocked = true,
            TombstoneOutcome::Applied
            | TombstoneOutcome::DeferredDir
            | TombstoneOutcome::KeptLocalChange => {}
        }
    }
    Ok(Some(blocked))
}

/// Record this pass's [`SyncAction::HoldVersion`]s in one ledger write.
async fn record_held_versions(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    holds: Vec<HeldVersion>,
) -> Result<(), ReconcileError> {
    if holds.is_empty() {
        return Ok(());
    }
    let planned = holds.len();
    let held = ctx.db.hold_versions(folder_id.to_owned(), holds).await?;
    tracing::info!(folder = %folder_id, planned, held, "held newer versions of content already on disk");
    Ok(())
}

/// Settle the manifest's `generation` against the folder's records
/// ([`crate::db::folder_generations::settle`]): [`ReconcileError::GenerationChanged`]
/// when the relay emptied the folder since they were made.
async fn check_generation(
    ctx: &ReconcileCtx<'_>,
    folder_id: &str,
    generation: i64,
) -> Result<(), ReconcileError> {
    match ctx
        .db
        .settle_folder_generation(folder_id.to_owned(), generation)
        .await?
    {
        GenerationCheck::Current => Ok(()),
        GenerationCheck::Changed { held } => {
            Err(ReconcileError::GenerationChanged { held, generation })
        }
    }
}

/// How many times a reconcile walks the manifest when each walk straddles a
/// move before it settles for the last one's newest entries.
const MANIFEST_WALK_ATTEMPTS: usize = 3;

/// Every entry of the manifest, one per identity (tombstones included).
///
/// A walk that serves a row twice (a move committed between pages) or whose
/// pages name different generations starts over, up to
/// [`MANIFEST_WALK_ATTEMPTS`]; the last attempt keeps each identity's newest
/// entry ([`keep_newest_per_identity`]).
async fn fetch_full_manifest(
    relay: &RelayClient,
    folder_id: &str,
) -> Result<ServedManifest, ReconcileError> {
    let mut attempt = 1;
    loop {
        let walk = walk_manifest(relay, folder_id).await?;
        let served_count = walk.entries.len();
        let manifest = ServedManifest {
            entries: keep_newest_per_identity(walk.entries),
            generation: walk.generation,
        };
        let twice = served_count - manifest.entries.len();
        if twice == 0 && !walk.torn {
            return Ok(manifest);
        }
        let last = attempt == MANIFEST_WALK_ATTEMPTS;
        log_changed_walk(folder_id, twice, walk.torn, attempt, last);
        if last {
            return Ok(manifest);
        }
        attempt += 1;
    }
}

/// Log a walk the manifest changed under: rows served twice by a move that
/// committed while it was paged, or pages naming different generations
/// because the folder was emptied meanwhile.
fn log_changed_walk(folder_id: &str, twice: usize, torn: bool, attempt: usize, last: bool) {
    let next = if last {
        "kept each row's newest entry"
    } else {
        "walking it again"
    };
    if twice > 0 {
        tracing::info!(folder = %folder_id, twice, attempt,
            "reconcile: the manifest served rows twice, a move committed while it was paged; {next}");
    }
    if torn {
        tracing::info!(folder = %folder_id, attempt,
            "reconcile: the manifest's pages named different generations, the folder was emptied while it was paged; {next}");
    }
}

/// The manifest one reconcile pass plans from.
struct ServedManifest {
    /// Every entry, one per identity.
    entries: Vec<ManifestEntry>,
    /// The folder's generation, the newest any page named.
    generation: i64,
}

/// What one walk of the manifest's pages served.
struct ManifestWalk {
    /// Every entry served, in page order.
    entries: Vec<ManifestEntry>,
    /// The newest generation any page named.
    generation: i64,
    /// The pages named different generations.
    torn: bool,
}

/// Page the manifest until `next_cursor` is empty, returning every entry served.
async fn walk_manifest(
    relay: &RelayClient,
    folder_id: &str,
) -> Result<ManifestWalk, ReconcileError> {
    let mut walk = ManifestWalk {
        entries: Vec::new(),
        generation: 0,
        torn: false,
    };
    let mut cursor = String::new();
    for page_number in 0usize.. {
        let page = relay
            .manifest_page(folder_id, &cursor, MANIFEST_PAGE_LIMIT)
            .await?;
        let next = page.next_cursor.clone();
        tracing::trace!(
            folder = %page.folder_id,
            page_files = page.files.len(),
            has_next = !next.is_empty(),
            "fetched manifest page"
        );
        if page_number > 0 && page.generation != walk.generation {
            walk.torn = true;
        }
        walk.generation = walk.generation.max(page.generation);
        walk.entries.extend(page.files);
        if next.is_empty() {
            break;
        }
        cursor = next;
    }
    Ok(walk)
}

/// Keep one entry per identity: the one with the highest `change_seq`, at its
/// own position (ties keep the first).
#[must_use]
fn keep_newest_per_identity(manifest: Vec<ManifestEntry>) -> Vec<ManifestEntry> {
    let mut newest: HashMap<&str, (i64, usize)> = HashMap::with_capacity(manifest.len());
    for (i, entry) in manifest.iter().enumerate() {
        newest
            .entry(entry.file_identity_id.as_str())
            .and_modify(|best| {
                if entry.change_seq > best.0 {
                    *best = (entry.change_seq, i);
                }
            })
            .or_insert((entry.change_seq, i));
    }
    let mut keep = vec![false; manifest.len()];
    for (_, i) in newest.into_values() {
        keep[i] = true;
    }
    manifest
        .into_iter()
        .zip(keep)
        .filter_map(|(entry, kept)| kept.then_some(entry))
        .collect()
}

/// This device's folder renames the relay has not committed yet, as
/// `(old_path, relative_path)`: a directory row holding an unsent rename. Its
/// `old_path` is where the relay holds the folder (the ledger keeps it in the
/// relay's terms), and its children already stand under the new path here.
fn unsent_folder_renames(local: &[LocalRow]) -> Vec<(&str, &str)> {
    local
        .iter()
        .filter(|row| {
            row.is_directory
                && !row.old_path.is_empty()
                && row.status.holds_unsent_local_change()
                && row.status != FileStatus::PendingDelete
        })
        .map(|row| (row.old_path.as_str(), row.relative_path.as_str()))
        .collect()
}

/// The inbound ignore gate (pure): drop every manifest entry whose path this
/// device ignores, matching directory-only patterns through `entry.is_dir`.
#[must_use]
fn gate_ignored_entries(manifest: Vec<ManifestEntry>, ignorer: &Ignorer) -> Vec<ManifestEntry> {
    manifest
        .into_iter()
        .filter(|e| !ignorer.is_ignored_path(&e.file_path, e.is_dir))
        .collect()
}

/// Drop every manifest entry of a file this device replaced by moving another
/// file over it and has not yet had retired
/// ([`crate::db::replaced_identities`]), so its live entry is not fetched back
/// over the moved file.
fn skip_replaced(manifest: Vec<ManifestEntry>, replaced: &HashSet<String>) -> Vec<ManifestEntry> {
    if replaced.is_empty() {
        return manifest;
    }
    manifest
        .into_iter()
        .filter(|e| !replaced.contains(&e.file_identity_id))
        .collect()
}

/// Drop from this pass every manifest entry whose local path is still
/// waiting in the watcher's settle window (see [`crate::sync::LocalPending`]).
/// A later pass plans it again. `None` (tests) defers nothing.
#[must_use]
fn defer_locally_pending(
    manifest: Vec<ManifestEntry>,
    folder_id: &str,
    pending: Option<&crate::sync::LocalPending>,
    local: &[LocalRow],
) -> Vec<ManifestEntry> {
    let Some(pending) = pending else {
        return manifest;
    };
    if pending.is_empty() {
        return manifest;
    }
    // The path each identity holds locally (first row wins, as in `plan_actions`).
    let mut local_path: HashMap<&str, &str> = HashMap::with_capacity(local.len());
    for row in local {
        local_path
            .entry(row.file_identity_id.as_str())
            .or_insert(row.relative_path.as_str());
    }
    manifest
        .into_iter()
        .filter(|e| {
            // Both are evaluated so each pending path is marked for a re-plan.
            let entry_path = pending.defer_if_pending(folder_id, &e.file_path);
            let row_path = local_path
                .get(e.file_identity_id.as_str())
                .is_some_and(|rel| *rel != e.file_path && pending.defer_if_pending(folder_id, rel));
            let held = entry_path || row_path;
            if held {
                tracing::debug!(folder = %folder_id, path = %e.file_path, "reconcile: entry deferred, a local change is still settling");
            }
            !held
        })
        .collect()
}

/// The pure diff: for each manifest entry, pick exactly one [`SyncAction`] by
/// matching it against the local rows keyed on `file_identity_id` (first row
/// wins). An entry inside a folder this device renamed and has not sent is
/// planned at its path under the new name ([`rebase_under_longest_prefix`]).
/// `now_utc` is compared against the download-retry schedule; pass
/// `db::time::now_utc_nanos()`.
#[must_use]
pub fn plan_actions(
    manifest: &[ManifestEntry],
    local: &[LocalRow],
    now_utc: i64,
) -> Vec<(ManifestEntry, SyncAction)> {
    // Two rows can share an identity, so `or_insert` keeps the first one seen.
    let mut by_identity: HashMap<&str, &LocalRow> = HashMap::with_capacity(local.len());
    for row in local {
        by_identity
            .entry(row.file_identity_id.as_str())
            .or_insert(row);
    }
    // Entries under an unsent folder rename apply under the new name; their
    // deletes wait for the rename to reach the relay.
    let renames = unsent_folder_renames(local);
    let mut out: Vec<(ManifestEntry, SyncAction)> = manifest
        .iter()
        .map(|entry| {
            let mut entry = entry.clone();
            let rebased = rebase_under_longest_prefix(&entry.file_path, &renames);
            let in_unsent_rename = rebased.is_some();
            if let Some(path) = rebased {
                entry.file_path = path;
            }
            let local_row = by_identity.get(entry.file_identity_id.as_str()).copied();
            let action = match plan_one(&entry, local_row, now_utc) {
                SyncAction::DeleteLocal if in_unsent_rename => SyncAction::DeleteAwaitsLocalChange,
                action => action,
            };
            (entry, action)
        })
        .collect();
    guard_occupied_paths(&mut out, local);
    adopt_identical_occupants(&mut out, local);
    out
}

/// The identities this plan disposes of locally: the ones whose tombstone it
/// applies. A tombstone the ordering gate skips, or one waiting for a local
/// change, frees nothing.
fn deleted_here(plan: &[(ManifestEntry, SyncAction)]) -> HashSet<String> {
    plan.iter()
        .filter(|(_, action)| *action == SyncAction::DeleteLocal)
        .map(|(entry, _)| entry.file_identity_id.clone())
        .collect()
}

/// Turn into [`SyncAction::AdoptOverOccupant`] every download of a file new to
/// this device whose path already holds the entry's bytes, `synced` under
/// another identity that this plan deletes. Matches on wire hashes, and only
/// for a file at the exact path.
fn adopt_identical_occupants(plan: &mut [(ManifestEntry, SyncAction)], local: &[LocalRow]) {
    let deleted = deleted_here(plan);
    if deleted.is_empty() {
        return;
    }
    let synced_files_by_path: HashMap<&str, &LocalRow> = local
        .iter()
        .filter(|r| r.status == FileStatus::Synced && !r.is_directory)
        .map(|r| (r.relative_path.as_str(), r))
        .collect();
    let fresh_download = SyncAction::Download {
        stale_path: None,
        had_local: false,
    };
    for (entry, action) in plan.iter_mut() {
        if entry.is_dir || entry.file_hash.is_empty() || *action != fresh_download {
            continue;
        }
        let Some(occupant) = synced_files_by_path.get(entry.file_path.as_str()) else {
            continue;
        };
        if occupant.file_identity_id != entry.file_identity_id
            && occupant.remote_hash == entry.file_hash
            && deleted.contains(&occupant.file_identity_id)
        {
            *action = SyncAction::AdoptOverOccupant {
                occupant: occupant.file_identity_id.clone(),
            };
        }
    }
}

/// Hold back, as [`SyncAction::AwaitsLocalChangeAtPath`], every entry that
/// would take over a path holding another identity's unsent local change: a
/// `RenameLocal`, a directory `Download` over a queued rename or delete, and
/// every `Download` or `RenameLocal` inside a directory held that way. A file's
/// `Download` is guarded at apply time instead ([`apply_download`]).
fn guard_occupied_paths(plan: &mut [(ManifestEntry, SyncAction)], local: &[LocalRow]) {
    let unsent_by_path: HashMap<&str, &LocalRow> = local
        .iter()
        .filter(|r| r.status.holds_unsent_local_change())
        .map(|r| (r.relative_path.as_str(), r))
        .collect();
    if unsent_by_path.is_empty() {
        return;
    }
    let deleted = deleted_here(plan);
    let mut held_dirs: Vec<(String, bool)> = Vec::new();
    for (entry, action) in plan.iter_mut() {
        let Some(occupant) = unsent_by_path.get(entry.file_path.as_str()) else {
            continue;
        };
        if occupant.file_identity_id == entry.file_identity_id {
            continue;
        }
        let held = match action {
            SyncAction::RenameLocal { .. } => true,
            SyncAction::Download { .. } | SyncAction::DetachIgnored => {
                entry.is_dir && !occupant.holds_only_an_unsent_create()
            }
            _ => false,
        };
        if held {
            let occupant_deleted = occupant.status == FileStatus::PendingDelete
                && deleted.contains(&occupant.file_identity_id);
            *action = SyncAction::AwaitsLocalChangeAtPath { occupant_deleted };
            if entry.is_dir {
                held_dirs.push((format!("{}/", entry.file_path), occupant_deleted));
            }
        }
    }
    if held_dirs.is_empty() {
        return;
    }
    for (entry, action) in plan.iter_mut() {
        if !matches!(
            action,
            SyncAction::Download { .. }
                | SyncAction::RenameLocal { .. }
                | SyncAction::DetachIgnored
        ) {
            continue;
        }
        if let Some((_, occupant_deleted)) = held_dirs
            .iter()
            .find(|(prefix, _)| entry.file_path.starts_with(prefix.as_str()))
        {
            *action = SyncAction::AwaitsLocalChangeAtPath {
                occupant_deleted: *occupant_deleted,
            };
        }
    }
}

/// Pick the action for one entry given its (optional) local row by identity.
///
/// `now_utc` is only read for the download-retry schedule: an `error_download`
/// row whose `next_retry_at` is still in the future is skipped.
fn plan_one(entry: &ManifestEntry, local: Option<&LocalRow>, now_utc: i64) -> SyncAction {
    if let Some(row) = local
        && row.status == FileStatus::Ignored
    {
        // An ignored row is never touched; only a newer live entry elsewhere detaches it.
        return if entry.is_deleted
            || !moved_past_ignored(entry, row)
            || row.relative_path == entry.file_path
        {
            SyncAction::Skip
        } else {
            SyncAction::DetachIgnored
        };
    }
    if let Some(row) = local
        && !newer_than_held(entry, row)
    {
        // The ordering gate: an entry no newer than the row's version is stale.
        return SyncAction::Skip;
    }
    if entry.is_deleted {
        // A delete never beats an unsent edit or move (for a directory, a rename).
        return match local {
            Some(row)
                if (!entry.is_dir || !row.old_path.is_empty())
                    && row.status.holds_unsent_local_change()
                    && row.status != FileStatus::PendingDelete =>
            {
                SyncAction::DeleteAwaitsLocalChange
            }
            Some(_) => SyncAction::DeleteLocal,
            None => SyncAction::Skip,
        };
    }
    if entry.is_dir {
        // A directory is only present or absent: absent downloads (creates),
        // elsewhere renames, unless its row holds an unsent rename or delete.
        return match local {
            None => SyncAction::Download {
                stale_path: None,
                had_local: false,
            },
            Some(row)
                if row.relative_path == entry.file_path
                    && row.status == FileStatus::Synced
                    && entry.change_seq > row.remote_seq =>
            {
                SyncAction::HoldVersion
            }
            Some(row) if row.relative_path == entry.file_path => SyncAction::Skip,
            Some(row)
                if row.status.holds_unsent_local_change() && !row.holds_only_an_unsent_create() =>
            {
                SyncAction::Skip
            }
            Some(row) => SyncAction::RenameLocal {
                from: row.relative_path.clone(),
            },
        };
    }
    match local {
        None => SyncAction::Download {
            stale_path: None,
            had_local: false,
        },
        Some(row) => {
            // A fetch in flight owns its temp file, and an unsent local change wins.
            if row.status == FileStatus::Downloading || row.status.holds_unsent_local_change() {
                return SyncAction::Skip;
            }
            // A failed fetch waits for its own durable retry schedule.
            if row.status == FileStatus::ErrorDownload && row.next_retry_at > now_utc {
                return SyncAction::Skip;
            }
            // Wire hash against wire hash: `file_hash` is plaintext under encryption.
            let same_content = !entry.file_hash.is_empty() && row.remote_hash == entry.file_hash;
            let same_path = row.relative_path == entry.file_path;
            match (same_content, same_path) {
                // Bytes and path held: record the newer version (or settle a failed fetch).
                (true, true)
                    if (row.status == FileStatus::Synced && entry.change_seq > row.remote_seq)
                        || row.status == FileStatus::ErrorDownload =>
                {
                    SyncAction::HoldVersion
                }
                // Fully converged.
                (true, true) => SyncAction::Skip,
                // Same bytes, new manifest path: a pure rename, no download.
                (true, false) => SyncAction::RenameLocal {
                    from: row.relative_path.clone(),
                },
                // Content changed in place. `had_local` means a version was held.
                (false, true) => SyncAction::Download {
                    stale_path: None,
                    had_local: !row.remote_hash.is_empty(),
                },
                // Content and path changed: download, then remove the old path.
                (false, false) => SyncAction::Download {
                    stale_path: Some(row.relative_path.clone()),
                    had_local: !row.remote_hash.is_empty(),
                },
            }
        }
    }
}

/// True iff the relay wrote `entry` after the version `row` records, by the
/// relay-assigned `change_seq` (strictly increasing per identity). Either side
/// at `0` disables the gate.
fn newer_than_held(entry: &ManifestEntry, row: &LocalRow) -> bool {
    entry.change_seq == 0 || row.remote_seq == 0 || entry.change_seq > row.remote_seq
}

/// Whether the relay moved past what the ignored `row` last knew of its
/// identity, so the row must let go of it. Proven by the sequences when both
/// sides carry one; otherwise by the evidence the row holds: other content
/// than its relay hash, or another path than the relay held it at. Unlike
/// [`newer_than_held`], a missing sequence never counts as newer.
fn moved_past_ignored(entry: &ManifestEntry, row: &LocalRow) -> bool {
    if entry.change_seq != 0 && row.remote_seq != 0 {
        return entry.change_seq > row.remote_seq;
    }
    let relay_path = if row.old_path.is_empty() {
        &row.relative_path
    } else {
        &row.old_path
    };
    entry.file_hash != row.remote_hash || entry.file_path != *relay_path
}

/// Begin and run the download for a live entry (adopting its identity at its
/// path), skipping when the content is already on disk, when a local edit is
/// preserved, or when the entry has no downloadable stored file yet. The queue
/// events are published by the DB writer from the ledger writes made here.
async fn apply_download(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    stale_path: Option<&str>,
    had_local: bool,
) -> Result<DownloadOutcome, ReconcileError> {
    if entry.is_dir {
        // A directory entry never has a `stored_file_id`.
        return apply_download_dir(folder_id, root, ctx, entry).await;
    }
    if entry.stored_file_id.is_empty() {
        // No stored version yet; a later reconcile retries.
        tracing::debug!(path = %entry.file_path, "reconcile: entry has no stored_file_id yet, deferring");
        return Ok(DownloadOutcome::NoOp);
    }

    // Read once; both pre-download guards decide from it.
    let dest = root.join(rel_to_native(&entry.file_path));
    let destination = inspect_destination(folder_id, root, &dest, ctx, entry).await?;
    match destination.verdict {
        // Only without a `stale_path`, so the old path's cleanup still runs.
        Verdict::HoldsManifestContent(ref disk_hash) if stale_path.is_none() => {
            return adopt_disk_content(
                folder_id,
                ctx,
                entry,
                had_local,
                disk_hash,
                destination.disk,
                destination.file_id,
            )
            .await;
        }
        Verdict::LedgerDiverged { ref hash, status } => {
            return refuse_diverged_download(folder_id, ctx, entry, hash, &destination, status)
                .await;
        }
        Verdict::HoldsManifestContent(_) | Verdict::Fetch => {}
    }
    dispatch_fetch(
        folder_id,
        root,
        ctx,
        entry,
        stale_path,
        had_local,
        destination.ledger_hash,
    )
    .await
}

/// Claim the path, fetch it, and settle: the second half of [`apply_download`],
/// entered only once both pre-download guards have let the entry through.
/// `ledger_hash` is what the ledger row at the destination recorded (see
/// [`DownloadTarget::ledger_hash`]).
async fn dispatch_fetch(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    stale_path: Option<&str>,
    had_local: bool,
    ledger_hash: String,
) -> Result<DownloadOutcome, ReconcileError> {
    if ctx.is_halted(folder_id) {
        return Ok(DownloadOutcome::NoOp);
    }
    let DownloadClaim::Claimed { prior } = ctx
        .db
        .begin_download(
            folder_id.to_owned(),
            entry.file_path.clone(),
            entry.file_identity_id.clone(),
        )
        .await?
    else {
        // A local edit is queued at this path, or a fetch is already in flight.
        return Ok(DownloadOutcome::NoOp);
    };
    tracing::info!(
        path = %entry.file_path,
        identity = %entry.file_identity_id,
        last_modified = %entry.last_modified,
        updated_by = %entry.updated_by_device,
        "downloading manifest entry"
    );
    let target = DownloadTarget {
        folder_id: folder_id.to_owned(),
        rel: entry.file_path.clone(),
        file_identity_id: entry.file_identity_id.clone(),
        file_id: entry.stored_file_id.clone(),
        wire_hash: entry.file_hash.clone(),
        ledger_hash,
        change_seq: entry.change_seq,
        content_seq: entry.content_seq,
        released_to: prior,
    };
    // A halt stops the fetch between two blocks and releases the claim.
    let halt = || ctx.is_halted(folder_id);
    let deps = download::DownloadDeps {
        relay: ctx.relay,
        own_writes: ctx.own_writes,
        db: ctx.db,
        counters: ctx.counters,
        encryption: ctx.encryption,
        halt: Some(&halt),
    };
    let result = download::download_file(&deps, root, &target).await?;
    // `Ok(size)` = placed and settled; `Err(outcome)` = this pass is done with
    // the entry.
    let settled: Result<i64, DownloadOutcome> = match result {
        download::DownloadResult::Synced { size } => Ok(size),
        download::DownloadResult::Failed => {
            // No stale-path cleanup: the old file is still the only good copy.
            retrack_save_made_during_fetch(folder_id, root, ctx, entry).await?;
            Err(DownloadOutcome::Failed)
        }
        // Nothing was placed by this pass: no retry, no event, no cleanup.
        download::DownloadResult::Halted
        | download::DownloadResult::AbortedVanished
        | download::DownloadResult::Superseded => Err(DownloadOutcome::NoOp),
    };
    // Pushed after the settle event, so a client's list is never behind the depth.
    ctx.push_queue_stats(false).await;
    match settled {
        Ok(size) => finish_placed(folder_id, root, ctx, entry, stale_path, had_local, size).await,
        Err(outcome) => Ok(outcome),
    }
}

/// After a fetch settled `synced`: clean what a rename+modify left at the old
/// path, then record the activity row (`renamed`, `modified` or `created`).
async fn finish_placed(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    stale_path: Option<&str>,
    had_local: bool,
    placed_size: i64,
) -> Result<DownloadOutcome, ReconcileError> {
    let mut outcome = DownloadOutcome::Progressed;
    if stale_path.is_some() {
        for stale in ctx
            .db
            .stale_rows_of_identity(
                folder_id.to_owned(),
                entry.file_identity_id.clone(),
                entry.file_path.clone(),
            )
            .await?
        {
            if clean_stale_path(folder_id, root, ctx, entry, &stale).await?
                == StaleCleanup::Unrecased
            {
                outcome = DownloadOutcome::PlacedUnrecased;
            }
        }
    }
    let (event_type, old_path) = match stale_path {
        Some(old) => (FileEventType::Renamed, old),
        None if had_local => (FileEventType::Modified, ""),
        None => (FileEventType::Created, ""),
    };
    ctx.record_remote_change(
        folder_id,
        entry,
        &entry.file_path,
        old_path,
        event_type,
        placed_size,
    )
    .await;
    Ok(outcome)
}

/// What the destination of one download holds, read once per dispatch.
struct Destination {
    /// Which pre-download guard the destination answers to.
    verdict: Verdict,
    /// The plaintext hash the ledger row at the path records, or empty.
    /// Threaded into the fetch as [`DownloadTarget::ledger_hash`].
    ledger_hash: String,
    /// The path of the ledger row describing the file: the entry's path, or
    /// another spelling on a case-folding volume ([`row_describing_destination`]).
    described_at: String,
    /// The `(size, mtime_nanos)` of the file on disk (`(0, 0)` when absent).
    disk: (i64, i64),
    /// The filesystem identity of the file on disk, recorded by whichever
    /// guard writes the row.
    file_id: Option<FileId>,
}

/// The three things the destination's on-disk bytes can be, relative to the
/// manifest entry being applied and to the ledger row at the path.
enum Verdict {
    /// Nothing usable on disk, or bytes the ledger already attributes to a
    /// relay-held version: fetch the entry.
    Fetch,
    /// The file on disk already hashes to the manifest's content hash.
    /// Carries the disk hash.
    HoldsManifestContent(String),
    /// The file on disk holds content the ledger does not describe: an edit no
    /// watcher event ever recorded. Carries the disk hash and the row's status.
    LedgerDiverged { hash: String, status: FileStatus },
}

/// Read the destination once and classify it (the two pre-download guards).
/// Nothing on disk costs one `symlink_metadata`; otherwise the ledger row at
/// the path ([`row_describing_destination`]) feeds [`classify_destination`].
async fn inspect_destination(
    folder_id: &str,
    root: &Path,
    dest: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<Destination, ReconcileError> {
    let absent = || Destination {
        verdict: Verdict::Fetch,
        ledger_hash: String::new(),
        described_at: entry.file_path.clone(),
        disk: (0, 0),
        file_id: None,
    };
    let Ok(Stat { meta, file_id, .. }) = file_id::lstat(Volume::of(root), dest) else {
        return Ok(absent()); // the fresh-download case: no row read, no hash
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(absent());
    }
    let disk = (
        i64::try_from(meta.len()).unwrap_or(i64::MAX),
        meta.modified()
            .map_or(0, crate::db::time::system_time_to_nanos),
    );
    let (described_at, row) =
        match row_describing_destination(folder_id, root, dest, ctx, entry).await? {
            Some((path, row)) => (path, Some(row)),
            None => (entry.file_path.clone(), None),
        };
    let verdict = classify_destination(
        &entry.file_hash,
        disk,
        row.as_ref(),
        || crate::scan::hash::hash_file(dest).ok(),
        |plain| crate::sync::batch::wire_hash_at(folder_id, dest, plain, ctx.encryption),
    );
    Ok(Destination {
        verdict,
        ledger_hash: row.map_or_else(String::new, |r| r.file_hash),
        described_at,
        disk,
        file_id,
    })
}

/// The ledger row that describes the file answering at `dest`: the row at the
/// entry's path, or, when there is none, the entry's own identity's row at
/// another spelling that names the same node (a case-folding volume).
async fn row_describing_destination(
    folder_id: &str,
    root: &Path,
    dest: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<Option<(String, crate::db::tracked_files::LocalContent)>, ReconcileError> {
    if let Some(row) = ctx
        .db
        .content_at_path(folder_id.to_owned(), entry.file_path.clone())
        .await?
    {
        return Ok(Some((entry.file_path.clone(), row)));
    }
    let stale = ctx
        .db
        .stale_rows_of_identity(
            folder_id.to_owned(),
            entry.file_identity_id.clone(),
            entry.file_path.clone(),
        )
        .await?;
    let Some(alias) = stale.into_iter().find(|row| {
        crate::os::rename::names_one_node(&root.join(rel_to_native(&row.relative_path)), dest)
    }) else {
        return Ok(None);
    };
    Ok(ctx
        .db
        .content_at_path(folder_id.to_owned(), alias.relative_path.clone())
        .await?
        .map(|row| (alias.relative_path, row)))
}

/// The pure decision behind [`inspect_destination`]: from the entry's wire
/// hash, the destination's `(size, mtime)`, the ledger row at that path, a
/// one-shot disk hasher and a plaintext-to-wire hash mapping, which guard the
/// destination answers to. A row that matches the disk answers `Fetch`, and so
/// does a queued row unless the disk holds the manifest's content. A row with
/// an empty `file_hash` can only reach the adopt.
fn classify_destination(
    entry_hash: &str,
    disk: (i64, i64),
    row: Option<&crate::db::tracked_files::LocalContent>,
    hash_disk: impl FnOnce() -> Option<String>,
    wire_of: impl Fn(&str) -> Option<String>,
) -> Verdict {
    let holds_manifest_content =
        |hash: &str| !entry_hash.is_empty() && wire_of(hash).is_some_and(|wire| wire == entry_hash);
    let Some(row) = row.filter(|r| !r.file_hash.is_empty()) else {
        return match hash_disk() {
            Some(hash) if holds_manifest_content(&hash) => Verdict::HoldsManifestContent(hash),
            _ => Verdict::Fetch,
        };
    };
    let Some(hash) = diverged_content_hash(row, disk, hash_disk) else {
        return Verdict::Fetch;
    };
    if holds_manifest_content(&hash) {
        return Verdict::HoldsManifestContent(hash);
    }
    if matches!(
        row.status,
        FileStatus::Pending
            | FileStatus::Uploading
            | FileStatus::ErrorUpload
            | FileStatus::PendingDelete
    ) {
        return Verdict::Fetch;
    }
    Verdict::LedgerDiverged {
        hash,
        status: row.status,
    }
}

/// Guard 1, the tracked-and-diverged refusal: the file at the destination
/// holds content the ledger does not describe, so the download is not
/// dispatched and the bytes are re-tracked as a local edit for upload.
async fn refuse_diverged_download(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    disk_hash: &str,
    destination: &Destination,
    status: FileStatus,
) -> Result<DownloadOutcome, ReconcileError> {
    let retracked = retrack_disk_content(
        folder_id,
        ctx,
        &destination.described_at,
        disk_hash,
        destination.disk,
        destination.file_id.clone(),
    )
    .await?;
    ctx.counters.inc_aborted_local_diverged();
    tracing::info!(
        path = %destination.described_at,
        identity = %entry.file_identity_id,
        status = status.as_str(),
        retracked = ?retracked,
        "download refused: the file on disk holds content the ledger does not describe; re-tracked for upload instead of overwritten"
    );
    Ok(DownloadOutcome::NoOp)
}

/// Guard 1 asked again the moment a fetch fails, so a save the user made
/// while the fetch was in flight is re-tracked for upload at once.
async fn retrack_save_made_during_fetch(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<(), ReconcileError> {
    let dest = root.join(rel_to_native(&entry.file_path));
    let destination = inspect_destination(folder_id, root, &dest, ctx, entry).await?;
    let Verdict::LedgerDiverged { hash, status } = destination.verdict else {
        return Ok(());
    };
    let retracked = retrack_disk_content(
        folder_id,
        ctx,
        &destination.described_at,
        &hash,
        destination.disk,
        destination.file_id,
    )
    .await?;
    tracing::info!(
        path = %destination.described_at,
        identity = %entry.file_identity_id,
        status = status.as_str(),
        retracked = ?retracked,
        "a save made during a failed fetch re-tracked for upload"
    );
    Ok(())
}

/// Record the file at `rel` as a local change, through the watcher's own
/// write path (keeping the row's identity, its `remote_hash` and its
/// `remote_seq`), and wake the upload worker.
async fn retrack_disk_content(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    rel: &str,
    disk_hash: &str,
    disk: (i64, i64),
    file_id: Option<FileId>,
) -> Result<WatchedUpsert, ReconcileError> {
    let retracked = ctx
        .db
        .upsert_watched(
            folder_id.to_owned(),
            rel.to_owned(),
            disk_hash.to_owned(),
            disk.0,
            disk.1,
            false,
            file_id,
        )
        .await?;
    ctx.wake_uploads();
    Ok(retracked)
}

/// The hash-equal skip: the file on disk already has the manifest's content
/// hash, so adopt the manifest identity at the path as `synced` without a
/// download. `Progressed` on an adopt, `NoOp` when a fetch in flight owns the
/// row. `disk_hash` is the plaintext hash; `entry.file_hash` is the wire hash.
async fn adopt_disk_content(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    had_local: bool,
    disk_hash: &str,
    disk: (i64, i64),
    file_id: Option<FileId>,
) -> Result<DownloadOutcome, ReconcileError> {
    let (size, mtime) = disk;
    let prior = ctx
        .db
        .adopt_synced_same_hash(
            folder_id.to_owned(),
            entry.file_path.clone(),
            entry.file_identity_id.clone(),
            disk_hash.to_owned(),
            entry.file_hash.clone(),
            RemoteVersion::content(entry.change_seq, entry.content_seq),
            size,
            mtime,
            file_id,
        )
        .await?;
    if prior == Some(FileStatus::Downloading) {
        tracing::debug!(path = %entry.file_path, "reconcile: hash-equal adopt deferred — a fetch in flight owns the row");
        return Ok(DownloadOutcome::NoOp);
    }
    if prior == Some(FileStatus::Ignored) {
        tracing::debug!(path = %entry.file_path, "reconcile: hash-equal adopt skipped — the path holds an ignored file");
        return Ok(DownloadOutcome::NoOp);
    }
    if prior == Some(FileStatus::ErrorDownload) {
        // Completes a download that had begun, so the activity row is due.
        let event_type = if had_local {
            FileEventType::Modified
        } else {
            FileEventType::Created
        };
        ctx.record_remote_change(folder_id, entry, &entry.file_path, "", event_type, size)
            .await;
    }
    ctx.counters.inc_skipped_same_hash();
    tracing::debug!(path = %entry.file_path, "reconcile: hash-equal skip (already have manifest content)");
    Ok(DownloadOutcome::Progressed)
}

/// Apply [`SyncAction::AdoptOverOccupant`]: hand the row at the entry's path
/// from `occupant` to the entry's identity, leaving the file where it is, and
/// report whether it was; `false` sends the entry to the ordinary download.
/// The file must still be a regular file holding the bytes the row records.
/// Nothing on disk changes and no activity row is recorded.
async fn adopt_over_occupant(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    occupant: &str,
) -> Result<bool, ReconcileError> {
    let abs = root.join(rel_to_native(&entry.file_path));
    let Ok(meta) = std::fs::symlink_metadata(&abs) else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Ok(false);
    }
    let Some(row) = ctx
        .db
        .content_at_path(folder_id.to_owned(), entry.file_path.clone())
        .await?
    else {
        return Ok(false);
    };
    let disk = (
        i64::try_from(meta.len()).unwrap_or(i64::MAX),
        meta.modified()
            .map_or(0, crate::db::time::system_time_to_nanos),
    );
    let holds_row_bytes = row.status == FileStatus::Synced
        && (disk == (row.file_size, row.last_modified)
            || crate::scan::hash::hash_file(&abs).is_ok_and(|hash| hash == row.file_hash));
    if !holds_row_bytes {
        tracing::debug!(path = %entry.file_path, "reconcile: the file changed since the plan; fetching the winner instead of adopting it");
        return Ok(false);
    }
    let handed_over = ctx
        .db
        .hand_over_identical_row(
            folder_id.to_owned(),
            entry.file_path.clone(),
            occupant.to_owned(),
            entry.file_identity_id.clone(),
            entry.file_hash.clone(),
            RemoteVersion::content(entry.change_seq, entry.content_seq),
        )
        .await?;
    if !handed_over {
        tracing::debug!(path = %entry.file_path, "reconcile: the row changed since the plan; fetching the winner instead of adopting it");
        return Ok(false);
    }
    ctx.counters.inc_skipped_same_hash();
    tracing::info!(
        path = %entry.file_path,
        from = %occupant,
        to = %entry.file_identity_id,
        "kept the file: the relay's copy at its path holds the same bytes"
    );
    Ok(true)
}

/// What cleaning one stale path left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaleCleanup {
    /// Nothing of the old path is left, on disk or in the ledger.
    Cleaned,
    /// The old path and the download name one node, and recasing it failed:
    /// the ledger records it at the spelling its volume kept.
    Unrecased,
}

/// Rename+modify cleanup: the download landed at the new path, so remove the
/// identity's old file and row at `stale`, locally and inside one engine write.
/// On a case-folding volume the two paths can name one node, which is recased
/// instead ([`case_alias`], [`recase`]). An old file with other bytes stays.
async fn clean_stale_path(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    stale: &StaleRow,
) -> Result<StaleCleanup, ReconcileError> {
    let old = stale.relative_path.as_str();
    let old_abs = root.join(rel_to_native(old));
    let _vacated = ctx.own_writes.begin(folder_id, old, DiskState::Absent);
    match case_alias(root, old, &entry.file_path) {
        Some(CaseAlias::Unrecased { from: held }) => {
            // The spelling the volume kept can be neither path (an ancestor
            // spelled a third way), and the recase empties it too.
            let _unspelled = ctx.own_writes.begin(folder_id, &held, DiskState::Absent);
            let _recased =
                ctx.own_writes
                    .begin(folder_id, &entry.file_path, DiskState::of(&old_abs));
            if let Err(e) = recase(root, &held, &entry.file_path).await {
                tracing::warn!(from = %held, to = %entry.file_path, error = %e, "reconcile: case-fix rename after rename+modify download failed; recording the spelling the volume kept");
                ctx.db
                    .keep_at_held_spelling(
                        folder_id.to_owned(),
                        old.to_owned(),
                        entry.file_path.clone(),
                        held,
                    )
                    .await?;
                return Ok(StaleCleanup::Unrecased);
            }
        }
        Some(CaseAlias::Recased) => {}
        None => remove_stale_file(&old_abs, old, &stale.file_hash),
    }
    ctx.db
        .delete_local_by_path(folder_id.to_owned(), old.to_owned())
        .await?;
    tracing::debug!(from = %old, to = %entry.file_path, "reconcile: cleaned stale old path after rename+modify download");
    Ok(StaleCleanup::Cleaned)
}

/// Remove the file a rename+modify left at `old_abs` when it still holds the
/// bytes its row recorded (`recorded_hash`); other bytes are a change of the
/// user's and stay.
fn remove_stale_file(old_abs: &Path, old: &str, recorded_hash: &str) {
    match crate::scan::hash::hash_file(old_abs) {
        Ok(hash) if hash == recorded_hash => {}
        Ok(_) => {
            tracing::info!(path = %old, "reconcile: the renamed file's old path holds a change of its own; keeping it as a new file");
            return;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::warn!(path = %old, error = %e, "reconcile: reading the renamed file's old path failed; keeping it");
            return;
        }
    }
    if let Err(e) = std::fs::remove_file(old_abs)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(path = %old, error = %e, "reconcile: remove stale renamed old file failed");
    }
}

/// Apply a directory manifest entry: ensure the directory exists on disk and
/// adopt the identity as `synced`. A mkdir runs inside an engine write until
/// the adopt.
async fn apply_download_dir(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<DownloadOutcome, ReconcileError> {
    let db = ctx.db;
    // A rename or delete queued at the path since the plan still holds the directory.
    if db
        .holds_a_change_a_directory_waits_for(
            folder_id.to_owned(),
            entry.file_path.clone(),
            entry.file_identity_id.clone(),
        )
        .await?
    {
        defer_to_local_change(folder_id, ctx, entry, false);
        return Ok(DownloadOutcome::NoOp);
    }
    let dest = root.join(rel_to_native(&entry.file_path));
    // `created`: this pass made the directory; an existing one is adopted silently.
    let volume = Volume::of(root);
    let (stat, created, _made) = match file_id::lstat(volume, &dest) {
        Ok(stat) if stat.meta.is_dir() => (Some(stat), false, None),
        Ok(_) => {
            // A file occupies the path; wait for its tombstone to apply.
            tracing::debug!(path = %entry.file_path, "reconcile: non-dir occupies dir path, deferring mkdir (collision being resolved)");
            return Ok(DownloadOutcome::NoOp);
        }
        Err(_) => {
            // Absent: create it, but never under a root that is gone.
            if !root.is_dir() {
                tracing::debug!(path = %entry.file_path, "reconcile: folder root is not a directory; deferring mkdir");
                return Ok(DownloadOutcome::NoOp);
            }
            let made = ctx
                .own_writes
                .begin(folder_id, &entry.file_path, DiskState::Directory);
            if let Err(e) = std::fs::create_dir_all(&dest) {
                tracing::warn!(path = %entry.file_path, error = %e, "reconcile: create directory failed");
                return Ok(DownloadOutcome::NoOp);
            }
            (file_id::lstat(volume, &dest).ok(), true, Some(made))
        }
    };
    let mtime = stat
        .as_ref()
        .and_then(|s| s.meta.modified().ok())
        .map_or(0, crate::db::time::system_time_to_nanos);
    let file_id = stat.and_then(|s| s.file_id);
    let adopted = db
        .adopt_dir_synced(
            folder_id.to_owned(),
            entry.file_path.clone(),
            entry.file_identity_id.clone(),
            RemoteVersion::content(entry.change_seq, entry.content_seq),
            mtime,
            file_id,
        )
        .await?;
    if !adopted {
        defer_to_local_change(folder_id, ctx, entry, false);
        return Ok(DownloadOutcome::NoOp);
    }
    tracing::debug!(path = %entry.file_path, created, "reconcile: directory ensured + adopted synced");
    if created {
        ctx.record_remote_change(
            folder_id,
            entry,
            &entry.file_path,
            "",
            FileEventType::Created,
            0,
        )
        .await;
    }
    Ok(DownloadOutcome::Progressed)
}

/// Leave an entry whose path holds an unsent local change for a later pass,
/// and answer whether the next pass should apply it (`occupant_deleted`).
/// Otherwise the local change's settle re-plans it.
fn defer_to_local_change(
    folder_id: &str,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
    occupant_deleted: bool,
) -> bool {
    tracing::debug!(folder = %folder_id, path = %entry.file_path, identity = %entry.file_identity_id, occupant_deleted,
        "reconcile: a peer's entry waits for the unsent local change at its path");
    if !occupant_deleted && let Some(pending) = ctx.local_pending {
        pending.replan_on_next_apply(folder_id, &entry.file_path);
    }
    occupant_deleted
}

/// Test hook: holds a peer's rename between its move on disk and its ledger
/// commit (see [`crate::os::e2e_hold`]). Inert unless
/// `SYNCDEN_E2E_RENAME_COMMIT_HOLD_FILE` is set.
static RENAME_COMMIT_HOLD: std::sync::LazyLock<crate::os::e2e_hold::HoldSeam> =
    std::sync::LazyLock::new(|| {
        crate::os::e2e_hold::HoldSeam::read(
            "SYNCDEN_E2E_RENAME_COMMIT_HOLD_FILE",
            "SYNCDEN_E2E_RENAME_COMMIT_HOLD_FILE is set: rename-commit holding is ACTIVE (test-only)",
            "SYNCDEN_E2E_RENAME_COMMIT_HOLD_FILE: holding a peer's rename before its ledger commit (test-only seam)",
        )
    });

/// Apply a peer's pure rename locally: move the on-disk node from `from` to the
/// manifest path and repoint the local row, inside engine writes at both paths.
/// A directory moves as one `fs::rename` of its whole subtree.
async fn apply_rename_local(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    planned_from: &str,
    entry: &ManifestEntry,
) -> Result<RenameOutcome, ReconcileError> {
    let db = ctx.db;
    let to = &entry.file_path;
    // The move starts where the ledger holds the node now; a local change
    // queued since the plan wins.
    let current = db
        .find_in_folder_by_identity(folder_id.to_owned(), entry.file_identity_id.clone())
        .await?;
    if let Some(row) = &current
        && row.status.holds_unsent_local_change()
        && !(entry.is_dir && row.holds_only_an_unsent_create())
    {
        tracing::info!(from = %row.relative_path, to = %to, status = row.status.as_str(), "reconcile rename-local: a local change was queued since the plan; leaving the rename for a later pass");
        return Ok(RenameOutcome::Blocked);
    }
    // Ignored since the plan: outside sync, so never moved.
    if let Some(row) = &current
        && row.status == FileStatus::Ignored
    {
        tracing::info!(from = %row.relative_path, to = %to, "reconcile rename-local: the node was ignored since the plan; leaving it where it is");
        return Ok(RenameOutcome::Blocked);
    }
    let from = current.map_or_else(|| planned_from.to_owned(), |row| row.relative_path);
    let from = from.as_str();
    let from_abs = root.join(rel_to_native(from));
    let to_abs = root.join(rel_to_native(to));

    // A move carries the node as it is; when an ancestor's rename already
    // carried it, it is at the destination.
    let moved = match DiskState::of(&from_abs) {
        DiskState::Absent => DiskState::of(&to_abs),
        node => node,
    };
    let _vacated = (from != to).then(|| ctx.own_writes.begin(folder_id, from, DiskState::Absent));
    let _placed = ctx.own_writes.begin(folder_id, to, moved);

    if from == to {
        tracing::debug!(from = %planned_from, to = %to, "reconcile rename-local: an ancestor's rename carried this node to its destination");
    } else {
        if let Some(parent) = to_abs.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            tracing::warn!(to = %to, error = %e, "reconcile rename-local: create parent failed");
            return Ok(RenameOutcome::Blocked);
        }
        if move_renamed_node(root, &from_abs, &to_abs, from, to, entry.is_dir).await
            == NodeMove::Blocked
        {
            return Ok(RenameOutcome::Blocked);
        }
    }
    // Test hook (see [`RENAME_COMMIT_HOLD`]).
    RENAME_COMMIT_HOLD.hold(to).await;
    let carried = db
        .apply_local_rename(
            folder_id.to_owned(),
            entry.file_identity_id.clone(),
            to.clone(),
            RemoteVersion::content(entry.change_seq, entry.content_seq),
            Volume::of(root).and_then(|v| v.file_id_at(&to_abs)),
        )
        .await?;
    tracing::info!(from = %from, to = %to, identity = %entry.file_identity_id, "applied peer rename locally");
    if from != to {
        remove_emptied_implicit_dirs(folder_id, root, ctx, from).await?;
    }
    if carried != crate::db::tracked_files::CarriedChildren::default() {
        tracing::info!(from = %from, to = %to, moved = carried.moved, blocked = carried.blocked,
            "renamed directory carried its descendants' rows to the new prefix");
    }
    if entry.is_dir {
        // Ignored rows carried to the new prefix that no pattern matches there sync again.
        let tally = crate::sync::ignore_runtime::retrack_unmatched_ignored(
            db,
            folder_id,
            root,
            ctx.ignorer,
            Some(to),
        )
        .await?;
        if tally.requeued > 0 {
            ctx.wake_uploads();
        }
        tally.log(
            folder_id,
            crate::sync::ignore_runtime::RetrackCause::FolderRenamed,
        );
    }
    let file_size = if entry.is_dir {
        0
    } else {
        std::fs::metadata(&to_abs).map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX))
    };
    // The feed names the rename the peer made, from the path it had then.
    ctx.record_remote_change(
        folder_id,
        entry,
        to,
        planned_from,
        FileEventType::Renamed,
        file_size,
    )
    .await;
    Ok(RenameOutcome::Applied)
}

/// Whether the on-disk half of a `RenameLocal` left the node at the manifest
/// path, whether this call moved it or an ancestor's rename already had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeMove {
    /// The node is at the destination; repoint the row.
    Placed,
    /// It is not, and the row must stay where it is.
    Blocked,
}

/// Move the node a `RenameLocal` names. A node an ancestor's rename already
/// carried is adopted, an empty destination directory is replaced, a non-empty
/// one is merged into, and a rename by case alone is recased in place
/// ([`case_alias`], [`recase`]). A file at neither path, a kind mismatch, or a
/// failed rename is `Blocked`.
async fn move_renamed_node(
    root: &Path,
    from_abs: &Path,
    to_abs: &Path,
    from: &str,
    to: &str,
    is_dir: bool,
) -> NodeMove {
    let alias = case_alias(root, from, to);
    if let Some(CaseAlias::Unrecased { from: held }) = &alias {
        return match recase(root, held, to).await {
            Ok(()) => NodeMove::Placed,
            Err(e) => {
                tracing::warn!(from = %held, to = %to, error = %e, "reconcile rename-local: recase failed; leaving the row for a later pass");
                NodeMove::Blocked
            }
        };
    }
    let from_present = alias.is_none() && std::fs::symlink_metadata(from_abs).is_ok();
    let to_meta = std::fs::symlink_metadata(to_abs).ok();
    match (from_present, to_meta) {
        // The parent's rename already moved this child.
        (false, Some(meta)) => {
            if meta.is_dir() == is_dir {
                tracing::debug!(from = %from, to = %to, is_dir, "reconcile rename-local: an ancestor's rename already moved this node; adopting it");
                NodeMove::Placed
            } else {
                tracing::warn!(from = %from, to = %to, is_dir, "reconcile rename-local: the destination holds the other node kind; leaving the row for a later pass");
                NodeMove::Blocked
            }
        }
        // Nothing here and nothing there.
        (false, None) => {
            if is_dir {
                match std::fs::create_dir_all(to_abs) {
                    Ok(()) => {
                        tracing::debug!(to = %to, "reconcile rename-local: the renamed directory's source is gone; created the destination");
                        NodeMove::Placed
                    }
                    Err(e) => {
                        tracing::warn!(to = %to, error = %e, "reconcile rename-local: create renamed directory failed");
                        NodeMove::Blocked
                    }
                }
            } else {
                tracing::warn!(from = %from, to = %to, "reconcile rename-local: the renamed file is at neither path; leaving the row for a later pass");
                NodeMove::Blocked
            }
        }
        // The ordinary move.
        (true, None) => rename_node(from_abs, to_abs, from, to),
        // Something occupies the destination.
        (true, Some(meta)) => {
            if !(is_dir && meta.is_dir()) {
                // A file rename replaces its destination; a file and directory
                // collision is the relay's to resolve.
                return if is_dir {
                    tracing::warn!(from = %from, to = %to, "reconcile rename-local: a non-directory occupies the renamed directory's path; leaving the row for a later pass (the relay's path dedup resolves it)");
                    NodeMove::Blocked
                } else {
                    rename_node(from_abs, to_abs, from, to)
                };
            }
            if std::fs::remove_dir(to_abs).is_ok() {
                return rename_node(from_abs, to_abs, from, to);
            }
            merge_dir_into(from_abs, to_abs, from, to)
        }
    }
}

/// One `fs::rename`, with the WARN and the outcome the callers share.
fn rename_node(from_abs: &Path, to_abs: &Path, from: &str, to: &str) -> NodeMove {
    match crate::os::rename::rename(from_abs, to_abs) {
        Ok(()) => NodeMove::Placed,
        Err(e) => {
            tracing::warn!(from = %from, to = %to, error = %e, "reconcile rename-local: fs rename failed");
            NodeMove::Blocked
        }
    }
}

/// Move the source directory's remaining top-level entries into a destination
/// directory that already exists and is not empty, then remove the emptied
/// source. A name the destination already holds is left alone. `Blocked` when
/// the source could not be emptied.
fn merge_dir_into(from_abs: &Path, to_abs: &Path, from: &str, to: &str) -> NodeMove {
    let Ok(entries) = std::fs::read_dir(from_abs) else {
        tracing::warn!(from = %from, to = %to, "reconcile rename-local: cannot list the renamed directory to merge it; leaving the row for a later pass");
        return NodeMove::Blocked;
    };
    let mut moved = 0usize;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let (Some(child_from), Some(child_to)) = (join_rel(from, &name), join_rel(to, &name))
        else {
            continue; // a name no relative path can carry
        };
        let dest = to_abs.join(&name);
        if std::fs::symlink_metadata(&dest).is_ok() {
            continue; // already at its new path
        }
        if let Err(e) = crate::os::rename::rename(&entry.path(), &dest) {
            tracing::warn!(from = %child_from, to = %child_to, error = %e, "reconcile rename-local: merging a child into the existing destination failed");
        } else {
            moved += 1;
        }
    }
    match std::fs::remove_dir(from_abs) {
        Ok(()) => {
            tracing::debug!(from = %from, to = %to, moved, "reconcile rename-local: merged the renamed directory into an existing destination");
            NodeMove::Placed
        }
        Err(e) => {
            tracing::debug!(from = %from, to = %to, moved, error = %e, "reconcile rename-local: the renamed directory is not empty yet; leaving the row for a later pass");
            NodeMove::Blocked
        }
    }
}

/// `dir/name` as a forward-slash relative path, or `None` when the OS name is
/// not valid UTF-8 (the ledger is UTF-8 keyed).
fn join_rel(dir: &str, name: &std::ffi::OsStr) -> Option<String> {
    let name = name.to_str()?;
    Some(if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    })
}

/// Apply a tombstone: dispose of the local file, then drop the local row by
/// identity, both inside one engine write. A file holding a change the delete
/// never saw is kept ([`keep_unseen_local_change`]), and a directory not yet
/// empty waits. A failed disposal keeps the row and reports
/// [`TombstoneOutcome::Blocked`] only while the file is still on disk;
/// otherwise the tombstone is consumed.
async fn apply_delete_local(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    entry: &ManifestEntry,
) -> Result<TombstoneOutcome, ReconcileError> {
    let db = ctx.db;
    // The local file path may differ from the manifest path if the identity was
    // renamed; resolve it from the local row.
    let local = db.list_in_folder(folder_id.to_owned()).await?;
    let of_identity = || {
        local
            .iter()
            .filter(|r| r.file_identity_id == entry.file_identity_id)
    };
    let held = of_identity().find(|r| r.status != FileStatus::Ignored);
    // An ignored row is never disposed of; beside a synced row it lets go of the identity.
    if of_identity().any(|r| r.status == FileStatus::Ignored) {
        if held.is_none() {
            return Ok(TombstoneOutcome::KeptLocalChange);
        }
        db.detach_ignored(folder_id.to_owned(), entry.file_identity_id.clone())
            .await?;
    }
    let rel = held.map(|r| r.relative_path.clone());
    let Some(rel) = rel else {
        // No path held for the identity any more: drop whatever row it has.
        db.delete_local_by_identity(folder_id.to_owned(), entry.file_identity_id.clone())
            .await?;
        return Ok(TombstoneOutcome::Applied);
    };
    let abs = root.join(rel_to_native(&rel));
    // Whether this identity's node really left this disk, for the activity row.
    let mut removed = true;
    // In flight until the row is dropped below, however long the disposal takes.
    let _removal = ctx.own_writes.begin(folder_id, &rel, DiskState::Absent);
    if entry.is_dir {
        // Non-recursive, so nothing still inside is ever removed.
        match std::fs::remove_dir(&abs) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                // Not empty yet: keep the row for a later trigger, not a failed pass.
                tracing::debug!(path = %rel, error = %e, "reconcile: directory not empty yet — deferring rmdir, keeping tombstone row for a later pass");
                return Ok(TombstoneOutcome::DeferredDir);
            }
        }
    } else {
        // Asked before the disposal: a change since the plan keeps the file.
        if keep_unseen_local_change(folder_id, root, &abs, &rel, ctx).await? {
            return Ok(TombstoneOutcome::KeptLocalChange);
        }
        // To the platform trash; a permanent delete only when the trash refuses.
        match crate::os::trash::dispose_file(&abs).await {
            Ok(disposal) => tracing::info!(path = %rel, ?disposal, "applied peer delete locally"),
            Err(e) if file_is_still_there(&abs) => {
                ctx.counters.inc_tombstone_blocked();
                tracing::warn!(path = %rel, error = %e, "reconcile: disposing of the tombstoned file failed; keeping the tombstone row for a later pass (the file is still on disk)");
                return Ok(TombstoneOutcome::Blocked);
            }
            Err(e) => {
                // No file of this identity at the path: no retry could apply it.
                removed = false;
                tracing::warn!(path = %rel, error = %e, "reconcile: disposing of the tombstoned file failed, but the path holds no file of this identity; consuming the tombstone");
            }
        }
    }
    // Nothing of this identity is at the path any more: consume the tombstone.
    db.delete_local_by_identity(folder_id.to_owned(), entry.file_identity_id.clone())
        .await?;
    if removed {
        remove_emptied_implicit_dirs(folder_id, root, ctx, &rel).await?;
        ctx.record_remote_change(folder_id, entry, &rel, "", FileEventType::Deleted, 0)
            .await;
    }
    Ok(TombstoneOutcome::Applied)
}

/// Remove the directories above `rel` that an apply just emptied and that
/// the patterns skip and the ledger has no row for, deepest first, stopping at
/// the first that does not qualify and at the folder root.
async fn remove_emptied_implicit_dirs(
    folder_id: &str,
    root: &Path,
    ctx: &ReconcileCtx<'_>,
    rel: &str,
) -> Result<(), ReconcileError> {
    let mut dir = rel;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        dir = parent;
        if !ctx.ignorer.is_ignored_path(dir, true)
            || ctx
                .db
                .node_at(folder_id.to_owned(), dir.to_owned())
                .await?
                .is_some()
        {
            break;
        }
        match std::fs::remove_dir(root.join(rel_to_native(dir))) {
            Ok(()) => {
                tracing::debug!(folder = %folder_id, dir = %dir, "reconcile: removed a skipped directory the apply left empty");
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => break,
        }
    }
    Ok(())
}

/// Keep the file a tombstone is about to dispose of when it holds a change
/// the delete never saw, and report whether it did. A queued row is kept as
/// is; a row describing other bytes than the disk's is re-tracked for upload.
/// Only a ledger failure propagates.
async fn keep_unseen_local_change(
    folder_id: &str,
    root: &Path,
    abs: &Path,
    rel: &str,
    ctx: &ReconcileCtx<'_>,
) -> Result<bool, ReconcileError> {
    let Ok(Stat { meta, file_id, .. }) = file_id::lstat(Volume::of(root), abs) else {
        return Ok(false); // already gone: the ordinary converged case
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(false);
    }
    // The row went since it was read: nothing to compare the bytes against.
    let Some(row) = ctx
        .db
        .content_at_path(folder_id.to_owned(), rel.to_owned())
        .await?
    else {
        return Ok(false);
    };
    if matches!(
        row.status,
        FileStatus::Pending | FileStatus::Uploading | FileStatus::ErrorUpload
    ) {
        tracing::info!(path = %rel, status = row.status.as_str(), "peer delete waits for an unsent local change");
        return Ok(true);
    }
    let disk = (
        i64::try_from(meta.len()).unwrap_or(i64::MAX),
        meta.modified()
            .map_or(0, crate::db::time::system_time_to_nanos),
    );
    let Some(hash) = diverged_content_hash(&row, disk, || crate::scan::hash::hash_file(abs).ok())
    else {
        return Ok(false);
    };
    let retracked = retrack_disk_content(folder_id, ctx, rel, &hash, disk, file_id).await?;
    if retracked == WatchedUpsert::Unchanged {
        return Ok(false);
    }
    tracing::info!(
        path = %rel,
        status = row.status.as_str(),
        retracked = ?retracked,
        "peer delete kept the file: it holds content the ledger does not describe; re-tracked for upload"
    );
    Ok(true)
}

/// The plaintext hash of content at a row's path that the relay never
/// received, or `None`. A queued status (`pending`, `uploading`,
/// `error_upload`) diverges on its own; otherwise a `(size, mtime_nanos)` equal
/// to the row's, or an equal hash, is converged. `hash_disk` runs at most once.
fn diverged_content_hash(
    row: &crate::db::tracked_files::LocalContent,
    disk: (i64, i64),
    hash_disk: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let queued = matches!(
        row.status,
        FileStatus::Pending | FileStatus::Uploading | FileStatus::ErrorUpload
    );
    if disk == (row.file_size, row.last_modified) {
        if !queued {
            return None;
        }
        if !row.file_hash.is_empty() {
            return Some(row.file_hash.clone());
        }
    }
    match hash_disk() {
        Some(hash) if !queued && hash == row.file_hash => None,
        Some(hash) => Some(hash),
        // Unhashable: a queued row's recorded hash still names the bytes.
        None if queued && !row.file_hash.is_empty() => Some(row.file_hash.clone()),
        None => None,
    }
}

/// After a failed disposal: whether the tombstoned file is still at `abs`, so
/// the row must be kept. Only an absent path or a non-file answers `false`; a
/// failed probe counts as still there.
fn file_is_still_there(abs: &Path) -> bool {
    match std::fs::symlink_metadata(abs) {
        Ok(meta) => meta.is_file(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// The deepest-first sort key for a delete action: `(segment count, path length)`.
/// Sorting descending puts a child (more segments / longer path) before its parent
/// directory, so `remove_dir` always sees an emptied directory.
fn delete_depth_key(entry: &ManifestEntry) -> (usize, usize) {
    (entry.file_path.matches('/').count(), entry.file_path.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock that leaves the download-retry gate off for rows with
    /// `next_retry_at: 0`.
    const AT_REST: i64 = 0;

    fn plan_one_at_rest(entry: &ManifestEntry, local: Option<&LocalRow>) -> SyncAction {
        plan_one(entry, local, AT_REST)
    }

    fn plan_actions_at_rest(
        manifest: &[ManifestEntry],
        local: &[LocalRow],
    ) -> Vec<(ManifestEntry, SyncAction)> {
        plan_actions(manifest, local, AT_REST)
    }

    fn entry(identity: &str, path: &str, hash: &str, deleted: bool, stored: &str) -> ManifestEntry {
        ManifestEntry {
            file_identity_id: identity.to_owned(),
            file_path: path.to_owned(),
            file_hash: hash.to_owned(),
            last_modified: String::new(),
            updated_by_device: String::new(),
            is_deleted: deleted,
            stored_file_id: stored.to_owned(),
            is_dir: false,
            change_seq: 0,
            content_seq: 0,
        }
    }

    // The unencrypted case: the wire `remote_hash` equals the plaintext hash.
    fn local(identity: &str, path: &str, hash: &str, status: FileStatus) -> LocalRow {
        LocalRow {
            file_identity_id: identity.to_owned(),
            relative_path: path.to_owned(),
            remote_hash: hash.to_owned(),
            remote_seq: 0,
            status,
            next_retry_at: 0,
            is_directory: false,
            old_path: String::new(),
        }
    }

    fn entry_seq(identity: &str, path: &str, hash: &str, deleted: bool, seq: i64) -> ManifestEntry {
        ManifestEntry {
            change_seq: seq,
            ..entry(identity, path, hash, deleted, "stored")
        }
    }

    fn local_seq(identity: &str, path: &str, hash: &str, seq: i64) -> LocalRow {
        LocalRow {
            remote_seq: seq,
            ..local(identity, path, hash, FileStatus::Synced)
        }
    }

    /// The ordering gate: an entry the relay wrote no later than the version
    /// the row holds is skipped before any hash or path compare.
    #[test]
    fn entry_not_newer_than_held_is_skipped_before_the_hash_compare() {
        let row = local_seq("id", "a.txt", "h2", 5);
        // A stale snapshot: the row's own previous version.
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h1", false, 4), Some(&row)),
            SyncAction::Skip
        );
        // The very write the row recorded (skipped by seq first).
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h2", false, 5), Some(&row)),
            SyncAction::Skip
        );
        // A newer write: the hash compare decides.
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h3", false, 6), Some(&row)),
            SyncAction::Download {
                stale_path: None,
                had_local: true,
            }
        );
        // A stale path (the device already renamed past it) and a stale
        // tombstone (the device already re-wrote past it) are skipped the same way.
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "old.txt", "h2", false, 4), Some(&row)),
            SyncAction::Skip
        );
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "", true, 5), Some(&row)),
            SyncAction::Skip
        );
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "", true, 6), Some(&row)),
            SyncAction::DeleteLocal
        );
    }

    /// A newer write that left the bytes as the row holds them (a peer's edit
    /// and its revert) moves nothing on disk; a `synced` row records it so its
    /// next edit is made on the version the relay holds now.
    #[test]
    fn a_newer_version_of_held_bytes_is_held_without_a_download() {
        let row = local_seq("id", "a.txt", "h2", 5);
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h2", false, 8), Some(&row)),
            SyncAction::HoldVersion
        );
    }

    /// A fetch that failed on a version the relay has since reverted to the
    /// bytes the row holds is settled on that version with nothing to transfer.
    #[test]
    fn a_failed_fetch_of_a_reverted_version_is_held() {
        let failed = LocalRow {
            status: FileStatus::ErrorDownload,
            ..local_seq("id", "a.txt", "h2", 0)
        };
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h2", false, 8), Some(&failed)),
            SyncAction::HoldVersion
        );
    }

    /// Either side at 0 leaves the hash compare in charge.
    #[test]
    fn ordering_gate_is_off_when_either_side_has_no_sequence() {
        let download = SyncAction::Download {
            stale_path: None,
            had_local: true,
        };
        assert_eq!(
            plan_one_at_rest(
                &entry_seq("id", "a.txt", "h1", false, 0),
                Some(&local_seq("id", "a.txt", "h2", 5))
            ),
            download
        );
        assert_eq!(
            plan_one_at_rest(
                &entry_seq("id", "a.txt", "h1", false, 4),
                Some(&local_seq("id", "a.txt", "h2", 0))
            ),
            download
        );
        // No row at all: nothing to compare against, the entry downloads.
        assert_eq!(
            plan_one_at_rest(&entry_seq("id", "a.txt", "h1", false, 4), None),
            SyncAction::Download {
                stale_path: None,
                had_local: false,
            }
        );
    }

    /// A retry of a first-ever fetch (empty `remote_hash`) is still a
    /// `created`; a failed re-fetch of a held version is a `modified`.
    #[test]
    fn error_download_retry_is_a_create_unless_a_version_was_held() {
        let m = [entry("X", "a.txt", "h1", false, "fid")];
        let never_held = [local("X", "a.txt", "", FileStatus::ErrorDownload)];
        assert_eq!(
            plan_actions_at_rest(&m, &never_held)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
        let held_old = [local("X", "a.txt", "h0", FileStatus::ErrorDownload)];
        assert_eq!(
            plan_actions_at_rest(&m, &held_old)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: true
            }
        );
    }

    /// The download-retry gate: an `error_download` row whose `next_retry_at`
    /// is still in the future is left alone.
    #[test]
    fn an_error_download_row_is_not_replanned_before_its_retry_is_due() {
        let m = [entry("X", "a.txt", "h1", false, "fid")];
        let now = 10_000;
        let scheduled = |next_retry_at: i64| {
            [LocalRow {
                next_retry_at,
                ..local("X", "a.txt", "h0", FileStatus::ErrorDownload)
            }]
        };

        let waiting = plan_actions(&m, &scheduled(now + 1), now);
        assert_eq!(
            waiting[0].1,
            SyncAction::Skip,
            "a fetch still inside its backoff is not re-attempted"
        );
        // A plan of nothing but skips leaves the pass converged.
        assert!(
            waiting.iter().all(|(_, a)| *a == SyncAction::Skip),
            "a not-due fetch leaves the pass with nothing that can fail: {waiting:?}"
        );
        // Due (and overdue) rows are planned normally.
        for next_retry_at in [now, now - 1, 0] {
            assert_eq!(
                plan_actions(&m, &scheduled(next_retry_at), now)[0].1,
                SyncAction::Download {
                    stale_path: None,
                    had_local: true
                },
                "a due retry is re-planned (next_retry_at={next_retry_at})"
            );
        }
    }

    /// The gate is scoped to the live-download branch: a tombstone never waits
    /// out a download's backoff.
    #[test]
    fn a_tombstone_ignores_the_download_retry_schedule() {
        let m = [entry("X", "a.txt", "", true, "")];
        let now = 10_000;
        let row = [LocalRow {
            next_retry_at: now + 60_000,
            ..local("X", "a.txt", "h0", FileStatus::ErrorDownload)
        }];
        assert_eq!(plan_actions(&m, &row, now)[0].1, SyncAction::DeleteLocal);
    }

    #[test]
    fn new_remote_identity_downloads() {
        let m = [entry("X", "a.txt", "h1", false, "fid")];
        let plan = plan_actions_at_rest(&m, &[]);
        assert_eq!(
            plan[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    #[test]
    fn same_hash_synced_local_skips() {
        let m = [entry("X", "a.txt", "h1", false, "fid")];
        let l = [local("X", "a.txt", "h1", FileStatus::Synced)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    #[test]
    fn different_hash_downloads_modify() {
        let m = [entry("X", "a.txt", "h2", false, "fid")];
        let l = [local("X", "a.txt", "h1", FileStatus::Synced)];
        // In-place content change: no stale path, and the feed calls it a modify.
        assert_eq!(
            plan_actions_at_rest(&m, &l)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: true
            }
        );
    }

    #[test]
    fn same_identity_same_content_new_path_renames_locally() {
        // A peer renamed the file: move it locally, no download.
        let m = [entry("X", "new.txt", "h1", false, "fid")];
        let l = [local("X", "old.txt", "h1", FileStatus::Synced)];
        assert_eq!(
            plan_actions_at_rest(&m, &l)[0].1,
            SyncAction::RenameLocal {
                from: "old.txt".to_owned()
            }
        );
    }

    #[test]
    fn same_identity_new_content_new_path_downloads_and_cleans_old_path() {
        // A peer's rename+modify: download to the new path and flag the old one as stale.
        let m = [entry("X", "new.txt", "h2", false, "fid")];
        let l = [local("X", "old.txt", "h1", FileStatus::Synced)];
        assert_eq!(
            plan_actions_at_rest(&m, &l)[0].1,
            SyncAction::Download {
                stale_path: Some("old.txt".to_owned()),
                had_local: true
            }
        );
    }

    #[test]
    fn in_flight_download_is_not_restarted() {
        // A fetch already in flight is never started a second time.
        let m = [entry("X", "a.txt", "h2", false, "fid")];
        let l = [local("X", "a.txt", "h1", FileStatus::Downloading)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    #[test]
    fn pending_local_edit_is_not_clobbered() {
        // The local row has a queued edit: a download must not overwrite it.
        let m = [entry("X", "a.txt", "h_remote", false, "fid")];
        let l = [local("X", "a.txt", "h_local", FileStatus::Pending)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    /// `a.txt` renamed here to `a.nds`, and `a.nds` ignored before the rename
    /// was sent: the row the plans below meet, holding version 5.
    fn ignored_after_a_rename() -> LocalRow {
        LocalRow {
            status: FileStatus::Ignored,
            old_path: "a.txt".to_owned(),
            ..local_seq("X", "a.nds", "h1", 5)
        }
    }

    /// A peer's revert puts the very bytes the ignored file holds back at its
    /// old path: never a move of the ignored file back there.
    #[test]
    fn a_newer_version_at_an_ignored_rows_old_path_detaches_it_instead_of_moving_it_back() {
        let m = [entry_seq("X", "a.txt", "h1", false, 8)];
        let l = [ignored_after_a_rename()];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::DetachIgnored);
    }

    /// A peer's edit elsewhere is never a download over the ignored file, nor
    /// a removal of it as the identity's stale path.
    #[test]
    fn an_ignored_row_lets_go_of_an_identity_a_peer_edited_elsewhere() {
        let m = [entry_seq("X", "a.txt", "h2", false, 8)];
        let l = [ignored_after_a_rename()];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::DetachIgnored);
    }

    /// The relay has not moved past the row: the rename the ignore caught is
    /// still this device's to send once the path syncs again.
    #[test]
    fn an_entry_no_newer_than_an_ignored_row_leaves_it_be() {
        let m = [entry_seq("X", "a.txt", "h1", false, 5)];
        let l = [ignored_after_a_rename()];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    #[test]
    fn a_tombstone_leaves_an_ignored_row_alone() {
        let m = [entry_seq("X", "a.txt", "h1", true, 8)];
        let l = [ignored_after_a_rename()];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    #[test]
    fn an_ignored_directory_lets_go_of_an_identity_a_peer_moved() {
        let m = [dir_entry_seq("D", "photos", 8)];
        let l = [LocalRow {
            remote_seq: 5,
            ..local_dir("D", "build", FileStatus::Ignored)
        }];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::DetachIgnored);
    }

    #[test]
    fn a_tombstone_leaves_an_ignored_directory_alone() {
        let m = [dir_entry_seq_deleted("D", "build", 8)];
        let l = [LocalRow {
            remote_seq: 5,
            ..local_dir("D", "build", FileStatus::Ignored)
        }];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    /// `ignored_after_a_rename` as it settled after a losing upload: holding
    /// no relay ordering, so the evidence it holds decides.
    fn ignored_with_no_ordering() -> LocalRow {
        LocalRow {
            remote_seq: 0,
            ..ignored_after_a_rename()
        }
    }

    /// The relay holds the file as the row last knew it, at its old path: the
    /// rename the ignore caught is still this device's to send.
    #[test]
    fn an_ignored_row_holding_no_ordering_keeps_an_identity_the_relay_holds_as_it_knew_it() {
        let m = [entry_seq("X", "a.txt", "h1", false, 8)];
        assert_eq!(
            plan_actions_at_rest(&m, &[ignored_with_no_ordering()])[0].1,
            SyncAction::Skip
        );
    }

    #[test]
    fn an_ignored_row_holding_no_ordering_lets_go_of_an_identity_whose_content_changed() {
        let m = [entry_seq("X", "a.txt", "h2", false, 8)];
        assert_eq!(
            plan_actions_at_rest(&m, &[ignored_with_no_ordering()])[0].1,
            SyncAction::DetachIgnored
        );
    }

    #[test]
    fn an_ignored_row_holding_no_ordering_lets_go_of_an_identity_moved_elsewhere() {
        let m = [entry_seq("X", "c.txt", "h1", false, 8)];
        assert_eq!(
            plan_actions_at_rest(&m, &[ignored_with_no_ordering()])[0].1,
            SyncAction::DetachIgnored
        );
    }

    /// An entry carrying no ordering is judged the same way.
    #[test]
    fn an_entry_holding_no_ordering_is_judged_by_what_the_ignored_row_knew() {
        let unchanged = [entry_seq("X", "a.txt", "h1", false, 0)];
        let l = [ignored_after_a_rename()];
        assert_eq!(plan_actions_at_rest(&unchanged, &l)[0].1, SyncAction::Skip);
    }

    fn local_dir(identity: &str, path: &str, status: FileStatus) -> LocalRow {
        LocalRow {
            is_directory: true,
            ..local(identity, path, "", status)
        }
    }

    /// A synced directory at the entry's path holding no ordering records the
    /// entry's.
    #[test]
    fn a_synced_folder_at_the_entrys_path_holds_its_ordering() {
        let m = [dir_entry_seq("D", "docs", 7)];
        let l = [local_dir("D", "docs", FileStatus::Synced)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::HoldVersion);
    }

    /// A folder with an unsent change at the entry's path is left to that
    /// change.
    #[test]
    fn a_folder_with_an_unsent_change_at_the_entrys_path_is_left_alone() {
        let m = [dir_entry_seq("D", "docs", 7)];
        let l = [local_dir("D", "docs", FileStatus::Pending)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    /// The folder `P`, renamed here from `proj` to `work` and not sent yet.
    fn folder_renamed_here() -> LocalRow {
        LocalRow {
            old_path: "proj".to_owned(),
            ..local_dir("P", "work", FileStatus::Pending)
        }
    }

    #[test]
    fn a_peers_edit_in_a_folder_renamed_here_is_fetched_under_the_new_name() {
        let m = [entry_seq("X", "proj/a.txt", "h2", false, 5)];
        let l = [folder_renamed_here(), local_seq("X", "work/a.txt", "h1", 3)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].0.file_path, "work/a.txt");
        assert_eq!(
            plan[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: true
            }
        );
    }

    #[test]
    fn a_peers_new_file_in_a_folder_renamed_here_lands_under_the_new_name() {
        let m = [entry_seq("N", "proj/new.txt", "h", false, 5)];
        let l = [folder_renamed_here()];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].0.file_path, "work/new.txt");
        assert!(matches!(plan[0].1, SyncAction::Download { .. }));
    }

    #[test]
    fn a_settled_folder_rename_translates_nothing() {
        let m = [entry_seq("N", "proj/new.txt", "h", false, 5)];
        let l = [local_dir("P", "work", FileStatus::Synced)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].0.file_path, "proj/new.txt");
    }

    #[test]
    fn a_row_served_twice_is_kept_once_at_its_newest_entry() {
        let m = vec![
            entry_seq("X", "proj/a.txt", "h", false, 3),
            entry_seq("Y", "b.txt", "h", false, 1),
            entry_seq("X", "work/a.txt", "h", false, 7),
        ];
        let kept: Vec<(String, String)> = keep_newest_per_identity(m)
            .into_iter()
            .map(|e| (e.file_identity_id, e.file_path))
            .collect();
        assert_eq!(
            kept,
            [
                ("Y".to_owned(), "b.txt".to_owned()),
                ("X".to_owned(), "work/a.txt".to_owned())
            ]
        );
    }

    #[test]
    fn a_row_served_twice_at_one_ordering_keeps_the_first() {
        let m = vec![
            entry_seq("X", "a.txt", "h", false, 3),
            entry_seq("X", "b.txt", "h", false, 3),
        ];
        let kept = keep_newest_per_identity(m);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].file_path, "a.txt");
    }

    /// A directory row holding an unsent rename or delete is not moved by a
    /// live entry at another path, as a file's queued edit is not overwritten.
    #[test]
    fn a_directory_row_with_an_unsent_change_is_not_moved_by_a_live_entry() {
        let m = [dir_entry_seq("Y", "new_dir", 201)];
        let renamed_here = |status| LocalRow {
            old_path: "older_dir".to_owned(),
            ..local_dir("Y", "old_dir", status)
        };
        for row in [
            renamed_here(FileStatus::Pending),
            renamed_here(FileStatus::ErrorUpload),
            local_dir("Y", "old_dir", FileStatus::Uploading),
            local_dir("Y", "old_dir", FileStatus::PendingDelete),
        ] {
            let status = row.status;
            let l = [row];
            assert_eq!(
                plan_actions_at_rest(&m, &l)[0].1,
                SyncAction::Skip,
                "a {status:?} directory row keeps its path until its change is announced"
            );
        }
        let settled = [local_dir("Y", "old_dir", FileStatus::Synced)];
        assert_eq!(
            plan_actions_at_rest(&m, &settled)[0].1,
            SyncAction::RenameLocal {
                from: "old_dir".to_owned()
            },
            "a settled directory row follows the relay's path"
        );
    }

    /// A directory whose only unsent change is its own create follows a
    /// peer's rename of it.
    #[test]
    fn a_directory_with_only_an_unsent_create_follows_a_peers_rename() {
        let m = [dir_entry_seq("Y", "final", 12)];
        for status in [FileStatus::Pending, FileStatus::ErrorUpload] {
            let l = [local_dir("Y", "drafts", status)];
            assert_eq!(
                plan_actions_at_rest(&m, &l)[0].1,
                SyncAction::RenameLocal {
                    from: "drafts".to_owned()
                },
                "a {status:?} directory whose create is unanswered follows the rename"
            );
        }
    }

    const AWAITS: SyncAction = SyncAction::AwaitsLocalChangeAtPath {
        occupant_deleted: false,
    };

    /// A peer's rename never lands on a path where another identity holds an
    /// unsent local change.
    #[test]
    fn a_rename_onto_another_identitys_unsent_change_waits() {
        let m = [entry("X", "b.txt", "h1", false, "fid")];
        let edited = [
            local("X", "a.txt", "h1", FileStatus::Synced),
            local("Y", "b.txt", "h_local", FileStatus::Pending),
        ];
        assert_eq!(plan_actions_at_rest(&m, &edited)[0].1, AWAITS);

        let dirs = [dir_entry_seq("D", "new_dir", 7)];
        let renamed_here = [
            local_dir("D", "old_dir", FileStatus::Synced),
            local_dir("R", "new_dir", FileStatus::Pending),
        ];
        assert_eq!(plan_actions_at_rest(&dirs, &renamed_here)[0].1, AWAITS);

        let settled = [
            local("X", "a.txt", "h1", FileStatus::Synced),
            local("Y", "b.txt", "h_other", FileStatus::Synced),
        ];
        assert_eq!(
            plan_actions_at_rest(&m, &settled)[0].1,
            SyncAction::RenameLocal {
                from: "a.txt".to_owned()
            },
            "a settled occupant is replaced, as a rename always replaces its destination"
        );
    }

    /// A directory this device does not hold is not adopted over a path where
    /// another identity's rename or delete is queued.
    #[test]
    fn a_new_directory_waits_for_a_queued_rename_or_delete_at_its_path() {
        let m = [dir_entry_seq("M", "work", 9)];
        let mut renamed_here = local_dir("P", "work", FileStatus::Pending);
        renamed_here.old_path = "proj".to_owned();
        assert_eq!(plan_actions_at_rest(&m, &[renamed_here])[0].1, AWAITS);

        let deleted_here = local_dir("P", "work", FileStatus::PendingDelete);
        assert_eq!(plan_actions_at_rest(&m, &[deleted_here])[0].1, AWAITS);
    }

    /// A folder held for a queued change at its path holds what is inside it
    /// too: a file fetched into it would make the folder on disk, which the
    /// watcher reads as the deleted folder coming back.
    #[test]
    fn what_a_held_directory_holds_waits_with_it() {
        let m = [
            dir_entry_seq("M", "work", 9),
            entry("X", "work/x.txt", "h1", false, "fid"),
            entry("Y", "workshop.txt", "h2", false, "fid"),
        ];
        let l = [local_dir("P", "work", FileStatus::PendingDelete)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].1, AWAITS);
        assert_eq!(plan[1].1, AWAITS, "a file inside the held folder waits");
        assert_eq!(
            plan[2].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            },
            "a sibling whose name only starts like the folder's is not inside it"
        );
    }

    /// The peer's file an ignored row lets go of downloads like any other: one
    /// inside a folder held for a queued change waits with it.
    #[test]
    fn a_detached_file_inside_a_held_directory_waits_with_it() {
        let m = [
            dir_entry_seq("M", "work", 9),
            entry_seq("X", "work/a.txt", "h2", false, 8),
        ];
        let l = [
            local_dir("P", "work", FileStatus::PendingDelete),
            ignored_after_a_rename(),
        ];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[1].1, AWAITS);
    }

    /// A directory occupant the relay tombstoned is disposed of by this plan
    /// only when this device deleted it too; otherwise the entry waits for the
    /// occupant's queued rename.
    #[test]
    fn a_new_directory_over_a_tombstoned_occupant_waits_for_its_disposal() {
        let m = [
            dir_entry_seq("M", "work", 9),
            dir_entry_seq_deleted("P", "work", 10),
        ];
        let mut renamed_here = local_dir("P", "work", FileStatus::Pending);
        renamed_here.old_path = "proj".to_owned();
        let plan = plan_actions_at_rest(&m, &[renamed_here]);
        assert_eq!(plan[0].1, AWAITS);
        assert_eq!(plan[1].1, SyncAction::DeleteAwaitsLocalChange);

        let deleted_here = local_dir("P", "work", FileStatus::PendingDelete);
        let plan = plan_actions_at_rest(&m, &[deleted_here]);
        assert_eq!(
            plan[0].1,
            SyncAction::AwaitsLocalChangeAtPath {
                occupant_deleted: true
            }
        );
    }

    /// A directory whose create is in flight is held like a queued rename:
    /// the announce's settle asks for the reconcile that adopts the entry.
    #[test]
    fn a_new_directory_waits_for_a_create_in_flight_at_its_path() {
        let m = [dir_entry_seq("M", "work", 9)];
        let in_flight = [local_dir("P", "work", FileStatus::Uploading)];
        assert_eq!(plan_actions_at_rest(&m, &in_flight)[0].1, AWAITS);
    }

    /// A directory whose only unsent change is its own create is merged with
    /// a peer's directory at the same path: the adopt undoes nothing queued.
    #[test]
    fn a_new_directory_is_adopted_over_an_unsent_create_at_its_path() {
        let m = [dir_entry_seq("M", "work", 9)];
        let created_here = [local_dir("P", "work", FileStatus::Pending)];
        assert_eq!(
            plan_actions_at_rest(&m, &created_here)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    /// A file's download keeps its own guard at apply time, so the plan
    /// leaves it as it is.
    #[test]
    fn a_new_file_over_a_queued_change_is_left_to_the_download_guard() {
        let m = [entry("X", "b.txt", "h1", false, "fid")];
        let l = [local("Y", "b.txt", "h_local", FileStatus::Pending)];
        assert_eq!(
            plan_actions_at_rest(&m, &l)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    /// A rename over an occupant this device deleted too is flagged to run in
    /// the next pass, after this plan's delete phase frees the path.
    #[test]
    fn a_rename_onto_an_occupant_this_plan_deletes_runs_after_the_delete() {
        let m = [
            entry("X", "b.txt", "h1", false, "fid"),
            entry("Y", "b.txt", "", true, ""),
        ];
        let l = [
            local("X", "a.txt", "h1", FileStatus::Synced),
            local("Y", "b.txt", "h_local", FileStatus::PendingDelete),
        ];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(
            plan[0].1,
            SyncAction::AwaitsLocalChangeAtPath {
                occupant_deleted: true
            }
        );
        assert_eq!(plan[1].1, SyncAction::DeleteLocal);
    }

    /// The same answer over an occupant holding an unsent edit: the tombstone
    /// waits for the edit, so nothing frees the path in this pass and the
    /// rename waits for the edit's settle too.
    #[test]
    fn a_rename_onto_a_tombstoned_occupant_with_an_unsent_edit_waits_for_it() {
        let m = [
            entry("X", "b.txt", "h1", false, "fid"),
            entry("Y", "b.txt", "", true, ""),
        ];
        let l = [
            local("X", "a.txt", "h1", FileStatus::Synced),
            local("Y", "b.txt", "h_local", FileStatus::Pending),
        ];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(
            plan[0].1,
            SyncAction::AwaitsLocalChangeAtPath {
                occupant_deleted: false
            }
        );
        assert_eq!(plan[1].1, SyncAction::DeleteAwaitsLocalChange);
    }

    #[test]
    fn tombstone_with_local_deletes_without_local_skips() {
        let m = [entry("X", "a.txt", "", true, "")];
        assert_eq!(
            plan_actions_at_rest(&m, &[local("X", "a.txt", "h", FileStatus::Synced)])[0].1,
            SyncAction::DeleteLocal
        );
        assert_eq!(plan_actions_at_rest(&m, &[])[0].1, SyncAction::Skip);
    }

    /// A delete never beats a change it did not see: a tombstone over a row
    /// holding an unsent edit or move waits for it, `uploading` included.
    #[test]
    fn a_tombstone_waits_for_an_unsent_local_change() {
        let m = [entry("X", "a.txt", "", true, "")];
        for status in [
            FileStatus::Pending,
            FileStatus::Uploading,
            FileStatus::ErrorUpload,
        ] {
            let l = [local("X", "a.txt", "h", status)];
            assert_eq!(
                plan_actions_at_rest(&m, &l)[0].1,
                SyncAction::DeleteAwaitsLocalChange,
                "a tombstone over a {status:?} row"
            );
        }
    }

    /// A directory's tombstone applies over its unsent create or move: the
    /// relay tombstones a directory unconditionally, so the announce could not
    /// bring it back.
    #[test]
    fn a_directory_tombstone_does_not_wait_for_an_unsent_directory_change() {
        let m = [ManifestEntry {
            is_dir: true,
            ..entry("D", "docs", "", true, "")
        }];
        let l = [local_dir("D", "docs", FileStatus::Pending)];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::DeleteLocal);
    }

    /// A row with no unsent change of its own takes the tombstone: this
    /// device's own delete, and a row a download owns or failed on.
    #[test]
    fn a_tombstone_is_planned_over_a_row_with_no_unsent_change() {
        let m = [entry("X", "a.txt", "", true, "")];
        for status in [
            FileStatus::PendingDelete,
            FileStatus::Downloading,
            FileStatus::ErrorDownload,
        ] {
            let l = [local("X", "a.txt", "h", status)];
            assert_eq!(
                plan_actions_at_rest(&m, &l)[0].1,
                SyncAction::DeleteLocal,
                "a tombstone over a {status:?} row"
            );
        }
    }

    /// The divergence gate's policy, without a filesystem: the status decides
    /// first, then the cheap stat, and the hash only when the stat cannot.
    #[test]
    fn the_divergence_gate_reads_the_status_then_the_stat_then_the_hash() {
        use crate::db::tracked_files::LocalContent;
        let row = |status, hash: &str, size, mtime| LocalContent {
            status,
            file_hash: hash.to_owned(),
            file_size: size,
            last_modified: mtime,
        };
        // A converged row whose stat pair is unchanged: no copy and no read.
        let read = std::cell::Cell::new(false);
        let probe = || -> Option<String> {
            read.set(true);
            Some("h_unread".to_owned())
        };
        assert_eq!(
            diverged_content_hash(&row(FileStatus::Synced, "h1", 16, 99), (16, 99), probe),
            None
        );
        assert!(!read.get(), "the converged fast path read the file");
        // A queued status diverges on its own: an unchanged stat names the bytes
        // by the row's hash, a moved one by the disk's.
        for status in [
            FileStatus::Pending,
            FileStatus::Uploading,
            FileStatus::ErrorUpload,
        ] {
            assert_eq!(
                diverged_content_hash(&row(status, "h1", 16, 99), (16, 99), probe),
                Some("h1".to_owned()),
                "a {status:?} row"
            );
            assert!(!read.get(), "a {status:?} row's unchanged file was read");
            assert_eq!(
                diverged_content_hash(&row(status, "h1", 16, 99), (20, 1234), || Some(
                    "h_disk".to_owned()
                )),
                Some("h_disk".to_owned()),
                "a {status:?} row"
            );
        }
        // A queued row whose bytes cannot be hashed falls back to its recorded hash.
        assert_eq!(
            diverged_content_hash(&row(FileStatus::Pending, "h1", 16, 99), (16, 99), || None),
            Some("h1".to_owned())
        );
        // A stat that moved but content that did not: nothing is preserved.
        assert_eq!(
            diverged_content_hash(&row(FileStatus::Synced, "h1", 16, 99), (16, 1234), || Some(
                "h1".to_owned()
            )),
            None
        );
        // A stat and content that both moved: an unrecorded edit, preserved.
        assert_eq!(
            diverged_content_hash(&row(FileStatus::Synced, "h1", 16, 99), (20, 1234), || Some(
                "h2".to_owned()
            )),
            Some("h2".to_owned())
        );
        // `pending_delete` is not a queued edit: the content comparison decides,
        // so a recreate at the path is preserved and a leftover row is not.
        assert_eq!(
            diverged_content_hash(
                &row(FileStatus::PendingDelete, "h1", 16, 99),
                (16, 99),
                probe
            ),
            None
        );
        assert!(!read.get(), "the converged fast path read the file");
        assert_eq!(
            diverged_content_hash(
                &row(FileStatus::PendingDelete, "h1", 16, 99),
                (5, 7),
                || Some("h_new".to_owned())
            ),
            Some("h_new".to_owned())
        );
        // An unhashable file under a non-queued row: nothing could be copied.
        assert_eq!(
            diverged_content_hash(&row(FileStatus::Synced, "h1", 16, 99), (20, 1234), || None),
            None
        );
    }

    /// [`classify_destination`] in a folder that is not encrypted: the wire
    /// hash is the plaintext hash.
    fn classify_plain(
        entry_hash: &str,
        disk: (i64, i64),
        row: Option<&crate::db::tracked_files::LocalContent>,
        hash_disk: impl FnOnce() -> Option<String>,
    ) -> Verdict {
        classify_destination(entry_hash, disk, row, hash_disk, |plain| {
            Some(plain.to_owned())
        })
    }

    /// In an encrypted folder the manifest holds the sealed hash: the disk's
    /// bytes are the version when they seal to it, and plaintext that equals
    /// the manifest's hash is not.
    #[test]
    fn an_encrypted_destination_is_adopted_by_its_sealed_hash() {
        let moved = (20, 1234);
        let sealed = |plain: &str| Some(format!("sealed:{plain}"));
        for row in [None, Some(content(FileStatus::Pending, "v1"))] {
            assert!(matches!(
                classify_destination("sealed:v2", moved, row.as_ref(), || Some("v2".to_owned()), sealed),
                Verdict::HoldsManifestContent(ref h) if h == "v2"
            ));
            assert!(!matches!(
                classify_destination("v2", moved, row.as_ref(), || Some("v2".to_owned()), sealed),
                Verdict::HoldsManifestContent(_)
            ));
        }
        assert!(
            matches!(
                classify_destination("sealed:v2", moved, None, || Some("v2".to_owned()), |_| None),
                Verdict::Fetch
            ),
            "a file that cannot be sealed is fetched"
        );
    }

    fn content(status: FileStatus, hash: &str) -> crate::db::tracked_files::LocalContent {
        crate::db::tracked_files::LocalContent {
            status,
            file_hash: hash.to_owned(),
            file_size: 16,
            last_modified: 99,
        }
    }

    /// Guard 1's decision, without a filesystem or a ledger: the file on
    /// disk is refused a download exactly when the row records content it does
    /// not hold.
    #[test]
    fn a_destination_diverging_from_its_row_refuses_the_download() {
        let disk = (16, 99);
        let moved = (20, 1234); // a stat the row does not describe
        // The guard's case: the row says v1, disk holds an edit no watcher
        // event recorded, the manifest holds v2. No download.
        assert!(matches!(
            classify_plain("v2", moved, Some(&content(FileStatus::Synced, "v1")), || Some(
                "local".to_owned()
            )),
            Verdict::LedgerDiverged {
                ref hash,
                status: FileStatus::Synced
            } if hash == "local"
        ));
        // The same divergence under every other status a download can claim.
        for status in [
            FileStatus::ErrorDownload,
            FileStatus::ErrorSave,
            FileStatus::Ignored,
        ] {
            assert!(
                matches!(
                    classify_plain("v2", moved, Some(&content(status, "v1")), || Some(
                        "local".to_owned()
                    )),
                    Verdict::LedgerDiverged { .. }
                ),
                "a {status:?} row"
            );
        }
        // The converged case (the row's own stat pair) reads no hash and fetches.
        let read = std::cell::Cell::new(false);
        let probe = || -> Option<String> {
            read.set(true);
            Some("v1".to_owned())
        };
        assert!(matches!(
            classify_plain("v2", disk, Some(&content(FileStatus::Synced, "v1")), probe),
            Verdict::Fetch
        ));
        assert!(!read.get(), "the converged case read the file");
        // A row that records no content is never read as an edit.
        assert!(matches!(
            classify_plain(
                "v2",
                moved,
                Some(&content(FileStatus::ErrorDownload, "")),
                || { Some("local".to_owned()) }
            ),
            Verdict::Fetch
        ));
        // No row at all: no divergence to read, only the adopt.
        assert!(matches!(
            classify_plain("v2", moved, None, || Some("local".to_owned())),
            Verdict::Fetch
        ));
        assert!(matches!(
            classify_plain("v2", moved, None, || Some("v2".to_owned())),
            Verdict::HoldsManifestContent(ref h) if h == "v2"
        ));
        // A queued row answers `Fetch`; `begin_download` then refuses it.
        for status in [
            FileStatus::Pending,
            FileStatus::Uploading,
            FileStatus::ErrorUpload,
            FileStatus::PendingDelete,
        ] {
            assert!(
                matches!(
                    classify_plain("v2", moved, Some(&content(status, "v1")), || Some(
                        "local".to_owned()
                    )),
                    Verdict::Fetch
                ),
                "a {status:?} row"
            );
        }
        // The adopt wins over the guard: disk bytes that are the manifest's content.
        assert!(matches!(
            classify_plain("v2", moved, Some(&content(FileStatus::Synced, "v1")), || Some(
                "v2".to_owned()
            )),
            Verdict::HoldsManifestContent(ref h) if h == "v2"
        ));
        // An entry with no content hash (nothing to adopt against) and a
        // diverging row is still a refusal; with no row it is a plain fetch.
        assert!(matches!(
            classify_plain(
                "",
                moved,
                Some(&content(FileStatus::Synced, "v1")),
                || Some("local".to_owned())
            ),
            Verdict::LedgerDiverged { .. }
        ));
        assert!(matches!(
            classify_plain("", moved, None, || Some(String::new())),
            Verdict::Fetch
        ));
        // An unreadable destination decides nothing: the fetch takes over.
        assert!(matches!(
            classify_plain(
                "v2",
                moved,
                Some(&content(FileStatus::Synced, "v1")),
                || None
            ),
            Verdict::Fetch
        ));
    }

    #[test]
    fn dedup_loser_tombstone_plus_winner_live_at_same_path() {
        // This peer created "a.txt" as L (tombstoned by the relay); another won as W.
        let m = [
            entry("L", "a.txt", "", true, ""),
            entry("W", "a.txt", "hw", false, "fid"),
        ];
        let l = [local("L", "a.txt", "hl", FileStatus::Synced)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].1, SyncAction::DeleteLocal); // loser identity removed
        // The winner is downloaded as an identity new to this device.
        assert_eq!(
            plan[1].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    /// Two devices created one file with the same bytes and this one lost the
    /// path: it already holds the winner's content, so it takes the winner's
    /// identity instead of trashing its file and fetching the same bytes.
    #[test]
    fn a_path_lost_to_identical_bytes_adopts_the_winner_over_the_local_file() {
        let m = [
            entry("L", "a.txt", "", true, ""),
            entry("W", "a.txt", "h", false, "fid"),
        ];
        let l = [local("L", "a.txt", "h", FileStatus::Synced)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].1, SyncAction::DeleteLocal);
        assert_eq!(
            plan[1].1,
            SyncAction::AdoptOverOccupant {
                occupant: "L".to_owned()
            }
        );
    }

    /// An occupant the plan does not delete is still live on the relay, at
    /// some other path: its file is not the winner's to take.
    #[test]
    fn an_identical_occupant_the_plan_does_not_delete_is_not_adopted() {
        let m = [entry("W", "a.txt", "h", false, "fid")];
        let l = [local("L", "a.txt", "h", FileStatus::Synced)];
        assert_eq!(
            plan_actions_at_rest(&m, &l)[0].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    /// An occupant this device deleted too is planned `DeleteLocal` like a
    /// settled one, but its file is gone here: there is nothing to adopt.
    #[test]
    fn an_occupant_deleted_here_too_is_not_adopted() {
        let m = [
            entry("L", "a.txt", "", true, ""),
            entry("W", "a.txt", "h", false, "fid"),
        ];
        let l = [local("L", "a.txt", "h", FileStatus::PendingDelete)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].1, SyncAction::DeleteLocal);
        assert_eq!(
            plan[1].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    /// A tombstone the ordering gate skips frees nothing, so the winner is
    /// not adopted over a file the plan keeps.
    #[test]
    fn an_occupant_whose_tombstone_the_ordering_gate_skips_is_not_adopted() {
        let m = [
            entry_seq("L", "a.txt", "", true, 4),
            entry_seq("W", "a.txt", "h", false, 3),
        ];
        let l = [local_seq("L", "a.txt", "h", 5)];
        let plan = plan_actions_at_rest(&m, &l);
        assert_eq!(plan[0].1, SyncAction::Skip);
        assert_eq!(
            plan[1].1,
            SyncAction::Download {
                stale_path: None,
                had_local: false
            }
        );
    }

    #[test]
    fn duplicate_local_identity_resolves_to_first_row() {
        // Two rows can share an identity; the first one (converged, so `Skip`) wins.
        let m = [entry("X", "a.txt", "h1", false, "fid")];
        let l = [
            local("X", "a.txt", "h1", FileStatus::Synced),
            local("X", "b.txt", "h2", FileStatus::Synced),
        ];
        assert_eq!(plan_actions_at_rest(&m, &l)[0].1, SyncAction::Skip);
    }

    #[test]
    fn gate_ignored_entries_drops_ignored_manifest_paths() {
        // Neither a live entry nor a tombstone at an ignored path is planned.
        let manifest = vec![
            entry("A", "keep.txt", "h1", false, "fid1"),
            entry("B", "secret.txt", "h2", false, "fid2"), // live, ignored → gated
            entry("C", "logs/app.log", "", true, ""),      // tombstone under ignored dir → gated
            entry("D", "src/main.rs", "h3", false, "fid3"),
        ];
        let ig = Ignorer::new(&["secret.txt", "logs/"]);
        let gated = gate_ignored_entries(manifest, &ig);
        let paths: Vec<&str> = gated.iter().map(|e| e.file_path.as_str()).collect();
        assert_eq!(paths, vec!["keep.txt", "src/main.rs"]);
    }

    /// Under `*` and `!*.sav`, the relay's entry for the directory a save sits
    /// in is skipped here, and the save itself is planned.
    #[test]
    fn inbound_gate_drops_a_descended_directory_entry_and_keeps_its_included_file() {
        let manifest = vec![
            ManifestEntry {
                is_dir: true,
                ..entry("D", "Pokemon", "", false, "")
            },
            entry("S", "Pokemon/black.sav", "h1", false, "fid1"),
            entry("R", "Pokemon/black.nds", "h2", false, "fid2"),
        ];
        let ig = Ignorer::new(&["*", "!*.sav"]);
        let gated = gate_ignored_entries(manifest, &ig);
        let paths: Vec<&str> = gated.iter().map(|e| e.file_path.as_str()).collect();
        assert_eq!(paths, vec!["Pokemon/black.sav"]);
    }

    #[test]
    fn skip_replaced_leaves_a_file_replaced_here_to_its_retire() {
        // draft.txt's old identity was moved over here: its live entry must not
        // be fetched back over the moved file while the retire is on its way.
        let manifest = vec![
            entry("old-draft", "draft.txt", "h1", false, "sf1"),
            entry("outline", "outline.txt", "h2", false, "sf2"),
        ];
        let replaced: HashSet<String> = ["old-draft".to_owned()].into_iter().collect();
        let kept = skip_replaced(manifest, &replaced);
        let ids: Vec<&str> = kept.iter().map(|e| e.file_identity_id.as_str()).collect();
        assert_eq!(ids, vec!["outline"]);
    }

    #[test]
    fn defer_locally_pending_leaves_settling_paths_for_a_later_pass() {
        // A settling path is dropped from this pass, live or tombstone, only in
        // its own folder. No registry and an empty one defer nothing.
        let manifest = || {
            vec![
                entry("A", "note.md", "h1", false, "fid1"),
                entry("B", "old.txt", "", true, ""),
                entry("C", "free.txt", "h3", false, "fid3"),
            ]
        };
        assert_eq!(defer_locally_pending(manifest(), "f", None, &[]).len(), 3);
        let pending = crate::sync::LocalPending::default();
        assert_eq!(
            defer_locally_pending(manifest(), "f", Some(&pending), &[]).len(),
            3
        );

        pending.insert(("f".to_owned(), "note.md".to_owned()));
        pending.insert(("f".to_owned(), "old.txt".to_owned()));
        pending.insert(("other".to_owned(), "free.txt".to_owned()));
        let kept = defer_locally_pending(manifest(), "f", Some(&pending), &[]);
        let paths: Vec<&str> = kept.iter().map(|e| e.file_path.as_str()).collect();
        assert_eq!(paths, vec!["free.txt"]);
        // The deferred paths are marked, so the end of their wait re-plans;
        // the untouched path is not.
        assert!(pending.finish(&("f".to_owned(), "note.md".to_owned())));
        assert!(pending.finish(&("f".to_owned(), "old.txt".to_owned())));
        assert!(!pending.finish(&("f".to_owned(), "free.txt".to_owned())));
    }

    /// The deferral is two-sided: a peer's rename of an identity whose local
    /// path is still settling is left alone too.
    #[test]
    fn defer_locally_pending_also_covers_the_identity_s_local_path() {
        let pending = crate::sync::LocalPending::default();
        pending.insert(("f".to_owned(), "a.txt".to_owned()));
        let local = vec![local("X", "a.txt", "h1", FileStatus::Synced)];
        // X moved to b.txt on the relay while a.txt is being edited here.
        let manifest = vec![
            entry("X", "b.txt", "h1", false, "fid1"),
            entry("Y", "c.txt", "h2", false, "fid2"),
        ];
        let kept = defer_locally_pending(manifest, "f", Some(&pending), &local);
        let paths: Vec<&str> = kept.iter().map(|e| e.file_path.as_str()).collect();
        assert_eq!(paths, vec!["c.txt"]);
        assert!(
            pending.finish(&("f".to_owned(), "a.txt".to_owned())),
            "the local path is what was marked"
        );
    }

    /// A scratch directory for the tests that need a real folder root.
    fn tempdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "syncden-reconcile-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// Track one file under `folder` the way a scan does, and answer the row it
    /// minted (identity included).
    async fn track_one(db: &DbHandle, folder: &str, rel: &str, hash: &str, size: i64) -> LocalRow {
        db.scan_upsert_batch_at_rest(
            folder.to_owned(),
            vec![crate::scan::scanner::ScanRow {
                relative_path: rel.to_owned(),
                file_hash: hash.to_owned(),
                file_size: size,
                mtime_nanos: 1,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            }],
        )
        .await
        .unwrap();
        db.list_in_folder(folder.to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .expect("the scan tracked the file")
    }

    /// Track one on-disk file the way a settle records it: `synced`, with the
    /// row's content columns taken from the file's own `(hash, size, mtime)`.
    /// [`track_one`] leaves a `pending` row instead.
    async fn track_one_settled(db: &DbHandle, folder: &str, root: &Path, rel: &str) -> LocalRow {
        let abs = root.join(rel_to_native(rel));
        let meta = std::fs::metadata(&abs).unwrap();
        let hash = crate::scan::hash::hash_file(&abs).unwrap();
        db.adopt_synced_same_hash(
            folder.to_owned(),
            rel.to_owned(),
            uuid::Uuid::new_v4().to_string(),
            hash.clone(),
            hash,
            RemoteVersion::content(1, 1),
            i64::try_from(meta.len()).unwrap(),
            meta.modified()
                .map_or(0, crate::db::time::system_time_to_nanos),
            None,
        )
        .await
        .unwrap();
        db.list_in_folder(folder.to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .expect("the adopt tracked the file")
    }

    /// The first conflict copy anywhere under `root`, if any: a file whose name
    /// carries the `(conflicted copy` marker `sync::conflict` names copies with.
    fn conflict_copy_in(root: &Path) -> Option<std::path::PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if e
                    .file_name()
                    .to_string_lossy()
                    .contains(" (conflicted copy")
                {
                    out.push(p);
                }
            }
        }
        let mut found = Vec::new();
        walk(root, &mut found);
        found.sort();
        found.into_iter().next()
    }

    /// A tombstone that reaches the apply over an edit queued after its plan
    /// was made keeps the file and its row: the edit's upload decides it.
    #[tokio::test]
    async fn a_tombstone_over_an_edit_queued_after_the_plan_keeps_it() {
        let dir = tempdir("keep-queued-edit");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let doc = root.join("sub/contract.txt");
        std::fs::write(&doc, b"the offline edit").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        // A `pending` row: the watcher recorded the edit, the relay never got it.
        let tracked = track_one(&db, "f", "sub/contract.txt", "h_edit", 16).await;
        assert_eq!(tracked.status, FileStatus::Pending);
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(&[]);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, "sub/contract.txt", "", true, 7);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert_eq!(outcome, TombstoneOutcome::KeptLocalChange);
        assert_eq!(std::fs::read(&doc).unwrap(), b"the offline edit");
        let rows = db.list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows.len(), 1, "the row was kept");
        assert_eq!(rows[0].status, FileStatus::Pending);
        assert_eq!(counters.conflict_copies_created(), 0);
        assert!(conflict_copy_in(&root).is_none(), "no conflict copy");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit no watcher event recorded: the row still describes the old
    /// bytes. The tombstone keeps the file and re-tracks the new bytes for
    /// upload, so the edit reaches the relay instead of the trash.
    #[tokio::test]
    async fn a_tombstone_over_an_edit_the_ledger_never_recorded_retracks_it() {
        let dir = tempdir("retrack-unrecorded-edit");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let doc = root.join("notes.txt");
        std::fs::write(&doc, b"as the relay has it").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let tracked = track_one_settled(&db, "f", &root, "notes.txt").await;
        std::fs::write(&doc, b"an edit the watcher never reported").unwrap();
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(&[]);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, "notes.txt", "", true, 7);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert_eq!(outcome, TombstoneOutcome::KeptLocalChange);
        assert_eq!(
            std::fs::read(&doc).unwrap(),
            b"an edit the watcher never reported"
        );
        let content = db
            .content_at_path("f".to_owned(), "notes.txt".to_owned())
            .await
            .unwrap()
            .expect("the row was kept");
        assert_eq!(content.status, FileStatus::Pending);
        assert_eq!(
            content.file_hash,
            crate::scan::hash::hash_file(&doc).unwrap(),
            "the row now records the edit"
        );
        assert!(conflict_copy_in(&root).is_none(), "no conflict copy");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A row that still describes the bytes on disk is not diverged, so a
    /// propagated delete writes no copy.
    #[tokio::test]
    async fn a_tombstone_over_a_converged_file_writes_no_conflict_copy() {
        let dir = tempdir("preserve-converged");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let doc = root.join("doomed.txt");
        std::fs::write(&doc, b"as the relay has it").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let tracked = track_one_settled(&db, "f", &root, "doomed.txt").await;
        assert_eq!(tracked.status, FileStatus::Synced);
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(&[]);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, "doomed.txt", "", true, 7);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert_eq!(outcome, TombstoneOutcome::Applied);
        assert!(!doc.exists());
        assert_eq!(counters.conflict_copies_created(), 0);
        assert!(conflict_copy_in(&root).is_none(), "no copy, no noise");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Applies a peer's delete of `rel` under `patterns`, its row settled
    /// first, and returns the folder root for the caller to look at.
    async fn delete_under(
        tag: &str,
        patterns: &[&str],
        rel: &str,
        also_on_disk: &[&str],
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = tempdir(tag);
        let root = dir.join("root");
        for path in std::iter::once(&rel).chain(also_on_disk) {
            let abs = root.join(path);
            std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
            std::fs::write(&abs, path.as_bytes()).unwrap();
        }
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let tracked = track_one_settled(&db, "f", &root, rel).await;
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(patterns);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, rel, "", true, 7);
        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();
        assert_eq!(outcome, TombstoneOutcome::Applied);
        assert!(!root.join(rel).exists());
        db.close().await;
        (dir, root)
    }

    /// The directories a peer created only to place a file a `!` line brings
    /// back go with the last such file, deepest first.
    #[tokio::test]
    async fn deleting_the_last_reincluded_file_removes_the_skipped_directories_it_emptied() {
        let (dir, root) = delete_under(
            "implicit-dirs-emptied",
            &["*", "!*.sav"],
            "Zelda/saves/deep.sav",
            &[],
        )
        .await;
        assert!(
            !root.join("Zelda").exists(),
            "Zelda and Zelda/saves were removed"
        );
        assert!(root.exists(), "the folder root stays");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A skipped directory that still holds a file, one the patterns skip
    /// included, stays: only an empty one is removed.
    #[tokio::test]
    async fn a_skipped_directory_that_still_holds_a_file_stays() {
        let (dir, root) = delete_under(
            "implicit-dirs-held",
            &["*", "!*.sav"],
            "Pokemon/black.sav",
            &["Pokemon/black.nds"],
        )
        .await;
        assert!(root.join("Pokemon/black.nds").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A directory the patterns include is the user's, empty or not: a delete
    /// never removes it.
    #[tokio::test]
    async fn an_included_directory_stays_when_its_last_file_is_deleted() {
        let (dir, root) = delete_under("implicit-dirs-included", &[], "docs/a.txt", &[]).await;
        assert!(root.join("docs").is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A path lost to identical bytes, applied in the order a pass applies
    /// it: the row is handed to the winner and the file stays, synced under the
    /// winner's identity.
    #[tokio::test]
    async fn an_identical_occupant_is_handed_to_the_winner_and_its_file_stays() {
        let dir = tempdir("adopt-identical");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let doc = root.join("notes.txt");
        std::fs::write(&doc, b"the same notes").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let loser = track_one_settled(&db, "f", &root, "notes.txt").await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let winner = entry_seq("winner", "notes.txt", &loser.remote_hash, false, 9);
        let tombstone = entry_seq(&loser.file_identity_id, "notes.txt", "", true, 10);

        let adopted = adopt_over_occupant("f", &root, &ctx, &winner, &loser.file_identity_id)
            .await
            .unwrap();
        let deleted = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert!(adopted);
        assert_eq!(deleted, TombstoneOutcome::Applied);
        assert_eq!(std::fs::read(&doc).unwrap(), b"the same notes");
        let rows = db.list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].file_identity_id, "winner");
        assert_eq!(rows[0].status, FileStatus::Synced);
        assert_eq!(rows[0].remote_seq, 9);
        assert_eq!(fx.counters.skipped_same_hash(), 1);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An edit no watcher event recorded yet is not the winner's content: the
    /// hand-over is refused and the row stays the loser's, for the tombstone's
    /// divergence gate to keep.
    #[tokio::test]
    async fn an_edit_made_after_the_plan_is_not_handed_to_the_winner() {
        let dir = tempdir("adopt-edited");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let doc = root.join("notes.txt");
        std::fs::write(&doc, b"the same notes").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let loser = track_one_settled(&db, "f", &root, "notes.txt").await;
        std::fs::write(&doc, b"an edit the watcher has not reported").unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let winner = entry_seq("winner", "notes.txt", &loser.remote_hash, false, 9);

        let adopted = adopt_over_occupant("f", &root, &ctx, &winner, &loser.file_identity_id)
            .await
            .unwrap();

        assert!(!adopted);
        let rows = db.list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows[0].file_identity_id, loser.file_identity_id);
        assert_eq!(fx.counters.skipped_same_hash(), 0);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A disposal the filesystem refuses (an unwritable parent) keeps the
    /// ledger row, answers [`TombstoneOutcome::Blocked`] and counts itself on
    /// `/metrics`.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_blocked_disposal_keeps_the_row_and_reports_the_pass_failed() {
        use rustix::fs::Mode;
        let dir = tempdir("blocked-disposal");
        let root = dir.join("root");
        let locked = root.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        let doc = locked.join("doc.txt");
        std::fs::write(&doc, b"held").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        // A settled row, so the divergence gate keeps out of this test.
        let tracked = track_one_settled(&db, "f", &root, "locked/doc.txt").await;
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(&[]);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, "locked/doc.txt", "", true, 7);

        // 0o500 on the parent blocks both the trash move and the unlink.
        crate::os::set_mode(&locked, Mode::from_bits_truncate(0o500)).unwrap();
        let blocked = apply_delete_local("f", &root, &ctx, &tombstone).await;
        // Restore before asserting, or a failure leaves an unremovable tempdir.
        crate::os::set_mode(&locked, Mode::from_bits_truncate(0o700)).unwrap();

        assert_eq!(blocked.unwrap(), TombstoneOutcome::Blocked);
        assert!(doc.exists(), "the local copy is still on disk");
        let kept = db.list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(kept.len(), 1, "the ledger row was kept: {kept:?}");
        assert_eq!(kept[0].file_identity_id, tracked.file_identity_id);
        // The kept row's status is untouched, so the next pass plans the delete again.
        assert_eq!(kept[0].status, tracked.status);
        assert_eq!(
            plan_one_at_rest(&tombstone, Some(&kept[0])),
            SyncAction::DeleteLocal,
            "the tombstone is planned again"
        );
        assert_eq!(counters.tombstones_blocked(), 1);

        // The same tombstone against a writable parent applies and consumes.
        let applied = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();
        assert_eq!(applied, TombstoneOutcome::Applied);
        assert!(!doc.exists(), "the local copy is gone");
        assert!(
            db.list_in_folder("f".to_owned()).await.unwrap().is_empty(),
            "the tombstone was consumed"
        );
        assert_eq!(counters.tombstones_blocked(), 1, "no second block");
        assert_eq!(
            counters.conflict_copies_created(),
            0,
            "a converged row is not diverged content"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A disposal that fails on a path holding no file of this identity (a
    /// directory where the manifest says file) consumes the tombstone anyway.
    #[tokio::test]
    async fn a_failed_disposal_of_a_foreign_path_consumes_the_tombstone() {
        let dir = tempdir("foreign-path");
        let root = dir.join("root");
        // The ledger row says `x` is this identity's file; disk says it is a directory.
        std::fs::create_dir_all(root.join("x")).unwrap();
        std::fs::write(root.join("x/inner.txt"), b"someone else's").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let tracked = track_one(&db, "f", "x", "h1", 4).await;
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "d".to_owned(),
        )
        .unwrap();
        let own_writes = OwnWrites::default();
        let counters = crate::metrics::SyncCounters::new();
        let ignorer = Ignorer::new(&[]);
        let ctx = ReconcileCtx::new(&db, &relay, &own_writes, &counters, None, &ignorer, None);
        let tombstone = entry_seq(&tracked.file_identity_id, "x", "", true, 7);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();
        assert_eq!(outcome, TombstoneOutcome::Applied);
        assert!(
            root.join("x/inner.txt").exists(),
            "the directory that owns the path is untouched"
        );
        assert!(
            db.list_in_folder("f".to_owned()).await.unwrap().is_empty(),
            "the tombstone was consumed rather than retried forever"
        );
        assert_eq!(counters.tombstones_blocked(), 0, "not counted as blocked");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // --- The receiver's half of a directory rename ----------------------------

    /// A live directory manifest entry at `path` under `identity`.
    fn dir_entry_seq(identity: &str, path: &str, seq: i64) -> ManifestEntry {
        ManifestEntry {
            is_dir: true,
            stored_file_id: String::new(),
            ..entry_seq(identity, path, "", false, seq)
        }
    }

    fn dir_entry_seq_deleted(identity: &str, path: &str, seq: i64) -> ManifestEntry {
        ManifestEntry {
            is_deleted: true,
            ..dir_entry_seq(identity, path, seq)
        }
    }

    /// The pieces every apply test borrows: an unreachable relay, a fresh write
    /// registry and counters.
    struct ApplyFixture {
        relay: RelayClient,
        own_writes: OwnWrites,
        counters: crate::metrics::SyncCounters,
        ignorer: Ignorer,
    }

    fn apply_fixture() -> ApplyFixture {
        ApplyFixture {
            relay: RelayClient::new(
                "http://127.0.0.1:1".to_owned(),
                "t".to_owned(),
                "d".to_owned(),
            )
            .unwrap(),
            own_writes: OwnWrites::default(),
            counters: crate::metrics::SyncCounters::new(),
            ignorer: Ignorer::new(&[]),
        }
    }

    impl ApplyFixture {
        fn ctx<'a>(&'a self, db: &'a DbHandle) -> ReconcileCtx<'a> {
            ReconcileCtx::new(
                db,
                &self.relay,
                &self.own_writes,
                &self.counters,
                None,
                &self.ignorer,
                None,
            )
        }
    }

    /// Track one directory the way an adopt does: `synced`, under `identity`,
    /// carrying the relay ordering it settled against.
    async fn track_dir_synced(db: &DbHandle, folder: &str, rel: &str, identity: &str, seq: i64) {
        let adopted = db
            .adopt_dir_synced(
                folder.to_owned(),
                rel.to_owned(),
                identity.to_owned(),
                RemoteVersion::content(seq, seq),
                1,
                None,
            )
            .await
            .unwrap();
        assert!(adopted, "nothing at {rel} holds the directory back");
    }

    /// The user deleted their own folder `work` after the plan read the ledger,
    /// and a peer's folder at `work` is applied next: the apply sees the
    /// queued delete itself, so it neither brings the deleted folder back on
    /// disk nor takes the row, and the delete is still announced.
    #[tokio::test]
    async fn a_peer_directory_is_not_made_over_a_delete_queued_after_the_plan() {
        let dir = tempdir("dir-over-queued-delete");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "work", "mine", 10).await;
        assert_eq!(
            db.delete_watched("f".to_owned(), "work".to_owned())
                .await
                .unwrap(),
            Some(true)
        );
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_download_dir("f", &root, &ctx, &dir_entry_seq("peer", "work", 11))
            .await
            .unwrap();

        assert_eq!(outcome, DownloadOutcome::NoOp);
        assert!(
            !root.join("work").exists(),
            "the deleted folder stays deleted"
        );
        assert_eq!(path_of(&db, "f", "mine").await, Some("work".to_owned()));
        assert_eq!(path_of(&db, "f", "peer").await, None);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    async fn path_of(db: &DbHandle, folder: &str, identity: &str) -> Option<String> {
        db.list_in_folder(folder.to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.file_identity_id == identity)
            .map(|r| r.relative_path)
    }

    /// A peer renamed a directory, and this device moves the whole subtree with
    /// one `fs::rename`, an empty subdirectory included.
    #[tokio::test]
    async fn a_peer_dir_rename_moves_the_whole_subtree_at_once() {
        let dir = tempdir("dir-rename-subtree");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("src/empty")).unwrap();
        std::fs::write(root.join("src/keep.txt"), b"keep me").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "src", "d0", 10).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local("f", &root, &ctx, "src", &dir_entry_seq("d0", "dst", 11))
            .await
            .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        assert!(
            root.join("dst/empty").is_dir(),
            "the empty subdirectory moved with its parent"
        );
        assert_eq!(
            std::fs::read(root.join("dst/keep.txt")).unwrap(),
            b"keep me"
        );
        assert!(!root.join("src").exists(), "the emptied source is gone");
        assert_eq!(path_of(&db, "f", "d0").await, Some("dst".to_owned()));
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A peer renamed `docs` to `papers` and then `papers/sub` to
    /// `papers/notes`, and this device applies both in one pass: the second
    /// rename starts where the first carried `sub`, not at the path the plan
    /// read before it, so `sub` is moved and not taken as already there.
    #[tokio::test]
    async fn a_directory_renamed_inside_a_renamed_directory_moves_from_where_the_first_rename_left_it()
     {
        let dir = tempdir("dir-rename-nested");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("docs/sub")).unwrap();
        std::fs::write(root.join("docs/sub/b.txt"), b"bee").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "docs", "d0", 10).await;
        track_dir_synced(&db, "f", "docs/sub", "d1", 10).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outer =
            apply_rename_local("f", &root, &ctx, "docs", &dir_entry_seq("d0", "papers", 11))
                .await
                .unwrap();
        let inner = apply_rename_local(
            "f",
            &root,
            &ctx,
            "docs/sub",
            &dir_entry_seq("d1", "papers/notes", 12),
        )
        .await
        .unwrap();

        assert_eq!(outer, RenameOutcome::Applied);
        assert_eq!(inner, RenameOutcome::Applied);
        assert_eq!(
            std::fs::read(root.join("papers/notes/b.txt")).unwrap(),
            b"bee"
        );
        assert!(!root.join("papers/sub").exists(), "sub left its old name");
        assert_eq!(
            path_of(&db, "f", "d1").await,
            Some("papers/notes".to_owned())
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The user renamed the directory after the plan read the ledger: their
    /// rename is queued, so the peer's rename waits for it instead of moving
    /// the user's directory and dropping the queued rename.
    #[tokio::test]
    async fn a_peer_rename_waits_for_a_rename_the_user_queued_since_the_plan() {
        let dir = tempdir("dir-rename-queued");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("mine")).unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "src", "d0", 10).await;
        db.rename_watched_dir("f".to_owned(), "src".to_owned(), "mine".to_owned(), 1, None)
            .await
            .unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local("f", &root, &ctx, "src", &dir_entry_seq("d0", "dst", 11))
            .await
            .unwrap();

        assert_eq!(outcome, RenameOutcome::Blocked);
        assert!(
            root.join("mine").is_dir(),
            "the user's rename stands on disk"
        );
        assert!(!root.join("dst").exists());
        assert_eq!(path_of(&db, "f", "d0").await, Some("mine".to_owned()));
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// On a case-folding volume, an unrecorded edit found through the new
    /// spelling belongs to the identity's row at the old spelling.
    #[tokio::test]
    async fn an_unrecorded_edit_under_the_old_spelling_is_described_by_its_own_row() {
        let dir = tempdir("destination-alias");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("notes.txt"), b"old").unwrap();
        if std::fs::symlink_metadata(root.join("NOTES.txt")).is_err() {
            std::fs::remove_dir_all(&dir).unwrap();
            return; // a volume that keeps case holds no alias
        }
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let row = track_one_settled(&db, "f", &root, "notes.txt").await;
        std::fs::write(root.join("notes.txt"), b"edited here").unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let entry = entry_seq(&row.file_identity_id, "Notes.txt", "peer bytes", false, 2);

        let destination = inspect_destination("f", &root, &root.join("Notes.txt"), &ctx, &entry)
            .await
            .unwrap();

        assert!(matches!(
            destination.verdict,
            Verdict::LedgerDiverged { .. }
        ));
        assert_eq!(destination.described_at, "notes.txt");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A peer's rename whose node an ancestor's rename already carried to its
    /// destination moves nothing on disk and still records the rename.
    #[tokio::test]
    async fn a_node_an_ancestors_rename_carried_to_its_destination_stays_put() {
        let dir = tempdir("dir-rename-carried");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("docs/empty")).unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "docs", "d0", 10).await;
        track_dir_synced(&db, "f", "docs/empty", "d1", 10).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        apply_rename_local("f", &root, &ctx, "docs", &dir_entry_seq("d0", "papers", 11))
            .await
            .unwrap();
        let carried = apply_rename_local(
            "f",
            &root,
            &ctx,
            "docs/empty",
            &dir_entry_seq("d1", "papers/empty", 11),
        )
        .await
        .unwrap();

        assert_eq!(carried, RenameOutcome::Applied);
        assert!(
            root.join("papers/empty").is_dir(),
            "the empty directory is kept"
        );
        assert_eq!(
            path_of(&db, "f", "d1").await,
            Some("papers/empty".to_owned())
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A peer renamed a directory by case alone: it is recased in place on a
    /// case-insensitive volume, and moved on a case-sensitive one.
    #[tokio::test]
    async fn a_peer_dir_rename_by_case_alone_recases_the_directory() {
        let dir = tempdir("dir-rename-case");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("Docs/empty")).unwrap();
        std::fs::write(root.join("Docs/keep.txt"), b"keep me").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "Docs", "d0", 10).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome =
            apply_rename_local("f", &root, &ctx, "Docs", &dir_entry_seq("d0", "docs", 11))
                .await
                .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        let names: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["docs"], "the directory holds the new casing alone");
        assert!(root.join("docs/empty").is_dir());
        assert_eq!(
            std::fs::read(root.join("docs/keep.txt")).unwrap(),
            b"keep me"
        );
        assert_eq!(path_of(&db, "f", "d0").await, Some("docs".to_owned()));
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A child that its directory's recase already carried is where the
    /// manifest says and is adopted, never blocked.
    #[tokio::test]
    async fn a_child_its_folders_recase_already_carried_is_adopted() {
        let dir = tempdir("dir-rename-case-child");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/keep.txt"), b"keep me").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let child = track_one_settled(&db, "f", &root, "docs/keep.txt").await;
        // Put the row back where the ledger still thought it was.
        db.apply_local_rename(
            "f".to_owned(),
            child.file_identity_id.clone(),
            "Docs/keep.txt".to_owned(),
            RemoteVersion::content(10, 10),
            None,
        )
        .await
        .unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local(
            "f",
            &root,
            &ctx,
            "Docs/keep.txt",
            &entry_seq(
                &child.file_identity_id,
                "docs/keep.txt",
                &child.remote_hash,
                false,
                11,
            ),
        )
        .await
        .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        assert_eq!(
            std::fs::read(root.join("docs/keep.txt")).unwrap(),
            b"keep me"
        );
        assert_eq!(
            path_of(&db, "f", &child.file_identity_id).await,
            Some("docs/keep.txt".to_owned())
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A rename onto an empty directory this device made for another identity
    /// replaces it, and the displaced identity is left holding no row.
    #[tokio::test]
    async fn a_dir_rename_takes_the_path_from_the_young_identity_this_device_created() {
        let dir = tempdir("dir-rename-young");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("src/empty")).unwrap();
        std::fs::create_dir_all(root.join("dst")).unwrap(); // created for the young identity

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "src", "d0", 10).await;
        track_dir_synced(&db, "f", "dst", "young", 11).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local("f", &root, &ctx, "src", &dir_entry_seq("d0", "dst", 12))
            .await
            .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        assert!(root.join("dst/empty").is_dir());
        assert!(!root.join("src").exists());
        assert_eq!(path_of(&db, "f", "d0").await, Some("dst".to_owned()));
        assert_eq!(
            path_of(&db, "f", "young").await,
            None,
            "the displaced identity holds no row"
        );

        // The displaced identity's tombstone finds no path and leaves the directory.
        let tombstone = ManifestEntry {
            is_dir: true,
            ..entry_seq("young", "dst", "", true, 13)
        };
        let disposal = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();
        assert_eq!(disposal, TombstoneOutcome::Applied);
        assert!(
            root.join("dst/empty").is_dir(),
            "the tombstone of the displaced identity reaped nothing"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A child the parent's rename already moved finds its source gone and its
    /// destination right, and is adopted, file and directory alike.
    #[tokio::test]
    async fn a_child_the_parents_rename_already_moved_is_adopted() {
        let dir = tempdir("dir-rename-adopt");
        let root = dir.join("root");
        // The state one `fs::rename` of the parent leaves behind.
        std::fs::create_dir_all(root.join("dst/empty")).unwrap();
        std::fs::write(root.join("dst/keep.txt"), b"keep me").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "src/empty", "d1", 10).await;
        let moved_file = track_one_settled(&db, "f", &root, "dst/keep.txt").await;
        // Put the file's row back where the ledger still thought it was.
        db.apply_local_rename(
            "f".to_owned(),
            moved_file.file_identity_id.clone(),
            "src/keep.txt".to_owned(),
            RemoteVersion::content(10, 10),
            None,
        )
        .await
        .unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let dir_child = apply_rename_local(
            "f",
            &root,
            &ctx,
            "src/empty",
            &dir_entry_seq("d1", "dst/empty", 11),
        )
        .await
        .unwrap();
        let file_child = apply_rename_local(
            "f",
            &root,
            &ctx,
            "src/keep.txt",
            &entry_seq(
                &moved_file.file_identity_id,
                "dst/keep.txt",
                &moved_file.remote_hash,
                false,
                11,
            ),
        )
        .await
        .unwrap();

        assert_eq!(dir_child, RenameOutcome::Applied);
        assert_eq!(file_child, RenameOutcome::Applied);
        assert_eq!(path_of(&db, "f", "d1").await, Some("dst/empty".to_owned()));
        assert_eq!(
            path_of(&db, "f", &moved_file.file_identity_id).await,
            Some("dst/keep.txt".to_owned())
        );
        assert_eq!(
            std::fs::read(root.join("dst/keep.txt")).unwrap(),
            b"keep me",
            "adopting re-fetched nothing and rewrote nothing"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A destination directory this device has already put content into, because
    /// a child's rename entry reached it in an earlier pass than its parent's.
    /// `remove_dir` cannot take that path, so the source's remaining entries are
    /// moved in and the emptied source removed.
    #[tokio::test]
    async fn a_dir_rename_merges_into_a_destination_that_already_holds_children() {
        let dir = tempdir("dir-rename-merge");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("src/empty")).unwrap();
        std::fs::create_dir_all(root.join("dst")).unwrap();
        // The child that arrived first, already at its new path.
        std::fs::write(root.join("dst/keep.txt"), b"keep me").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "src", "d0", 10).await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local("f", &root, &ctx, "src", &dir_entry_seq("d0", "dst", 11))
            .await
            .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        assert!(
            root.join("dst/empty").is_dir(),
            "the leftover child moved in"
        );
        assert_eq!(
            std::fs::read(root.join("dst/keep.txt")).unwrap(),
            b"keep me",
            "the child already at its new path was left alone"
        );
        assert!(!root.join("src").exists(), "the emptied source was removed");
        assert_eq!(path_of(&db, "f", "d0").await, Some("dst".to_owned()));
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A rename whose file is at neither path cannot be applied: the row stays
    /// where it is and the pass reports it has not converged.
    #[tokio::test]
    async fn a_rename_with_no_node_at_either_path_blocks_the_pass() {
        let dir = tempdir("dir-rename-blocked");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ghost.txt"), b"v1").unwrap();

        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let row = track_one_settled(&db, "f", &root, "ghost.txt").await;
        std::fs::remove_file(root.join("ghost.txt")).unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let outcome = apply_rename_local(
            "f",
            &root,
            &ctx,
            "ghost.txt",
            &entry_seq(
                &row.file_identity_id,
                "moved.txt",
                &row.remote_hash,
                false,
                11,
            ),
        )
        .await
        .unwrap();

        assert_eq!(outcome, RenameOutcome::Blocked);
        assert_eq!(
            path_of(&db, "f", &row.file_identity_id).await,
            Some("ghost.txt".to_owned()),
            "the row is left for a later pass to re-plan"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Write `bytes` at `rel` under `root` and track the file the way a walk
    /// does: a `pending` create under an identity of this device's own.
    async fn walked_create(db: &DbHandle, root: &Path, rel: &str, bytes: &[u8]) -> LocalRow {
        let abs = root.join(rel_to_native(rel));
        std::fs::write(&abs, bytes).unwrap();
        let hash = crate::scan::hash::hash_file(&abs).unwrap();
        let size = i64::try_from(bytes.len()).unwrap();
        track_one(db, "f", rel, &hash, size).await
    }

    /// The row the ledger holds at `rel`.
    async fn row_at(db: &DbHandle, rel: &str) -> LocalRow {
        db.list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .expect("a row at the path")
    }

    /// A peer's entry planned as a download onto a local create, as the pass
    /// routes it before the upload hold lifts.
    fn onto_a_create(entry: ManifestEntry) -> Vec<(ManifestEntry, Option<String>, bool)> {
        vec![(entry, None, false)]
    }

    /// A folder added again walks its files as creates; a peer's entry at the
    /// same path holding the same bytes adopts the create under the relay's
    /// identity, fetching nothing and leaving nothing to upload.
    #[tokio::test]
    async fn a_download_onto_a_local_create_holding_its_bytes_adopts_it() {
        let dir = tempdir("adopt-local-create");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        walked_create(&db, &root, "notes.txt", b"the relay holds these bytes").await;
        let hash = crate::scan::hash::hash_file(&root.join("notes.txt")).unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let applied = apply_fetches(
            "f",
            &root,
            &ctx,
            onto_a_create(entry_seq("peer", "notes.txt", &hash, false, 5)),
        )
        .await
        .unwrap();

        assert_eq!(applied, (true, false));
        let row = row_at(&db, "notes.txt").await;
        assert_eq!(row.file_identity_id, "peer");
        assert_eq!(row.status, FileStatus::Synced);
        assert_eq!(row.remote_seq, 5);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A create holding other bytes than the peer's entry at its path is left
    /// to its upload, which the relay keeps as a conflict copy: nothing is
    /// fetched over it.
    #[tokio::test]
    async fn a_download_onto_a_local_create_holding_other_bytes_leaves_the_create() {
        let dir = tempdir("keep-local-create");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let mine = walked_create(&db, &root, "notes.txt", b"an edit made while not synced").await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let applied = apply_fetches(
            "f",
            &root,
            &ctx,
            onto_a_create(entry_seq(
                "peer",
                "notes.txt",
                "the relay's other bytes",
                false,
                5,
            )),
        )
        .await
        .unwrap();

        assert_eq!(applied, (false, false));
        let row = row_at(&db, "notes.txt").await;
        assert_eq!(row.file_identity_id, mine.file_identity_id);
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(
            std::fs::read(root.join("notes.txt")).unwrap(),
            b"an edit made while not synced"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A directory walked as a create is adopted under the peer's identity for
    /// the directory at its path.
    #[tokio::test]
    async fn a_directory_onto_a_local_directory_create_adopts_it() {
        let dir = tempdir("adopt-local-dir-create");
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("photos")).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        db.scan_upsert_batch_at_rest(
            "f".to_owned(),
            vec![crate::scan::scanner::ScanRow {
                relative_path: "photos".to_owned(),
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
        assert_eq!(row_at(&db, "photos").await.status, FileStatus::Pending);
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);

        let applied = apply_fetches(
            "f",
            &root,
            &ctx,
            onto_a_create(dir_entry_seq("peer", "photos", 5)),
        )
        .await
        .unwrap();

        assert_eq!(applied, (true, false));
        let row = row_at(&db, "photos").await;
        assert_eq!(row.file_identity_id, "peer");
        assert_eq!(row.status, FileStatus::Synced);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folder's first reconcile marks it in the ledger and lets its
    /// uploads go, once: a restart then finds the folder reconciled.
    #[tokio::test]
    async fn the_first_reconcile_lifts_the_upload_hold_and_marks_the_folder() {
        let dir = tempdir("lift-upload-hold");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let gates = crate::sync::FolderGates::default();
        let epoch = hold_and_walk(&gates, "f");
        let fx = apply_fixture();
        let ctx = fx.ctx(&db).with_gates(&gates);

        release_held_uploads("f", &ctx, epoch).await.unwrap();

        assert!(!gates.awaits_first_reconcile("f"));
        assert!(gates.upload_excluded_folders().is_empty());
        assert!(db.reconciled_folders().await.unwrap().contains("f"));
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A create a walk queued before a pattern edit, and still queued when the
    /// first reconcile lets the uploads go, never reaches the Changes feed:
    /// the walk's catch-up untracks it.
    #[tokio::test]
    async fn the_first_reconcile_records_no_create_the_folders_patterns_skip() {
        let dir = tempdir("lift-ignored-create");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        for path in ["rom.nds", "slot1.sav"] {
            db.upsert_watched(
                "f".to_owned(),
                path.to_owned(),
                "h".to_owned(),
                1,
                1,
                false,
                None,
            )
            .await
            .unwrap();
        }
        let gates = crate::sync::FolderGates::default();
        let epoch = hold_and_walk(&gates, "f");
        let fx = apply_fixture();
        let ignorer = Ignorer::new(&["*.nds"]);
        let bus = EventBus::new();
        let ctx = ReconcileCtx::new(
            &db,
            &fx.relay,
            &fx.own_writes,
            &fx.counters,
            None,
            &ignorer,
            Some(&bus),
        )
        .with_gates(&gates);

        release_held_uploads("f", &ctx, epoch).await.unwrap();

        let recorded: Vec<String> = db
            .recent_events(50, Some("f".to_owned()))
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.relative_path)
            .collect();
        assert_eq!(recorded, vec!["slot1.sav".to_owned()]);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Settle `rel` under `identity` at relay version 5, the file written
    /// under `root`.
    async fn settled_under(db: &DbHandle, root: &Path, rel: &str, identity: &str) {
        let abs = root.join(rel_to_native(rel));
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, b"as the relay has it").unwrap();
        db.adopt_synced_same_hash(
            "f".to_owned(),
            rel.to_owned(),
            identity.to_owned(),
            "h1".to_owned(),
            "h1".to_owned(),
            RemoteVersion::content(5, 5),
            1,
            1,
            None,
        )
        .await
        .unwrap();
    }

    /// `rel` under `identity`, edited here and ignored before the edit was
    /// sent.
    async fn ignored_with_an_unsent_edit(db: &DbHandle, root: &Path, rel: &str, identity: &str) {
        settled_under(db, root, rel, identity).await;
        std::fs::write(root.join(rel_to_native(rel)), b"the unsent edit").unwrap();
        db.upsert_watched(
            "f".to_owned(),
            rel.to_owned(),
            "h_edit".to_owned(),
            15,
            2,
            false,
            None,
        )
        .await
        .unwrap();
        db.mark_ignored("f".to_owned(), rel.to_owned())
            .await
            .unwrap();
    }

    /// A peer renamed `docs` to `notes`: the rename carries the file ignored
    /// under the anchored `docs/drafts/` to `notes/drafts/f.md`, which no
    /// pattern matches, so it syncs again there with the edit it held unsent,
    /// before its own entry could download over it.
    #[tokio::test]
    async fn a_folder_rename_that_carries_an_ignored_file_out_of_its_pattern_tracks_it_again() {
        let dir = tempdir("carried-out-of-pattern");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "docs", "d0", 5).await;
        ignored_with_an_unsent_edit(&db, &root, "docs/drafts/f.md", "X").await;
        let fx = ApplyFixture {
            ignorer: Ignorer::new(&["docs/drafts/"]),
            ..apply_fixture()
        };
        let ctx = fx.ctx(&db);

        let outcome =
            apply_rename_local("f", &root, &ctx, "docs", &dir_entry_seq("d0", "notes", 8))
                .await
                .unwrap();

        assert_eq!(outcome, RenameOutcome::Applied);
        let row = row_at(&db, "notes/drafts/f.md").await;
        assert_eq!(row.file_identity_id, "X");
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(
            std::fs::read(root.join("notes/drafts/f.md")).unwrap(),
            b"the unsent edit"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The same carry onto a path a pattern still matches leaves the file
    /// ignored.
    #[tokio::test]
    async fn a_folder_rename_that_carries_an_ignored_file_within_its_pattern_leaves_it_ignored() {
        let dir = tempdir("carried-within-pattern");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        track_dir_synced(&db, "f", "docs", "d0", 5).await;
        ignored_with_an_unsent_edit(&db, &root, "docs/drafts/f.md", "X").await;
        let fx = ApplyFixture {
            ignorer: Ignorer::new(&["drafts/"]),
            ..apply_fixture()
        };
        let ctx = fx.ctx(&db);

        apply_rename_local("f", &root, &ctx, "docs", &dir_entry_seq("d0", "notes", 8))
            .await
            .unwrap();

        let row = row_at(&db, "notes/drafts/f.md").await;
        assert_eq!(row.file_identity_id, "X");
        assert_eq!(row.status, FileStatus::Ignored);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An ignored row lets go of the entry's identity: the entry downloads
    /// beside it.
    #[tokio::test]
    async fn an_ignored_file_lets_go_of_an_identity_a_peer_changed() {
        let dir = tempdir("detach-elsewhere");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        ignored_with_an_unsent_edit(&db, &root, "a.nds", "X").await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let edited = entry_seq("X", "a.txt", "h2", false, 8);

        assert!(detach_ignored("f", &ctx, &edited).await.unwrap());

        let row = row_at(&db, "a.nds").await;
        assert_ne!(row.file_identity_id, "X");
        assert_eq!(row.status, FileStatus::Ignored);
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An ignored row beside a row of the same identity this device syncs at
    /// the entry's path lets go of it, and the synced row keeps it for the
    /// download.
    #[tokio::test]
    async fn an_ignored_duplicate_lets_go_of_the_identity_its_synced_twin_keeps() {
        let dir = tempdir("detach-duplicate");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        ignored_with_an_unsent_edit(&db, &root, "a.txt", "X").await;
        settled_under(&db, &root, "b.txt", "X").await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let edited = entry_seq("X", "b.txt", "h2", false, 8);

        assert!(detach_ignored("f", &ctx, &edited).await.unwrap());

        assert_ne!(row_at(&db, "a.txt").await.file_identity_id, "X");
        assert_eq!(row_at(&db, "b.txt").await.file_identity_id, "X");
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A tombstone keeps an identity's file while an ignored row alone holds
    /// it.
    #[tokio::test]
    async fn a_tombstone_keeps_a_file_ignored_since_the_plan() {
        let dir = tempdir("tombstone-ignored-alone");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        ignored_with_an_unsent_edit(&db, &root, "a.nds", "X").await;
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let tombstone = entry_seq("X", "a.txt", "", true, 8);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert_eq!(outcome, TombstoneOutcome::KeptLocalChange);
        assert_eq!(row_at(&db, "a.nds").await.file_identity_id, "X");
        assert_eq!(
            std::fs::read(root.join("a.nds")).unwrap(),
            b"the unsent edit"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Beside a row of the identity this device syncs, the ignored row lets go
    /// of the identity and the synced one takes the tombstone: the folder
    /// converges, and the ignored file stays.
    #[tokio::test]
    async fn a_tombstone_disposes_of_the_synced_twin_of_an_ignored_file() {
        let dir = tempdir("tombstone-ignored-duplicate");
        let root = dir.join("root");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        settled_under(&db, &root, "a.txt", "X").await;
        ignored_with_an_unsent_edit(&db, &root, "b.nds", "X").await;
        // Gone already, so the apply has no file to send to the trash.
        std::fs::remove_file(root.join("a.txt")).unwrap();
        let fx = apply_fixture();
        let ctx = fx.ctx(&db);
        let tombstone = entry_seq("X", "a.txt", "", true, 8);

        let outcome = apply_delete_local("f", &root, &ctx, &tombstone)
            .await
            .unwrap();

        assert_eq!(outcome, TombstoneOutcome::Applied);
        let rows = db.list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows.len(), 1, "only the ignored row is left");
        assert_eq!(rows[0].relative_path, "b.nds");
        assert_ne!(rows[0].file_identity_id, "X");
        assert_eq!(rows[0].status, FileStatus::Ignored);
        assert_eq!(
            std::fs::read(root.join("b.nds")).unwrap(),
            b"the unsent edit"
        );
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A pause taken before the lift keeps the hold: the pass that resumes the
    /// folder lifts it.
    #[tokio::test]
    async fn a_halted_folder_keeps_its_upload_hold() {
        let dir = tempdir("halted-upload-hold");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let gates = crate::sync::FolderGates::default();
        let epoch = hold_and_walk(&gates, "f");
        gates.set_paused("f", true);
        let fx = apply_fixture();
        let ctx = fx.ctx(&db).with_gates(&gates);

        release_held_uploads("f", &ctx, epoch).await.unwrap();

        assert!(gates.awaits_first_reconcile("f"));
        assert!(db.reconciled_folders().await.unwrap().is_empty());
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A pass of a folder removed and added again while it ran leaves the new
    /// folder's hold, and its mark, to the new folder's own first reconcile.
    #[tokio::test]
    async fn a_pass_of_a_removed_folder_leaves_the_re_added_folder_held() {
        let dir = tempdir("re-added-upload-hold");
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let gates = crate::sync::FolderGates::default();
        let earlier = hold_and_walk(&gates, "f");
        gates.forget("f");
        gates.hold_uploads_until_reconciled("f");
        let fx = apply_fixture();
        let ctx = fx.ctx(&db).with_gates(&gates);

        release_held_uploads("f", &ctx, earlier).await.unwrap();

        assert!(gates.awaits_first_reconcile("f"));
        assert!(db.reconciled_folders().await.unwrap().is_empty());
        db.close().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Hold `folder_id`'s uploads and record a whole walk of it, answering the
    /// hold's epoch as a pass beginning now reads it.
    fn hold_and_walk(gates: &crate::sync::FolderGates, folder_id: &str) -> u64 {
        gates.hold_uploads_until_reconciled(folder_id);
        gates.note_folder_walked(folder_id);
        gates.walked_hold(folder_id).expect("a walked hold")
    }
}
