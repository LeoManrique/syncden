//! The filesystem's own identity of a file or directory, which a rename keeps.
//!
//! The engine records a node's file ID on its tracked row and pairs a vanished
//! path with an appeared one holding the same ID as a move. An ID is recorded
//! only on a filesystem that keeps IDs stable ([`Volume::of`]), only for a node
//! on the root's own device, and only with a birth time that confirms it
//! ([`FileId::names_same_node`]). [`lstat`] reads a node's metadata and ID together.

use std::fs::Metadata;
use std::io;
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

/// The filesystem's identity of one node: its number on the volume and the
/// moment it was created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileId {
    /// The node's number on its volume: the inode big-endian on Unix, the
    /// 16-byte file ID on Windows. Stored as a BLOB, so a wider ID fits the
    /// same column.
    number: Vec<u8>,
    /// The node's creation time as unix-nanos. `None` only on a row recorded
    /// without one, which then pairs with nothing.
    birth_ns: Option<i64>,
}

impl FileId {
    /// The ID a row recorded, read back from the ledger.
    #[must_use]
    pub const fn from_stored(number: Vec<u8>, birth_ns: Option<i64>) -> Self {
        Self { number, birth_ns }
    }

    /// The node's number, as the ledger stores it.
    #[must_use]
    pub fn number(&self) -> &[u8] {
        &self.number
    }

    /// The node's creation time as unix-nanos, as the ledger stores it.
    #[must_use]
    pub const fn birth_ns(&self) -> Option<i64> {
        self.birth_ns
    }

    /// Whether this live ID names the node a row recorded as `stored`: the
    /// same number, born at the same moment. Without a birth time on both
    /// sides nothing is proved, so nothing pairs.
    #[must_use]
    pub fn names_same_node(&self, stored: &Self) -> bool {
        self.number == stored.number && self.birth_ns.is_some() && self.birth_ns == stored.birth_ns
    }
}

/// A folder root whose filesystem keeps file IDs stable, and the volume its
/// nodes must be on for their IDs to be recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    /// The device the root is on.
    #[cfg(unix)]
    dev: u64,
    /// The 64-bit serial of the volume the root is on.
    #[cfg(windows)]
    serial: u64,
}

impl Volume {
    /// The volume of `root`, or `None` when its filesystem is not one that
    /// keeps file IDs stable (or `root` cannot be read). Asked once per walk
    /// and once per applied event.
    #[must_use]
    pub fn of(root: &Path) -> Option<Self> {
        platform::volume_of(root)
    }

    /// The ID of the node at `abs`, read with [`lstat`].
    #[must_use]
    pub fn file_id_at(self, abs: &Path) -> Option<FileId> {
        lstat(Some(self), abs).ok()?.file_id
    }

    /// `before`, the ID read at `abs` before the file there was read, if that
    /// node is still the one at `abs`: a path swapped while it was hashed (an
    /// atomic save, an editor's backup rename) records no ID rather than
    /// another node's with these bytes.
    #[must_use]
    pub fn still_at(self, abs: &Path, before: Option<FileId>) -> Option<FileId> {
        let before = before?;
        (self.file_id_at(abs).as_ref() == Some(&before)).then_some(before)
    }
}

/// A node's `lstat` and its file ID, read together.
#[derive(Debug)]
pub struct Stat {
    /// What `std::fs::symlink_metadata` returns for the node.
    pub meta: Metadata,
    /// The node's ID, or `None` when its volume keeps none, or it is on
    /// another volume, or has no birth time.
    pub file_id: Option<FileId>,
    /// How many names the node has: more than one for a hard-linked file.
    pub links: u32,
}

/// `lstat` the node at `abs` (a symlink itself, not its target) and, when
/// `volume` is the root's volume and keeps IDs, read the node's ID with it.
///
/// # Errors
///
/// What `std::fs::symlink_metadata` returns: the node is gone, or cannot be
/// read.
pub fn lstat(volume: Option<Volume>, abs: &Path) -> io::Result<Stat> {
    platform::lstat(volume, abs)
}

/// When the node `meta` describes was created, as unix-nanos, where the
/// standard library's metadata carries it.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
fn created_ns(meta: &Metadata) -> Option<i64> {
    let created = meta.created().ok()?;
    Some(crate::db::time::system_time_to_nanos(created)).filter(|&ns| ns != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-file-id-{name}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn id(number: u64, birth_ns: Option<i64>) -> FileId {
        FileId::from_stored(number.to_be_bytes().to_vec(), birth_ns)
    }

    #[test]
    fn the_same_number_and_birth_name_the_same_node() {
        assert!(id(7, Some(100)).names_same_node(&id(7, Some(100))));
    }

    #[test]
    fn another_number_is_another_node() {
        assert!(!id(7, Some(100)).names_same_node(&id(8, Some(100))));
    }

    #[test]
    fn a_reused_number_born_later_is_another_node() {
        assert!(!id(7, Some(200)).names_same_node(&id(7, Some(100))));
    }

    #[test]
    fn without_a_birth_time_nothing_pairs() {
        assert!(!id(7, None).names_same_node(&id(7, Some(100))));
        assert!(!id(7, Some(100)).names_same_node(&id(7, None)));
        assert!(!id(7, None).names_same_node(&id(7, None)));
    }

    #[test]
    fn a_rename_keeps_the_id_of_a_file_and_of_a_directory() {
        let root = scratch("rename");
        let Some(volume) = Volume::of(&root) else {
            return; // the temp dir is on a filesystem that records no IDs
        };
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        std::fs::create_dir(root.join("d")).unwrap();
        let Some(file_before) = volume.file_id_at(&root.join("a.txt")) else {
            return; // the temp dir's filesystem keeps no birth time
        };
        let dir_before = volume.file_id_at(&root.join("d")).unwrap();
        std::fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
        std::fs::rename(root.join("d"), root.join("e")).unwrap();
        let file_after = volume.file_id_at(&root.join("b.txt")).unwrap();
        let dir_after = volume.file_id_at(&root.join("e")).unwrap();
        assert!(file_after.names_same_node(&file_before));
        assert!(dir_after.names_same_node(&dir_before));
        assert!(!file_after.names_same_node(&dir_before));
    }

    /// A rename that changes only the case of a name moves the same node, on a
    /// case-insensitive volume as on any other.
    #[test]
    fn a_case_only_rename_keeps_the_id() {
        let root = scratch("recase");
        let Some(volume) = Volume::of(&root) else {
            return;
        };
        std::fs::write(root.join("notes.txt"), b"x").unwrap();
        let Some(before) = volume.file_id_at(&root.join("notes.txt")) else {
            return;
        };
        std::fs::rename(root.join("notes.txt"), root.join("Notes.txt")).unwrap();
        let after = volume.file_id_at(&root.join("Notes.txt")).unwrap();
        assert!(after.names_same_node(&before));
    }

    #[test]
    fn every_name_of_a_hard_linked_file_records_its_one_id() {
        let root = scratch("hardlink");
        let Some(volume) = Volume::of(&root) else {
            return;
        };
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        let Some(before) = volume.file_id_at(&root.join("a.txt")) else {
            return; // a filesystem that keeps no birth time records no ID
        };
        std::fs::hard_link(root.join("a.txt"), root.join("b.txt")).unwrap();
        let a = lstat(Some(volume), &root.join("a.txt")).unwrap();
        let b = lstat(Some(volume), &root.join("b.txt")).unwrap();
        assert_eq!((a.links, b.links), (2, 2));
        assert!(a.file_id.unwrap().names_same_node(&before));
        assert!(b.file_id.unwrap().names_same_node(&before));
    }

    /// A file deleted and created again under its name is another node. NTFS
    /// hands the new file the old one's creation time (tunnelling), so it is
    /// the number that tells them apart.
    #[test]
    fn a_file_recreated_under_its_name_is_another_node() {
        let root = scratch("recreate");
        let Some(volume) = Volume::of(&root) else {
            return;
        };
        let path = root.join("a.txt");
        std::fs::write(&path, b"x").unwrap();
        let Some(before) = volume.file_id_at(&path) else {
            return;
        };
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"y").unwrap();
        let after = volume.file_id_at(&path).unwrap();
        #[cfg(windows)]
        assert_eq!(
            after.birth_ns(),
            before.birth_ns(),
            "NTFS tunnels the creation time"
        );
        assert!(!after.names_same_node(&before));
    }

    /// `lstat` returns what `symlink_metadata` does, with or without a volume.
    #[test]
    fn lstat_reads_what_symlink_metadata_reads() {
        let root = scratch("lstat");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::create_dir(root.join("d")).unwrap();
        for volume in [Volume::of(&root), None] {
            for rel in ["a.txt", "d"] {
                let path = root.join(rel);
                let stat = lstat(volume, &path).unwrap();
                let std_meta = std::fs::symlink_metadata(&path).unwrap();
                assert_eq!(stat.meta.file_type(), std_meta.file_type());
                assert_eq!(stat.meta.len(), std_meta.len());
                assert_eq!(stat.meta.modified().unwrap(), std_meta.modified().unwrap());
                if volume.is_none() {
                    assert_eq!(stat.file_id, None);
                }
            }
        }
        assert_eq!(
            lstat(Volume::of(&root), &root.join("missing"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_missing_root_has_no_volume() {
        assert_eq!(Volume::of(&scratch("missing").join("not-there")), None);
    }

    /// The temp directory of a developer machine is on a filesystem that
    /// keeps IDs (APFS, ext4, NTFS), so the tests above are not all skipped.
    #[test]
    fn the_temp_dir_records_ids() {
        let root = scratch("records");
        let volume = Volume::of(&root).expect("the temp dir's filesystem keeps IDs");
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        assert!(volume.file_id_at(&root.join("a.txt")).is_some());
    }
}
