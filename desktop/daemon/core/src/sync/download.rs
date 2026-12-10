//! Downloading one file: block by block when the relay lists blocks, else one
//! whole-file GET, verified, written to a sibling temp file and renamed into
//! place.
//!
//! The row records the hash, length and modification time read from the temp
//! before the rename, and the rename and settle run inside an [`OwnWrite`].

use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::crypto::{FolderKey, SEAL_OVERHEAD, VaultKey};
use crate::db::tracked_files::RemoteVersion;
use crate::relay::RelayClient;
use crate::relay::wire::BLOCK_SIZE;
use crate::scan::file_id::{self, FileId, Stat, Volume};
use crate::sync::{DiskState, OwnWrite, OwnWrites, SyncError, conflict, rel_to_native};

/// How many times to re-fetch a block whose hash fails verification.
const BLOCK_RETRIES: u32 = 3;

/// The outcome of one [`download_file`]: did it place the file, fail the fetch,
/// or abandon the placement because the local destination vanished mid-fetch?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadResult {
    /// Fetched, verified, placed, and the row is now `synced`; `size` is the
    /// placed file's on-disk length (the download queue's only known size).
    Synced { size: i64 },
    /// The fetch failed; the row is `error_download` with a backed-off
    /// `next_retry_at`.
    Failed,
    /// A halt stopped the fetch: the temp was dropped and the claim released,
    /// so the row is as it was before the fetch. Not retried by the caller.
    Halted,
    /// The destination the ledger recorded was moved or deleted during the
    /// fetch, so nothing was placed and the row is left to the watcher. Not
    /// retried by the caller.
    AbortedVanished,
    /// The row left `downloading` under another transition before the settle,
    /// which then matched nothing; that transition owns the row.
    Superseded,
}

/// The fully-resolved target of one download (the reconcile assembles it).
#[derive(Debug, Clone)]
pub struct DownloadTarget {
    pub folder_id: String,
    /// Forward-slash relative path within the folder.
    pub rel: String,
    pub file_identity_id: String,
    /// The relay `stored_file_id` to fetch.
    pub file_id: String,
    /// The manifest (wire) hash to verify the reassembled file against
    /// (the plaintext hash when unencrypted).
    pub wire_hash: String,
    /// The plaintext hash the ledger row at `rel` recorded when the reconcile
    /// decided this download, or empty when it held none. The pre-rename guard
    /// treats destination bytes that match neither this nor the fetch as diverged.
    pub ledger_hash: String,
    /// The entry's relay-assigned `change_seq`, recorded as the row's
    /// `remote_seq` on settle so the reconcile's ordering gate knows this
    /// version is held.
    pub change_seq: i64,
    /// The entry's `content_seq`, recorded as the row's `remote_content_seq`:
    /// the content version this device's next edit of the file is made on.
    pub content_seq: i64,
    /// The status a release restores when a halt stops the fetch; `None` when
    /// the claim inserted the row, which a release deletes.
    pub released_to: Option<syncden_ipc_contract::files::FileStatus>,
}

/// The collaborators a download borrows for its lifetime.
pub struct DownloadDeps<'a> {
    pub relay: &'a RelayClient,
    pub own_writes: &'a OwnWrites,
    pub db: &'a crate::db::DbHandle,
    pub counters: &'a crate::metrics::SyncCounters,
    pub encryption: Option<&'a VaultKey>,
    /// Consulted between block fetches: `true` halts the fetch (the folder was
    /// paused or is being removed, [`crate::sync::Halt`]). `None` never halts.
    pub halt: Option<&'a (dyn Fn() -> bool + Sync)>,
}

impl DownloadDeps<'_> {
    fn halted(&self) -> bool {
        self.halt.is_some_and(|halt| halt())
    }
}

/// Download one file: fetch, verify, atomically place it, and settle the row to
/// what was placed. `root` is the folder's absolute root. See
/// [`DownloadResult`] for the outcomes.
pub async fn download_file(
    deps: &DownloadDeps<'_>,
    root: &Path,
    target: &DownloadTarget,
) -> Result<DownloadResult, SyncError> {
    let dest = root.join(rel_to_native(&target.rel));
    // Lets the pre-rename guard detect a local edit or removal during the fetch.
    let pre_hash = hash_if_exists(&dest);
    let result = fetch_and_place(deps, &dest, root, target, pre_hash.as_deref()).await;
    let db = deps.db;

    match result {
        Ok(Placement::Halted) => {
            tracing::info!(path = %target.rel, "download: halted — the folder was paused or removed");
            release(db, target).await
        }
        Ok(Placement::Vanished) => {
            // The row is left to the watcher, which records the move or delete.
            tracing::info!(path = %target.rel, "download: destination vanished mid-fetch — placement abandoned (no resurrection)");
            Ok(DownloadResult::AbortedVanished)
        }
        Ok(Placement::Placed(placed)) => {
            // `placed` keeps the write in flight until this arm ends. The row
            // records the plaintext hash placed and the wire hash fetched.
            let settled = db
                .mark_synced_preserving_newer(
                    target.folder_id.clone(),
                    target.rel.clone(),
                    target.file_identity_id.clone(),
                    placed.hash.clone(),
                    target.wire_hash.clone(),
                    RemoteVersion::content(target.change_seq, target.content_seq),
                    placed.size,
                    placed.mtime,
                    placed.file_id.clone(),
                )
                .await?;
            if settled {
                return Ok(DownloadResult::Synced { size: placed.size });
            }
            tracing::info!(path = %target.rel, "download: row left `downloading` mid-fetch — settle superseded");
            take_back(deps, &dest, target, &placed).await?;
            Ok(DownloadResult::Superseded)
        }
        Err(e) => fail(db, target, &e).await,
    }
}

/// Route the row to `error_download`, schedule its retry and log it.
/// [`DownloadResult::Failed`] when the CAS took it,
/// [`DownloadResult::Superseded`] when the row had already left `downloading`.
async fn fail(
    db: &crate::db::DbHandle,
    target: &DownloadTarget,
    error: &SyncError,
) -> Result<DownloadResult, SyncError> {
    let failure = crate::sync::failure::download_failure(error);
    let reason = failure.reason.as_str();
    let Some(retry) = db
        .fail_download(target.folder_id.clone(), target.rel.clone(), failure)
        .await?
    else {
        tracing::info!(path = %target.rel, error = %error, "download: row left `downloading` mid-fetch — failure superseded");
        return Ok(DownloadResult::Superseded);
    };
    let retry_in_secs =
        (retry.next_retry_at - crate::db::time::now_utc_nanos()).max(0) / 1_000_000_000;
    tracing::warn!(
        path = %target.rel,
        folder = %target.folder_id,
        error = %error,
        reason,
        retry_count = retry.retry_count,
        retry_in_secs,
        "download failed; retrying on the durable ladder"
    );
    Ok(DownloadResult::Failed)
}

/// Put the claim back: [`DownloadResult::Halted`] when the CAS took it,
/// [`DownloadResult::Superseded`] when the row had already left `downloading`.
async fn release(
    db: &crate::db::DbHandle,
    target: &DownloadTarget,
) -> Result<DownloadResult, SyncError> {
    if db
        .release_download(
            target.folder_id.clone(),
            target.rel.clone(),
            target.released_to,
        )
        .await?
    {
        Ok(DownloadResult::Halted)
    } else {
        tracing::info!(path = %target.rel, "download: row left `downloading` mid-fetch — release superseded");
        Ok(DownloadResult::Superseded)
    }
}

/// Take back the bytes a superseded settle left at `dest`: when no row claims
/// the path and it still holds exactly what this fetch placed, they go to the
/// platform trash. A halted folder's disk is left alone.
async fn take_back(
    deps: &DownloadDeps<'_>,
    dest: &Path,
    target: &DownloadTarget,
    placed: &Placed<'_>,
) -> Result<(), SyncError> {
    if deps.halted()
        || deps
            .db
            .has_tracked_row(target.folder_id.clone(), target.rel.clone())
            .await?
    {
        return Ok(());
    }
    if DiskState::of(dest) != placed.leaves
        || crate::scan::hash::hash_file(dest).ok().as_deref() != Some(placed.hash.as_str())
    {
        return Ok(());
    }
    let _removal = deps
        .own_writes
        .begin(&target.folder_id, &target.rel, DiskState::Absent);
    match crate::os::trash::dispose_file(dest).await {
        Ok(disposal) => {
            tracing::info!(path = %target.rel, ?disposal, "download: took back a placement no row claims");
        }
        Err(e) => {
            tracing::warn!(path = %target.rel, error = %e, "download: taking back a placement no row claims failed");
        }
    }
    Ok(())
}

/// What the rename placed at the destination, read from the temp before it
/// moved, and the write it keeps in flight until the row settles.
struct Placed<'a> {
    /// The plaintext SHA-256.
    hash: String,
    size: i64,
    mtime: i64,
    /// The filesystem identity of the temp, which the rename carries to the
    /// destination.
    file_id: Option<FileId>,
    leaves: DiskState,
    _write: OwnWrite<'a>,
}

/// Whether [`fetch_and_place`] renamed the fetched bytes into the destination, or
/// abandoned the placement because the local destination vanished mid-fetch.
enum Placement<'a> {
    /// The temp was atomically renamed into `dest`.
    Placed(Placed<'a>),
    /// The destination existed at fetch start but was moved or deleted before
    /// the rename; the temp was dropped and no file was placed.
    Vanished,
    /// The folder was halted mid-fetch; the temp was dropped and no file was
    /// placed, and the caller releases the claim.
    Halted,
}

/// Whether a fetch ran to its end or stopped because the folder was halted
/// (at a block boundary, or before the single GET).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetch {
    Complete,
    Halted,
}

/// Fetch the bytes, verify them, and rename them into `dest`. Errors on any
/// verify or IO failure; see [`Placement`] for the other outcomes.
async fn fetch_and_place<'a>(
    deps: &DownloadDeps<'a>,
    dest: &Path,
    root: &Path,
    target: &DownloadTarget,
    pre_hash: Option<&str>,
) -> Result<Placement<'a>, SyncError> {
    let relay = deps.relay;
    let tmp = TempFile::new(temp_path(dest));

    // Never place into a root that is gone, which would recreate it.
    if !root.is_dir() {
        return Err(io_terminal(format!(
            "folder root {} is not a directory",
            root.display()
        )));
    }
    // The temp is a sibling of `dest`, so the parent must exist before the write.
    if let Some(parent) = dest.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(io_terminal(format!(
            "create parent {}: {e}",
            parent.display()
        )));
    }

    let manifest = relay.block_manifest(&target.file_id).await?;
    let chunked = manifest.filter(|m| !m.blocks.is_empty());

    let fetched = match chunked {
        Some(m) => write_chunked(deps, &tmp.path, &m, target).await?,
        None => write_whole(deps, &tmp.path, target).await?,
    };
    if fetched == Fetch::Halted {
        return Ok(Placement::Halted);
    }

    // Read from the temp before the guards, so nothing slow sits between their
    // look at the destination and the rename.
    let hash = crate::scan::hash::hash_file(&tmp.path)
        .map_err(|e| io_terminal(format!("hash temp {}: {e}", tmp.path.display())))?;
    // The rename keeps the node, so the temp's file ID is the placed file's.
    let Stat { meta, file_id, .. } = file_id::lstat(Volume::of(root), &tmp.path)
        .map_err(|e| io_terminal(format!("stat temp {}: {e}", tmp.path.display())))?;
    let leaves = DiskState::from_metadata(&meta);

    // A tracked destination that was moved or deleted during the fetch is not
    // recreated: the placement is abandoned and the row left to the watcher.
    if pre_hash.is_some()
        && !target.ledger_hash.is_empty()
        && std::fs::symlink_metadata(dest).is_err()
    {
        return Ok(Placement::Vanished);
    }

    // Local bytes the rename would replace are kept as a conflict copy first;
    // if they cannot be kept, the placement fails instead.
    preserve_local_if_diverged(root, dest, pre_hash, &hash, target, deps)?;

    // In flight from before the rename until the row settles: the watcher
    // holds every event on the path until then.
    let write = deps
        .own_writes
        .begin(&target.folder_id, &target.rel, leaves);
    crate::os::rename::rename(&tmp.path, dest)
        .map_err(|e| io_terminal(format!("rename into {}: {e}", dest.display())))?;
    tmp.disarm();
    Ok(Placement::Placed(Placed {
        hash,
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        mtime: meta
            .modified()
            .map_or(0, crate::db::time::system_time_to_nanos),
        file_id,
        leaves,
        _write: write,
    }))
}

/// The fetch's sibling temp file, removed when dropped (including when the
/// fetch is cancelled) unless the rename into place disarmed it.
pub(super) struct TempFile {
    path: PathBuf,
    armed: bool,
}

impl TempFile {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// The temp was renamed away: nothing to remove.
    pub(super) fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Reassemble a chunked file into the temp path, each block verified against its
/// stored hash. Plaintext blocks are written at their offsets; encrypted blocks
/// are opened in index order and written sequentially. A halt between blocks
/// answers [`Fetch::Halted`].
async fn write_chunked(
    deps: &DownloadDeps<'_>,
    tmp: &Path,
    manifest: &crate::relay::wire::BlockManifestResponse,
    target: &DownloadTarget,
) -> Result<Fetch, SyncError> {
    let (relay, encryption) = (deps.relay, deps.encryption);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(tmp)
        .map_err(|e| io_terminal(format!("create temp {}: {e}", tmp.display())))?;
    tracing::debug!(
        file_id = %manifest.file_id,
        block_size = manifest.block_size,
        blocks = manifest.blocks.len(),
        file_size = manifest.file_size,
        encrypted = encryption.is_some(),
        "reassembling chunked download"
    );

    match encryption {
        None => {
            // Plaintext: the stored bytes are the file.
            let len = u64::try_from(manifest.file_size.max(0)).unwrap_or(0);
            file.set_len(len)
                .map_err(|e| io_terminal(format!("set_len: {e}")))?;
            for block in &manifest.blocks {
                if deps.halted() {
                    return Ok(Fetch::Halted);
                }
                let bytes = fetch_block_verified(relay, &target.file_id, block).await?;
                let off = u64::try_from(block.offset.max(0)).unwrap_or(0);
                file.seek(SeekFrom::Start(off))
                    .map_err(|e| io_terminal(format!("seek block {}: {e}", block.index)))?;
                file.write_all(&bytes)
                    .map_err(|e| io_terminal(format!("write block {}: {e}", block.index)))?;
            }
        }
        Some(key) => {
            // Encrypted: open each verified ciphertext block and write the
            // plaintext sequentially in index order.
            let key = folder_key(key, target)?;
            let mut ordered: Vec<&crate::relay::wire::BlockInfo> = manifest.blocks.iter().collect();
            ordered.sort_by_key(|b| b.index);
            let last = ordered.len().saturating_sub(1);
            for (position, block) in ordered.into_iter().enumerate() {
                if deps.halted() {
                    return Ok(Fetch::Halted);
                }
                let ciphertext = fetch_block_verified(relay, &target.file_id, block).await?;
                let plaintext = open_block(&key, &ciphertext, position, position == last)?;
                file.write_all(&plaintext)
                    .map_err(|e| io_terminal(format!("write block {}: {e}", block.index)))?;
            }
        }
    }
    file.flush()
        .map_err(|e| io_terminal(format!("flush: {e}")))?;
    Ok(Fetch::Complete)
}

/// Fetch one block, verifying `SHA256(body) == block.hash` with up to 3 retries.
async fn fetch_block_verified(
    relay: &RelayClient,
    file_id: &str,
    block: &crate::relay::wire::BlockInfo,
) -> Result<Vec<u8>, SyncError> {
    let mut last: Option<String> = None;
    for _ in 0..BLOCK_RETRIES {
        let (bytes, _header) = relay.download_block(file_id, block.index).await?;
        let got = hex::encode(Sha256::digest(&bytes));
        if got == block.hash {
            return Ok(bytes);
        }
        last = Some(got);
    }
    Err(io_terminal(format!(
        "block {} hash mismatch after {BLOCK_RETRIES} tries: expected {}, got {}",
        block.index,
        block.hash,
        last.unwrap_or_default()
    )))
}

/// The single-GET fallback: fetch the whole file, verify it against the wire
/// hash, and write the plaintext to the temp. Halts before the GET when the
/// folder was halted meanwhile.
async fn write_whole(
    deps: &DownloadDeps<'_>,
    tmp: &Path,
    target: &DownloadTarget,
) -> Result<Fetch, SyncError> {
    if deps.halted() {
        return Ok(Fetch::Halted);
    }
    let bytes = deps.relay.download_whole(&target.file_id).await?;
    let got = hex::encode(Sha256::digest(&bytes));
    if !target.wire_hash.is_empty() && got != target.wire_hash {
        return Err(io_terminal(format!(
            "whole-file hash mismatch: expected {}, got {got}",
            target.wire_hash
        )));
    }
    let plaintext = match deps.encryption {
        Some(key) => decrypt_whole(&folder_key(key, target)?, &bytes)?,
        None => bytes,
    };
    std::fs::write(tmp, &plaintext)
        .map_err(|e| io_terminal(format!("write temp {}: {e}", tmp.display())))?;
    Ok(Fetch::Complete)
}

/// Open a whole stored file of consecutive sealed blocks of
/// `BLOCK_SIZE + SEAL_OVERHEAD` bytes back into its plaintext. Empty input is
/// refused: every encrypted file holds at least one sealed block.
fn decrypt_whole(key: &FolderKey, sealed: &[u8]) -> Result<Vec<u8>, SyncError> {
    if sealed.is_empty() {
        return Err(io_terminal(
            "an encrypted file holds at least one sealed block; got none".to_owned(),
        ));
    }
    let segments: Vec<&[u8]> = sealed.chunks(BLOCK_SIZE + SEAL_OVERHEAD).collect();
    let last = segments.len().saturating_sub(1);
    let mut plaintext = Vec::with_capacity(sealed.len());
    for (position, segment) in segments.into_iter().enumerate() {
        plaintext.extend_from_slice(&open_block(key, segment, position, position == last)?);
    }
    Ok(plaintext)
}

/// The key the target's folder seals its blocks under.
fn folder_key(key: &VaultKey, target: &DownloadTarget) -> Result<FolderKey, SyncError> {
    key.folder_key(&target.folder_id)
        .map_err(|e| io_terminal(format!("folder key: {e}")))
}

/// Open the sealed block at `position` of a file, `last` when it is the
/// file's final block.
fn open_block(
    key: &FolderKey,
    sealed: &[u8],
    position: usize,
    last: bool,
) -> Result<Vec<u8>, SyncError> {
    let index = u64::try_from(position)
        .map_err(|_| io_terminal(format!("block index {position} exceeds u64")))?;
    key.open_block(sealed, index, last)
        .map_err(|e| io_terminal(format!("decrypt block {position}: {e}")))
}

/// The sibling temp path `.syncden.<base>.tmp` next to `dest`, which the
/// watcher and scanner ignore.
pub(super) fn temp_path(dest: &Path) -> PathBuf {
    let base = dest
        .file_name()
        .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
    let tmp_name = format!(".syncden.{base}.tmp");
    match dest.parent() {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}

/// The current plaintext SHA-256 of `path` if it is an existing regular file,
/// else `None`. The pre-download snapshot the mid-download guard compares against.
fn hash_if_exists(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    crate::scan::hash::hash_file(path).ok()
}

/// Preserve a locally diverged destination ([`Divergence`]) as a conflict copy
/// before a download overwrites it. `fetched` is the plaintext hash of the temp.
/// Errors when a divergent destination could not be copied.
fn preserve_local_if_diverged(
    root: &Path,
    dest: &Path,
    pre_hash: Option<&str>,
    fetched: &str,
    target: &DownloadTarget,
    deps: &DownloadDeps<'_>,
) -> Result<(), SyncError> {
    let rel = target.rel.as_str();
    let Ok(meta) = std::fs::symlink_metadata(dest) else {
        return Ok(()); // nothing on disk to clobber
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(());
    }
    let Ok(cur_hash) = crate::scan::hash::hash_file(dest) else {
        return Ok(());
    };
    let divergence = classify_divergence(pre_hash, &target.ledger_hash, &cur_hash, fetched);
    if divergence == Divergence::None {
        return Ok(());
    }
    let mtime = meta
        .modified()
        .map_or(0, crate::db::time::system_time_to_nanos);
    let label = conflict::device_label(deps.relay.device_name(), deps.relay.device_id());
    let Some(conflict_rel) = conflict::preserve_as_conflict_copy(
        root,
        dest,
        rel,
        &cur_hash,
        mtime,
        &label,
        deps.counters,
    ) else {
        return Err(io_terminal(format!(
            "{rel}: the local bytes the download would replace could not be kept as a conflict copy"
        )));
    };
    match divergence {
        Divergence::Snapshot => {
            tracing::info!(path = %rel, conflict = %conflict_rel, "mid-download local edit preserved as conflict copy before overwrite");
        }
        Divergence::Ledger => {
            tracing::info!(path = %rel, conflict = %conflict_rel, "pre-download local content the ledger did not describe preserved as conflict copy before overwrite");
        }
        Divergence::None => {}
    }
    Ok(())
}

/// Why the destination's bytes must be kept before the rename replaces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Divergence {
    /// They are the fetched bytes, or the bytes the fetch started from and the
    /// ledger records: nothing to preserve.
    None,
    /// They changed since the fetch's `pre_hash` snapshot.
    Snapshot,
    /// They predate the fetch but the ledger does not record them.
    Ledger,
}

/// The pure rule behind [`preserve_local_if_diverged`]. An empty `ledger_hash`
/// means the path carried no recorded content.
fn classify_divergence(
    pre_hash: Option<&str>,
    ledger_hash: &str,
    cur_hash: &str,
    fetched: &str,
) -> Divergence {
    if cur_hash == fetched {
        return Divergence::None;
    }
    if pre_hash != Some(cur_hash) {
        return Divergence::Snapshot;
    }
    if ledger_hash == cur_hash {
        return Divergence::None;
    }
    Divergence::Ledger
}

/// Wrap a local write, verify or decrypt failure as this device's side of the
/// transfer, so it flows through [`SyncError`] apart from the relay's answers.
fn io_terminal(msg: String) -> SyncError {
    SyncError::Relay(crate::relay::RelayError::Local(msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_path_is_dot_syncden_sibling() {
        let dest = Path::new("/data/sync/sub/a.txt");
        let tmp = temp_path(dest);
        assert_eq!(tmp, Path::new("/data/sync/sub/.syncden.a.txt.tmp"));
    }

    fn test_key() -> FolderKey {
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        VaultKey::from_bytes(&raw)
            .unwrap()
            .folder_key("folder")
            .unwrap()
    }

    /// The stored bytes an upload of `plaintext` publishes, block by block:
    /// sealed by the upload's own reader.
    fn seal_as_uploaded(key: &FolderKey, plaintext: &[u8]) -> Vec<Vec<u8>> {
        let path = std::env::temp_dir().join(format!(
            "syncden-download-{}",
            crate::test_scratch::unique()
        ));
        std::fs::write(&path, plaintext).unwrap();
        let mut blocks = Vec::new();
        crate::sync::upload::for_each_wire_block(&path, Some(key), |body| blocks.push(body))
            .unwrap();
        let _ = std::fs::remove_file(&path);
        blocks
    }

    /// The whole-file fallback in an encrypted folder: the relay serves the
    /// stored blocks back to back, each sealed on its own, and the fallback
    /// must open every one of them to write the plaintext.
    #[test]
    fn a_whole_file_of_sealed_blocks_decrypts_to_its_plaintext() {
        let key = test_key();
        let plaintext: Vec<u8> = (0..BLOCK_SIZE * 2 + 100)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let sealed = seal_as_uploaded(&key, &plaintext).concat();
        assert_eq!(decrypt_whole(&key, &sealed).unwrap(), plaintext);
    }

    #[test]
    fn a_whole_file_ending_on_a_block_boundary_decrypts_to_its_plaintext() {
        let key = test_key();
        let plaintext = vec![6_u8; BLOCK_SIZE * 2];
        let sealed = seal_as_uploaded(&key, &plaintext).concat();
        assert_eq!(decrypt_whole(&key, &sealed).unwrap(), plaintext);
    }

    #[test]
    fn an_empty_file_decrypts_from_its_one_sealed_block() {
        let key = test_key();
        let sealed = seal_as_uploaded(&key, &[]).concat();
        assert!(decrypt_whole(&key, &sealed).unwrap().is_empty());
    }

    /// A relay that serves no bytes at all for a file of an encrypted folder
    /// is refused: every such file, even an empty one, is a sealed block.
    #[test]
    fn no_bytes_do_not_decrypt_as_an_empty_file() {
        assert!(decrypt_whole(&test_key(), &[]).is_err());
    }

    /// A relay that drops a file's trailing blocks serves bytes whose final
    /// segment was not sealed as the last block, so they do not open.
    #[test]
    fn a_whole_file_missing_its_last_block_does_not_decrypt() {
        let key = test_key();
        let mut blocks = seal_as_uploaded(&key, &vec![9_u8; BLOCK_SIZE * 2 + 100]);
        blocks.pop();
        assert!(decrypt_whole(&key, &blocks.concat()).is_err());
    }

    #[test]
    fn a_whole_file_with_its_blocks_swapped_does_not_decrypt() {
        let key = test_key();
        let mut blocks = seal_as_uploaded(&key, &vec![9_u8; BLOCK_SIZE * 3]);
        blocks.swap(0, 1);
        assert!(decrypt_whole(&key, &blocks.concat()).is_err());
    }

    #[test]
    fn a_whole_file_sealed_in_another_folder_does_not_decrypt() {
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        let other = VaultKey::from_bytes(&raw)
            .unwrap()
            .folder_key("another-folder")
            .unwrap();
        let sealed = other.seal_block(b"secret", 0, true).unwrap();
        assert!(decrypt_whole(&test_key(), &sealed).is_err());
    }

    #[test]
    fn temp_path_root_level() {
        let dest = Path::new("a.txt");
        let tmp = temp_path(dest);
        assert_eq!(tmp, Path::new(".syncden.a.txt.tmp"));
    }

    /// The pre-rename guard keeps the destination's bytes unless they are both
    /// what the fetch started from and what the ledger records.
    #[test]
    fn the_pre_rename_guard_keeps_bytes_no_version_accounts_for() {
        // The converged download: the snapshot and the row agree with disk.
        assert_eq!(
            classify_divergence(Some("v1"), "v1", "v1", "fetched"),
            Divergence::None
        );
        // An edit during the fetch.
        assert_eq!(
            classify_divergence(Some("v1"), "v1", "local", "fetched"),
            Divergence::Snapshot
        );
        // A file that appeared where the snapshot saw nothing.
        assert_eq!(
            classify_divergence(None, "", "local", "fetched"),
            Divergence::Snapshot
        );
        // An edit that predates the fetch: only the row tells it apart.
        assert_eq!(
            classify_divergence(Some("local"), "v1", "local", "fetched"),
            Divergence::Ledger
        );
        // Plaintext on both sides, so an encrypted folder's converged file is silent.
        assert_eq!(
            classify_divergence(Some("plain"), "plain", "plain", "fetched"),
            Divergence::None
        );
        // No recorded content for the path: the bytes belong to no version.
        assert_eq!(
            classify_divergence(Some("local"), "", "local", "fetched"),
            Divergence::Ledger
        );
    }

    /// Bytes identical to the ones arriving lose nothing to the rename.
    #[test]
    fn the_pre_rename_guard_keeps_nothing_the_rename_puts_back() {
        assert_eq!(classify_divergence(None, "", "v2", "v2"), Divergence::None);
        assert_eq!(
            classify_divergence(Some("v2"), "", "v2", "v2"),
            Divergence::None
        );
        assert_eq!(
            classify_divergence(Some("v1"), "v1", "v2", "v2"),
            Divergence::None
        );
    }

    #[test]
    fn temp_file_is_removed_on_drop_unless_disarmed() {
        let dir = std::env::temp_dir().join(format!(
            "syncden-tempfile-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dropped = dir.join(".syncden.a.txt.tmp");
        std::fs::write(&dropped, b"partial").unwrap();
        drop(TempFile::new(dropped.clone()));
        assert!(!dropped.exists(), "an armed temp is removed on drop");

        let kept = dir.join(".syncden.b.txt.tmp");
        std::fs::write(&kept, b"placed").unwrap();
        TempFile::new(kept.clone()).disarm();
        assert!(kept.exists(), "a disarmed temp is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
