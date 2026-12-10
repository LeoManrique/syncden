//! The folder marker: a hidden, never-synced file (`.syncden-folder`) the
//! daemon keeps at the top of every sync root, so an emptied root can be told
//! from a missing volume. [`crate::scan::root_health`] establishes it once per
//! folder and holds the folder whenever an established marker is gone.

use std::io;
use std::path::{Path, PathBuf};

pub use crate::config::folders::FOLDER_MARKER;

/// What the marker says, for a user who finds it.
const MARKER_TEXT: &str = "This file marks a Syncden sync folder.\n\
Syncden uses it to tell an emptied folder from a missing volume. Keep it: \
if it is gone, the folder stops syncing until it is recreated (any content \
will do) or the folder is removed and added again.\n";

/// Windows `FILE_ATTRIBUTE_HIDDEN` (`winnt.h`), so Explorer hides the marker
/// the way the dot prefix does elsewhere.
#[cfg(windows)]
const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;

/// The marker's path inside `root`.
#[must_use]
pub fn path(root: &Path) -> PathBuf {
    root.join(FOLDER_MARKER)
}

/// Whether anything named like the marker exists in `root`, a file or a
/// directory.
#[must_use]
pub fn is_present(root: &Path) -> bool {
    std::fs::symlink_metadata(path(root)).is_ok()
}

/// Create the marker in `root`. A marker already there is left as it is.
pub fn create(root: &Path) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.attributes(FILE_ATTRIBUTE_HIDDEN);
    }
    match options.open(path(root)) {
        Ok(mut file) => {
            use io::Write;
            file.write_all(MARKER_TEXT.as_bytes())?;
            file.sync_all()?;
            // Flush the directory entry before the ledger records the marker.
            crate::os::atomic_write::sync_directory(root)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

/// Remove the marker from `root` (a folder being forgotten). An absent marker
/// is not an error; a hand-made directory marker is removed too.
pub fn remove(root: &Path) -> io::Result<()> {
    let marker = path(root);
    let result = match std::fs::symlink_metadata(&marker) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir(&marker),
        Ok(_) => std::fs::remove_file(&marker),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-marker-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_is_idempotent_and_leaves_an_existing_marker_alone() {
        let root = tempdir("create");
        assert!(!is_present(&root));
        create(&root).unwrap();
        assert!(is_present(&root));
        assert_eq!(std::fs::read_to_string(path(&root)).unwrap(), MARKER_TEXT);

        std::fs::write(path(&root), b"hand-made").unwrap();
        create(&root).unwrap();
        assert_eq!(
            std::fs::read_to_string(path(&root)).unwrap(),
            "hand-made",
            "an existing marker is not rewritten"
        );
    }

    #[test]
    fn remove_takes_a_file_or_a_directory_and_forgives_absence() {
        let root = tempdir("remove");
        remove(&root).unwrap();
        create(&root).unwrap();
        remove(&root).unwrap();
        assert!(!is_present(&root));

        std::fs::create_dir(path(&root)).unwrap();
        assert!(is_present(&root), "a hand-made directory counts");
        remove(&root).unwrap();
        assert!(!is_present(&root));
    }
}
