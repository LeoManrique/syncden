//! The disk-walk orchestrator, run on triggers such as boot and a watcher
//! overflow: it turns a folder's disk state into `pending` `tracked_files` rows
//! via the [`DbHandle`], pairs moves no watcher saw, and tombstones rows whose
//! files vanished ([`detect_deletions`]).

pub mod file_id;
pub mod hash;
pub mod ignore;
pub mod marker;
mod move_plan;
pub mod scanner;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

pub use self::ignore::Ignorer;
use crate::db::tracked_files::{self, FileStatusExt, LedgerNode, LocalRow, NodeProof, WalkedPath};
use crate::db::{DbHandle, ScanChange};
use crate::sync::ignore_runtime::{RetrackCause, retrack_unmatched_ignored};
use crate::sync::{BusyProbe, DiskState};
use syncden_ipc_contract::files::FileStatus;

/// The aggregate result of one boot folder pass
/// ([`crate::watch::arm_and_scan_folders`]), for logging.
#[derive(Debug, Default, Clone, Copy)]
pub struct ScanReport {
    /// Folders walked.
    pub folders: u64,
    /// Files seen on disk across all folders.
    pub scanned: u64,
    /// Of [`Self::scanned`], the files the walks read to hash.
    pub hashed: u64,
    /// Of [`Self::scanned`], the files taken unread ([`FolderScan::reused`]).
    pub reused: u64,
    /// New `pending` rows inserted.
    pub new: u64,
    /// Existing rows re-queued as `pending` after a content change.
    pub modified: u64,
    /// Tracked rows found at another path, by their node's file ID or by
    /// their content, and moved there ([`FolderScan::moved`]).
    pub moved: u64,
    /// Tracked rows whose file vanished, tombstoned or dropped by the
    /// deletion diff.
    pub deleted: u64,
    /// Rows a live watcher event moved while the walk was running, whose stale
    /// observation was dropped ([`FolderScan::superseded`]).
    pub superseded: u64,
    /// Non-fatal per-file/per-folder errors (walk, hash, upsert).
    pub errors: u64,
    /// Folders whose root was unhealthy before or during the walk; nothing was
    /// tombstoned in them.
    pub held: u64,
}

impl ScanReport {
    /// Fold one folder's walk into the boot totals.
    pub fn add_folder(&mut self, scan: &FolderScan) {
        self.scanned += scan.scanned;
        self.hashed += scan.hashed;
        self.reused += scan.reused;
        self.new += scan.new;
        self.modified += scan.modified;
        self.moved += scan.moved;
        self.deleted += scan.deleted;
        self.superseded += scan.superseded;
        self.errors += scan.errors;
        if scan.held.is_some() {
            self.held += 1;
        }
    }
}

/// What one folder's walk ([`scan_folder`]) found and wrote.
#[derive(Debug, Default, Clone)]
pub struct FolderScan {
    /// Files seen on disk.
    pub scanned: u64,
    /// Of [`Self::scanned`], the files the walk read to hash.
    pub hashed: u64,
    /// Of [`Self::scanned`], the files the ledger vouched for, taken unread.
    pub reused: u64,
    /// New `pending` rows inserted.
    pub new: u64,
    /// Existing rows re-queued as `pending` after a content change.
    pub modified: u64,
    /// Tracked rows found at another path, by their node's file ID or by
    /// their content, and moved there with their identity
    /// ([`pair_moved_nodes`]).
    pub moved: u64,
    /// Tracked rows whose file was gone, tombstoned or dropped by the
    /// deletion diff.
    pub deleted: u64,
    /// Rows a live watcher event moved after the walk read their path, whose
    /// stale observation was dropped.
    pub superseded: u64,
    /// Non-fatal per-file errors (walk, hash, upsert).
    pub errors: u64,
    /// Rows the deletion diff spared because the walk could not see their
    /// path ([`DeletionDiff::spared`]).
    pub spared: u64,
    /// Rows the deletion diff left to one of the engine's writes in flight
    /// at their path ([`DeletionDiff::busy`]).
    pub busy: u64,
    /// Set when the post-walk health re-check found the root gone, or the walk
    /// saw none of the folder: nothing was tombstoned, and the caller must
    /// report the hold to the watcher ([`DeletionDiff::held`]).
    pub held: Option<RootProblem>,
    /// The changes the walk recorded, for the Activity feed: the nodes it
    /// moved, the paths it found new or changed, and the paths it found gone.
    pub changed: Vec<crate::db::ScanChange>,
}

/// A failure that aborts a whole folder's scan. Per-file errors are non-fatal
/// and never surface here.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// A ledger read or write failed.
    #[error("persist scanned batch: {0}")]
    Persist(#[from] crate::db::DbError),
}

/// Why a folder's root cannot be scanned or pulled into right now
/// ([`root_health`]). A folder with a root problem is held, never diffed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootProblem {
    /// The root path does not exist.
    Missing,
    /// The root path exists but is not a directory.
    NotADirectory,
    /// The root cannot be listed.
    Unreadable,
    /// The root holds nothing and has no folder marker ([`marker`]) while
    /// other devices hold the folder's files, as at a bare mount point.
    MarkerMissing,
}

impl RootProblem {
    /// The contract reason literal carried by the `error` watch status.
    #[must_use]
    pub fn reason(self) -> &'static str {
        use syncden_ipc_contract::folders::error_reason;
        match self {
            Self::Missing => error_reason::ROOT_MISSING,
            Self::NotADirectory => error_reason::ROOT_NOT_A_DIRECTORY,
            Self::Unreadable => error_reason::ROOT_UNREADABLE,
            Self::MarkerMissing => error_reason::MARKER_MISSING,
        }
    }
}

impl std::fmt::Display for RootProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

/// The root health check, run before any scan diff and every pull: the root
/// must exist, be a listable directory, and, when it holds nothing but
/// [`VOLUME_JUNK`], carry the folder marker ([`marker`]) if other devices hold
/// its files. A confirmed root gets the marker. The filesystem part runs on
/// the blocking pool.
pub async fn root_health(db: &DbHandle, folder_id: &str, root: &Path) -> Result<(), RootProblem> {
    let probe = root.to_path_buf();
    let state = tokio::task::spawn_blocking(move || probe_root(&probe))
        .await
        .unwrap_or(Err(RootProblem::Unreadable))?;
    match state {
        RootState::Marked => Ok(()),
        RootState::Unmarked { populated: true } => confirm_root(folder_id, root).await,
        RootState::Unmarked { populated: false } => {
            if holds_announced_files(db, folder_id).await? {
                return Err(RootProblem::MarkerMissing);
            }
            confirm_root(folder_id, root).await
        }
    }
}

/// Create the marker in a root the check has just confirmed. A root the
/// marker cannot be written to stays usable, without the guard.
async fn confirm_root(folder_id: &str, root: &Path) -> Result<(), RootProblem> {
    let target = root.to_path_buf();
    match tokio::task::spawn_blocking(move || marker::create(&target)).await {
        Ok(Ok(())) => {
            tracing::info!(folder = %folder_id, path = %root.display(), "folder marker created");
        }
        Ok(Err(e)) => {
            tracing::warn!(folder = %folder_id, path = %root.display(), error = %e, "folder marker could not be created; the emptied-root guard is off for this folder until it can be");
        }
        Err(_) => {}
    }
    Ok(())
}

/// Whether anything beyond this device is at stake in the folder: a row the
/// diff would announce as a new tombstone ([`DbHandle::has_announced_rows`]).
/// One indexed `EXISTS`, so the probe can ask every tick.
async fn holds_announced_files(db: &DbHandle, folder_id: &str) -> Result<bool, RootProblem> {
    db.has_announced_rows(folder_id.to_owned())
        .await
        .map_err(|e| ledger_unavailable(folder_id, &e))
}

/// The ledger could not answer: log it and hold the folder as `Unreadable`.
fn ledger_unavailable(folder_id: &str, error: &crate::db::DbError) -> RootProblem {
    tracing::warn!(folder = %folder_id, error = %error, "root health check could not read the ledger; holding the folder");
    RootProblem::Unreadable
}

/// The presence half of the health check (the root exists and is a
/// directory), for the live watcher apply. The marker is not checked.
pub fn root_present(root: &Path) -> Result<(), RootProblem> {
    match std::fs::metadata(root) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(RootProblem::NotADirectory),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(RootProblem::Missing),
        Err(_) => Err(RootProblem::Unreadable),
    }
}

/// What the filesystem half of [`root_health`] finds at a present, listable
/// root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootState {
    /// The marker is there: the directory is the folder's own volume.
    Marked,
    /// No marker; `populated` says whether any entry that is not volume junk
    /// exists, ignored files included.
    Unmarked { populated: bool },
}

/// Entries an operating system leaves at a bare volume root or mount point
/// on its own, never a sign that the user's files are there.
const VOLUME_JUNK: &[&str] = &[
    ".DS_Store",
    ".localized",
    ".Spotlight-V100",
    ".fseventsd",
    ".Trashes",
    ".TemporaryItems",
    ".VolumeIcon.icns",
    "Thumbs.db",
    "desktop.ini",
    "$RECYCLE.BIN",
    "System Volume Information",
    "lost+found",
];

fn probe_root(root: &Path) -> Result<RootState, RootProblem> {
    root_present(root)?;
    if marker::is_present(root) {
        return Ok(RootState::Marked);
    }
    let entries = std::fs::read_dir(root).map_err(|_| RootProblem::Unreadable)?;
    for entry in entries {
        let entry = entry.map_err(|_| RootProblem::Unreadable)?;
        let name = entry.file_name();
        if !VOLUME_JUNK.iter().any(|junk| name == *junk) {
            return Ok(RootState::Unmarked { populated: true });
        }
    }
    Ok(RootState::Unmarked { populated: false })
}

/// Test hook that holds one folder's boot walk ([`crate::os::e2e_hold`]):
/// inert unless `SYNCDEN_E2E_BOOT_WALK_HOLD_FILE` is set.
static BOOT_WALK_HOLD: std::sync::LazyLock<crate::os::e2e_hold::HoldSeam> =
    std::sync::LazyLock::new(|| {
        crate::os::e2e_hold::HoldSeam::read(
            "SYNCDEN_E2E_BOOT_WALK_HOLD_FILE",
            "SYNCDEN_E2E_BOOT_WALK_HOLD_FILE is set: boot-walk holding is ACTIVE (test-only)",
            "SYNCDEN_E2E_BOOT_WALK_HOLD_FILE: holding a folder's boot walk (test-only seam)",
        )
    });

/// The boot walk of one folder, run after its watcher is armed
/// ([`crate::watch::arm_and_scan_folders`]): pair moves, upsert the result as
/// `pending` rows, then run the deletion diff. The caller reports a returned
/// [`FolderScan::held`]. `ignorer` is the folder's effective ignorer; `busy` is
/// asked before each write ([`WalkCheck`]).
///
/// # Errors
///
/// [`ScanError::Persist`] when a ledger read or write fails; per-file errors are
/// only tallied.
pub async fn scan_folder(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    ignorer: &Ignorer,
    busy: &BusyProbe,
) -> Result<FolderScan, ScanError> {
    BOOT_WALK_HOLD.hold(folder_id).await;

    // When this observation starts: the batch never writes over a row a live
    // event recorded after it (`db::tracked_files::upsert_scanned`).
    let observed_at = crate::db::time::now_utc_nanos();

    let recorded = recorded_files(db, folder_id).await;
    let walk_started = std::time::Instant::now();
    let (rows, stats) = walk_restoring_recases(root, folder_id, ignorer, &recorded, |_| false);
    // The walk alone, without the ledger writes after it.
    let walk_ms = walk_started.elapsed().as_millis();

    // The on-disk path set from this walk, for the deletion diff below.
    let on_disk: HashSet<String> = rows.iter().map(|r| r.relative_path.clone()).collect();

    // Moves made while unwatched, paired before the upserts and the diff.
    let moved = pair_moved_nodes(db, folder_id, root, &rows, &stats.blind, ignorer, busy).await?;

    let check = WalkCheck::new(root, busy);
    let outcome = db
        .scan_upsert_batch(
            folder_id.to_owned(),
            rows,
            observed_at,
            move |row, tracked| check.row(row)(tracked),
        )
        .await
        .map_err(ScanError::Persist)?;

    // The deletion diff: tombstone every tracked row whose file vanished,
    // excluding what the walk's own ignorer skips.
    let diff = detect_deletions(db, folder_id, root, &on_disk, &stats.blind, ignorer, busy).await?;

    let scan = FolderScan {
        scanned: stats.files,
        hashed: stats.hashed,
        reused: stats.reused,
        new: outcome.inserted,
        modified: outcome.modified,
        moved: moved.rows,
        deleted: diff.deleted,
        superseded: outcome.superseded,
        errors: stats.errors + outcome.errors,
        spared: diff.spared,
        busy: diff.busy,
        held: diff.held,
        changed: [moved.changes, outcome.changed, diff.changes]
            .into_iter()
            .flatten()
            .collect(),
    };
    tracing::info!(
        folder = %folder_id,
        path = %root.display(),
        scanned = scan.scanned,
        hashed = scan.hashed,
        reused = scan.reused,
        new = scan.new,
        modified = scan.modified,
        moved = scan.moved,
        deleted = scan.deleted,
        superseded = scan.superseded,
        errors = scan.errors,
        walk_ms,
        "scanned folder"
    );
    Ok(scan)
}

/// Walk the folder at `root` ([`scanner::walk`]), first putting back any node
/// a stop left under a recase temp name ([`crate::sync::recase`]), which takes
/// a second walk. `busy` says whether an engine write is in flight at a path.
/// The stats are the last walk's, with every walk's reads in `hashed`.
pub fn walk_restoring_recases(
    root: &Path,
    folder_id: &str,
    ignorer: &Ignorer,
    recorded: &scanner::RecordedFiles,
    busy: impl Fn(&str) -> bool,
) -> (Vec<scanner::ScanRow>, scanner::WalkStats) {
    let (rows, stats) = scanner::walk(root, ignorer, recorded);
    if crate::sync::recase::restore_stranded(root, folder_id, &stats.recase_temps, busy) == 0 {
        return (rows, stats);
    }
    let (rows, mut again) = scanner::walk(root, ignorer, recorded);
    again.hashed += stats.hashed;
    (rows, again)
}

/// The files of `folder_id` a walk may take as unchanged unread
/// ([`crate::db::DbHandle::recorded_files`]). A ledger that cannot be read
/// vouches for none.
pub async fn recorded_files(db: &DbHandle, folder_id: &str) -> scanner::RecordedFiles {
    match db.recorded_files(folder_id.to_owned()).await {
        Ok(recorded) => recorded,
        Err(e) => {
            tracing::warn!(folder = %folder_id, error = %e, "scan: the ledger's recorded stats could not be read; the walk reads every file");
            scanner::RecordedFiles::new()
        }
    }
}

/// Pair the nodes a walk found at untracked paths with the rows whose paths it
/// did not find, by file ID first and then by content, and move each row with
/// its identity ([`move_plan::plan_moves`]). Run before any write of a walk;
/// each move is re-checked inside the writer and deferred while `busy`.
/// Returns the rows moved and one Activity change per move.
///
/// # Errors
///
/// [`ScanError::Persist`] when a ledger read or write fails.
pub async fn pair_moved_nodes(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    rows: &[scanner::ScanRow],
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
    busy: &BusyProbe,
) -> Result<PairedMoves, ScanError> {
    let tracked = db
        .list_folder_nodes(folder_id.to_owned())
        .await
        .map_err(ScanError::Persist)?;
    let by_id = moves_by_file_id(&tracked, rows, blind, ignorer);
    let by_content = moves_by_content(&tracked, rows, blind, ignorer, &by_id);
    let proofs: HashMap<String, NodeProof> = by_id
        .iter()
        .filter_map(|(from, row)| Some((from.clone(), NodeProof::FileId(row.file_id.clone()?))))
        .chain(
            by_content
                .iter()
                .map(|(from, row)| (from.clone(), content_proof(row))),
        )
        .collect();
    let (paired_by_id, paired_by_content) = (by_id.len(), by_content.len());
    let pairs: Vec<(String, &scanner::ScanRow)> = by_id.into_iter().chain(by_content).collect();
    let untracked_paths: HashSet<&str> = tracked
        .iter()
        .filter(|n| n.status == FileStatus::Ignored)
        .map(|n| n.relative_path.as_str())
        .collect();
    // The new paths of the directories that carried an ignored row.
    let mut retrack_under: Vec<String> = Vec::new();
    let mut paired = PairedMoves::default();
    for step in move_plan::plan_moves(&tracked, rows, pairs, blind) {
        let (move_plan::ScanMove::Own { from, .. } | move_plan::ScanMove::Carry { from, .. }) =
            &step;
        let Some(proof) = proofs.get(from).cloned() else {
            continue;
        };
        match step {
            move_plan::ScanMove::Own { from, row } => {
                paired.own(
                    apply_own_move(db, folder_id, root, from, row.clone(), proof, busy).await?,
                );
            }
            move_plan::ScanMove::Carry { from, row, carried } => {
                let to = row.relative_path.clone();
                let touched = [from.clone(), to.clone()]
                    .into_iter()
                    .chain(carried.iter().flat_map(|n| [n.from.clone(), n.to.clone()]))
                    .collect();
                let applied = db
                    .apply_scanned_carry(
                        folder_id.to_owned(),
                        from.clone(),
                        row.clone(),
                        proof,
                        carried.clone(),
                        move_refused(root, &from, busy, touched),
                    )
                    .await
                    .map_err(ScanError::Persist)?;
                if applied > 0 {
                    tracing::debug!(folder = %folder_id, from = %from, to = %to, rows = applied, "scan: moved a directory, carrying what is under it");
                    if carried
                        .iter()
                        .any(|n| untracked_paths.contains(n.from.as_str()))
                    {
                        retrack_under.push(to.clone());
                    }
                    paired.rows += applied as u64;
                    paired.changes.push(ScanChange::moved(
                        from,
                        to,
                        row.file_size,
                        row.is_directory,
                    ));
                } else {
                    // The directory's write was refused: each paired node moves
                    // on its own, and the rest is left to the diff.
                    for node in carried {
                        let Some(proof) = proofs.get(&node.from).cloned() else {
                            continue;
                        };
                        if let Some(walked) = node.walked {
                            paired.own(
                                apply_own_move(db, folder_id, root, node.from, walked, proof, busy)
                                    .await?,
                            );
                        }
                    }
                }
            }
        }
    }
    retrack_carried_ignored(db, folder_id, root, ignorer, retrack_under).await;
    paired.changes = moved_changes(std::mem::take(&mut paired.changes));
    if paired.rows > 0 {
        tracing::info!(
            folder = %folder_id,
            moved = paired.rows,
            paired_by_id,
            paired_by_content,
            "scan: paired nodes moved while unwatched"
        );
    }
    Ok(paired)
}

/// Track again the ignored rows the directories now at `dirs` carried, where
/// no pattern matches their new paths. A failure is logged: the next boot
/// tries again ([`RetrackCause::Boot`]).
async fn retrack_carried_ignored(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    ignorer: &Ignorer,
    dirs: Vec<String>,
) {
    for dir in dirs {
        match retrack_unmatched_ignored(db, folder_id, root, ignorer, Some(&dir)).await {
            Ok(tally) => tally.log(folder_id, RetrackCause::FolderRenamed),
            Err(e) => {
                tracing::warn!(folder = %folder_id, dir = %dir, error = %e, "scan: tracking again the ignored rows a moved directory carried failed");
            }
        }
    }
}

/// What [`pair_moved_nodes`] moved.
#[derive(Debug, Default)]
pub struct PairedMoves {
    /// The rows moved, each carried row counted.
    pub rows: u64,
    /// The moves' Activity changes: one per directory carrying what is under
    /// it, and one per node moved on its own outside a directory moved with
    /// it ([`moved_changes`]).
    pub changes: Vec<ScanChange>,
}

impl PairedMoves {
    /// Count a node's own move, if [`apply_own_move`] made it.
    fn own(&mut self, moved: Option<ScanChange>) {
        if let Some(change) = moved {
            self.rows += 1;
            self.changes.push(change);
        }
    }
}

/// One node's own move, from `from` to where the walk found it (`row`), as
/// `proof` showed. Returns the move's Activity change when it was made.
async fn apply_own_move(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    from: String,
    row: scanner::ScanRow,
    proof: NodeProof,
    busy: &BusyProbe,
) -> Result<Option<ScanChange>, ScanError> {
    let to = row.relative_path.clone();
    let (file_size, is_directory) = (row.file_size, row.is_directory);
    let refused = move_refused(root, &from, busy, vec![from.clone(), to.clone()]);
    let applied = db
        .apply_scanned_move(folder_id.to_owned(), from.clone(), row, proof, refused)
        .await
        .map_err(ScanError::Persist)?;
    if !applied {
        return Ok(None);
    }
    tracing::debug!(folder = %folder_id, from = %from, to = %to, "scan: moved, identity kept");
    Ok(Some(ScanChange::moved(from, to, file_size, is_directory)))
}

/// The proof of a pair [`moves_by_content`] made: the bytes a file holds, or
/// for a directory the files that moved with it.
fn content_proof(row: &scanner::ScanRow) -> NodeProof {
    if row.is_directory {
        NodeProof::MovedFiles
    } else {
        NodeProof::Content(row.file_hash.clone())
    }
}

/// Whether the tracked `node` can be the source of a move a walk found: it was
/// placed on this disk ([`tracked_files::node_was_placed`]), and the walk did
/// not find its path, could see it, and does not ignore it.
fn is_move_source(
    node: &LedgerNode,
    on_disk: &HashSet<&str>,
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
) -> bool {
    tracked_files::node_was_placed(node.status, node.is_directory, &node.file_hash)
        && !on_disk.contains(node.relative_path.as_str())
        && !blind.covers(&node.relative_path)
        && !ignorer.is_ignored_path(&node.relative_path, node.is_directory)
}

/// Whether a move a walk found must not be made, asked inside the writer right
/// before it: its node is back at `from`, or an engine write is in flight at a
/// path in `touched`. The disk is probed first, as [`BusyProbe`] requires.
fn move_refused(
    root: &Path,
    from: &str,
    busy: &BusyProbe,
    touched: Vec<String>,
) -> impl FnOnce() -> bool + Send + 'static {
    let root = root.to_path_buf();
    let from = from.to_owned();
    let busy = busy.clone();
    move || present_for_walk(&root, &from) || busy.defers(touched.iter().map(String::as_str))
}

/// The first tier of [`pair_moved_nodes`]: every walked row at an untracked
/// path whose node the ledger recorded at a path the walk did not find, as
/// `(that path, the walked row)`, paired by file ID
/// ([`file_id::FileId::names_same_node`]). Only one-to-one pairs are kept.
fn moves_by_file_id<'a>(
    tracked: &[LedgerNode],
    rows: &'a [scanner::ScanRow],
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
) -> Vec<(String, &'a scanner::ScanRow)> {
    let on_disk: HashSet<&str> = rows.iter().map(|r| r.relative_path.as_str()).collect();
    let tracked_paths: HashSet<&str> = tracked.iter().map(|n| n.relative_path.as_str()).collect();
    let sources: Vec<&LedgerNode> = tracked
        .iter()
        .filter(|n| n.file_id.is_some() && is_move_source(n, &on_disk, blind, ignorer))
        .collect();
    if sources.is_empty() {
        return Vec::new();
    }
    let mut pairs: Vec<(String, &scanner::ScanRow)> = Vec::new();
    for row in rows {
        let Some(live) = row.file_id.as_ref() else {
            continue;
        };
        if tracked_paths.contains(row.relative_path.as_str()) {
            continue;
        }
        let mut named = sources.iter().filter(|n| {
            n.is_directory == row.is_directory
                && n.file_id
                    .as_ref()
                    .is_some_and(|stored| live.names_same_node(stored))
        });
        if let (Some(source), None) = (named.next(), named.next()) {
            pairs.push((source.relative_path.clone(), row));
        }
    }
    let mut claims: HashMap<&str, usize> = HashMap::new();
    for (from, _) in &pairs {
        *claims.entry(from.as_str()).or_default() += 1;
    }
    let unique: HashSet<String> = claims
        .into_iter()
        .filter(|&(_, n)| n == 1)
        .map(|(from, _)| from.to_owned())
        .collect();
    pairs.retain(|(from, _)| unique.contains(from));
    pairs
}

/// The second tier of [`pair_moved_nodes`]: the vanished rows no file ID
/// paired (`by_id`), matched with walked rows at untracked paths by what they
/// hold, as `(the row's path, the walked row)`. A file pairs only when its
/// non-empty bytes are unique on both sides; a directory pairs by the files
/// that moved out of it ([`directories_by_moved_files`]). A tie pairs nothing.
fn moves_by_content<'a>(
    tracked: &[LedgerNode],
    rows: &'a [scanner::ScanRow],
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
    by_id: &[(String, &'a scanner::ScanRow)],
) -> Vec<(String, &'a scanner::ScanRow)> {
    let on_disk: HashSet<&str> = rows.iter().map(|r| r.relative_path.as_str()).collect();
    let tracked_paths: HashSet<&str> = tracked.iter().map(|n| n.relative_path.as_str()).collect();
    let paired_from: HashSet<&str> = by_id.iter().map(|(from, _)| from.as_str()).collect();
    let paired_to: HashSet<&str> = by_id
        .iter()
        .map(|(_, row)| row.relative_path.as_str())
        .collect();
    let walked_ids = walked_file_ids(rows);
    // Every vanished file with identifying bytes, paired by file ID or not:
    // what a vanished directory's files are counted from.
    let vanished_files: Vec<&LedgerNode> = tracked
        .iter()
        .filter(|n| {
            !n.is_directory
                && holds_identifying_bytes(n)
                && n.status != FileStatus::PendingDelete
                && is_move_source(n, &on_disk, blind, ignorer)
        })
        .collect();
    let unpaired = |n: &&LedgerNode| {
        !paired_from.contains(n.relative_path.as_str()) && !found_elsewhere(n, &walked_ids)
    };
    let file_sources: Vec<&LedgerNode> = vanished_files.iter().copied().filter(&unpaired).collect();
    let dir_sources: Vec<&str> = tracked
        .iter()
        .filter(|n| n.is_directory && is_move_source(n, &on_disk, blind, ignorer))
        .filter(&unpaired)
        .map(|n| n.relative_path.as_str())
        .collect();
    if file_sources.is_empty() && dir_sources.is_empty() {
        return Vec::new();
    }
    let found: Vec<&scanner::ScanRow> = rows
        .iter()
        .filter(|r| {
            !tracked_paths.contains(r.relative_path.as_str())
                && !paired_to.contains(r.relative_path.as_str())
        })
        .collect();
    let files = files_by_content(&file_sources, &found);
    let moved_files: HashMap<&str, &str> = by_id
        .iter()
        .filter(|(_, row)| !row.is_directory)
        .chain(files.iter())
        .map(|(from, row)| (from.as_str(), row.relative_path.as_str()))
        .collect();
    let mut pairs = directories_by_moved_files(&dir_sources, &vanished_files, &moved_files, &found);
    pairs.extend(files);
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    pairs
}

/// Whether the bytes a file row recorded tell its file apart: an empty file
/// holds the bytes every empty file holds.
fn holds_identifying_bytes(node: &LedgerNode) -> bool {
    identifies(&node.file_hash)
}

/// Whether bytes hashing to `file_hash` tell their file apart: some bytes,
/// and not the bytes of every empty file.
fn identifies(file_hash: &str) -> bool {
    !file_hash.is_empty() && file_hash != hash::EMPTY_CONTENT_HASH
}

/// The file IDs the walk recorded, by node number.
fn walked_file_ids(rows: &[scanner::ScanRow]) -> HashMap<&[u8], Vec<&file_id::FileId>> {
    let mut ids: HashMap<&[u8], Vec<&file_id::FileId>> = HashMap::new();
    for id in rows.iter().filter_map(|r| r.file_id.as_ref()) {
        ids.entry(id.number()).or_default().push(id);
    }
    ids
}

/// Whether the node `node`'s row recorded is one the walk found, at whatever
/// path.
fn found_elsewhere(node: &LedgerNode, walked_ids: &HashMap<&[u8], Vec<&file_id::FileId>>) -> bool {
    node.file_id.as_ref().is_some_and(|stored| {
        walked_ids
            .get(stored.number())
            .is_some_and(|live| live.iter().any(|id| id.names_same_node(stored)))
    })
}

/// The files of [`moves_by_content`]: each vanished file with the one walked
/// file holding the bytes it recorded, when each is the only one on its side
/// holding them.
fn files_by_content<'a>(
    sources: &[&LedgerNode],
    found: &[&'a scanner::ScanRow],
) -> Vec<(String, &'a scanner::ScanRow)> {
    let mut vanished: HashMap<&str, Vec<&LedgerNode>> = HashMap::new();
    for &node in sources {
        vanished
            .entry(node.file_hash.as_str())
            .or_default()
            .push(node);
    }
    let mut holding: HashMap<&str, Vec<&'a scanner::ScanRow>> = HashMap::new();
    for &row in found.iter().filter(|r| !r.is_directory && r.file_size > 0) {
        holding.entry(row.file_hash.as_str()).or_default().push(row);
    }
    holding
        .into_iter()
        .filter_map(
            |(hash, rows)| match (rows.as_slice(), vanished.get(hash).map(Vec::as_slice)) {
                ([row], Some([node])) => Some((node.relative_path.clone(), *row)),
                _ => None,
            },
        )
        .collect()
}

/// The directories of [`moves_by_content`]: each vanished directory in
/// `dir_sources` with the walked directory it moved to, as the files that were
/// under it prove ([`DirectoryProof`]). Resolved deepest first; when several
/// resolve to one place, only an outermost one holding all the others keeps it.
fn directories_by_moved_files<'p, 'a: 'p>(
    dir_sources: &[&'p str],
    vanished_files: &[&'p LedgerNode],
    moved_files: &HashMap<&'p str, &'p str>,
    found: &[&'a scanner::ScanRow],
) -> Vec<(String, &'a scanner::ScanRow)> {
    if dir_sources.is_empty() {
        return Vec::new();
    }
    let vanished_dirs: HashSet<&str> = dir_sources.iter().copied().collect();
    let walked = WalkedPlaces::new(found);
    let mut files_under: HashMap<&'p str, Vec<&'p LedgerNode>> = HashMap::new();
    for &node in vanished_files {
        for dir in ancestors(&node.relative_path).filter(|dir| vanished_dirs.contains(dir)) {
            files_under.entry(dir).or_default().push(node);
        }
    }
    let mut deepest_first: Vec<&'p str> = files_under.keys().copied().collect();
    deepest_first.sort_by(|a, b| depth(b).cmp(&depth(a)).then_with(|| a.cmp(b)));
    let mut resolved: HashMap<&'p str, MovedDirectory<'p>> = HashMap::new();
    for dir in deepest_first {
        let proof = DirectoryProof {
            dir,
            files: &files_under[dir],
            moved_files,
            walked: &walked,
            resolved: &resolved,
        };
        if let Some(moved) = proof.destination() {
            resolved.insert(dir, moved);
        }
    }
    let mut by_place: HashMap<&'p str, Vec<&'p str>> = HashMap::new();
    for (&dir, moved) in &resolved {
        by_place.entry(moved.to).or_default().push(dir);
    }
    by_place
        .into_iter()
        .filter_map(|(place, mut dirs)| {
            dirs.sort_by_key(|dir| depth(dir));
            let (&outermost, rest) = dirs.split_first()?;
            rest.iter()
                .all(|dir| is_strictly_under(dir, outermost))
                .then(|| (outermost.to_owned(), walked.dirs[place]))
        })
        .collect()
}

/// The untracked nodes a walk found, as the directory pairing reads them.
struct WalkedPlaces<'p, 'a> {
    /// The directories, by path.
    dirs: HashMap<&'p str, &'a scanner::ScanRow>,
    /// The files whose bytes identify them: their hash, by path.
    files: HashMap<&'p str, &'p str>,
    /// For a path under a directory and the bytes a file there holds, every
    /// such directory: `(suffix, hash)` found at `<dir>/<suffix>`.
    by_suffix: HashMap<(&'p str, &'p str), Vec<&'p str>>,
}

impl<'p, 'a: 'p> WalkedPlaces<'p, 'a> {
    fn new(found: &[&'a scanner::ScanRow]) -> Self {
        let dirs: HashMap<&'p str, &'a scanner::ScanRow> = found
            .iter()
            .filter(|r| r.is_directory)
            .map(|&r| (r.relative_path.as_str(), r))
            .collect();
        let files: HashMap<&'p str, &'p str> = found
            .iter()
            .filter(|r| !r.is_directory && identifies(&r.file_hash))
            .map(|&r| (r.relative_path.as_str(), r.file_hash.as_str()))
            .collect();
        let mut by_suffix: HashMap<(&'p str, &'p str), Vec<&'p str>> = HashMap::new();
        for (&path, &file_hash) in &files {
            for dir in ancestors(path).filter(|dir| dirs.contains_key(dir)) {
                by_suffix
                    .entry((&path[dir.len() + 1..], file_hash))
                    .or_default()
                    .push(dir);
            }
        }
        Self {
            dirs,
            files,
            by_suffix,
        }
    }
}

/// Where a vanished directory went, and which of its files were found there.
struct MovedDirectory<'p> {
    to: &'p str,
    found: HashSet<&'p str>,
}

/// What the files that were under one vanished directory `dir` say about
/// where it went. Each found file votes for the walked directories it stands
/// under at the same suffix; `dir` moved to the top-voted one when more than
/// half of its files are found there and it is neither above nor below `dir`.
struct DirectoryProof<'r, 'p, 'a> {
    dir: &'p str,
    /// Its files whose absence the walk proved and whose bytes identify them.
    files: &'r [&'p LedgerNode],
    moved_files: &'r HashMap<&'p str, &'p str>,
    walked: &'r WalkedPlaces<'p, 'a>,
    /// The deeper directories already resolved.
    resolved: &'r HashMap<&'p str, MovedDirectory<'p>>,
}

impl<'p> DirectoryProof<'_, 'p, '_> {
    /// Where the directory moved, or `None` when its files do not prove it.
    fn destination(&self) -> Option<MovedDirectory<'p>> {
        let mut votes: HashMap<&'p str, usize> = HashMap::new();
        for &file in self.files {
            let mut places = self.places_voted_by(file);
            places.sort_unstable();
            places.dedup();
            for place in places {
                *votes.entry(place).or_default() += 1;
            }
        }
        let best = votes.values().copied().max()?;
        let mut top = votes.into_iter().filter(|&(_, n)| n == best);
        let (to, _) = top.next()?;
        if top.next().is_some()
            || to == self.dir
            || is_strictly_under(to, self.dir)
            || is_strictly_under(self.dir, to)
        {
            return None;
        }
        let found: HashSet<&'p str> = self
            .files
            .iter()
            .copied()
            .filter(|file| self.found_under(file, to))
            .map(|file| file.relative_path.as_str())
            .collect();
        (found.len() * 2 > self.files.len()).then_some(MovedDirectory { to, found })
    }

    /// The path `file` had under the directory.
    fn suffix(&self, file: &'p LedgerNode) -> &'p str {
        &file.relative_path[self.dir.len() + 1..]
    }

    /// Every walked directory `file` votes for, possibly twice.
    fn places_voted_by(&self, file: &'p LedgerNode) -> Vec<&'p str> {
        let path = file.relative_path.as_str();
        let suffix = self.suffix(file);
        let mut places = Vec::new();
        if let Some(place) = self
            .moved_files
            .get(path)
            .and_then(|to| to.strip_suffix(suffix))
            .and_then(|prefix| prefix.strip_suffix('/'))
            .filter(|place| self.walked.dirs.contains_key(place))
        {
            places.push(place);
        }
        if let Some(holding) = self
            .walked
            .by_suffix
            .get(&(suffix, file.file_hash.as_str()))
        {
            places.extend(holding.iter().copied());
        }
        if let Some((child, _)) = suffix.split_once('/')
            && let Some(moved) = self.resolved.get(&path[..self.dir.len() + 1 + child.len()])
            && moved.found.contains(path)
            && let Some((parent, _)) = moved.to.rsplit_once('/')
            && self.walked.dirs.contains_key(parent)
        {
            places.push(parent);
        }
        places
    }

    /// Whether `file` is found under the walked directory `place`.
    fn found_under(&self, file: &'p LedgerNode, place: &str) -> bool {
        let path = file.relative_path.as_str();
        self.moved_files
            .get(path)
            .is_some_and(|to| is_strictly_under(to, place))
            || self
                .walked
                .files
                .get(format!("{place}/{}", self.suffix(file)).as_str())
                == Some(&file.file_hash.as_str())
            || ancestors(path)
                .filter(|dir| is_strictly_under(dir, self.dir))
                .any(|dir| {
                    self.resolved.get(dir).is_some_and(|moved| {
                        is_strictly_under(moved.to, place) && moved.found.contains(path)
                    })
                })
    }
}

/// How many directories deep `path` is.
fn depth(path: &str) -> usize {
    path.matches('/').count()
}

/// Every proper ancestor directory of `path`, outermost first.
fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(i, _)| &path[..i])
}

/// Whether `path` is a descendant of `ancestor`, not `ancestor` itself.
fn is_strictly_under(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// The deletion diff for one folder: tombstone, or drop if never announced,
/// every tracked row absent from `on_disk`, which must come from the walk that
/// pruned with `ignorer`. It first re-checks [`root_health`] and returns
/// [`DeletionDiff::held`] on failure, spares the walk's blind spots, and decides
/// each candidate inside the writer ([`DbHandle::delete_watched_if_vanished`]),
/// deferring one while `busy`. Call it only under a [`crate::sync::WorkClaim`]
/// or in the boot folder pass, since the re-check may create the marker.
///
/// # Errors
///
/// [`ScanError::Persist`] when a ledger read or write fails.
pub async fn detect_deletions(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    on_disk: &HashSet<String>,
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
    busy: &BusyProbe,
) -> Result<DeletionDiff, ScanError> {
    // The post-walk health re-check: the root must still be the folder's own.
    if let Err(problem) = root_health(db, folder_id, root).await {
        tracing::warn!(
            folder = %folder_id,
            path = %root.display(),
            reason = %problem,
            "deletion diff: the folder root became unhealthy during the walk; nothing tombstoned"
        );
        return Ok(DeletionDiff {
            held: Some(problem),
            ..DeletionDiff::default()
        });
    }
    // A walk that saw nothing of the folder holds it like an unreadable root.
    if blind.covers_root() {
        tracing::warn!(
            folder = %folder_id,
            path = %root.display(),
            "deletion diff: the walk could not see the folder; nothing tombstoned and the folder is held"
        );
        return Ok(DeletionDiff {
            held: Some(RootProblem::Unreadable),
            ..DeletionDiff::default()
        });
    }
    let tracked = db
        .list_in_folder(folder_id.to_owned())
        .await
        .map_err(ScanError::Persist)?;
    let vanished = vanished_paths(&tracked, on_disk, blind, ignorer);
    if vanished.spared > 0 {
        tracing::warn!(
            folder = %folder_id,
            unreadable_dirs = blind.dirs(),
            unreadable_entries = blind.entries(),
            rows_spared = vanished.spared,
            "deletion diff: part of the folder was unreadable; deletions deferred there"
        );
    }
    let mut diff = DeletionDiff {
        spared: vanished.spared,
        ..DeletionDiff::default()
    };
    let mut deleted = Vec::new();
    for rel in vanished.paths {
        let root = root.to_path_buf();
        let probe = rel.clone();
        let candidate_busy = busy.clone();
        let deferred = Arc::new(AtomicBool::new(false));
        let deferred_here = Arc::clone(&deferred);
        let tombstoned = db
            .delete_watched_if_vanished(folder_id.to_owned(), rel.clone(), move || {
                if present_for_walk(&root, &probe) {
                    return true;
                }
                let busy = candidate_busy.defers([probe.as_str()]);
                deferred_here.store(busy, Ordering::Relaxed);
                busy
            })
            .await
            .map_err(ScanError::Persist)?;
        if let Some(is_directory) = tombstoned {
            diff.deleted += 1;
            deleted.push((rel, is_directory));
        } else if deferred.load(Ordering::Relaxed) {
            diff.busy += 1;
            tracing::debug!(folder = %folder_id, path = %rel, "deletion diff: one of the engine's writes is in flight at the candidate; deferred");
        } else {
            tracing::debug!(folder = %folder_id, path = %rel, "deletion diff: candidate landed or changed since the walk; not vanished");
        }
    }
    diff.changes = deletion_changes(&deleted);
    Ok(diff)
}

/// The Activity changes of a walk's moves: a node that moved along with a
/// directory that also moved is part of that one change.
fn moved_changes(moves: Vec<ScanChange>) -> Vec<ScanChange> {
    let directories: Vec<(String, String)> = moves
        .iter()
        .filter(|m| m.is_directory)
        .map(|m| (format!("{}/", m.old_path), format!("{}/", m.relative_path)))
        .collect();
    moves
        .into_iter()
        .filter(|m| {
            !directories.iter().any(|(from, to)| {
                m.old_path
                    .strip_prefix(from.as_str())
                    .is_some_and(|rest| m.relative_path.strip_prefix(to.as_str()) == Some(rest))
            })
        })
        .collect()
}

/// The Activity changes of the paths a diff tombstoned (`deleted`, each with
/// whether it is a directory). A path under another deleted directory is left out.
fn deletion_changes(deleted: &[(String, bool)]) -> Vec<ScanChange> {
    let directories: HashSet<&str> = deleted
        .iter()
        .filter(|(_, is_directory)| *is_directory)
        .map(|(path, _)| path.as_str())
        .collect();
    deleted
        .iter()
        .filter(|(path, _)| {
            !path
                .match_indices('/')
                .any(|(end, _)| directories.contains(&path[..end]))
        })
        .map(|(path, is_directory)| ScanChange::deleted(path.clone(), *is_directory))
        .collect()
}

/// What one deletion diff ([`detect_deletions`]) did.
#[derive(Debug, Default, Clone)]
pub struct DeletionDiff {
    /// Rows tombstoned (or dropped, never having been announced) by this
    /// diff; a tombstone a walk before it wrote is not counted again.
    pub deleted: u64,
    /// Rows absent from the walk that were not nominated because the walk
    /// could not see their path ([`scanner::BlindSpots`]).
    pub spared: u64,
    /// Rows absent from disk that were not tombstoned because one of the
    /// engine's writes was in flight at their path ([`BusyProbe`]).
    pub busy: u64,
    /// Set when the post-walk [`root_health`] re-check failed: nothing was
    /// nominated, and the caller must report the problem
    /// ([`crate::sync::SyncEngine::report_root_problem`]).
    pub held: Option<RootProblem>,
    /// One Activity change per deleted path ([`deletion_changes`]).
    pub changes: Vec<ScanChange>,
}

/// Whether `rel` would appear in a walk of `root` right now: present under its
/// exact casing and not a symlink. Costs one `lstat` plus one `read_dir` per
/// path component.
pub(crate) fn present_for_walk(root: &Path, rel: &str) -> bool {
    crate::sync::exists_case_exact(root, rel)
        && std::fs::symlink_metadata(root.join(crate::sync::rel_to_native(rel)))
            .is_ok_and(|m| !m.file_type().is_symlink())
}

/// The check each write made from a walk passes inside the writer, right
/// before it writes the walk's reading of a path: the boot walk's batch
/// ([`DbHandle::scan_upsert_batch`]) and the rescan's per-row upserts
/// ([`tracked_files::upsert_rescanned`]). Answers [`WalkedPath::Changed`] when
/// the node differs from the walk's reading, then [`WalkedPath::Busy`] when an
/// engine write is in flight there. Directory listings are cached per pass.
#[derive(Clone)]
pub(crate) struct WalkCheck {
    root: Arc<Path>,
    busy: BusyProbe,
    listings: Arc<Mutex<HashMap<PathBuf, HashSet<std::ffi::OsString>>>>,
}

impl WalkCheck {
    pub(crate) fn new(root: &Path, busy: &BusyProbe) -> Self {
        Self {
            root: Arc::from(root),
            busy: busy.clone(),
            listings: Arc::default(),
        }
    }

    /// The check of `row`, for the writer to call with whether the ledger
    /// tracks its path.
    pub(crate) fn row(
        &self,
        row: &scanner::ScanRow,
    ) -> impl FnOnce(bool) -> WalkedPath + Send + 'static {
        let check = self.clone();
        let rel = row.relative_path.clone();
        let read = if row.is_directory {
            DiskState::Directory
        } else {
            DiskState::File {
                len: u64::try_from(row.file_size).unwrap_or(0),
                mtime: row.mtime_nanos,
            }
        };
        move |tracked| check.path(&rel, read, tracked)
    }

    fn path(&self, rel: &str, read: DiskState, tracked: bool) -> WalkedPath {
        let now = DiskState::of(&self.root.join(crate::sync::rel_to_native(rel)));
        if now != read || (!tracked && !self.spelled_as_walked(rel)) {
            WalkedPath::Changed
        } else if self.busy.defers([rel]) {
            WalkedPath::Busy
        } else {
            WalkedPath::AsWalked
        }
    }

    /// Whether every component of `rel` is an entry of its parent's listing
    /// under exactly that spelling.
    fn spelled_as_walked(&self, rel: &str) -> bool {
        let mut listings = self.listings.lock().unwrap_or_else(PoisonError::into_inner);
        let mut dir = self.root.to_path_buf();
        for component in rel.split('/') {
            if !listings.contains_key(&dir) {
                // A listing that fails is not kept: the next path under the
                // directory reads it again.
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    return false;
                };
                let names = entries
                    .filter_map(|e| e.ok().map(|e| e.file_name()))
                    .collect();
                listings.insert(dir.clone(), names);
            }
            if !listings[&dir].contains(std::ffi::OsStr::new(component)) {
                return false;
            }
            dir.push(component);
        }
        true
    }
}

/// The pure set-diff: the paths of tracked rows absent from `on_disk` whose
/// status says the file was on disk
/// ([`FileStatus::counts_as_local_deletion_when_absent`](syncden_ipc_contract::files::FileStatus::counts_as_local_deletion_when_absent))
/// and that `ignorer` does not skip. Rows under a `blind` spot are counted as
/// [`VanishedRows::spared`] instead.
#[must_use]
pub fn vanished_paths(
    tracked: &[LocalRow],
    on_disk: &HashSet<String>,
    blind: &scanner::BlindSpots,
    ignorer: &Ignorer,
) -> VanishedRows {
    let mut out = VanishedRows::default();
    for row in tracked {
        if on_disk.contains(&row.relative_path)
            || !row.status.counts_as_local_deletion_when_absent()
            || ignorer.is_ignored_path(&row.relative_path, row.is_directory)
        {
            continue;
        }
        if blind.covers(&row.relative_path) {
            out.spared += 1;
            continue;
        }
        out.paths.push(row.relative_path.clone());
    }
    out
}

/// The pure set-diff's answer: the rows to decide inside the writer, and how
/// many the walk's blind spots spared.
#[derive(Debug, Default)]
pub struct VanishedRows {
    /// Absent, materialized, non-ignored rows the walk could see: the
    /// candidates [`detect_deletions`] re-probes and tombstones.
    pub paths: Vec<String>,
    /// Rows the walk could not see the path of, so their absence is no evidence
    /// of a delete.
    pub spared: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncden_ipc_contract::activity::FileEventType;
    use syncden_ipc_contract::files::FileStatus;

    fn local(rel: &str) -> LocalRow {
        local_with(rel, FileStatus::Synced)
    }

    fn local_with(rel: &str, status: FileStatus) -> LocalRow {
        LocalRow {
            file_identity_id: format!("id-{rel}"),
            relative_path: rel.to_owned(),
            remote_hash: "h".to_owned(),
            remote_seq: 0,
            status,
            next_retry_at: 0,
            is_directory: false,
            old_path: String::new(),
        }
    }

    /// An ignorer that matches nothing (the default for the status-gate tests).
    fn no_ignore() -> Ignorer {
        Ignorer::new(&[])
    }

    /// A walk that saw the whole folder: the default for every test that is
    /// not about the blind-spot gate.
    fn no_blind() -> scanner::BlindSpots {
        scanner::BlindSpots::default()
    }

    /// A walk with the given directories unlistable and entries unclassifiable.
    fn blind(dirs: &[&str], entries: &[&str]) -> scanner::BlindSpots {
        let mut b = scanner::BlindSpots::default();
        for d in dirs {
            b.add_dir((*d).to_owned());
        }
        for e in entries {
            b.add_entry((*e).to_owned());
        }
        b
    }

    #[test]
    fn vanished_paths_returns_only_tracked_rows_absent_from_disk() {
        let tracked = [local("a.txt"), local("sub/b.txt"), local("old_dir/c.txt")];
        let on_disk: HashSet<String> = [
            "a.txt".to_owned(),
            "sub/b.txt".to_owned(),
            "new_dir/c.txt".to_owned(),
        ]
        .into_iter()
        .collect();
        let vanished = vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore());
        assert_eq!(vanished.paths, vec!["old_dir/c.txt".to_owned()]);
        assert_eq!(vanished.spared, 0);
    }

    #[test]
    fn vanished_paths_empty_when_all_present() {
        let tracked = [local("a.txt"), local("b.txt")];
        let on_disk: HashSet<String> = ["a.txt".to_owned(), "b.txt".to_owned()]
            .into_iter()
            .collect();
        assert!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore())
                .paths
                .is_empty()
        );
    }

    #[test]
    fn vanished_paths_all_when_disk_empty() {
        let tracked = [local("a.txt"), local("b.txt")];
        let on_disk: HashSet<String> = HashSet::new();
        let mut v = vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore()).paths;
        v.sort();
        assert_eq!(v, vec!["a.txt".to_owned(), "b.txt".to_owned()]);
    }

    #[test]
    fn vanished_paths_excludes_download_side_states() {
        // A row mid-download or after a failed one has no bytes at its path
        // yet, so its absence is not a deletion.
        let tracked = [
            local_with("dl.txt", FileStatus::Downloading),
            local_with("err_dl.txt", FileStatus::ErrorDownload),
        ];
        let on_disk: HashSet<String> = HashSet::new();
        assert!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore())
                .paths
                .is_empty(),
            "download-side rows must never be treated as local deletions"
        );
    }

    #[test]
    fn vanished_paths_excludes_error_save() {
        // `ErrorSave` marks a status that could not be read: never tombstone it.
        let tracked = [local_with("corrupt.txt", FileStatus::ErrorSave)];
        let on_disk: HashSet<String> = HashSet::new();
        assert!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore())
                .paths
                .is_empty()
        );
    }

    #[test]
    fn vanished_paths_includes_all_materialized_states() {
        // Every status implying the file once existed on disk: its absence is
        // a local delete to propagate.
        let tracked = [
            local_with("synced.txt", FileStatus::Synced),
            local_with("pending.txt", FileStatus::Pending),
            local_with("uploading.txt", FileStatus::Uploading),
            local_with("err_up.txt", FileStatus::ErrorUpload),
            local_with("pend_del.txt", FileStatus::PendingDelete),
        ];
        let on_disk: HashSet<String> = HashSet::new();
        let mut v = vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore()).paths;
        v.sort();
        assert_eq!(
            v,
            vec![
                "err_up.txt".to_owned(),
                "pend_del.txt".to_owned(),
                "pending.txt".to_owned(),
                "synced.txt".to_owned(),
                "uploading.txt".to_owned(),
            ]
        );
    }

    /// The root's own `read_dir` failed: the walk saw nothing, so nothing may
    /// be read as deleted.
    #[test]
    fn vanished_paths_spares_everything_when_the_root_was_unreadable() {
        let tracked = [local("a.txt"), local("sub/b.txt"), local("sub/deep/c.txt")];
        let on_disk: HashSet<String> = HashSet::new();
        let v = vanished_paths(&tracked, &on_disk, &blind(&[""], &[]), &no_ignore());
        assert!(
            v.paths.is_empty(),
            "an unreadable root is not a mass deletion"
        );
        assert_eq!(v.spared, 3, "every row is deferred, and the count says so");
    }

    /// One subtree's `read_dir` failed: the diff narrows to what the walk
    /// could look at.
    #[test]
    fn vanished_paths_spares_only_the_rows_under_an_unreadable_subtree() {
        let tracked = [
            local("a.txt"),
            local("sub"),
            local("sub/b.txt"),
            local("sub/deep/c.txt"),
            local("subtle.txt"),
        ];
        let on_disk: HashSet<String> = HashSet::new();
        let mut v = vanished_paths(&tracked, &on_disk, &blind(&["sub"], &[]), &no_ignore());
        v.paths.sort();
        assert_eq!(
            v.paths,
            vec!["a.txt".to_owned(), "subtle.txt".to_owned()],
            "the unreadable prefix is a path prefix, not a string prefix: `subtle.txt` is outside it"
        );
        assert_eq!(v.spared, 3, "`sub`, `sub/b.txt` and `sub/deep/c.txt`");
    }

    /// An entry the listing named but the walk could not classify exists, so
    /// its absence from the walk is no deletion.
    #[test]
    fn vanished_paths_spares_an_entry_the_walk_could_not_classify() {
        let tracked = [local("odd.bin"), local("plain.txt")];
        let on_disk: HashSet<String> = HashSet::new();
        let v = vanished_paths(&tracked, &on_disk, &blind(&[], &["odd.bin"]), &no_ignore());
        assert_eq!(v.paths, vec!["plain.txt".to_owned()]);
        assert_eq!(v.spared, 1);
    }

    /// A hash failure is not a blind spot: the row is nominated, and
    /// `present_for_walk` spares it inside the writer.
    #[test]
    fn vanished_paths_derives_deletions_when_only_a_hash_failed() {
        let tracked = [local("locked.txt"), local("gone.txt")];
        let on_disk: HashSet<String> = HashSet::new();
        let mut v = vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore());
        v.paths.sort();
        assert_eq!(
            v.paths,
            vec!["gone.txt".to_owned(), "locked.txt".to_owned()]
        );
        assert_eq!(v.spared, 0);
    }

    #[test]
    fn vanished_paths_excludes_ignorer_matched_paths() {
        // A synced row whose path is now ignored is absent from the walk but
        // never tombstoned; a non-ignored vanished sibling still is.
        let tracked = [local("secret.txt"), local("keep_deleted.txt")];
        let on_disk: HashSet<String> = HashSet::new(); // both absent from the walk
        let ignorer = Ignorer::new(&["secret.txt"]);
        assert_eq!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &ignorer).paths,
            vec!["keep_deleted.txt".to_owned()],
            "an ignored path must be excluded; a genuinely-deleted non-ignored path still tombstones"
        );
    }

    #[test]
    fn vanished_paths_excludes_file_under_ignored_directory() {
        // `build/` is dir-only, but the walk prunes the whole subtree, so
        // `build/out.o` must be excluded too.
        let tracked = [local("build/out.o")];
        let on_disk: HashSet<String> = HashSet::new();
        let ignorer = Ignorer::new(&["build/"]);
        assert!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &ignorer)
                .paths
                .is_empty(),
            "a file under an ignored directory must not be treated as a deletion"
        );
    }

    /// A save `!*.sav` brings back under a directory `*` skips is walked, so
    /// its absence is a delete like any other.
    #[test]
    fn vanished_paths_keeps_files_reincluded_by_negation() {
        let tracked = [local("Pokemon/black.sav"), local("Pokemon/black.nds")];
        let on_disk: HashSet<String> = HashSet::new();
        let ignorer = Ignorer::new(&["*", "!*.sav"]);
        assert_eq!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &ignorer).paths,
            vec!["Pokemon/black.sav".to_owned()]
        );
    }

    #[test]
    fn vanished_paths_mixed_excludes_only_download_side() {
        // Synced files vanished beside an in-flight download row: only the
        // synced absences are tombstone candidates.
        let tracked = [
            local_with("kept_on_disk.txt", FileStatus::Synced),
            local_with("deleted.txt", FileStatus::Synced),
            local_with("file_07.txt", FileStatus::ErrorDownload),
        ];
        let on_disk: HashSet<String> = ["kept_on_disk.txt".to_owned()].into_iter().collect();
        assert_eq!(
            vanished_paths(&tracked, &on_disk, &no_blind(), &no_ignore()).paths,
            vec!["deleted.txt".to_owned()]
        );
    }

    /// A unique temp dir.
    fn tempdir(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "syncden-scan-test-{tag}-{}-{}-{seq}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[tokio::test]
    async fn detect_deletions_keeps_a_row_whose_file_landed_after_the_walk() {
        let root = tempdir("root");
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        db.scan_upsert_batch_at_rest(
            "main".to_owned(),
            vec![crate::scan::scanner::ScanRow {
                relative_path: "late.txt".to_owned(),
                file_hash: "h".to_owned(),
                file_size: 1,
                mtime_nanos: 1,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            }],
        )
        .await
        .unwrap();
        // The walk ran before the file existed; the file lands before the diff
        // reads the ledger.
        std::fs::write(root.join("late.txt"), b"x").unwrap();
        let empty_walk = HashSet::new();
        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &empty_walk,
            &no_blind(),
            &no_ignore(),
            &BusyProbe::idle(),
        )
        .await
        .unwrap();
        assert_eq!(
            diff.deleted, 0,
            "a path present at tombstone time is not vanished"
        );
        assert_eq!(diff.held, None, "the root was healthy after the walk");
        // Once it is really gone, the same stale walk tombstones it.
        std::fs::remove_file(root.join("late.txt")).unwrap();
        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &empty_walk,
            &no_blind(),
            &no_ignore(),
            &BusyProbe::idle(),
        )
        .await
        .unwrap();
        assert_eq!(diff.deleted, 1);
    }

    #[tokio::test]
    async fn detect_deletions_defers_a_row_whose_path_an_engine_write_holds() {
        // A peer's rename applied here moved the node away and has not
        // committed the row's new path yet: the absence is the engine's.
        let root = tempdir("root");
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        db.scan_upsert_batch_at_rest("main".to_owned(), vec![walked_file("moving.txt")])
            .await
            .unwrap();
        let writes = Arc::new(crate::sync::OwnWrites::default());
        let busy = BusyProbe::of(Arc::clone(&writes), "main");
        let moving = writes.begin("main", "moving.txt", DiskState::Absent);
        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &HashSet::new(),
            &no_blind(),
            &no_ignore(),
            &busy,
        )
        .await
        .unwrap();
        assert_eq!(diff.deleted, 0);
        assert_eq!(diff.busy, 1);
        assert_eq!(busy.deferred(), ["moving.txt"], "left for the follow-up");
        drop(moving);
        let next_walk = BusyProbe::of(Arc::clone(&writes), "main");
        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &HashSet::new(),
            &no_blind(),
            &no_ignore(),
            &next_walk,
        )
        .await
        .unwrap();
        assert_eq!(
            diff.deleted, 1,
            "once the write is done, the absence is a delete"
        );
    }

    fn walked_file(rel: &str) -> scanner::ScanRow {
        scanner::ScanRow {
            relative_path: rel.to_owned(),
            file_hash: "h".to_owned(),
            file_size: 1,
            mtime_nanos: 1,
            is_directory: false,
            file_id: None,
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// The row a walk of `root` reads at `rel` now.
    fn walk_now(root: &Path, rel: &str) -> scanner::ScanRow {
        let meta = std::fs::metadata(root.join(rel)).unwrap();
        scanner::ScanRow {
            file_size: i64::try_from(meta.len()).unwrap(),
            mtime_nanos: crate::db::time::system_time_to_nanos(meta.modified().unwrap()),
            ..walked_file(rel)
        }
    }

    #[test]
    fn a_walked_move_whose_node_is_back_at_its_source_is_refused() {
        let root = tempdir("move");
        std::fs::write(root.join("draft.txt"), b"hello").unwrap();
        let touched = vec!["draft.txt".to_owned(), "final.txt".to_owned()];
        assert!(move_refused(
            &root,
            "draft.txt",
            &BusyProbe::idle(),
            touched
        )());
    }

    #[test]
    fn a_walked_move_touching_an_engine_write_is_refused() {
        // A peer's rename applied here: the walk saw the node at its new
        // path before the engine committed the row there.
        let root = tempdir("move");
        let writes = Arc::new(crate::sync::OwnWrites::default());
        let busy = BusyProbe::of(Arc::clone(&writes), "main");
        let _applying = writes.begin("main", "final.txt", DiskState::Absent);
        let touched = vec!["draft.txt".to_owned(), "final.txt".to_owned()];
        assert!(move_refused(&root, "draft.txt", &busy, touched)());
        assert_eq!(
            busy.deferred(),
            ["draft.txt", "final.txt"],
            "neither end of the move is written from the walk"
        );
    }

    #[test]
    fn a_walked_move_nothing_else_touches_is_made() {
        let root = tempdir("move");
        let writes = Arc::new(crate::sync::OwnWrites::default());
        let busy = BusyProbe::of(Arc::clone(&writes), "main");
        let _elsewhere = writes.begin("main", "other.txt", DiskState::Absent);
        let touched = vec!["draft.txt".to_owned(), "final.txt".to_owned()];
        assert!(!move_refused(&root, "draft.txt", &busy, touched)());
        assert!(busy.deferred().is_empty());
    }

    #[test]
    fn a_path_holding_what_the_walk_read_is_as_walked() {
        let root = tempdir("walked");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let check = WalkCheck::new(&root, &BusyProbe::idle()).row(&walk_now(&root, "a.txt"));
        assert_eq!(check(false), WalkedPath::AsWalked);
    }

    #[test]
    fn a_path_saved_over_since_the_walk_is_changed() {
        let root = tempdir("walked");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let read = walk_now(&root, "a.txt");
        std::fs::write(root.join("a.txt"), b"hello, again").unwrap();
        assert_eq!(
            WalkCheck::new(&root, &BusyProbe::idle()).row(&read)(true),
            WalkedPath::Changed
        );
    }

    #[test]
    fn a_path_emptied_since_the_walk_is_changed() {
        let root = tempdir("walked");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let read = walk_now(&root, "a.txt");
        std::fs::remove_file(root.join("a.txt")).unwrap();
        assert_eq!(
            WalkCheck::new(&root, &BusyProbe::idle()).row(&read)(true),
            WalkedPath::Changed
        );
    }

    #[test]
    fn an_untracked_path_the_disk_spells_otherwise_is_changed() {
        // A recase landed since the walk: on a case-insensitive volume the
        // old spelling still stats as the file, and must not mint a row.
        let root = tempdir("walked");
        std::fs::write(root.join("Report.txt"), b"hello").unwrap();
        let read = scanner::ScanRow {
            relative_path: "report.txt".to_owned(),
            ..walk_now(&root, "Report.txt")
        };
        assert_eq!(
            WalkCheck::new(&root, &BusyProbe::idle()).row(&read)(false),
            WalkedPath::Changed
        );
    }

    #[test]
    fn a_path_under_an_engine_write_is_busy() {
        let root = tempdir("walked");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let writes = Arc::new(crate::sync::OwnWrites::default());
        let busy = BusyProbe::of(Arc::clone(&writes), "main");
        let _landing = writes.begin("main", "a.txt", DiskState::Absent);
        assert_eq!(
            WalkCheck::new(&root, &busy).row(&walk_now(&root, "a.txt"))(true),
            WalkedPath::Busy
        );
        assert_eq!(busy.deferred(), ["a.txt"]);
    }

    /// The root goes away between the walk and the diff: nothing is
    /// nominated, the problem comes back for the caller, and the row the
    /// truncated walk did not reach keeps its status.
    #[tokio::test]
    async fn detect_deletions_nominates_nothing_when_the_root_vanished_after_the_walk() {
        let root = tempdir("vanishing_root");
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        track_synced_file(&db, "main").await;
        // A walk that saw the file, so only the health re-check can spare it.
        let seen: HashSet<String> = HashSet::new();
        std::fs::remove_dir_all(&root).unwrap();

        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &seen,
            &no_blind(),
            &no_ignore(),
            &BusyProbe::idle(),
        )
        .await
        .unwrap();
        assert_eq!(
            diff.held,
            Some(RootProblem::Missing),
            "the diff answers the problem for the caller to report"
        );
        assert_eq!(diff.deleted, 0, "no row was nominated at all");
        let rows = db.list_in_folder("main".to_owned()).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].status,
            syncden_ipc_contract::files::FileStatus::Synced,
            "the announced row is untouched: no tombstone to announce"
        );
    }

    /// The same diff with the root back derives the deletion, so the test above
    /// proves the gate and not merely an empty ledger.
    #[tokio::test]
    async fn detect_deletions_derives_the_deletion_once_the_root_is_back() {
        let root = tempdir("returning_root");
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        track_synced_file(&db, "main").await;
        // The root is there and marked (the health check confirms a populated
        // root), but `kept.txt` is genuinely gone.
        marker::create(&root).unwrap();
        let seen: HashSet<String> = HashSet::new();

        let diff = detect_deletions(
            &db,
            "main",
            &root,
            &seen,
            &no_blind(),
            &no_ignore(),
            &BusyProbe::idle(),
        )
        .await
        .unwrap();
        assert_eq!(diff.held, None);
        assert_eq!(diff.deleted, 1, "a real deletion still converges");
    }

    /// One synced (announced) file row for `folder`, so its absence would be
    /// a tombstone.
    async fn track_synced_file(db: &DbHandle, folder: &str) {
        db.scan_upsert_batch_at_rest(
            folder.to_owned(),
            vec![crate::scan::scanner::ScanRow {
                relative_path: "kept.txt".to_owned(),
                file_hash: "h".to_owned(),
                file_size: 1,
                mtime_nanos: 1,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            }],
        )
        .await
        .unwrap();
        let row = db
            .next_pending_batch(1, vec![folder.to_owned()])
            .await
            .unwrap()
            .remove(0);
        assert!(db.mark_uploading(row.id).await.unwrap());
        assert!(
            db.mark_synced_if_hash(
                row.id,
                "h".to_owned(),
                "h".to_owned(),
                crate::db::tracked_files::RemoteVersion::content(0, 0)
            )
            .await
            .unwrap()
        );
    }

    #[tokio::test]
    async fn root_health_confirms_content_and_holds_an_empty_root_without_its_marker() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("health");
        // A fresh empty root with nothing tracked is confirmed (first add):
        // the marker is created.
        assert_eq!(root_health(&db, "main", &root).await, Ok(()));
        assert!(marker::is_present(&root));

        // An emptied root that keeps its marker is healthy even with announced
        // files: that is a delete-all to propagate, not a missing volume.
        track_synced_file(&db, "main").await;
        assert_eq!(root_health(&db, "main", &root).await, Ok(()));

        // The marker gone from an empty root with announced files is held,
        // and the daemon does not create the marker there.
        std::fs::remove_file(marker::path(&root)).unwrap();
        assert_eq!(
            root_health(&db, "main", &root).await,
            Err(RootProblem::MarkerMissing)
        );
        assert!(!marker::is_present(&root));
        // Volume junk alone is not content: a mount point may carry it.
        std::fs::write(root.join(".DS_Store"), b"x").unwrap();
        assert_eq!(
            root_health(&db, "main", &root).await,
            Err(RootProblem::MarkerMissing)
        );
        assert!(!marker::is_present(&root));
        // Any real entry confirms the directory (a replaced root, or the user
        // adding a file): the marker is created there.
        std::fs::write(root.join("new.txt"), b"x").unwrap();
        assert_eq!(root_health(&db, "main", &root).await, Ok(()));
        assert!(marker::is_present(&root));

        // A marker recreated by hand, even as a directory, confirms an empty
        // root.
        std::fs::remove_file(root.join("new.txt")).unwrap();
        std::fs::remove_file(root.join(".DS_Store")).unwrap();
        std::fs::remove_file(marker::path(&root)).unwrap();
        assert_eq!(
            root_health(&db, "main", &root).await,
            Err(RootProblem::MarkerMissing)
        );
        std::fs::create_dir(marker::path(&root)).unwrap();
        assert_eq!(root_health(&db, "main", &root).await, Ok(()));
        std::fs::remove_dir(marker::path(&root)).unwrap();
        marker::create(&root).unwrap();

        let aside = tempdir("aside").join("moved");
        std::fs::rename(&root, &aside).unwrap();
        assert_eq!(
            root_health(&db, "main", &root).await,
            Err(RootProblem::Missing)
        );
        std::fs::write(&root, b"not a dir").unwrap();
        assert_eq!(
            root_health(&db, "main", &root).await,
            Err(RootProblem::NotADirectory)
        );
        std::fs::remove_file(&root).unwrap();
        std::fs::rename(&aside, &root).unwrap();
        assert_eq!(root_health(&db, "main", &root).await, Ok(()));
    }

    #[tokio::test]
    async fn a_never_announced_folder_may_be_empty() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        // Another folder's announced files do not count.
        track_synced_file(&db, "other").await;
        // A never-uploaded row is not protected: its absence is dropped, not
        // announced, so an empty root with only such rows is confirmed.
        let fresh = tempdir("fresh");
        db.scan_upsert_batch_at_rest(
            "fresh".to_owned(),
            vec![crate::scan::scanner::ScanRow {
                relative_path: "never.txt".to_owned(),
                file_hash: "n".to_owned(),
                file_size: 1,
                mtime_nanos: 1,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            }],
        )
        .await
        .unwrap();
        assert!(!db.has_announced_rows("fresh".to_owned()).await.unwrap());
        assert!(db.has_announced_rows("other".to_owned()).await.unwrap());
        assert_eq!(root_health(&db, "fresh", &fresh).await, Ok(()));
        assert!(marker::is_present(&fresh));
    }

    /// The boot walk's two halves over one folder: the upserts on the first
    /// pass, then the deletion diff once the file is gone.
    #[tokio::test]
    async fn scan_folder_tracks_what_is_there_then_tombstones_what_left() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("walk");
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        // The effective ignorer, so the marker the health re-check creates is
        // not walked in as a new file on the second pass.
        let ignorer = Ignorer::system_only();

        let first = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!(
            (first.scanned, first.new, first.deleted, first.superseded),
            (1, 1, 0, 0)
        );

        let again = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!(
            (again.new, again.modified, again.deleted, again.superseded),
            (0, 0, 0, 0),
            "an unchanged re-walk writes nothing"
        );

        std::fs::remove_file(root.join("a.txt")).unwrap();
        let gone = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!((gone.scanned, gone.deleted), (0, 1));
        assert!(
            marker::is_present(&root),
            "the diff's health re-check confirmed the root and left its marker"
        );
    }

    /// A root listing that leaves out the marker on the walk and on the walk
    /// at once after it tombstones nothing and holds the folder; one short
    /// listing is healed by the walk after it.
    #[tokio::test]
    async fn a_short_root_listing_tombstones_nothing_and_holds_the_folder() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("short");
        std::fs::write(root.join("kept.txt"), b"k").unwrap();
        marker::create(&root).unwrap();
        track_synced_file(&db, "main").await;
        let ignorer = Ignorer::system_only();

        scanner::short_listing::serve(&root, 2);
        let short = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!(short.deleted, 0);
        assert_eq!(short.held, Some(RootProblem::Unreadable));
        let tracked = db.list_in_folder("main".to_owned()).await.unwrap();
        assert!(tracked.iter().any(|row| row.relative_path == "kept.txt"));

        scanner::short_listing::serve(&root, 1);
        let healed = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!((healed.deleted, healed.held), (0, None));
        assert_eq!(
            healed.scanned, 1,
            "the walk after the short one read the folder"
        );
    }

    /// The first walk reads every file and records each one's stat; the next
    /// reads only the file whose stat moved. The files are dated an hour back
    /// and first walked once their change times are past the racy window.
    #[tokio::test]
    async fn a_second_scan_reads_only_the_file_that_changed() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("walk");
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_hours(1);
        for name in ["kept.txt", "edited.txt"] {
            std::fs::write(root.join(name), b"first").unwrap();
            std::fs::File::options()
                .write(true)
                .open(root.join(name))
                .unwrap()
                .set_modified(an_hour_ago)
                .unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(2_100)).await;
        let ignorer = Ignorer::system_only();

        let first = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!((first.scanned, first.hashed, first.reused), (2, 2, 0));

        std::fs::write(root.join("edited.txt"), b"other").unwrap();
        let again = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        assert_eq!((again.scanned, again.hashed, again.reused), (2, 1, 1));
        assert_eq!(
            again.modified, 1,
            "the same-size edit was read and recorded"
        );
    }

    /// A stop between the two renames of a recase leaves the node under a temp
    /// name the walk ignores. The next scan puts it back at its old name,
    /// which the ledger still holds, instead of reading it as deleted.
    #[tokio::test]
    async fn a_node_a_stop_left_under_a_recase_temp_name_is_put_back() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("recase");
        std::fs::write(root.join("readme.txt"), b"read me").unwrap();
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        std::fs::rename(
            root.join("readme.txt"),
            root.join(".syncden-recase.0123abcd.readme.txt.tmp"),
        )
        .unwrap();
        let again = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!((again.scanned, again.new, again.deleted), (1, 0, 0));
        assert_eq!(std::fs::read(root.join("readme.txt")).unwrap(), b"read me");
    }

    fn id(number: u64, birth_ns: i64) -> file_id::FileId {
        file_id::FileId::from_stored(number.to_be_bytes().to_vec(), Some(birth_ns))
    }

    fn node(rel: &str, is_directory: bool, status: FileStatus, id: file_id::FileId) -> LedgerNode {
        LedgerNode {
            relative_path: rel.to_owned(),
            file_hash: String::new(),
            is_directory,
            status,
            file_id: Some(id),
            remote_seq: 1,
        }
    }

    fn walked(rel: &str, is_directory: bool, id: file_id::FileId) -> scanner::ScanRow {
        scanner::ScanRow {
            relative_path: rel.to_owned(),
            file_hash: String::new(),
            file_size: 0,
            mtime_nanos: 0,
            is_directory,
            file_id: Some(id),
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// The pairs [`moves_by_file_id`] makes, as `(from, to)`.
    fn moves(
        tracked: &[LedgerNode],
        rows: &[scanner::ScanRow],
        blind: &scanner::BlindSpots,
    ) -> Vec<(String, String)> {
        moves_by_file_id(tracked, rows, blind, &no_ignore())
            .into_iter()
            .map(|(from, row)| (from, row.relative_path.clone()))
            .collect()
    }

    #[test]
    fn a_vanished_row_pairs_with_the_new_path_holding_its_node() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("todo.txt", false, FileStatus::Pending, id(2, 20)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("done.txt", false, id(2, 20)),
        ];
        assert_eq!(
            moves(&tracked, &rows, &no_blind()),
            vec![
                ("docs".to_owned(), "papers".to_owned()),
                ("todo.txt".to_owned(), "done.txt".to_owned())
            ]
        );
    }

    /// Every name of a hard-linked file records the one ID, so a name made
    /// beside a name still on disk pairs nothing, a link made before the old
    /// name was unlinked (how some tools move) is that name moved, and two
    /// new names of one vanished row are an answer the walk cannot give.
    #[test]
    fn a_hard_link_pairs_only_with_the_one_name_that_vanished() {
        let kept = [node("a.txt", false, FileStatus::Synced, id(1, 10))];
        let linked = [
            walked("a.txt", false, id(1, 10)),
            walked("b.txt", false, id(1, 10)),
        ];
        assert!(moves(&kept, &linked, &no_blind()).is_empty());

        let moved = [walked("b.txt", false, id(1, 10))];
        assert_eq!(
            moves(&kept, &moved, &no_blind()),
            vec![("a.txt".to_owned(), "b.txt".to_owned())]
        );

        let two_new = [
            walked("b.txt", false, id(1, 10)),
            walked("c.txt", false, id(1, 10)),
        ];
        assert!(moves(&kept, &two_new, &no_blind()).is_empty());

        // Of two tracked names, the one unlinked is gone and nothing new
        // appeared: no pair, the diff deletes that path alone.
        let both = [
            node("a.txt", false, FileStatus::Synced, id(1, 10)),
            node("b.txt", false, FileStatus::Synced, id(1, 10)),
        ];
        assert!(moves(&both, &moved, &no_blind()).is_empty());
    }

    #[test]
    fn a_row_whose_path_the_walk_found_is_not_moved() {
        let tracked = [node("a.txt", false, FileStatus::Synced, id(1, 10))];
        let rows = [
            walked("a.txt", false, id(9, 90)),
            walked("b.txt", false, id(1, 10)),
        ];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    #[test]
    fn a_node_of_another_kind_or_birth_does_not_pair() {
        let tracked = [
            node("d", true, FileStatus::Synced, id(1, 10)),
            node("f.txt", false, FileStatus::Synced, id(2, 20)),
        ];
        let rows = [
            walked("e.txt", false, id(1, 10)),
            walked("g.txt", false, id(2, 21)),
        ];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    /// A first fetch holds no content: nothing of it was ever on this disk, so
    /// it is not the source of any node the walk finds.
    #[test]
    fn a_row_awaiting_its_first_fetch_is_not_a_source() {
        let tracked = [node("a.txt", false, FileStatus::Downloading, id(1, 10))];
        let rows = [walked("b.txt", false, id(1, 10))];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    /// A file fetching a newer version still held the version it placed
    /// before, so the node it recorded turning up elsewhere is that file moved.
    #[test]
    fn a_file_fetching_a_newer_version_pairs_with_its_moved_node() {
        let tracked = [LedgerNode {
            file_hash: "v1".to_owned(),
            ..node("a.txt", false, FileStatus::Downloading, id(1, 10))
        }];
        let rows = [walked("b.txt", false, id(1, 10))];
        assert_eq!(
            moves(&tracked, &rows, &no_blind()),
            vec![("a.txt".to_owned(), "b.txt".to_owned())]
        );
    }

    #[test]
    fn a_row_the_walk_could_not_see_is_not_a_source() {
        let tracked = [node("hidden/a.txt", false, FileStatus::Synced, id(1, 10))];
        let rows = [walked("b.txt", false, id(1, 10))];
        assert!(moves(&tracked, &rows, &blind(&["hidden"], &[])).is_empty());
    }

    #[test]
    fn a_walked_path_the_ledger_already_holds_is_not_a_destination() {
        let tracked = [
            node("a.txt", false, FileStatus::Synced, id(1, 10)),
            node("b.txt", false, FileStatus::Synced, id(2, 20)),
        ];
        let rows = [walked("b.txt", false, id(1, 10))];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    #[test]
    fn a_source_two_walked_paths_name_pairs_nothing() {
        let tracked = [node("d", true, FileStatus::Synced, id(1, 10))];
        let rows = [walked("e", true, id(1, 10)), walked("f", true, id(1, 10))];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    #[test]
    fn a_walked_path_two_sources_name_pairs_nothing() {
        let tracked = [
            node("d", true, FileStatus::Synced, id(1, 10)),
            node("e", true, FileStatus::Synced, id(1, 10)),
        ];
        let rows = [walked("f", true, id(1, 10))];
        assert!(moves(&tracked, &rows, &no_blind()).is_empty());
    }

    /// A synced row on a volume that keeps no file IDs: a file recording
    /// `hash`, or a directory when `hash` is empty.
    fn unidentified(rel: &str, hash: &str) -> LedgerNode {
        LedgerNode {
            relative_path: rel.to_owned(),
            file_hash: hash.to_owned(),
            is_directory: hash.is_empty(),
            status: FileStatus::Synced,
            file_id: None,
            remote_seq: 1,
        }
    }

    /// What a walk of a volume that keeps no file IDs found: a file holding
    /// `hash`, or a directory when `hash` is empty.
    fn found(rel: &str, hash: &str) -> scanner::ScanRow {
        scanner::ScanRow {
            relative_path: rel.to_owned(),
            file_hash: hash.to_owned(),
            file_size: i64::try_from(hash.len()).unwrap(),
            mtime_nanos: 0,
            is_directory: hash.is_empty(),
            file_id: None,
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// The pairs [`moves_by_content`] makes when no file ID paired anything,
    /// as `(from, to)`.
    fn content_moves(tracked: &[LedgerNode], rows: &[scanner::ScanRow]) -> Vec<(String, String)> {
        moves_by_content(tracked, rows, &no_blind(), &no_ignore(), &[])
            .into_iter()
            .map(|(from, row)| (from, row.relative_path.clone()))
            .collect()
    }

    fn pair(from: &str, to: &str) -> (String, String) {
        (from.to_owned(), to.to_owned())
    }

    #[test]
    fn a_vanished_file_pairs_with_the_one_new_file_holding_its_bytes() {
        let tracked = [unidentified("todo.txt", "milk")];
        let rows = [found("done.txt", "milk")];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("todo.txt", "done.txt")]
        );
    }

    /// On a volume that folds case, the exact spelling is all that tells a
    /// case-only rename apart, and the walk's paths keep it.
    #[test]
    fn a_file_renamed_by_case_alone_pairs_by_its_bytes() {
        let tracked = [unidentified("readme.txt", "read me")];
        let rows = [found("README.txt", "read me")];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("readme.txt", "README.txt")]
        );
    }

    #[test]
    fn a_second_new_file_holding_the_bytes_pairs_nothing() {
        let tracked = [unidentified("todo.txt", "milk")];
        let rows = [found("done.txt", "milk"), found("copy.txt", "milk")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    #[test]
    fn a_second_vanished_file_that_held_the_bytes_pairs_nothing() {
        let tracked = [
            unidentified("todo.txt", "milk"),
            unidentified("list.txt", "milk"),
        ];
        let rows = [found("done.txt", "milk")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    /// Every empty file holds the same bytes, so an empty one proves nothing.
    #[test]
    fn an_empty_file_never_pairs_by_content() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let tracked = [unidentified("a.txt", empty)];
        let rows = [scanner::ScanRow {
            file_size: 0,
            ..found("b.txt", empty)
        }];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    #[test]
    fn a_file_edited_on_its_way_does_not_pair_by_content() {
        let tracked = [unidentified("todo.txt", "milk")];
        let rows = [found("done.txt", "bought milk")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    #[test]
    fn a_vanished_file_whose_bytes_are_at_a_tracked_path_does_not_pair() {
        let tracked = [
            unidentified("todo.txt", "milk"),
            unidentified("done.txt", "milk"),
        ];
        let rows = [found("done.txt", "milk")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    #[test]
    fn a_node_its_file_id_paired_is_not_paired_again_by_content() {
        let tracked = [
            LedgerNode {
                file_hash: "bytes".to_owned(),
                ..node("a.txt", false, FileStatus::Synced, id(1, 10))
            },
            unidentified("b.txt", "bytes"),
        ];
        let rows = [
            scanner::ScanRow {
                file_hash: "bytes".to_owned(),
                file_size: 5,
                ..walked("c.txt", false, id(1, 10))
            },
            found("d.txt", "bytes"),
        ];
        let by_id = moves_by_file_id(&tracked, &rows, &no_blind(), &no_ignore());
        let by_content: Vec<(String, String)> =
            moves_by_content(&tracked, &rows, &no_blind(), &no_ignore(), &by_id)
                .into_iter()
                .map(|(from, row)| (from, row.relative_path.clone()))
                .collect();
        assert_eq!(by_content, vec![pair("b.txt", "d.txt")]);
    }

    #[test]
    fn a_directory_pairs_with_the_one_its_files_moved_into() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/sub", ""),
            unidentified("docs/sub/b.txt", "beta"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "alpha"),
            found("papers/sub", ""),
            found("papers/sub/b.txt", "beta"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![
                pair("docs", "papers"),
                pair("docs/a.txt", "papers/a.txt"),
                pair("docs/sub", "papers/sub"),
                pair("docs/sub/b.txt", "papers/sub/b.txt"),
            ]
        );
    }

    #[test]
    fn a_directory_renamed_inside_a_moved_directory_pairs_with_its_own_destination() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/sub", ""),
            unidentified("docs/sub/b.txt", "beta"),
            unidentified("docs/sub/c.txt", "gamma"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "alpha"),
            found("papers/notes", ""),
            found("papers/notes/b.txt", "beta"),
            found("papers/notes/c.txt", "gamma"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![
                pair("docs", "papers"),
                pair("docs/a.txt", "papers/a.txt"),
                pair("docs/sub", "papers/notes"),
                pair("docs/sub/b.txt", "papers/notes/b.txt"),
                pair("docs/sub/c.txt", "papers/notes/c.txt"),
            ]
        );
    }

    /// A licence a deleted folder and a new one both hold is one file of
    /// many: the others are gone, so the folder did not move.
    #[test]
    fn a_directory_one_of_whose_files_moved_does_not_pair() {
        let tracked = [
            unidentified("projA", ""),
            unidentified("projA/LICENSE", "mit"),
            unidentified("projA/a.txt", "alpha"),
            unidentified("projA/b.txt", "beta"),
        ];
        let rows = [
            found("projB", ""),
            found("projB/LICENSE", "mit"),
            found("projB/x.txt", "xray"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("projA/LICENSE", "projB/LICENSE")]
        );
    }

    #[test]
    fn a_directory_holding_only_empty_files_does_not_pair() {
        let empty = hash::EMPTY_CONTENT_HASH;
        let tracked = [unidentified("old", ""), unidentified("old/.nomedia", empty)];
        let mut marker = found("new/.nomedia", empty);
        marker.file_size = 0;
        let rows = [found("new", ""), marker];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    #[test]
    fn a_directory_most_of_whose_files_moved_into_one_pairs_with_it() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/b.txt", "beta"),
            unidentified("docs/c.txt", "gamma"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "alpha"),
            found("papers/b.txt", "beta"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![
                pair("docs", "papers"),
                pair("docs/a.txt", "papers/a.txt"),
                pair("docs/b.txt", "papers/b.txt"),
            ]
        );
    }

    #[test]
    fn a_directory_half_of_whose_files_moved_does_not_pair() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/b.txt", "beta"),
        ];
        let rows = [found("papers", ""), found("papers/a.txt", "alpha")];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("docs/a.txt", "papers/a.txt")]
        );
    }

    #[test]
    fn a_directory_whose_only_file_moved_pairs_with_it() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
        ];
        let rows = [found("papers", ""), found("papers/a.txt", "alpha")];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("docs", "papers"), pair("docs/a.txt", "papers/a.txt")]
        );
    }

    /// Two files holding the same bytes pair with nothing on their own, but
    /// each found at its own path under the new directory with those bytes
    /// proves the directory moved, and the directory's move carries them.
    #[test]
    fn copies_found_where_they_were_prove_their_directory_moved() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "same"),
            unidentified("docs/b.txt", "same"),
            unidentified("docs/c.txt", "gamma"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "same"),
            found("papers/b.txt", "same"),
            found("papers/c.txt", "gamma"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("docs", "papers"), pair("docs/c.txt", "papers/c.txt")]
        );
    }

    #[test]
    fn a_directory_holding_only_copies_pairs_with_it() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "same"),
            unidentified("docs/b.txt", "same"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "same"),
            found("papers/b.txt", "same"),
        ];
        assert_eq!(content_moves(&tracked, &rows), vec![pair("docs", "papers")]);
    }

    /// `mv docs papers`, then `papers/sub`'s file moved up into `papers` and
    /// `sub` removed: both directories resolve to `papers`, and the one
    /// holding the other keeps it.
    #[test]
    fn a_directory_emptied_into_its_renamed_parent_leaves_the_parent_its_place() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/sub", ""),
            unidentified("docs/sub/c.txt", "gamma"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "alpha"),
            found("papers/c.txt", "gamma"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![
                pair("docs", "papers"),
                pair("docs/a.txt", "papers/a.txt"),
                pair("docs/sub/c.txt", "papers/c.txt"),
            ]
        );
    }

    /// Every file sits under a renamed subdirectory, so none kept its path
    /// under the outer directory: the subdirectory's move votes for the
    /// outer one's.
    #[test]
    fn a_directory_renamed_with_every_directory_in_it_pairs_with_it() {
        let tracked = [
            unidentified("Music", ""),
            unidentified("Music/Artist", ""),
            unidentified("Music/Artist/x.mp3", "ex"),
            unidentified("Music/Artist/y.mp3", "why"),
        ];
        let rows = [
            found("Audio", ""),
            found("Audio/ArtistX", ""),
            found("Audio/ArtistX/x.mp3", "ex"),
            found("Audio/ArtistX/y.mp3", "why"),
        ];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![
                pair("Music", "Audio"),
                pair("Music/Artist", "Audio/ArtistX"),
                pair("Music/Artist/x.mp3", "Audio/ArtistX/x.mp3"),
                pair("Music/Artist/y.mp3", "Audio/ArtistX/y.mp3"),
            ]
        );
    }

    /// A ledger that lacks a directory above a vanished one never pairs the
    /// vanished one with its own ancestor.
    #[test]
    fn a_directory_never_pairs_with_its_own_ancestor() {
        let tracked = [unidentified("x/y", ""), unidentified("x/y/z.txt", "zed")];
        let rows = [found("x", ""), found("x/z.txt", "zed")];
        assert_eq!(
            content_moves(&tracked, &rows),
            vec![pair("x/y/z.txt", "x/z.txt")]
        );
    }

    /// A delete this device had not sent yet: its bytes turning up under
    /// another name is no proof the same file came back.
    #[test]
    fn a_file_being_deleted_does_not_pair_by_content() {
        let mut deleted = unidentified("old.txt", "milk");
        deleted.status = FileStatus::PendingDelete;
        let rows = [found("new.txt", "milk")];
        assert!(content_moves(&[deleted], &rows).is_empty());
    }

    /// A file being deleted holding the same bytes as a renamed one does not
    /// make the rename ambiguous.
    #[test]
    fn a_file_being_deleted_does_not_hide_a_rename_of_the_same_bytes() {
        let mut deleted = unidentified("x.txt", "milk");
        deleted.status = FileStatus::PendingDelete;
        let tracked = [deleted, unidentified("a.txt", "milk")];
        let rows = [found("b.txt", "milk")];
        assert_eq!(content_moves(&tracked, &rows), vec![pair("a.txt", "b.txt")]);
    }

    /// Its node is still on disk under another name, as its file ID says: the
    /// file there is the node, and a copy elsewhere is not.
    #[test]
    fn a_file_whose_node_the_walk_found_does_not_pair_by_content() {
        let live = file_id::FileId::from_stored(vec![7], Some(100));
        let mut moved = unidentified("a.txt", "milk");
        moved.file_id = Some(live.clone());
        let mut node = found("b.txt", "other");
        node.file_id = Some(live);
        let rows = [node, found("c.txt", "milk")];
        assert!(content_moves(&[moved], &rows).is_empty());
    }

    #[test]
    fn two_directories_whose_files_moved_into_one_pair_neither() {
        let tracked = [
            unidentified("one", ""),
            unidentified("one/a.txt", "alpha"),
            unidentified("two", ""),
            unidentified("two/a.txt", "alpha"),
        ];
        let rows = [found("both", ""), found("both/a.txt", "alpha")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    /// A directory whose files hold no bytes it recorded has nothing to prove
    /// where it went, and is left to the diff.
    #[test]
    fn a_directory_whose_files_were_all_edited_does_not_pair() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
        ];
        let rows = [found("papers", ""), found("papers/a.txt", "omega")];
        assert!(content_moves(&tracked, &rows).is_empty());
    }

    /// A folder moved on a volume that keeps no file IDs is one move of the
    /// folder carrying what is under it: the files its content paired, the
    /// subfolder by its place, and the empty folder inside it.
    #[test]
    fn a_folder_moved_without_file_ids_is_one_move_carrying_what_is_under_it() {
        let tracked = [
            unidentified("docs", ""),
            unidentified("docs/a.txt", "alpha"),
            unidentified("docs/empty", ""),
            unidentified("docs/sub", ""),
            unidentified("docs/sub/b.txt", "beta"),
        ];
        let rows = [
            found("papers", ""),
            found("papers/a.txt", "alpha"),
            found("papers/empty", ""),
            found("papers/sub", ""),
            found("papers/sub/b.txt", "beta"),
        ];
        let pairs = moves_by_content(&tracked, &rows, &no_blind(), &no_ignore(), &[]);
        let plan: Vec<(String, Option<Vec<Carried>>)> =
            move_plan::plan_moves(&tracked, &rows, pairs, &no_blind())
                .into_iter()
                .map(summarize_step)
                .collect();
        assert_eq!(
            plan,
            vec![(
                "docs".to_owned(),
                Some(vec![
                    carried("docs/a.txt", "papers/a.txt", true),
                    carried("docs/empty", "papers/empty", true),
                    carried("docs/sub", "papers/sub", true),
                    carried("docs/sub/b.txt", "papers/sub/b.txt", true),
                ])
            )]
        );
    }

    /// One carried node as `(from, to, took the walk's reading)`.
    type Carried = (String, String, bool);

    /// The writes [`move_plan::plan_moves`] makes of a walk, as `(from,
    /// carried)`: `None` for a node moved on its own, the carried nodes sorted
    /// by old path for a directory that carries them.
    fn planned(
        tracked: &[LedgerNode],
        rows: &[scanner::ScanRow],
        blind: &scanner::BlindSpots,
    ) -> Vec<(String, Option<Vec<Carried>>)> {
        let pairs = moves_by_file_id(tracked, rows, blind, &no_ignore());
        move_plan::plan_moves(tracked, rows, pairs, blind)
            .into_iter()
            .map(summarize_step)
            .collect()
    }

    /// One write of a plan as `(from, carried)`: `None` for a node moved on
    /// its own, the carried nodes sorted by old path for a directory that
    /// carries them.
    fn summarize_step(step: move_plan::ScanMove<'_>) -> (String, Option<Vec<Carried>>) {
        match step {
            move_plan::ScanMove::Own { from, .. } => (from, None),
            move_plan::ScanMove::Carry { from, carried, .. } => {
                let mut nodes: Vec<Carried> = carried
                    .into_iter()
                    .map(|n| (n.from, n.to, n.walked.is_some()))
                    .collect();
                nodes.sort();
                (from, Some(nodes))
            }
        }
    }

    fn carried(from: &str, to: &str, walked: bool) -> Carried {
        (from.to_owned(), to.to_owned(), walked)
    }

    #[test]
    fn nodes_moved_with_their_directory_are_carried_by_it() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/a.txt", false, FileStatus::Synced, id(2, 20)),
            node("docs/sub", true, FileStatus::Synced, id(3, 30)),
            node("docs/sub/b.txt", false, FileStatus::Synced, id(4, 40)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/a.txt", false, id(2, 20)),
            walked("papers/sub", true, id(3, 30)),
            walked("papers/sub/b.txt", false, id(4, 40)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![(
                "docs".to_owned(),
                Some(vec![
                    carried("docs/a.txt", "papers/a.txt", true),
                    carried("docs/sub", "papers/sub", true),
                    carried("docs/sub/b.txt", "papers/sub/b.txt", true),
                ])
            )]
        );
    }

    #[test]
    fn a_node_renamed_inside_its_moved_directory_is_its_own_move() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/a.txt", false, FileStatus::Synced, id(2, 20)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/z.txt", false, id(2, 20)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![("docs".to_owned(), None), ("docs/a.txt".to_owned(), None)]
        );
    }

    #[test]
    fn a_directory_renamed_inside_a_moved_one_carries_what_is_under_it() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/sub", true, FileStatus::Synced, id(3, 30)),
            node("docs/sub/b.txt", false, FileStatus::Synced, id(4, 40)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/sub2", true, id(3, 30)),
            walked("papers/sub2/b.txt", false, id(4, 40)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![
                ("docs".to_owned(), None),
                (
                    "docs/sub".to_owned(),
                    Some(vec![carried("docs/sub/b.txt", "papers/sub2/b.txt", true)])
                ),
            ]
        );
    }

    /// A file an atomic save replaced has a new file ID: nothing pairs it, and
    /// the node of its kind at its place under the moved directory is it.
    #[test]
    fn an_unpaired_row_under_a_moved_directory_takes_what_the_walk_found_in_its_place() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/a.txt", false, FileStatus::Synced, id(2, 20)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/a.txt", false, id(9, 90)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![(
                "docs".to_owned(),
                Some(vec![carried("docs/a.txt", "papers/a.txt", true)])
            )]
        );
    }

    #[test]
    fn rows_the_walk_cannot_read_in_their_place_are_carried_by_path_alone() {
        let first_fetch = LedgerNode {
            file_id: None,
            ..node("docs/new.txt", false, FileStatus::ErrorDownload, id(0, 0))
        };
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/skip.log", false, FileStatus::Ignored, id(2, 20)),
            node("docs/locked/x.txt", false, FileStatus::Synced, id(3, 30)),
            first_fetch,
        ];
        let rows = [walked("papers", true, id(1, 10))];
        assert_eq!(
            planned(&tracked, &rows, &blind(&["papers/locked"], &[])),
            vec![(
                "docs".to_owned(),
                Some(vec![
                    carried("docs/locked/x.txt", "papers/locked/x.txt", false),
                    carried("docs/new.txt", "papers/new.txt", false),
                    carried("docs/skip.log", "papers/skip.log", false),
                ])
            )]
        );
    }

    /// What the moved directory no longer holds is gone, and a tombstone is
    /// already on its way out: the deletion diff has both.
    #[test]
    fn a_row_gone_from_the_moved_directory_or_a_tombstone_is_not_carried() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/gone.txt", false, FileStatus::Synced, id(2, 20)),
            node(
                "docs/deleted.txt",
                false,
                FileStatus::PendingDelete,
                id(3, 30),
            ),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/deleted.txt", false, id(8, 80)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![("docs".to_owned(), None)]
        );
    }

    /// A directory the relay never committed sends no rename that could move
    /// what is under it there (its files may have reached the relay placed by
    /// path), so each node under it moves on its own.
    #[test]
    fn a_directory_the_relay_has_not_committed_carries_nothing() {
        let tracked = [
            LedgerNode {
                remote_seq: 0,
                ..node("docs", true, FileStatus::ErrorUpload, id(1, 10))
            },
            node("docs/a.txt", false, FileStatus::Synced, id(2, 20)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/a.txt", false, id(2, 20)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![("docs".to_owned(), None), ("docs/a.txt".to_owned(), None)]
        );
    }

    /// A directory being deleted whose node the walk found again (trashed and
    /// put back, then moved with its parent) is its own rename, which brings
    /// it back: carried by path alone it would stay deleted at its new path.
    /// What is under it is still carried by the parent's move.
    #[test]
    fn a_directory_being_deleted_is_never_carried() {
        let tracked = [
            node("docs", true, FileStatus::Synced, id(1, 10)),
            node("docs/sub", true, FileStatus::PendingDelete, id(3, 30)),
            node("docs/sub/b.txt", false, FileStatus::Synced, id(4, 40)),
        ];
        let rows = [
            walked("papers", true, id(1, 10)),
            walked("papers/sub", true, id(3, 30)),
            walked("papers/sub/b.txt", false, id(4, 40)),
        ];
        assert_eq!(
            planned(&tracked, &rows, &no_blind()),
            vec![
                (
                    "docs".to_owned(),
                    Some(vec![carried("docs/sub/b.txt", "papers/sub/b.txt", true)])
                ),
                ("docs/sub".to_owned(), None),
            ]
        );
    }

    /// The ID of the node at `rel`, or `None` when the temp dir's filesystem
    /// records none (no stable IDs, or no birth time), which skips the test.
    fn records_ids(root: &Path, rel: &str) -> Option<file_id::FileId> {
        file_id::Volume::of(root).and_then(|v| v.file_id_at(&root.join(rel)))
    }

    /// A pairing decided from an earlier read of the ledger is applied only
    /// while the row at the source still records the walked node
    /// (`tracked_files::still_holds_node`).
    #[tokio::test]
    async fn a_scanned_move_rechecks_the_source_row_in_the_writer() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("recheck");
        std::fs::write(root.join("a.txt"), b"alpha").unwrap();
        let Some(id) = records_ids(&root, "a.txt") else {
            return;
        };
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        std::fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
        let walked = scanner::ScanRow {
            relative_path: "b.txt".to_owned(),
            file_hash: "h".to_owned(),
            file_size: 5,
            mtime_nanos: 1,
            is_directory: false,
            file_id: Some(id.clone()),
            ctime_nanos: 0,
            reused: false,
        };
        let move_it = |row: scanner::ScanRow| {
            let proof = NodeProof::FileId(row.file_id.clone().unwrap());
            db.apply_scanned_move("main".to_owned(), "a.txt".to_owned(), row, proof, || false)
        };

        let reborn =
            file_id::FileId::from_stored(id.number().to_vec(), id.birth_ns().map(|b| b + 1));
        let stranger = scanner::ScanRow {
            file_id: Some(reborn),
            ..walked.clone()
        };
        assert!(
            !move_it(stranger).await.unwrap(),
            "another node moves nothing"
        );
        assert!(move_it(walked).await.unwrap(), "the recorded node moves");
    }

    /// The identity each row of `folder` holds, by path.
    async fn identities(db: &DbHandle, folder: &str) -> HashMap<String, String> {
        db.list_in_folder(folder.to_owned())
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.relative_path, r.file_identity_id))
            .collect()
    }

    /// Nodes moved while no watcher ran (between two walks) keep their rows,
    /// each paired by its own ID: the populated directory, the empty one and
    /// the file inside it, and a file renamed and then edited.
    #[tokio::test]
    async fn a_walk_moves_the_rows_of_nodes_moved_while_unwatched() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("moved");
        std::fs::create_dir_all(root.join("docs/empty")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("todo.txt"), b"buy milk").unwrap();
        if records_ids(&root, "todo.txt").is_none() {
            return;
        }
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        let before = identities(&db, "main").await;

        std::fs::rename(root.join("docs"), root.join("papers")).unwrap();
        std::fs::rename(root.join("todo.txt"), root.join("done.txt")).unwrap();
        std::fs::write(root.join("done.txt"), b"bought milk").unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!((report.moved, report.new, report.deleted), (4, 0, 0));
        let after = identities(&db, "main").await;
        for (from, to) in [
            ("docs", "papers"),
            ("docs/empty", "papers/empty"),
            ("docs/a.txt", "papers/a.txt"),
            ("todo.txt", "done.txt"),
        ] {
            assert_eq!(
                after.get(to),
                before.get(from),
                "{to} kept {from}'s identity"
            );
            assert!(!after.contains_key(from), "{from} left the ledger");
        }
    }

    /// Settle every queued row of folder `main` as a committed send does.
    async fn settle_all(db: &DbHandle) {
        use crate::db::tracked_files::RemoteVersion;
        for row in db
            .next_pending_batch(100, vec!["main".to_owned()])
            .await
            .unwrap()
        {
            assert!(db.mark_uploading(row.id).await.unwrap());
            assert!(
                db.mark_synced_if_hash(
                    row.id,
                    row.file_hash.clone(),
                    row.file_hash,
                    RemoteVersion::content(3, 3),
                )
                .await
                .unwrap()
            );
        }
    }

    /// A settled folder moved while unwatched is one rename: the directory is
    /// queued, and the nodes under it follow by path, keeping their identity.
    /// A file edited in place is queued as a content change, and so is one an
    /// atomic save replaced (a new file ID, found in its place).
    #[tokio::test]
    async fn a_folder_moved_while_unwatched_is_one_rename_carrying_what_is_under_it() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("carried");
        std::fs::create_dir_all(root.join("docs/empty")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("docs/b.txt"), b"beta").unwrap();
        std::fs::write(root.join("docs/c.txt"), b"gamma").unwrap();
        if records_ids(&root, "docs/a.txt").is_none() {
            return;
        }
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;
        let before = identities(&db, "main").await;

        std::fs::rename(root.join("docs"), root.join("papers")).unwrap();
        std::fs::write(root.join("papers/b.txt"), b"beta, edited").unwrap();
        std::fs::write(root.join("papers/c.tmp"), b"gamma, saved").unwrap();
        std::fs::rename(root.join("papers/c.tmp"), root.join("papers/c.txt")).unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!((report.moved, report.new, report.deleted), (5, 0, 0));
        let after = identities(&db, "main").await;
        for name in ["", "/empty", "/a.txt", "/b.txt", "/c.txt"] {
            assert_eq!(
                after.get(&format!("papers{name}")),
                before.get(&format!("docs{name}")),
                "papers{name} kept its identity"
            );
        }
        let mut queued: Vec<(String, String)> = db
            .next_pending_batch(100, vec!["main".to_owned()])
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.relative_path, r.old_path))
            .collect();
        queued.sort();
        assert_eq!(
            queued,
            [
                ("papers".to_owned(), "docs".to_owned()),
                ("papers/b.txt".to_owned(), String::new()),
                ("papers/c.txt".to_owned(), String::new()),
            ]
        );
    }

    /// A folder moved while unwatched carries the ignored rows under it by
    /// path, even where the walk reads their new path because an anchored
    /// pattern (`docs/drafts/`) no longer matches it, and tracks them again
    /// there: the file keeps its identity and the edit it held unsent is
    /// queued again, with no new row for it and none left at the old path.
    #[tokio::test]
    async fn a_folder_moved_while_unwatched_tracks_again_the_ignored_rows_it_carries_out_of_their_pattern()
     {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("carried-ignored");
        std::fs::create_dir_all(root.join("docs/drafts")).unwrap();
        std::fs::write(root.join("docs/drafts/f.md"), b"v1").unwrap();
        if records_ids(&root, "docs").is_none() {
            return;
        }
        let everything = Ignorer::system_only();
        scan_folder(&db, "main", &root, &everything, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;
        std::fs::write(root.join("docs/drafts/f.md"), b"v2, unsent").unwrap();
        scan_folder(&db, "main", &root, &everything, &BusyProbe::idle())
            .await
            .unwrap();
        for rel in ["docs/drafts", "docs/drafts/f.md"] {
            db.mark_ignored("main".to_owned(), rel.to_owned())
                .await
                .unwrap();
        }
        let before = identities(&db, "main").await;

        std::fs::rename(root.join("docs"), root.join("notes")).unwrap();
        let drafts_ignored =
            Ignorer::effective(&["docs/drafts/".to_owned()], &crate::scan::ignore::NO_RULES);
        let report = scan_folder(&db, "main", &root, &drafts_ignored, &BusyProbe::idle())
            .await
            .unwrap();

        let rows: HashMap<String, (String, FileStatus)> = db
            .list_in_folder("main".to_owned())
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.relative_path, (r.file_identity_id, r.status)))
            .collect();
        assert_eq!(
            (report.moved, report.new, report.deleted),
            (3, 0, 0),
            "{rows:?}"
        );
        assert_eq!(rows.len(), 3, "no row is left at the old paths: {rows:?}");
        assert_eq!(
            rows.get("notes/drafts"),
            Some(&(before["docs/drafts"].clone(), FileStatus::Synced))
        );
        assert_eq!(
            rows.get("notes/drafts/f.md"),
            Some(&(before["docs/drafts/f.md"].clone(), FileStatus::Pending))
        );
    }

    /// The `(path, old path)` of every move among a walk's changes, sorted.
    fn renames(changes: &[ScanChange]) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = changes
            .iter()
            .filter(|c| c.event_type == FileEventType::Renamed)
            .map(|c| (c.relative_path.clone(), c.old_path.clone()))
            .collect();
        out.sort();
        out
    }

    /// The deletes among a walk's changes, in order.
    fn deletes(changes: &[ScanChange]) -> Vec<ScanChange> {
        changes
            .iter()
            .filter(|c| c.event_type == FileEventType::Deleted)
            .cloned()
            .collect()
    }

    #[tokio::test]
    async fn a_walk_records_each_node_moved_on_its_own_as_a_rename() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("moved-activity");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("todo.txt"), b"buy milk").unwrap();
        if records_ids(&root, "todo.txt").is_none() {
            return;
        }
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        std::fs::rename(root.join("docs"), root.join("papers")).unwrap();
        std::fs::rename(root.join("todo.txt"), root.join("done.txt")).unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!(
            renames(&report.changed),
            [
                ("done.txt".to_owned(), "todo.txt".to_owned()),
                ("papers".to_owned(), "docs".to_owned()),
            ],
            "no row was sent, so each node moved on its own, and what moved with docs is part of its move"
        );
        assert!(deletes(&report.changed).is_empty());
    }

    #[tokio::test]
    async fn a_walk_records_a_folder_carrying_what_is_under_it_as_one_rename() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("carried-activity");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("docs/b.txt"), b"beta").unwrap();
        if records_ids(&root, "docs/a.txt").is_none() {
            return;
        }
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;

        std::fs::rename(root.join("docs"), root.join("papers")).unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!(
            renames(&report.changed),
            [("papers".to_owned(), "docs".to_owned())]
        );
        assert!(report.changed.iter().all(|c| c.is_directory));
    }

    #[tokio::test]
    async fn a_walk_records_a_directory_gone_whole_as_one_delete() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("gone-dir");
        std::fs::create_dir_all(root.join("docs/sub")).unwrap();
        std::fs::write(root.join("docs/a.txt"), b"alpha").unwrap();
        std::fs::write(root.join("docs/sub/b.txt"), b"beta").unwrap();
        std::fs::write(root.join("kept.txt"), b"kept").unwrap();
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;

        std::fs::remove_dir_all(root.join("docs")).unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!(report.deleted, 4, "every row under docs is tombstoned");
        assert_eq!(
            deletes(&report.changed),
            [ScanChange::deleted("docs".to_owned(), true)]
        );
    }

    #[tokio::test]
    async fn a_walk_records_a_file_gone_as_a_delete() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("gone-file");
        std::fs::write(root.join("gone.txt"), b"gone").unwrap();
        std::fs::write(root.join("kept.txt"), b"kept").unwrap();
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;

        std::fs::remove_file(root.join("gone.txt")).unwrap();
        let report = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!(
            report.changed,
            [ScanChange::deleted("gone.txt".to_owned(), false)]
        );
    }

    #[test]
    fn deletion_changes_leave_out_what_was_under_a_deleted_directory() {
        let deleted = [
            ("docs".to_owned(), true),
            ("docs/a.txt".to_owned(), false),
            ("docs/sub".to_owned(), true),
            ("docs/sub/b.txt".to_owned(), false),
        ];
        assert_eq!(
            deletion_changes(&deleted),
            [ScanChange::deleted("docs".to_owned(), true)]
        );
    }

    #[test]
    fn deletion_changes_keep_a_sibling_whose_name_starts_like_the_directory() {
        let deleted = [
            ("docs".to_owned(), true),
            ("docs2/b.txt".to_owned(), false),
            ("docs.txt".to_owned(), false),
        ];
        assert_eq!(
            deletion_changes(&deleted),
            [
                ScanChange::deleted("docs".to_owned(), true),
                ScanChange::deleted("docs2/b.txt".to_owned(), false),
                ScanChange::deleted("docs.txt".to_owned(), false),
            ]
        );
    }

    #[tokio::test]
    async fn a_walk_records_a_delete_once() {
        let db = crate::db::open(&tempdir("db").join("syncden.db"))
            .await
            .unwrap();
        let root = tempdir("gone-once");
        std::fs::write(root.join("gone.txt"), b"gone").unwrap();
        let ignorer = Ignorer::system_only();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();
        settle_all(&db).await;
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        let again = scan_folder(&db, "main", &root, &ignorer, &BusyProbe::idle())
            .await
            .unwrap();

        assert_eq!(
            again.deleted, 0,
            "the tombstone is still waiting to be announced"
        );
        assert!(again.changed.is_empty());
    }

    #[test]
    fn moved_changes_fold_what_moved_with_a_directory_into_its_move() {
        let moves = vec![
            ScanChange::moved("docs".to_owned(), "papers".to_owned(), 0, true),
            ScanChange::moved("docs/a.txt".to_owned(), "papers/a.txt".to_owned(), 5, false),
            ScanChange::moved("docs/sub".to_owned(), "papers/sub".to_owned(), 0, true),
        ];
        assert_eq!(
            moved_changes(moves),
            [ScanChange::moved(
                "docs".to_owned(),
                "papers".to_owned(),
                0,
                true
            )]
        );
    }

    #[test]
    fn moved_changes_keep_a_node_that_left_the_moved_directory() {
        let moves = vec![
            ScanChange::moved("docs".to_owned(), "papers".to_owned(), 0, true),
            ScanChange::moved("docs/a.txt".to_owned(), "a.txt".to_owned(), 5, false),
            ScanChange::moved("docs/b.txt".to_owned(), "papers/c.txt".to_owned(), 5, false),
        ];
        assert_eq!(
            moved_changes(moves),
            [
                ScanChange::moved("docs".to_owned(), "papers".to_owned(), 0, true),
                ScanChange::moved("docs/a.txt".to_owned(), "a.txt".to_owned(), 5, false),
                ScanChange::moved("docs/b.txt".to_owned(), "papers/c.txt".to_owned(), 5, false),
            ]
        );
    }
}
