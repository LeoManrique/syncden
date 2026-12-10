//! The batched half of an upload-worker drain pass. [`plan_pass`] routes each
//! row: tombstones, directories, file moves and retires go out in announce
//! batches ([`announce_all`]), one-block files in stage and finalize batches
//! ([`stage_all`]), and larger files on the chunked path ([`super::engine`]).
//! Each row still settles on its own answer through [`super::settle`].

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::stream::StreamExt as _;
use syncden_ipc_contract::activity::FileEventType;

use crate::crypto::{SEAL_OVERHEAD, VaultKey};
use crate::db::folder_deletes::DeletedUnder;
use crate::db::replaced_identities::OrphanReplaced;
use crate::db::tracked_files::{
    NodeAtPath, NodeContent, ParentRef, PendingRow, TombstoneCheck, TombstonedNode,
};
use crate::relay::RelayClient;
use crate::relay::throttle::Budget;
use crate::relay::wire::{
    ANNOUNCE_BATCH_MAX_ENTRIES, AnnounceRequest, BLOCK_SIZE, DeletedRow, ReplacedIdentity,
    StageItem, UPLOAD_BATCH_MAX_BYTES, UPLOAD_BATCH_MAX_ITEMS,
};
use crate::relay_state::UploadLimit;
use crate::scan::file_id::{self, Stat, Volume};
use crate::sync::settle::{self, RenameSettle, RowOutcome, RowReport};
use crate::sync::upload::{self, UploadOutcome};
use crate::sync::{BusyProbe, DiskState, SyncEngine, rel_to_native};

/// How many stage requests of a pass are in flight at once, which bounds the
/// pass's memory to a few times [`UPLOAD_BATCH_MAX_BYTES`].
const STAGE_REQUESTS_IN_FLIGHT: usize = 2;

/// What an announce entry announces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnnounceKind {
    /// A tombstone, of a file or a directory. The row is not claimed (the
    /// delete CAS keys on `pending_delete` itself), but its path is checked
    /// once more right before the batch is sent ([`confirm_delete`]).
    Delete,
    /// A directory create or rename: metadata only, a directory carries no
    /// content.
    Directory,
    /// The move of a file whose content the relay already holds at the row's
    /// `remote_seq`; `wire_hash` is that content's wire hash.
    FileRename { wire_hash: String },
    /// The delete of a replaced file no queued row names: its carrier left the
    /// queue without naming it. The job's row is not a ledger row (see
    /// [`AnnounceJob::retire`]).
    Retire,
}

/// One row the pass announces.
#[derive(Debug)]
pub struct AnnounceJob {
    pub row: PendingRow,
    pub kind: AnnounceKind,
}

impl AnnounceJob {
    /// The retire of a replaced file, shaped as the tombstone row it stands for:
    /// its identity, the path it had, and the ordering this device held for it.
    /// `id` 0 names no ledger row; the retire settles on the replaced-file entry.
    #[must_use]
    pub fn retire(orphan: OrphanReplaced) -> Self {
        Self {
            row: PendingRow {
                id: 0,
                file_identity_id: orphan.file_identity_id,
                relative_path: orphan.relative_path,
                sync_folder: orphan.sync_folder,
                old_path: String::new(),
                status: syncden_ipc_contract::files::FileStatus::PendingDelete,
                file_hash: String::new(),
                file_size: 0,
                last_modified: 0,
                version: 0,
                is_directory: false,
                remote_seq: orphan.held_seq,
                remote_content_seq: orphan.held_content_seq,
                remote_hash: String::new(),
                replaces: Vec::new(),
                parent: ParentRef::ByPath,
                deleted_under: None,
            },
            kind: AnnounceKind::Retire,
        }
    }
}

/// The replaced files `row`'s relay write names, as the wire carries them.
#[must_use]
pub fn wire_replaces(row: &PendingRow) -> Vec<ReplacedIdentity> {
    row.replaces
        .iter()
        .map(|r| ReplacedIdentity {
            file_identity_id: r.file_identity_id.clone(),
            held_content_seq: r.held_content_seq,
        })
        .collect()
}

/// One file row whose content the pass uploads. `claimed` when an earlier step
/// of the pass already moved the row to `uploading` (a move the relay did not
/// apply, a file that outgrew one block), so the upload must not claim it
/// again.
#[derive(Debug)]
pub struct ContentJob {
    pub row: PendingRow,
    pub claimed: bool,
}

/// One pass's rows, routed.
#[derive(Debug, Default)]
pub struct PassPlan {
    /// Rows of a folder that stopped syncing since the batch was read: left
    /// queued, untouched.
    pub halted: Vec<PendingRow>,
    /// Rows whose folder's create has not reached the relay and is not
    /// announced in this pass: left queued, untouched, until it is.
    pub waiting: Vec<PendingRow>,
    pub announces: Vec<AnnounceJob>,
    /// Files of at most one block, by the size the ledger recorded.
    pub staged: Vec<ContentJob>,
    /// Larger files, for the chunked path.
    pub chunked: Vec<ContentJob>,
    /// Files over [`Self::limit`]: parked with no relay call and no read.
    pub too_large: Vec<ContentJob>,
    /// The per-file limit the relay last published; `None` until one is known,
    /// and then every file is sent and the relay judges it.
    pub limit: Option<UploadLimit>,
}

impl PassPlan {
    /// Route a content upload by the size the ledger recorded for it, the same
    /// plaintext size the relay checks against the limit.
    pub fn route_content(&mut self, job: ContentJob) {
        if self
            .limit
            .is_some_and(|limit| limit.refuses(job.row.file_size))
        {
            self.too_large.push(job);
        } else if fits_one_block(&job.row) {
            self.staged.push(job);
        } else {
            self.chunked.push(job);
        }
    }
}

/// Route one pass's rows (see the module docs). A content upload over `limit`
/// is parked. `may_sync` is the folder's halt as the pass starts.
/// `current_wire_hash` is asked only about a rename that could be a move.
pub fn plan_pass(
    rows: Vec<PendingRow>,
    limit: Option<UploadLimit>,
    may_sync: impl Fn(&str) -> bool,
    current_wire_hash: impl Fn(&PendingRow) -> Option<String>,
) -> PassPlan {
    let mut plan = PassPlan {
        limit,
        ..PassPlan::default()
    };
    let announced_dirs: HashSet<String> = rows
        .iter()
        .filter(|row| {
            row.is_directory
                && row.event_type() != FileEventType::Deleted
                && may_sync(&row.sync_folder)
        })
        .map(|row| row.file_identity_id.clone())
        .collect();
    for row in rows {
        if !may_sync(&row.sync_folder) {
            plan.halted.push(row);
            continue;
        }
        if waits_for_parent(&row, &announced_dirs) {
            plan.waiting.push(row);
            continue;
        }
        let kind = if row.event_type() == FileEventType::Deleted {
            // A directory delete is a plain tombstone too.
            Some(AnnounceKind::Delete)
        } else if row.is_directory {
            Some(AnnounceKind::Directory)
        } else {
            rename_only_hash(&row, &current_wire_hash)
                .map(|wire_hash| AnnounceKind::FileRename { wire_hash })
        };
        match kind {
            Some(kind) => plan.announces.push(AnnounceJob { row, kind }),
            None => plan.route_content(ContentJob {
                row,
                claimed: false,
            }),
        }
    }
    plan
}

/// Whether `row` has to wait for its folder: it names a directory whose create
/// has not reached the relay, and this pass does not announce it
/// (`announced_dirs`). A delete never waits.
fn waits_for_parent(row: &PendingRow, announced_dirs: &HashSet<String>) -> bool {
    match &row.parent {
        ParentRef::Dir {
            identity,
            sent: false,
        } => row.event_type() != FileEventType::Deleted && !announced_dirs.contains(identity),
        _ => false,
    }
}

/// The order a pass's announces go out in, which the relay applies them in:
/// directory creates and renames shallowest first, so a folder stands before
/// anything is placed in it; then file moves; then deletes deepest first, so
/// every row has left a folder before the folder is deleted. Stable within
/// each group, keeping the claim order.
fn announce_order(job: &AnnounceJob) -> (u8, i64) {
    let depth = i64::try_from(job.row.relative_path.matches('/').count()).unwrap_or(i64::MAX);
    match job.kind {
        AnnounceKind::Directory => (0, depth),
        AnnounceKind::FileRename { .. } => (1, 0),
        AnnounceKind::Delete | AnnounceKind::Retire => (2, -depth),
    }
}

/// The wire hash a renamed file row can be announced as a move with, or `None`
/// when the move has to travel with its content: a move is announced only when
/// the current wire hash equals the relay-held `remote_hash`.
pub fn rename_only_hash(
    row: &PendingRow,
    current_wire_hash: impl Fn(&PendingRow) -> Option<String>,
) -> Option<String> {
    if row.old_path.is_empty() || row.remote_seq <= 0 || row.remote_hash.is_empty() {
        return None;
    }
    current_wire_hash(row).filter(|hash| *hash == row.remote_hash)
}

/// What an upload of `row` would publish now, as its whole-file wire hash. An
/// encrypted folder's file is read and sealed under `root`. `None` when the
/// file cannot be read.
#[must_use]
pub fn current_wire_hash(
    row: &PendingRow,
    root: Option<&std::path::Path>,
    encryption: Option<&VaultKey>,
) -> Option<String> {
    if encryption.is_none() {
        return Some(row.file_hash.clone());
    }
    let abs = root?.join(rel_to_native(&row.relative_path));
    wire_hash_at(&row.sync_folder, &abs, &row.file_hash, encryption)
}

/// The wire hash of the file at `abs` in `folder_id`, whose plaintext hash is
/// `plain`: the hash the relay holds for those bytes (sealing is deterministic).
/// `None` when the file cannot be read or the key derived.
#[must_use]
pub fn wire_hash_at(
    folder_id: &str,
    abs: &std::path::Path,
    plain: &str,
    encryption: Option<&VaultKey>,
) -> Option<String> {
    let Some(vault) = encryption else {
        return Some(plain.to_owned());
    };
    let key = vault.folder_key(folder_id).ok()?;
    upload::wire_hash(abs, Some(&key)).ok()
}

/// Whether the ledger's size for `row` fits one block, the stage batch's
/// limit. A negative size takes the chunked path.
#[must_use]
pub fn fits_one_block(row: &PendingRow) -> bool {
    usize::try_from(row.file_size).is_ok_and(|size| size <= BLOCK_SIZE)
}

/// The content bytes a staged `row` is expected to carry: its ledger size,
/// plus what sealing adds to its one block in an encrypted folder (an empty
/// file included, which is sealed as an empty block).
fn expected_wire_bytes(row: &PendingRow, encrypted: bool) -> usize {
    let plain = usize::try_from(row.file_size).unwrap_or(0);
    if encrypted {
        plain + SEAL_OVERHEAD
    } else {
        plain
    }
}

/// Split `items`, in order, into consecutive chunks of at most `max_items`
/// items and at most `max_bytes` by `bytes_of`. An item larger than
/// `max_bytes` on its own travels alone.
pub fn chunk_by_limits<T>(
    items: Vec<T>,
    max_items: usize,
    max_bytes: usize,
    bytes_of: impl Fn(&T) -> usize,
) -> Vec<Vec<T>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    let mut current_bytes = 0usize;
    for item in items {
        let bytes = bytes_of(&item);
        if !current.is_empty()
            && (current.len() >= max_items || current_bytes.saturating_add(bytes) > max_bytes)
        {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(bytes);
        current.push(item);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Announce the pass's metadata rows, batch by batch, in [`announce_order`].
/// Returns the report of every row that settled, and the claimed file rows
/// whose move has to travel as a content upload after all
/// ([`RenameSettle::UploadContent`]).
pub async fn announce_all(
    engine: &SyncEngine,
    relay: &RelayClient,
    mut jobs: Vec<AnnounceJob>,
) -> (Vec<RowReport>, Vec<ContentJob>) {
    jobs.sort_by_key(announce_order);
    let mut reports = Vec::new();
    let mut uploads = Vec::new();
    for chunk in chunk_by_limits(jobs, ANNOUNCE_BATCH_MAX_ENTRIES, usize::MAX, |_| 0) {
        // Claim only once the relay serves the batch, so a row waiting out a
        // rate-limit pause still reads as queued.
        relay.wait_open(&Budget::BATCH).await;
        let mut sending = Vec::new();
        for job in chunk {
            match claim_announce(engine, &job).await {
                Ok(true) => sending.push(job),
                Ok(false) => reports.push(RowReport::new(&job.row, Ok(RowOutcome::LEFT_QUEUED))),
                Err(e) => reports.push(RowReport::new(&job.row, Err(e))),
            }
        }
        if sending.is_empty() {
            continue;
        }
        let entries: Vec<AnnounceRequest> = sending
            .iter()
            .map(|job| announce_request(relay.device_id(), job))
            .collect();
        let answers = relay.announce_batch(&entries).await;
        for (job, answer) in sending.into_iter().zip(answers) {
            let answer = answer.as_ref().map_err(|e| &**e);
            let outcome = match &job.kind {
                AnnounceKind::Delete => settle::settle_delete(engine, &job.row, answer).await,
                AnnounceKind::Retire => settle::settle_retire(engine, &job.row, answer).await,
                AnnounceKind::Directory => settle::settle_dir(engine, &job.row, answer).await,
                AnnounceKind::FileRename { wire_hash } => {
                    match settle::settle_rename(engine, &job.row, wire_hash, answer).await {
                        RenameSettle::Settled(outcome) => outcome,
                        RenameSettle::UploadContent => {
                            uploads.push(ContentJob {
                                row: job.row,
                                claimed: true,
                            });
                            continue;
                        }
                    }
                }
            };
            reports.push(RowReport::new(&job.row, outcome));
        }
    }
    (reports, uploads)
}

/// Claim an announce row right before its batch is sent: re-read the folder's
/// halt, then CAS a directory or a file move to `uploading`. A tombstone is not
/// claimed but confirmed ([`confirm_delete`]). `false` leaves the row queued.
async fn claim_announce(
    engine: &SyncEngine,
    job: &AnnounceJob,
) -> Result<bool, crate::sync::SyncError> {
    if !engine.may_sync(&job.row.sync_folder) {
        return Ok(false);
    }
    match job.kind {
        AnnounceKind::Delete => confirm_delete(engine, &job.row).await,
        AnnounceKind::Retire => Ok(true),
        AnnounceKind::Directory | AnnounceKind::FileRename { .. } => {
            Ok(engine.db().mark_uploading(job.row.id).await?)
        }
    }
}

/// Whether the tombstone `row` is still to be announced: the last look at its
/// path ([`crate::db::DbHandle::confirm_tombstone`]). When the recorded node is
/// still there, its row is restored instead. A folder no longer configured
/// leaves the row queued.
async fn confirm_delete(
    engine: &SyncEngine,
    row: &PendingRow,
) -> Result<bool, crate::sync::SyncError> {
    let Some(root) = engine.root_of(&row.sync_folder) else {
        return Ok(false);
    };
    let rel = row.relative_path.clone();
    let content = if !row.is_directory && crate::scan::present_for_walk(&root, &rel) {
        read_node_content(engine, &row.sync_folder, &root.join(rel_to_native(&rel)))
    } else {
        None
    };
    let probe = rel.clone();
    let busy = BusyProbe::of(Arc::clone(engine.own_writes()), &row.sync_folder);
    let check = engine
        .db()
        .confirm_tombstone(row.id, rel.clone(), content, move |node| {
            node_at_path(&root, &probe, node, &busy)
        })
        .await?;
    match check {
        TombstoneCheck::Announce => Ok(true),
        TombstoneCheck::Changed => Ok(false),
        TombstoneCheck::Unread => {
            tracing::info!(folder = %row.sync_folder, path = %rel, identity = %row.file_identity_id,
                "the file a queued delete names is still at its path but could not be read; leaving the delete queued");
            Ok(false)
        }
        TombstoneCheck::Busy => {
            tracing::info!(folder = %row.sync_folder, path = %rel, identity = %row.file_identity_id,
                "one of the engine's writes is in flight at a queued delete's path; leaving the delete queued");
            engine.after_own_writes(&row.sync_folder, vec![rel], SyncEngine::wake);
            Ok(false)
        }
        TombstoneCheck::Restored(status) => {
            tracing::warn!(folder = %row.sync_folder, path = %rel, identity = %row.file_identity_id,
                status = status.as_str(),
                "the node a queued delete names is still at its path; restored its row instead of announcing the delete");
            // This pass settled nothing for the row, so the drain may stop
            // here; a `pending` row it restored still has to upload.
            engine.wake();
            Ok(false)
        }
    }
}

/// What the file at `abs` holds on disk, for a tombstone whose node may still
/// be there. `None` when it is not a regular file, cannot be read, or its
/// folder's key is missing.
fn read_node_content(
    engine: &SyncEngine,
    folder_id: &str,
    abs: &std::path::Path,
) -> Option<NodeContent> {
    let key = engine.folder_key(folder_id).ok()?;
    let DiskState::File { len, mtime } = DiskState::of(abs) else {
        return None;
    };
    let file_hash = crate::scan::hash::hash_file(abs).ok()?;
    let wire_hash = match key {
        Some(key) => upload::wire_hash(abs, Some(&key)).ok()?,
        None => file_hash.clone(),
    };
    Some(NodeContent {
        file_hash,
        wire_hash,
        file_size: i64::try_from(len).unwrap_or(i64::MAX),
        last_modified: mtime,
    })
}

/// What `rel` under `root` holds against what a tombstone's row recorded
/// (`node`): the same node when the file IDs name one node, or, when either
/// side has none, a node alike when the kind matches and a file keeps the
/// recorded size and modification time. An empty path is asked of `busy`
/// after the disk, as [`BusyProbe`] requires.
fn node_at_path(
    root: &std::path::Path,
    rel: &str,
    node: &TombstonedNode,
    busy: &BusyProbe,
) -> NodeAtPath {
    let empty = || {
        if busy.defers([rel]) {
            NodeAtPath::Busy
        } else {
            NodeAtPath::Absent
        }
    };
    if !crate::scan::present_for_walk(root, rel) {
        return empty();
    }
    let abs = root.join(rel_to_native(rel));
    let Ok(Stat {
        meta,
        file_id: live,
        ..
    }) = file_id::lstat(Volume::of(root), &abs)
    else {
        return empty();
    };
    if meta.is_dir() != node.is_directory {
        return NodeAtPath::Other;
    }
    match (live, &node.file_id) {
        (Some(live), Some(stored)) if live.names_same_node(stored) => NodeAtPath::SameNode,
        (Some(_), Some(_)) => NodeAtPath::Other,
        _ if node.is_directory
            || DiskState::from_metadata(&meta)
                == DiskState::File {
                    len: u64::try_from(node.file_size).unwrap_or(0),
                    mtime: node.last_modified,
                } =>
        {
            NodeAtPath::Alike
        }
        _ => NodeAtPath::Other,
    }
}

/// The announce entry for one row. Every entry carries `held_change_seq`, the
/// ordering this device holds for the identity. A tombstone omits
/// `last_modified`, and a directory that is not renamed is announced as
/// `created` whatever the row's derived event type.
fn announce_request(device_id: &str, job: &AnnounceJob) -> AnnounceRequest {
    let row = &job.row;
    let (event_type, old_path, file_hash, last_modified, is_dir) = match &job.kind {
        AnnounceKind::Delete | AnnounceKind::Retire => (
            FileEventType::Deleted,
            String::new(),
            String::new(),
            String::new(),
            false,
        ),
        AnnounceKind::Directory => (
            if row.old_path.is_empty() {
                FileEventType::Created
            } else {
                FileEventType::Renamed
            },
            row.old_path.clone(),
            String::new(),
            crate::db::time::nanos_to_wire(row.last_modified),
            true,
        ),
        AnnounceKind::FileRename { wire_hash } => (
            FileEventType::Renamed,
            row.old_path.clone(),
            wire_hash.clone(),
            crate::db::time::nanos_to_wire(row.last_modified),
            false,
        ),
    };
    AnnounceRequest {
        device_id: device_id.to_owned(),
        folder_id: row.sync_folder.clone(),
        file_identity_id: row.file_identity_id.clone(),
        file_path: row.relative_path.clone(),
        old_path,
        event_type: event_type.as_str().to_owned(),
        file_hash,
        file_size: 0,
        last_modified,
        is_dir,
        held_change_seq: row.remote_seq,
        base_content_seq: match job.kind {
            AnnounceKind::Delete | AnnounceKind::Retire => row.remote_content_seq,
            AnnounceKind::Directory | AnnounceKind::FileRename { .. } => 0,
        },
        replaces: wire_replaces(row),
        parent_identity_id: match job.kind {
            AnnounceKind::Delete | AnnounceKind::Retire => None,
            AnnounceKind::Directory | AnnounceKind::FileRename { .. } => row.parent.wire(),
        },
        deleted_under: match job.kind {
            AnnounceKind::Delete => row.deleted_under.as_ref().map(wire_deleted_under),
            AnnounceKind::Retire | AnnounceKind::Directory | AnnounceKind::FileRename { .. } => {
                None
            }
        },
        more_follows: matches!(job.kind, AnnounceKind::Delete)
            && row
                .deleted_under
                .as_ref()
                .is_some_and(|list| list.more_follows),
    }
}

/// The wire list of a directory delete: each row it deletes with the
/// directory, with the orderings this device holds for it.
fn wire_deleted_under(list: &DeletedUnder) -> Vec<DeletedRow> {
    list.rows
        .iter()
        .map(|listed| DeletedRow {
            file_identity_id: listed.file_identity_id.clone(),
            held_change_seq: listed.remote_seq,
            base_content_seq: listed.remote_content_seq,
        })
        .collect()
}

/// Stage and publish the pass's one-block files, at most
/// [`STAGE_REQUESTS_IN_FLIGHT`] batches at once, each re-split on the bytes
/// actually read. Returns every settled row's report, and the claimed rows
/// whose file outgrew one block, for the chunked path.
pub async fn stage_all(
    engine: &SyncEngine,
    relay: &RelayClient,
    jobs: Vec<ContentJob>,
) -> (Vec<RowReport>, Vec<ContentJob>) {
    let encrypted = engine.encryption().is_some();
    let planned = chunk_by_limits(
        jobs,
        UPLOAD_BATCH_MAX_ITEMS,
        UPLOAD_BATCH_MAX_BYTES,
        |job| expected_wire_bytes(&job.row, encrypted),
    );
    let done: Vec<(Vec<RowReport>, Vec<ContentJob>)> = futures_util::stream::iter(
        planned
            .into_iter()
            .map(|batch| stage_batch(engine, relay, batch)),
    )
    .buffer_unordered(STAGE_REQUESTS_IN_FLIGHT)
    .collect()
    .await;
    let mut reports = Vec::new();
    let mut grown = Vec::new();
    for (batch_reports, batch_grown) in done {
        reports.extend(batch_reports);
        grown.extend(batch_grown);
    }
    (reports, grown)
}

/// A claimed file read whole, ready to stage.
struct ReadyFile {
    row: PendingRow,
    abs: PathBuf,
    item: StageItem,
}

/// What preparing one file for the stage batch came to.
enum Prepared {
    Ready(Box<ReadyFile>),
    /// The file holds more than one block now: the chunked path takes it.
    Grown(ContentJob),
    Settled(RowReport),
}

/// One planned stage batch: claim and read its files once the relay serves
/// the batch, then stage and publish them in requests within the limits.
async fn stage_batch(
    engine: &SyncEngine,
    relay: &RelayClient,
    jobs: Vec<ContentJob>,
) -> (Vec<RowReport>, Vec<ContentJob>) {
    relay.wait_open(&Budget::BATCH).await;
    let mut reports = Vec::new();
    let mut grown = Vec::new();
    let mut ready = Vec::new();
    for job in jobs {
        match prepare(engine, job).await {
            Prepared::Ready(file) => ready.push(*file),
            Prepared::Grown(job) => grown.push(job),
            Prepared::Settled(report) => reports.push(report),
        }
    }
    for files in chunk_by_limits(
        ready,
        UPLOAD_BATCH_MAX_ITEMS,
        UPLOAD_BATCH_MAX_BYTES,
        |file| file.item.content.len(),
    ) {
        reports.extend(stage_and_finalize(engine, relay, files).await);
    }
    (reports, grown)
}

/// Claim one file row (unless the pass already has), then read it whole, with
/// the same halt checks and outcomes as the chunked path.
async fn prepare(engine: &SyncEngine, job: ContentJob) -> Prepared {
    let row = job.row;
    if !job.claimed {
        if !engine.may_sync(&row.sync_folder) {
            return Prepared::Settled(RowReport::new(&row, Ok(RowOutcome::LEFT_QUEUED)));
        }
        match engine.db().mark_uploading(row.id).await {
            Ok(true) => {}
            Ok(false) => {
                return Prepared::Settled(RowReport::new(&row, Ok(RowOutcome::LEFT_QUEUED)));
            }
            Err(e) => return Prepared::Settled(RowReport::new(&row, Err(e.into()))),
        }
    }
    let Some(root) = engine.root_of(&row.sync_folder) else {
        // No configured root: requeue rather than leave the row `uploading`.
        let outcome = engine
            .db()
            .reset_to_pending(row.id)
            .await
            .map(|()| RowOutcome::LEFT_QUEUED)
            .map_err(Into::into);
        return Prepared::Settled(RowReport::new(&row, outcome));
    };
    if let Some(aborted) =
        upload::abort_if_halted_before_send(&row.relative_path, !engine.may_sync(&row.sync_folder))
    {
        let outcome = settle::settle_upload(engine, &row, aborted).await;
        return Prepared::Settled(RowReport::new(&row, outcome));
    }
    let abs = root.join(rel_to_native(&row.relative_path));
    let read = engine
        .folder_key(&row.sync_folder)
        .map_err(std::io::Error::other)
        .and_then(|key| upload::read_single_block(&abs, key.as_ref()));
    match read {
        Ok(Some(block)) => {
            let item = StageItem {
                folder_id: row.sync_folder.clone(),
                file_identity_id: row.file_identity_id.clone(),
                file_path: row.relative_path.clone(),
                old_path: row.old_path.clone(),
                event_type: row.event_type().as_str().to_owned(),
                file_hash: block.wire_hash,
                file_size: block.file_size,
                last_modified: crate::db::time::nanos_to_wire(row.last_modified),
                base_content_seq: row.remote_content_seq,
                content: block.content,
                replaces: wire_replaces(&row),
                parent_identity_id: row.parent.wire(),
                held_change_seq: row.remote_seq,
            };
            Prepared::Ready(Box::new(ReadyFile { row, abs, item }))
        }
        Ok(None) => Prepared::Grown(ContentJob { row, claimed: true }),
        Err(e) => {
            let failure = upload::read_failure(&abs, &e);
            let outcome = settle::settle_upload_failure(engine, &row, &failure).await;
            Prepared::Settled(RowReport::new(&row, outcome))
        }
    }
}

/// A staged file waiting for the finalize batch.
struct StagedFile {
    row: PendingRow,
    abs: PathBuf,
    wire_hash: String,
}

/// Stage `files` in one request, run each staged file past the vanish and halt
/// guards, and publish the survivors in one finalize request. Every file
/// settles on its own element's answer, or on the guard that stopped it.
async fn stage_and_finalize(
    engine: &SyncEngine,
    relay: &RelayClient,
    files: Vec<ReadyFile>,
) -> Vec<RowReport> {
    let (staged, items): (Vec<StagedFile>, Vec<StageItem>) = files
        .into_iter()
        .map(|file| {
            let staged = StagedFile {
                row: file.row,
                abs: file.abs,
                wire_hash: file.item.file_hash.clone(),
            };
            (staged, file.item)
        })
        .unzip();
    let answers = relay.upload_stage_batch(&items).await;
    drop(items);

    let mut reports = Vec::new();
    let mut finalizing: Vec<(StagedFile, String)> = Vec::new();
    for (file, answer) in staged.into_iter().zip(answers) {
        let stage = match answer {
            Ok(stage) => stage,
            Err(e) => {
                let outcome = settle::settle_upload_failure(engine, &file.row, &e).await;
                reports.push(RowReport::new(&file.row, outcome));
                continue;
            }
        };
        tracing::debug!(path = %file.row.relative_path, upload = %stage.upload_id, stored = stage.stored, "staged for the batch finalize");
        let folder = &file.row.sync_folder;
        match upload::abort_before_finalize(&file.abs, &file.row.relative_path, || {
            !engine.may_sync(folder)
        }) {
            Some(aborted) => {
                let outcome = settle::settle_upload(engine, &file.row, aborted).await;
                reports.push(RowReport::new(&file.row, outcome));
            }
            None => finalizing.push((file, stage.upload_id)),
        }
    }
    if finalizing.is_empty() {
        return reports;
    }

    let upload_ids: Vec<String> = finalizing.iter().map(|(_, id)| id.clone()).collect();
    let answers = relay.upload_finalize_batch(&upload_ids).await;
    for ((file, _), answer) in finalizing.into_iter().zip(answers) {
        let outcome = match answer {
            Ok(finalize) => {
                let finalized = UploadOutcome::Finalized {
                    finalize,
                    wire_hash: file.wire_hash,
                };
                settle::settle_upload(engine, &file.row, finalized).await
            }
            Err(e) => settle::settle_upload_failure(engine, &file.row, &e).await,
        };
        reports.push(RowReport::new(&file.row, outcome));
    }
    reports
}

#[cfg(test)]
mod tests {
    use syncden_ipc_contract::files::FileStatus;

    use super::*;

    /// A queued file row: `rel` created, `size` bytes, plaintext hash `plain`.
    fn file_row(rel: &str, size: i64) -> PendingRow {
        PendingRow {
            id: 1,
            file_identity_id: format!("id-{rel}"),
            relative_path: rel.to_owned(),
            sync_folder: "f".to_owned(),
            old_path: String::new(),
            status: FileStatus::Pending,
            file_hash: "plain".to_owned(),
            file_size: size,
            last_modified: 0,
            version: 1,
            is_directory: false,
            remote_seq: 0,
            remote_content_seq: 0,
            remote_hash: String::new(),
            replaces: Vec::new(),
            parent: ParentRef::Root,
            deleted_under: None,
        }
    }

    /// A file moved from `old` to `rel` after it settled at ordering 4 with
    /// wire hash `remote_hash`.
    fn renamed_row(rel: &str, old: &str, remote_hash: &str) -> PendingRow {
        PendingRow {
            old_path: old.to_owned(),
            version: 2,
            remote_seq: 4,
            remote_hash: remote_hash.to_owned(),
            ..file_row(rel, 10)
        }
    }

    fn plan(rows: Vec<PendingRow>) -> PassPlan {
        plan_pass(rows, None, |_| true, |row| Some(row.file_hash.clone()))
    }

    /// `rows` planned under a published per-file limit of `max_file_size`.
    fn plan_under(rows: Vec<PendingRow>, max_file_size: i64) -> PassPlan {
        let limit = UploadLimit {
            max_file_size,
            upgrade_raises: false,
        };
        plan_pass(
            rows,
            Some(limit),
            |_| true,
            |row| Some(row.file_hash.clone()),
        )
    }

    fn paths(jobs: &[ContentJob]) -> Vec<&str> {
        jobs.iter().map(|j| j.row.relative_path.as_str()).collect()
    }

    fn test_key() -> VaultKey {
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        VaultKey::from_bytes(&raw).unwrap()
    }

    #[test]
    fn a_halted_folders_rows_are_left_out_of_every_bucket() {
        let mut other = file_row("b.txt", 1);
        other.sync_folder = "paused".to_owned();
        let plan = plan_pass(
            vec![file_row("a.txt", 1), other],
            None,
            |folder| folder != "paused",
            |_| None,
        );
        assert_eq!(plan.halted.len(), 1);
        assert_eq!(plan.halted[0].relative_path, "b.txt");
        assert_eq!(paths(&plan.staged), ["a.txt"]);
        assert!(plan.announces.is_empty() && plan.chunked.is_empty());
    }

    /// A directory row `rel` with identity `id-<rel>`.
    fn dir_row(rel: &str) -> PendingRow {
        PendingRow {
            is_directory: true,
            ..file_row(rel, 0)
        }
    }

    /// `row` placed in the folder `rel`, whose create has reached the relay
    /// or not.
    fn inside(mut row: PendingRow, rel: &str, sent: bool) -> PendingRow {
        row.parent = ParentRef::Dir {
            identity: format!("id-{rel}"),
            sent,
        };
        row
    }

    #[test]
    fn a_row_waits_for_its_unsent_folder_unless_the_pass_announces_it() {
        let plan = plan(vec![
            dir_row("new"),
            inside(file_row("new/a.txt", 1), "new", false),
            inside(file_row("other/b.txt", 1), "other", false),
            inside(file_row("known/c.txt", 1), "known", true),
        ]);
        assert_eq!(paths(&plan.staged), ["new/a.txt", "known/c.txt"]);
        assert_eq!(plan.waiting.len(), 1);
        assert_eq!(plan.waiting[0].relative_path, "other/b.txt");
    }

    #[test]
    fn a_delete_in_an_unsent_folder_does_not_wait() {
        let mut row = inside(file_row("other/gone.txt", 1), "other", false);
        row.status = FileStatus::PendingDelete;
        let plan = plan(vec![row]);
        assert!(plan.waiting.is_empty());
        assert_eq!(plan.announces[0].kind, AnnounceKind::Delete);
    }

    #[test]
    fn announces_go_folders_first_then_moves_then_deletes_deepest_first() {
        let job = |row: PendingRow, kind: AnnounceKind| AnnounceJob { row, kind };
        let mut jobs = [
            job(file_row("a/gone.txt", 1), AnnounceKind::Delete),
            job(file_row("x", 0), AnnounceKind::Delete),
            job(
                renamed_row("a/b/moved.txt", "moved.txt", "wire"),
                AnnounceKind::FileRename {
                    wire_hash: "wire".to_owned(),
                },
            ),
            job(dir_row("a/b"), AnnounceKind::Directory),
            job(dir_row("a"), AnnounceKind::Directory),
        ];
        jobs.sort_by_key(announce_order);
        let order: Vec<&str> = jobs.iter().map(|j| j.row.relative_path.as_str()).collect();
        assert_eq!(order, ["a", "a/b", "a/b/moved.txt", "a/gone.txt", "x"]);
    }

    #[test]
    fn a_folder_or_a_move_names_its_folder_and_a_delete_names_none() {
        let dir = AnnounceJob {
            row: inside(dir_row("a/b"), "a", true),
            kind: AnnounceKind::Directory,
        };
        assert_eq!(
            announce_request("dev", &dir).parent_identity_id,
            Some("id-a".to_owned())
        );
        let delete = AnnounceJob {
            row: inside(file_row("a/gone.txt", 1), "a", true),
            kind: AnnounceKind::Delete,
        };
        assert_eq!(announce_request("dev", &delete).parent_identity_id, None);
    }

    #[test]
    fn a_tombstone_is_announced_as_a_delete() {
        let mut row = file_row("gone.txt", 1);
        row.status = FileStatus::PendingDelete;
        let plan = plan(vec![row]);
        assert_eq!(plan.announces.len(), 1);
        assert_eq!(plan.announces[0].kind, AnnounceKind::Delete);
    }

    #[test]
    fn a_directory_tombstone_is_announced_as_a_delete() {
        let mut row = file_row("docs", 0);
        row.is_directory = true;
        row.status = FileStatus::PendingDelete;
        assert_eq!(plan(vec![row]).announces[0].kind, AnnounceKind::Delete);
    }

    #[test]
    fn a_directory_is_announced_as_metadata() {
        let mut row = file_row("docs", 0);
        row.is_directory = true;
        assert_eq!(plan(vec![row]).announces[0].kind, AnnounceKind::Directory);
    }

    #[test]
    fn a_file_of_one_block_is_staged_and_a_larger_one_is_chunked() {
        let block = i64::try_from(BLOCK_SIZE).unwrap();
        let plan = plan(vec![
            file_row("empty.txt", 0),
            file_row("full.bin", block),
            file_row("big.bin", block + 1),
        ]);
        assert_eq!(paths(&plan.staged), ["empty.txt", "full.bin"]);
        assert_eq!(paths(&plan.chunked), ["big.bin"]);
        assert!(plan.staged.iter().all(|j| !j.claimed));
    }

    #[test]
    fn a_rename_of_the_content_the_relay_holds_is_announced_as_a_move() {
        let row = renamed_row("new.txt", "old.txt", "plain");
        let plan = plan(vec![row]);
        assert_eq!(
            plan.announces[0].kind,
            AnnounceKind::FileRename {
                wire_hash: "plain".to_owned()
            }
        );
    }

    #[test]
    fn a_rename_with_changed_content_uploads_the_content() {
        let row = renamed_row("new.txt", "old.txt", "what-the-relay-holds");
        let plan = plan(vec![row]);
        assert!(plan.announces.is_empty());
        assert_eq!(paths(&plan.staged), ["new.txt"]);
    }

    #[test]
    fn a_rename_of_a_file_the_relay_never_held_uploads_the_content() {
        let mut row = renamed_row("new.txt", "old.txt", "plain");
        row.remote_seq = 0;
        assert!(plan(vec![row]).announces.is_empty());
        let mut row = renamed_row("new.txt", "old.txt", "");
        row.file_hash = String::new();
        assert!(plan(vec![row]).announces.is_empty());
    }

    #[test]
    fn a_rename_whose_file_cannot_be_read_uploads_the_content() {
        let row = renamed_row("new.txt", "old.txt", "plain");
        let plan = plan_pass(vec![row], None, |_| true, |_| None);
        assert!(plan.announces.is_empty());
        assert_eq!(paths(&plan.staged), ["new.txt"]);
    }

    #[test]
    fn a_file_over_the_known_limit_is_parked_without_a_relay_call() {
        let plan = plan_under(
            vec![file_row("game.nds", 101), file_row("game.sav", 100)],
            100,
        );
        assert_eq!(paths(&plan.too_large), ["game.nds"]);
        assert_eq!(paths(&plan.staged), ["game.sav"]);
        assert!(plan.chunked.is_empty());
    }

    #[test]
    fn with_no_known_limit_every_file_is_sent() {
        let plan = plan(vec![file_row("game.nds", i64::MAX)]);
        assert!(plan.too_large.is_empty());
        assert_eq!(paths(&plan.chunked), ["game.nds"]);
    }

    #[test]
    fn a_move_of_a_synced_file_over_the_limit_is_still_announced() {
        let mut row = renamed_row("roms/game.nds", "game.nds", "plain");
        row.file_size = 101;
        let plan = plan_under(vec![row], 100);
        assert!(plan.too_large.is_empty());
        assert_eq!(
            plan.announces[0].kind,
            AnnounceKind::FileRename {
                wire_hash: "plain".to_owned()
            }
        );
    }

    #[test]
    fn a_delete_of_a_file_over_the_limit_is_still_announced() {
        let mut row = file_row("game.nds", 101);
        row.status = FileStatus::PendingDelete;
        let plan = plan_under(vec![row], 100);
        assert!(plan.too_large.is_empty());
        assert_eq!(plan.announces[0].kind, AnnounceKind::Delete);
    }

    #[test]
    fn a_move_the_relay_did_not_apply_is_parked_when_over_the_limit() {
        let mut plan = plan_under(Vec::new(), 100);
        plan.route_content(ContentJob {
            row: file_row("roms/game.nds", 101),
            claimed: true,
        });
        assert_eq!(paths(&plan.too_large), ["roms/game.nds"]);
    }

    #[test]
    fn a_plaintext_folders_wire_hash_is_the_ledger_hash() {
        let row = file_row("a.txt", 1);
        assert_eq!(
            current_wire_hash(&row, None, None),
            Some("plain".to_owned())
        );
    }

    #[test]
    fn an_encrypted_rename_is_a_move_only_when_the_sealed_content_matches() {
        let root =
            std::env::temp_dir().join(format!("syncden-batch-{}", crate::test_scratch::unique()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("new.txt"), b"same bytes").unwrap();
        let key = test_key();
        let folder = renamed_row("new.txt", "old.txt", "").sync_folder;
        let sealed = key
            .folder_key(&folder)
            .unwrap()
            .seal_block(b"same bytes", 0, true)
            .unwrap();
        let sealed_hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&sealed));
        let wire = |row: &PendingRow| current_wire_hash(row, Some(&root), Some(&key));

        let held = renamed_row("new.txt", "old.txt", &sealed_hash);
        assert_eq!(rename_only_hash(&held, wire), Some(sealed_hash.clone()));

        // The plaintext hash is not what an encrypted folder published.
        let plaintext_recorded = renamed_row("new.txt", "old.txt", "plain");
        assert_eq!(rename_only_hash(&plaintext_recorded, wire), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_content_upload_is_routed_by_its_ledger_size() {
        let mut plan = PassPlan::default();
        plan.route_content(ContentJob {
            row: file_row("small.txt", 5),
            claimed: true,
        });
        plan.route_content(ContentJob {
            row: file_row("big.bin", i64::try_from(BLOCK_SIZE).unwrap() + 1),
            claimed: true,
        });
        assert_eq!(paths(&plan.staged), ["small.txt"]);
        assert_eq!(paths(&plan.chunked), ["big.bin"]);
    }

    #[test]
    fn chunks_close_at_the_item_limit() {
        let chunks = chunk_by_limits((0..7).collect(), 3, usize::MAX, |_| 0);
        assert_eq!(chunks, vec![vec![0, 1, 2], vec![3, 4, 5], vec![6]]);
    }

    #[test]
    fn chunks_close_before_the_byte_limit() {
        let chunks = chunk_by_limits(vec![400, 400, 300, 500], 10, 1000, |b| *b);
        assert_eq!(chunks, vec![vec![400, 400], vec![300, 500]]);
    }

    #[test]
    fn an_item_over_the_byte_limit_travels_alone() {
        let chunks = chunk_by_limits(vec![10, 2000, 10], 10, 1000, |b| *b);
        assert_eq!(chunks, vec![vec![10], vec![2000], vec![10]]);
    }

    #[test]
    fn no_items_make_no_chunks() {
        assert!(chunk_by_limits(Vec::<u8>::new(), 3, 10, |_| 1).is_empty());
    }

    #[test]
    fn a_full_stage_batch_of_one_block_files_stays_within_the_limits() {
        let block = BLOCK_SIZE + SEAL_OVERHEAD;
        let chunks = chunk_by_limits(
            vec![block; 9],
            UPLOAD_BATCH_MAX_ITEMS,
            UPLOAD_BATCH_MAX_BYTES,
            |b| *b,
        );
        assert!(
            chunks
                .iter()
                .all(|c| c.iter().sum::<usize>() <= UPLOAD_BATCH_MAX_BYTES)
        );
        assert_eq!(chunks.iter().map(Vec::len).sum::<usize>(), 9);
    }

    #[test]
    fn an_encrypted_file_is_expected_to_carry_its_seal_overhead() {
        let row = file_row("a.txt", 10);
        assert_eq!(expected_wire_bytes(&row, false), 10);
        assert_eq!(expected_wire_bytes(&row, true), 10 + SEAL_OVERHEAD);
        assert_eq!(expected_wire_bytes(&file_row("e", 0), true), SEAL_OVERHEAD);
        assert_eq!(expected_wire_bytes(&file_row("e", 0), false), 0);
    }

    #[test]
    fn a_tombstone_entry_omits_the_mtime_and_carries_the_held_ordering() {
        let mut row = file_row("gone.txt", 1);
        row.status = FileStatus::PendingDelete;
        row.remote_seq = 8;
        row.last_modified = 1_000;
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::Delete,
            },
        );
        assert_eq!(entry.event_type, "deleted");
        assert!(entry.last_modified.is_empty());
        assert_eq!(entry.held_change_seq, 8);
        assert!(!entry.is_dir);
    }

    #[test]
    fn a_folder_delete_entry_lists_what_it_deletes() {
        let mut row = file_row("docs", 1);
        row.status = FileStatus::PendingDelete;
        row.is_directory = true;
        row.deleted_under = Some(DeletedUnder {
            rows: vec![crate::db::folder_deletes::ListedDelete {
                id: 7,
                file_identity_id: "id-a".to_owned(),
                remote_seq: 5,
                remote_content_seq: 4,
            }],
            more_follows: true,
        });
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::Delete,
            },
        );
        assert_eq!(
            entry.deleted_under,
            Some(vec![DeletedRow {
                file_identity_id: "id-a".to_owned(),
                held_change_seq: 5,
                base_content_seq: 4,
            }])
        );
        assert!(entry.more_follows);
    }

    #[test]
    fn a_file_delete_entry_lists_nothing() {
        let mut row = file_row("gone.txt", 1);
        row.status = FileStatus::PendingDelete;
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::Delete,
            },
        );
        assert_eq!(entry.deleted_under, None);
        assert!(!entry.more_follows);
    }

    #[test]
    fn a_revived_directory_is_announced_as_created() {
        let mut row = file_row("out", 0);
        row.is_directory = true;
        row.version = 3;
        row.remote_seq = 5;
        assert_eq!(row.event_type(), FileEventType::Modified);
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::Directory,
            },
        );
        assert_eq!(entry.event_type, "created");
        assert!(entry.old_path.is_empty());
        assert!(entry.is_dir);
    }

    #[test]
    fn a_renamed_directory_is_announced_as_renamed() {
        let mut row = file_row("new_dir", 0);
        row.is_directory = true;
        row.old_path = "old_dir".to_owned();
        row.remote_seq = 5;
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::Directory,
            },
        );
        assert_eq!(entry.event_type, "renamed");
        assert_eq!(entry.old_path, "old_dir");
        assert_eq!(entry.held_change_seq, 5);
    }

    #[test]
    fn a_move_entry_is_a_file_rename_with_the_held_ordering_and_wire_hash() {
        let row = renamed_row("new.txt", "old.txt", "wire");
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::FileRename {
                    wire_hash: "wire".to_owned(),
                },
            },
        );
        assert_eq!(entry.event_type, "renamed");
        assert_eq!(entry.old_path, "old.txt");
        assert_eq!(entry.file_hash, "wire");
        assert_eq!(entry.held_change_seq, 4);
        assert!(!entry.is_dir);
    }

    #[test]
    fn a_move_entry_names_the_files_the_move_replaced() {
        let mut row = renamed_row("draft.txt", "outline.txt", "wire");
        row.replaces = vec![crate::db::replaced_identities::Replaced {
            file_identity_id: "id-draft".to_owned(),
            held_content_seq: 7,
        }];
        let entry = announce_request(
            "dev",
            &AnnounceJob {
                row,
                kind: AnnounceKind::FileRename {
                    wire_hash: "wire".to_owned(),
                },
            },
        );
        assert_eq!(
            entry.replaces,
            vec![ReplacedIdentity {
                file_identity_id: "id-draft".to_owned(),
                held_content_seq: 7,
            }]
        );
    }

    #[test]
    fn a_retire_is_announced_as_a_delete_of_the_replaced_file_it_last_saw() {
        let job = AnnounceJob::retire(OrphanReplaced {
            sync_folder: "f".to_owned(),
            file_identity_id: "id-draft".to_owned(),
            held_seq: 7,
            held_content_seq: 5,
            relative_path: "draft.txt".to_owned(),
        });
        let entry = announce_request("dev", &job);
        assert_eq!(entry.event_type, "deleted");
        assert_eq!(entry.file_identity_id, "id-draft");
        assert_eq!(entry.file_path, "draft.txt");
        assert_eq!(entry.folder_id, "f");
        assert_eq!(entry.held_change_seq, 7);
        assert_eq!(entry.base_content_seq, 5);
        assert!(entry.last_modified.is_empty());
        assert!(entry.replaces.is_empty());
    }

    #[test]
    fn a_retire_is_routed_as_an_unclaimed_announce() {
        // A retire has no ledger row to claim; `claim_announce` sends it as it
        // sends a tombstone, and the plan never sees it (the drain appends it).
        let job = AnnounceJob::retire(OrphanReplaced {
            sync_folder: "f".to_owned(),
            file_identity_id: "id-draft".to_owned(),
            held_seq: 7,
            held_content_seq: 5,
            relative_path: "draft.txt".to_owned(),
        });
        assert_eq!(job.kind, AnnounceKind::Retire);
        assert_eq!(job.row.id, 0);
        assert_eq!(job.row.status, FileStatus::PendingDelete);
    }

    // --- The disk check before a delete is announced ---

    fn scratch_root() -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("syncden-batch-{}", crate::test_scratch::unique()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// What a tombstone of the file at `rel` records now, with its file ID
    /// when `with_id`.
    fn recorded(root: &std::path::Path, rel: &str, with_id: bool) -> TombstonedNode {
        let abs = root.join(rel);
        let DiskState::File { len, mtime } = DiskState::of(&abs) else {
            unreachable!("{rel} is a file");
        };
        TombstonedNode {
            is_directory: false,
            file_id: with_id
                .then(|| Volume::of(root).and_then(|v| v.file_id_at(&abs)))
                .flatten(),
            file_size: i64::try_from(len).unwrap(),
            last_modified: mtime,
        }
    }

    #[test]
    fn an_empty_path_is_absent() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", true);
        std::fs::remove_file(root.join("a.txt")).unwrap();
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::Absent
        );
    }

    #[test]
    fn an_empty_path_under_an_engine_write_is_busy() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", true);
        std::fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
        let writes = Arc::new(crate::sync::OwnWrites::default());
        let _moving = writes.begin("f", "a.txt", DiskState::Absent);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        assert_eq!(node_at_path(&root, "a.txt", &node, &busy), NodeAtPath::Busy);
    }

    #[test]
    fn the_recorded_file_still_there_is_the_same_node() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", true);
        if node.file_id.is_none() {
            return; // a volume with no file IDs: the alike tests cover it
        }
        std::fs::write(root.join("a.txt"), b"edited in place").unwrap();
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::SameNode,
            "an edit keeps the node"
        );
    }

    #[test]
    fn another_file_at_the_path_is_another_node() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", true);
        if node.file_id.is_none() {
            return;
        }
        std::fs::write(root.join("b.txt"), b"hello").unwrap();
        std::fs::rename(root.join("b.txt"), root.join("a.txt")).unwrap();
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::Other
        );
    }

    #[test]
    fn a_file_with_no_recorded_id_and_the_same_stat_is_alike() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", false);
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::Alike
        );
    }

    #[test]
    fn a_file_with_no_recorded_id_and_another_length_is_another_node() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", false);
        std::fs::write(root.join("a.txt"), b"hello, and more").unwrap();
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::Other
        );
    }

    #[test]
    fn a_directory_where_a_file_was_is_another_node() {
        let root = scratch_root();
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        let node = recorded(&root, "a.txt", true);
        std::fs::remove_file(root.join("a.txt")).unwrap();
        std::fs::create_dir(root.join("a.txt")).unwrap();
        assert_eq!(
            node_at_path(&root, "a.txt", &node, &BusyProbe::idle()),
            NodeAtPath::Other
        );
    }
}
