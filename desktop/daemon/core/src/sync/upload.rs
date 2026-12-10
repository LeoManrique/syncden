//! The file side of an upload: reading a file into its wire bytes, the
//! three-phase chunked protocol (init, block PUTs, finalize), and the guards
//! every upload passes before it publishes anything.
//!
//! In an encrypted folder each plaintext block is sealed before it is hashed,
//! so every wire value is over ciphertext; `file_size` stays the plaintext
//! byte count.

use std::io::Read as _;
use std::path::Path;

use sha2::{Digest as _, Sha256};

use syncden_ipc_contract::activity::FileEventType;

use crate::crypto::FolderKey;
use crate::relay::wire::{
    BLOCK_SIZE, BlockInfo, BlockUploadResponse, ChunkedUploadInitRequest, FinalizeUploadResponse,
};
use crate::relay::{RelayClient, RelayError};

/// The per-block read buffer size (heap-allocated).
const READ_BUF: usize = BLOCK_SIZE;

/// The result of one upload attempt. After either abort the blocks may be on
/// the relay, but nothing was published; the relay reclaims the session.
#[derive(Debug)]
pub enum UploadOutcome {
    /// The relay finalized the upload. `wire_hash` is the whole-file hash
    /// shipped, which the engine records as the row's `remote_hash`.
    Finalized {
        finalize: FinalizeUploadResponse,
        wire_hash: String,
    },
    /// The source file vanished before finalize; no manifest entry was created.
    AbortedVanished,
    /// The folder was halted (paused or removed) before finalize; no manifest
    /// entry was created.
    AbortedHalted,
}

/// The fully-prepared inputs for one chunked upload (the engine assembles this
/// from the claimed `PendingRow`).
#[derive(Debug, Clone)]
pub struct UploadParams {
    pub device_id: String,
    pub folder_id: String,
    pub file_path: String,
    pub old_path: String,
    pub event_type: FileEventType,
    pub file_identity_id: String,
    /// `RFC3339Nano`, or empty to omit (the relay defaults it).
    pub last_modified: String,
    /// The content version this edit was made on (the row's
    /// `remote_content_seq`); 0 for a file the relay never held content for.
    pub base_content_seq: i64,
    /// The files this file replaced, which the init names for the finalize to
    /// retire.
    pub replaces: Vec<crate::relay::wire::ReplacedIdentity>,
    /// The folder the file goes in (see
    /// [`crate::db::tracked_files::ParentRef::wire`]).
    pub parent_identity_id: Option<String>,
    /// The ordering this device holds for the file (the row's `remote_seq`).
    pub held_change_seq: i64,
}

/// A file of at most one block, read whole: what a stage batch sends for it.
#[derive(Debug)]
pub struct SingleBlock {
    /// The wire bytes: the sealed block when encrypting, else the plaintext.
    pub content: Vec<u8>,
    /// SHA-256 of `content`, the file's whole-file wire hash.
    pub wire_hash: String,
    /// The plaintext byte count.
    pub file_size: i64,
}

/// The computed block layout and whole-file hash from a single read.
struct ComputedBlocks {
    blocks: Vec<BlockInfo>,
    /// Each block's wire bytes, in index order, replayed on the PUTs.
    bodies: Vec<Vec<u8>>,
    whole_file_hash: String,
    file_size: i64,
}

/// Upload the file at `abs` through the chunked protocol. `encryption` is the
/// folder's key, if any. `halt` is consulted before the init, between block
/// PUTs and before the finalize; `None` never halts.
pub async fn upload_file(
    relay: &RelayClient,
    abs: &Path,
    params: &UploadParams,
    encryption: Option<&FolderKey>,
    halt: Option<&(dyn Fn() -> bool + Sync)>,
) -> Result<UploadOutcome, RelayError> {
    let halted = || halt.is_some_and(|h| h());
    if let Some(aborted) = abort_if_halted_before_send(&params.file_path, halted()) {
        return Ok(aborted);
    }
    let computed = compute_blocks(abs, encryption).map_err(|e| read_failure(abs, &e))?;

    let init = ChunkedUploadInitRequest {
        device_id: params.device_id.clone(),
        folder_id: params.folder_id.clone(),
        file_path: params.file_path.clone(),
        old_path: params.old_path.clone(),
        event_type: params.event_type.as_str().to_owned(),
        file_hash: computed.whole_file_hash.clone(),
        file_identity_id: params.file_identity_id.clone(),
        file_size: computed.file_size,
        last_modified: params.last_modified.clone(),
        blocks: computed.blocks.clone(),
        is_dir: false,
        base_content_seq: params.base_content_seq,
        replaces: params.replaces.clone(),
        parent_identity_id: params.parent_identity_id.clone(),
        held_change_seq: params.held_change_seq,
    };

    let init_resp = relay.upload_init(&init).await?;

    // PUT each block the relay still needs (a resumed upload reuses the rest).
    for idx in &init_resp.needed_blocks {
        if halted() {
            tracing::info!(path = %params.file_path, "upload: folder halted mid-upload; not finalizing");
            return Ok(UploadOutcome::AbortedHalted);
        }
        let Ok(pos) = usize::try_from(*idx) else {
            continue;
        };
        let Some(body) = computed.bodies.get(pos) else {
            // The relay asked for a block index not computed: a terminal error.
            return Err(RelayError::Terminal4xx {
                code: 0,
                body: format!("relay requested unknown block index {idx}"),
            });
        };
        let block_hash = hex::encode(Sha256::digest(body));
        let resp: BlockUploadResponse = relay
            .upload_block(&init_resp.upload_id, *idx, body, &block_hash)
            .await?;
        tracing::trace!(
            upload = %init_resp.upload_id,
            block = idx,
            remaining = resp.blocks_remaining,
            "uploaded block"
        );
    }
    tracing::debug!(
        upload = %init_resp.upload_id,
        needed = init_resp.needed_blocks.len(),
        reused = init_resp.reused_blocks,
        "all needed blocks uploaded, finalizing"
    );

    if let Some(aborted) = abort_before_finalize(abs, &params.file_path, halted) {
        return Ok(aborted);
    }

    let finalize = relay.upload_finalize(&init_resp.upload_id).await?;
    Ok(UploadOutcome::Finalized {
        finalize,
        wire_hash: computed.whole_file_hash,
    })
}

/// The halt boundary before anything is sent: a folder halted since its row
/// was claimed uploads nothing. `Some(AbortedHalted)` when `halted`.
pub fn abort_if_halted_before_send(file_path: &str, halted: bool) -> Option<UploadOutcome> {
    if !halted {
        return None;
    }
    tracing::info!(path = %file_path, "upload: folder halted before init; nothing uploaded");
    Some(UploadOutcome::AbortedHalted)
}

/// The guards between a file's uploaded bytes and its finalize: the source
/// vanished ([`UploadOutcome::AbortedVanished`]), or the folder was halted
/// ([`UploadOutcome::AbortedHalted`]). `None` when the finalize may go ahead.
pub fn abort_before_finalize(
    abs: &Path,
    file_path: &str,
    halted: impl FnOnce() -> bool,
) -> Option<UploadOutcome> {
    if std::fs::symlink_metadata(abs).is_err() {
        tracing::info!(
            path = %file_path,
            "upload: source vanished before finalize, aborting to avoid orphan manifest entry"
        );
        return Some(UploadOutcome::AbortedVanished);
    }
    if halted() {
        tracing::info!(
            path = %file_path,
            "upload: folder halted before finalize; nothing published"
        );
        return Some(UploadOutcome::AbortedHalted);
    }
    None
}

/// The failure an unreadable source settles on; the engine schedules a retry.
pub fn read_failure(abs: &Path, e: &std::io::Error) -> RelayError {
    RelayError::Local(format!("read {} for upload: {e}", abs.display()))
}

/// Read a file of at most one block whole, as its wire bytes, sealed exactly as
/// the chunked path would seal it (an empty file too). Answers `None` when the
/// file holds more than one block.
pub fn read_single_block(
    abs: &Path,
    encryption: Option<&FolderKey>,
) -> Result<Option<SingleBlock>, std::io::Error> {
    let file = std::fs::File::open(abs)?;
    let mut plain = Vec::new();
    file.take(u64::try_from(BLOCK_SIZE + 1).unwrap_or(u64::MAX))
        .read_to_end(&mut plain)?;
    if plain.len() > BLOCK_SIZE {
        return Ok(None);
    }
    let file_size = i64::try_from(plain.len()).unwrap_or(i64::MAX);
    let content = wire_block(&plain, encryption, 0, true)?;
    Ok(Some(SingleBlock {
        wire_hash: hex::encode(Sha256::digest(&content)),
        file_size,
        content,
    }))
}

/// The whole-file wire hash of the file at `abs` as it is now: what an upload
/// of it would publish. One streaming read; no block is kept.
pub fn wire_hash(abs: &Path, encryption: Option<&FolderKey>) -> Result<String, std::io::Error> {
    let mut whole = Sha256::new();
    for_each_wire_block(abs, encryption, |body| {
        whole.update(&body);
    })?;
    Ok(hex::encode(whole.finalize()))
}

/// Read the file once, computing the block list (offsets are the running sum of
/// wire sizes) and the whole-file wire hash. `file_size` is the plaintext byte
/// count.
fn compute_blocks(
    abs: &Path,
    encryption: Option<&FolderKey>,
) -> Result<ComputedBlocks, std::io::Error> {
    let mut whole = Sha256::new();
    let mut blocks: Vec<BlockInfo> = Vec::new();
    let mut bodies: Vec<Vec<u8>> = Vec::new();
    let mut offset: i64 = 0;
    let file_size = for_each_wire_block(abs, encryption, |body| {
        whole.update(&body);
        let size = i64::try_from(body.len()).unwrap_or(i64::MAX);
        blocks.push(BlockInfo {
            index: i64::try_from(blocks.len()).unwrap_or(i64::MAX),
            offset,
            size,
            hash: hex::encode(Sha256::digest(&body)),
        });
        bodies.push(body);
        offset += size;
    })?;
    Ok(ComputedBlocks {
        blocks,
        bodies,
        whole_file_hash: hex::encode(whole.finalize()),
        file_size,
    })
}

/// Read the file once, block by block, handing each block's wire body to
/// `on_block` in index order, and return the plaintext byte count. When
/// encrypting, an empty file is one empty sealed block; otherwise it has none.
pub(super) fn for_each_wire_block(
    abs: &Path,
    encryption: Option<&FolderKey>,
    mut on_block: impl FnMut(Vec<u8>),
) -> Result<i64, std::io::Error> {
    let mut file = std::fs::File::open(abs)?;
    let mut current = vec![0_u8; READ_BUF];
    let mut next = vec![0_u8; READ_BUF];
    let mut filled = fill_block(&mut file, &mut current)?;
    if filled == 0 {
        if encryption.is_some() {
            on_block(wire_block(&[], encryption, 0, true)?);
        }
        return Ok(0);
    }
    let mut index: u64 = 0;
    let mut plaintext_total: i64 = 0;

    while filled > 0 {
        // A short block ends the file; a full one ends it only if nothing follows.
        let next_filled = if filled == READ_BUF {
            fill_block(&mut file, &mut next)?
        } else {
            0
        };
        plaintext_total += i64::try_from(filled).unwrap_or(i64::MAX);
        on_block(wire_block(
            &current[..filled],
            encryption,
            index,
            next_filled == 0,
        )?);
        std::mem::swap(&mut current, &mut next);
        filled = next_filled;
        index += 1;
    }
    Ok(plaintext_total)
}

/// Fill `buf` from `file` as far as the file goes (a read may return short
/// before EOF), returning how many bytes it holds.
fn fill_block(file: &mut std::fs::File, buf: &mut [u8]) -> Result<usize, std::io::Error> {
    let mut filled = 0usize;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// One block's wire body: the sealed ciphertext when encrypting, else the
/// plaintext verbatim.
fn wire_block(
    plain: &[u8],
    encryption: Option<&FolderKey>,
    index: u64,
    last: bool,
) -> Result<Vec<u8>, std::io::Error> {
    match encryption {
        Some(key) => key
            .seal_block(plain, index, last)
            .map_err(|e| std::io::Error::other(format!("encrypt block {index}: {e}"))),
        None => Ok(plain.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// The halt hook is consulted before anything is sent. The relay points at
    /// a closed port, so `Ok(AbortedHalted)` shows no request was made.
    #[tokio::test]
    async fn a_halted_folder_uploads_nothing_at_all() {
        let p = temp_file("halted", b"some bytes to publish");
        let relay = RelayClient::new(
            "http://127.0.0.1:1".to_owned(),
            "t".to_owned(),
            "dev".to_owned(),
        )
        .expect("client");
        let params = UploadParams {
            device_id: "dev".to_owned(),
            folder_id: "f".to_owned(),
            file_path: "halted.txt".to_owned(),
            old_path: String::new(),
            event_type: FileEventType::Created,
            file_identity_id: "id".to_owned(),
            last_modified: String::new(),
            base_content_seq: 0,
            replaces: Vec::new(),
            parent_identity_id: Some(String::new()),
            held_change_seq: 0,
        };
        let halt = || true;
        let outcome = upload_file(&relay, &p, &params, None, Some(&halt)).await;
        assert!(
            matches!(outcome, Ok(UploadOutcome::AbortedHalted)),
            "a halted folder aborts before the init, got {outcome:?}"
        );
        let _ = std::fs::remove_file(&p);
    }

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-upload-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::File::create(&p).unwrap().write_all(bytes).unwrap();
        p
    }

    #[test]
    fn zero_byte_file_yields_no_blocks_and_empty_hash() {
        let p = temp_file("empty", b"");
        let c = compute_blocks(&p, None).unwrap();
        assert!(c.blocks.is_empty());
        assert_eq!(c.file_size, 0);
        assert_eq!(
            c.whole_file_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn small_file_is_one_block_with_whole_file_hash() {
        let p = temp_file("small", b"abc");
        let c = compute_blocks(&p, None).unwrap();
        assert_eq!(c.blocks.len(), 1);
        assert_eq!(c.blocks[0].index, 0);
        assert_eq!(c.blocks[0].offset, 0);
        assert_eq!(c.blocks[0].size, 3);
        // sha256("abc")
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(c.blocks[0].hash, abc);
        assert_eq!(c.whole_file_hash, abc);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn multi_block_offsets_are_running_sum_and_whole_hash_matches_concatenation() {
        // 2.5 blocks worth.
        let data = vec![7_u8; BLOCK_SIZE * 2 + 100];
        let p = temp_file("multi", &data);
        let c = compute_blocks(&p, None).unwrap();
        let block = i64::try_from(BLOCK_SIZE).unwrap();
        assert_eq!(c.blocks.len(), 3);
        assert_eq!(c.blocks[0].offset, 0);
        assert_eq!(c.blocks[1].offset, block);
        assert_eq!(c.blocks[2].offset, block * 2);
        assert_eq!(c.blocks[0].size, block);
        assert_eq!(c.blocks[2].size, 100);
        assert_eq!(c.file_size, i64::try_from(data.len()).unwrap());
        // The whole-file hash equals a fresh hash over the full bytes.
        let direct = hex::encode(Sha256::digest(&data));
        assert_eq!(c.whole_file_hash, direct);
        // Each body re-hashes to its block hash (the PUT X-Block-Hash).
        for (b, body) in c.blocks.iter().zip(c.bodies.iter()) {
            assert_eq!(hex::encode(Sha256::digest(body)), b.hash);
        }
        let _ = std::fs::remove_file(&p);
    }

    fn test_key() -> FolderKey {
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        crate::crypto::VaultKey::from_bytes(&raw)
            .unwrap()
            .folder_key("folder")
            .unwrap()
    }

    #[test]
    fn a_single_block_read_matches_what_the_chunked_path_would_send() {
        let p = temp_file("single-plain", b"abc");
        let single = read_single_block(&p, None).unwrap().unwrap();
        let chunked = compute_blocks(&p, None).unwrap();
        assert_eq!(single.content, chunked.bodies[0]);
        assert_eq!(single.wire_hash, chunked.whole_file_hash);
        assert_eq!(single.file_size, 3);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn an_encrypted_single_block_is_sealed_exactly_as_the_chunked_path_seals_it() {
        let key = test_key();
        let p = temp_file("single-enc", b"secret bytes");
        let single = read_single_block(&p, Some(&key)).unwrap().unwrap();
        let chunked = compute_blocks(&p, Some(&key)).unwrap();
        assert_eq!(single.content, chunked.bodies[0]);
        assert_eq!(single.wire_hash, chunked.whole_file_hash);
        assert_eq!(single.file_size, 12, "the plaintext size");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn an_empty_plaintext_file_reads_as_an_empty_single_block() {
        let p = temp_file("single-empty", b"");
        let single = read_single_block(&p, None).unwrap().unwrap();
        assert!(single.content.is_empty(), "no block to send");
        assert_eq!(
            single.wire_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = std::fs::remove_file(&p);
    }

    /// An empty file in an encrypted folder is still one sealed block, on the
    /// stage path and the chunked path alike, so the relay cannot pass any file
    /// off as empty.
    #[test]
    fn an_empty_encrypted_file_is_one_sealed_empty_block() {
        let key = test_key();
        let p = temp_file("single-empty-enc", b"");
        let single = read_single_block(&p, Some(&key)).unwrap().unwrap();
        assert_eq!(single.content.len(), crate::crypto::SEAL_OVERHEAD);
        assert!(key.open_block(&single.content, 0, true).unwrap().is_empty());
        let chunked = compute_blocks(&p, Some(&key)).unwrap();
        assert_eq!(chunked.bodies, vec![single.content]);
        assert_eq!(chunked.file_size, 0);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn an_encrypted_file_of_exactly_one_block_is_sealed_as_the_chunked_path_seals_it() {
        let key = test_key();
        let p = temp_file("single-full-enc", &vec![4_u8; BLOCK_SIZE]);
        let single = read_single_block(&p, Some(&key)).unwrap().unwrap();
        let chunked = compute_blocks(&p, Some(&key)).unwrap();
        assert_eq!(chunked.bodies, vec![single.content]);
        assert_eq!(single.wire_hash, chunked.whole_file_hash);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_file_of_exactly_one_block_is_a_single_block() {
        let p = temp_file("single-full", &vec![1_u8; BLOCK_SIZE]);
        let single = read_single_block(&p, None).unwrap().unwrap();
        assert_eq!(single.content.len(), BLOCK_SIZE);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_file_past_one_block_is_no_single_block() {
        let p = temp_file("single-grown", &vec![1_u8; BLOCK_SIZE + 1]);
        assert!(read_single_block(&p, None).unwrap().is_none());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn the_wire_hash_is_the_chunked_whole_file_hash() {
        let key = test_key();
        let p = temp_file("wire-hash", &vec![3_u8; BLOCK_SIZE + 10]);
        assert_eq!(
            wire_hash(&p, Some(&key)).unwrap(),
            compute_blocks(&p, Some(&key)).unwrap().whole_file_hash
        );
        assert_eq!(
            wire_hash(&p, None).unwrap(),
            compute_blocks(&p, None).unwrap().whole_file_hash
        );
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn a_vanished_source_aborts_before_the_finalize() {
        let gone = std::env::temp_dir().join("syncden-upload-test-never-created");
        assert!(matches!(
            abort_before_finalize(&gone, "gone.txt", || false),
            Some(UploadOutcome::AbortedVanished)
        ));
    }

    #[test]
    fn a_halted_folder_aborts_before_the_finalize() {
        let p = temp_file("guard-halt", b"x");
        assert!(matches!(
            abort_before_finalize(&p, "x.txt", || true),
            Some(UploadOutcome::AbortedHalted)
        ));
        assert!(abort_before_finalize(&p, "x.txt", || false).is_none());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn encrypted_blocks_are_ciphertext_with_plaintext_file_size() {
        // 1.5 blocks of plaintext, encrypted: the wire values are over
        // ciphertext, but file_size stays the plaintext byte count.
        let key = test_key();
        let data = vec![0x5A_u8; BLOCK_SIZE + 1000];
        let p = temp_file("enc", &data);
        let c = compute_blocks(&p, Some(&key)).unwrap();

        assert_eq!(c.blocks.len(), 2);
        // file_size is plaintext, not the ciphertext total.
        assert_eq!(c.file_size, i64::try_from(data.len()).unwrap());
        // Each ciphertext block is its plaintext length + the seal overhead.
        let overhead = crate::crypto::SEAL_OVERHEAD;
        assert_eq!(
            c.blocks[0].size,
            i64::try_from(BLOCK_SIZE + overhead).unwrap()
        );
        assert_eq!(c.blocks[1].size, i64::try_from(1000 + overhead).unwrap());
        // Offsets are the running sum of ciphertext sizes.
        assert_eq!(c.blocks[0].offset, 0);
        assert_eq!(
            c.blocks[1].offset,
            i64::try_from(BLOCK_SIZE + overhead).unwrap()
        );
        // The wire whole-hash is over ciphertext, not the plaintext.
        let plain_hash = hex::encode(Sha256::digest(&data));
        assert_ne!(c.whole_file_hash, plain_hash, "wire hash is ciphertext");
        // Each wire body re-hashes to its block hash, and opens back to plaintext.
        for (i, (b, body)) in c.blocks.iter().zip(c.bodies.iter()).enumerate() {
            assert_eq!(hex::encode(Sha256::digest(body)), b.hash);
            let pt = key
                .open_block(body, u64::try_from(i).unwrap(), i == 1)
                .unwrap();
            let want_len = if i == 0 { BLOCK_SIZE } else { 1000 };
            assert_eq!(pt.len(), want_len);
            assert!(pt.iter().all(|&b| b == 0x5A));
        }
        let _ = std::fs::remove_file(&p);
    }

    /// A file that ends on a block boundary: its last block is full, and only
    /// the read after it says nothing follows. That block alone is sealed as the
    /// last one.
    #[test]
    fn a_full_last_block_is_sealed_as_the_last() {
        let key = test_key();
        let p = temp_file("enc-aligned", &vec![0x33_u8; BLOCK_SIZE * 2]);
        let c = compute_blocks(&p, Some(&key)).unwrap();
        assert_eq!(c.blocks.len(), 2);
        assert!(key.open_block(&c.bodies[0], 0, false).is_ok());
        assert!(key.open_block(&c.bodies[1], 1, true).is_ok());
        assert!(key.open_block(&c.bodies[1], 1, false).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
