//! The rename every move the engine makes on disk goes through, and what a
//! move needs to know about names on a volume that folds case.
//!
//! On a volume that folds case (APFS and NTFS by default, Android's shared
//! storage, vfat, exFAT) every spelling of a name answers for the one entry the
//! directory holds, and that entry keeps one spelling ([`spelling_on_disk`]).
//! Two paths spelled differently can therefore name one node
//! ([`names_one_node`]).

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

/// Test hook: inert unless `SYNCDEN_E2E_CASE_RENAME_NOOP` is set. When armed,
/// [`rename`] behaves as on a volume that folds case and ignores a rename
/// between two names of one node; read once, and an armed daemon logs one WARN.
static CASE_RENAME_NOOP: LazyLock<bool> = LazyLock::new(|| {
    let armed = std::env::var_os("SYNCDEN_E2E_CASE_RENAME_NOOP").is_some_and(|v| !v.is_empty());
    if armed {
        tracing::warn!(
            seam = "SYNCDEN_E2E_CASE_RENAME_NOOP",
            "E2E seam armed: renames behave as on a volume that folds case and ignores a rename between two names of one node"
        );
    }
    armed
});

/// Rename `from` to `to` ([`std::fs::rename`]), replacing what `to` holds.
///
/// # Errors
/// The rename's own error.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    if *CASE_RENAME_NOOP {
        return rename_as_a_folding_volume(from, to);
    }
    std::fs::rename(from, to)
}

/// [`rename`], unless `to` answers for a node other than `from`'s
/// ([`refuse_to_replace`]).
///
/// # Errors
/// [`io::ErrorKind::AlreadyExists`] when another node answers at `to`, and
/// the rename's own error.
pub fn rename_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    refuse_to_replace(from, to)?;
    rename(from, to)
}

/// Refuse a rename of `from` to `to` that would replace a node other than
/// `from`'s. The check and the rename are not one atomic step, so a node made
/// at `to` in between can still be replaced.
///
/// # Errors
/// [`io::ErrorKind::AlreadyExists`] when another node answers at `to`, and
/// the error of reading `to` other than its absence.
pub fn refuse_to_replace(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(to) {
        Ok(_) if !names_one_node(from, to) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} holds another node", to.display()),
        )),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether `a` and `b` are two paths answering for one node: the same file or
/// directory, not two with the same content. False when either is absent.
#[must_use]
pub fn names_one_node(a: &Path, b: &Path) -> bool {
    same_node(a, b)
}

/// One node: the same number on the same device.
#[cfg(unix)]
fn same_node(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let (Ok(a), Ok(b)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) else {
        return false;
    };
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// One node: the same file ID on the same volume ([`crate::os::file_info`]),
/// falling back to comparing folded spellings when an ID cannot be read.
#[cfg(windows)]
fn same_node(a: &Path, b: &Path) -> bool {
    use crate::os::file_info::lstat_with_id;
    match (lstat_with_id(a), lstat_with_id(b)) {
        (Ok(a), Ok(b)) => a.volume_serial == b.volume_serial && a.file_id == b.file_id,
        _ => spellings_fold_together(a, b),
    }
}

/// The fallback when a node's ID cannot be read: a volume folds case in every
/// directory unless it was switched off for that directory, so two paths of
/// one kind that both answer are one node when their spellings fold together.
#[cfg(windows)]
fn spellings_fold_together(a: &Path, b: &Path) -> bool {
    let (Ok(a_meta), Ok(b_meta)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b))
    else {
        return false;
    };
    a_meta.is_dir() == b_meta.is_dir()
        && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// The spelling the directory entry answering for `path`'s last component
/// has: that component itself when an entry spells it exactly, else the one
/// entry whose name folds to it. `None` when no entry answers, or the parent
/// cannot be read.
#[must_use]
pub fn spelling_on_disk(path: &Path) -> Option<OsString> {
    let name = path.file_name()?;
    let parent = path.parent()?;
    let folded = name.to_string_lossy().to_lowercase();
    let mut folding = None;
    for entry in std::fs::read_dir(parent).ok()?.flatten() {
        let held = entry.file_name();
        if held == name {
            return Some(held);
        }
        if held.to_string_lossy().to_lowercase() == folded {
            folding = Some(held);
        }
    }
    folding
}

/// A rename as a volume that folds case and reuses entries does it: nothing
/// at all between two names of one node, and a replaced node's entry keeps its
/// spelling.
///
/// # Errors
/// [`io::ErrorKind::Unsupported`] when an entry folds to `to` but `to` does
/// not answer for it (the volume's lookups do not fold), else the rename's own error.
fn rename_as_a_folding_volume(from: &Path, to: &Path) -> io::Result<()> {
    if names_one_node(from, to) {
        return Ok(());
    }
    match spelling_on_disk(to) {
        Some(held) if Some(held.as_os_str()) != to.file_name() => {
            let held = to.with_file_name(held);
            if !names_one_node(&held, to) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "SYNCDEN_E2E_CASE_RENAME_NOOP needs a volume that folds lookups",
                ));
            }
            std::fs::rename(from, held)
        }
        _ => std::fs::rename(from, to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-rename-{name}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Whether the volume holding `dir` folds case: another spelling of an
    /// entry answers for it.
    fn folds_case(dir: &Path) -> bool {
        std::fs::write(dir.join("probe"), b"").unwrap();
        let folds = std::fs::symlink_metadata(dir.join("PROBE")).is_ok();
        std::fs::remove_file(dir.join("probe")).unwrap();
        folds
    }

    /// The names the directory at `dir` holds, as its entries spell them.
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn two_names_of_one_file_name_one_node() {
        let dir = scratch("one-node");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        std::fs::hard_link(dir.join("a.txt"), dir.join("b.txt")).unwrap();
        assert!(names_one_node(&dir.join("a.txt"), &dir.join("b.txt")));
    }

    #[test]
    fn two_files_with_the_same_bytes_are_two_nodes() {
        let dir = scratch("two-nodes");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        std::fs::write(dir.join("b.txt"), b"x").unwrap();
        assert!(!names_one_node(&dir.join("a.txt"), &dir.join("b.txt")));
    }

    #[test]
    fn an_absent_path_names_no_node() {
        let dir = scratch("absent");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        assert!(!names_one_node(&dir.join("a.txt"), &dir.join("gone.txt")));
    }

    #[test]
    fn two_spellings_name_one_node_on_a_volume_that_folds_case() {
        let dir = scratch("spellings");
        if !folds_case(&dir) {
            return;
        }
        std::fs::create_dir(dir.join("Docs")).unwrap();
        std::fs::write(dir.join("Docs/readme.txt"), b"x").unwrap();
        assert!(names_one_node(
            &dir.join("Docs/readme.txt"),
            &dir.join("docs/README.txt")
        ));
    }

    #[test]
    fn an_exact_entry_is_its_own_spelling() {
        let dir = scratch("exact");
        std::fs::write(dir.join("readme.txt"), b"x").unwrap();
        assert_eq!(
            spelling_on_disk(&dir.join("readme.txt")),
            Some(OsString::from("readme.txt"))
        );
    }

    #[test]
    fn another_spelling_answers_with_the_entry_it_folds_to() {
        let dir = scratch("folded");
        if !folds_case(&dir) {
            return;
        }
        std::fs::write(dir.join("readme.txt"), b"x").unwrap();
        assert_eq!(
            spelling_on_disk(&dir.join("README.txt")),
            Some(OsString::from("readme.txt"))
        );
    }

    #[test]
    fn an_absent_name_has_no_spelling() {
        let dir = scratch("no-spelling");
        assert_eq!(spelling_on_disk(&dir.join("readme.txt")), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_folding_volume_does_nothing_between_two_names_of_one_node() {
        let dir = scratch("noop");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        std::fs::hard_link(dir.join("a.txt"), dir.join("b.txt")).unwrap();
        rename_as_a_folding_volume(&dir.join("a.txt"), &dir.join("b.txt")).unwrap();
        assert_eq!(names_in(&dir), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_folding_volume_keeps_the_spelling_of_a_replaced_entry() {
        let dir = scratch("keeps-spelling");
        if !folds_case(&dir) {
            return;
        }
        std::fs::write(dir.join("notes.txt"), b"old").unwrap();
        std::fs::write(dir.join("download.tmp"), b"new").unwrap();
        rename_as_a_folding_volume(&dir.join("download.tmp"), &dir.join("Notes.txt")).unwrap();
        assert_eq!(names_in(&dir), ["notes.txt"]);
        assert_eq!(std::fs::read(dir.join("notes.txt")).unwrap(), b"new");
    }

    #[test]
    fn the_seam_refuses_a_volume_whose_lookups_do_not_fold() {
        let dir = scratch("no-fold");
        if folds_case(&dir) {
            return;
        }
        std::fs::write(dir.join("readme.txt"), b"x").unwrap();
        let err = rename_as_a_folding_volume(&dir.join("readme.txt"), &dir.join("README.txt"))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert_eq!(names_in(&dir), ["readme.txt"]);
    }

    #[test]
    fn a_folding_volume_moves_a_node_to_a_free_name() {
        let dir = scratch("free");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        rename_as_a_folding_volume(&dir.join("a.txt"), &dir.join("b.txt")).unwrap();
        assert_eq!(names_in(&dir), ["b.txt"]);
    }

    #[test]
    fn a_rename_that_may_not_replace_refuses_another_node() {
        let dir = scratch("refuses");
        std::fs::write(dir.join("a.txt"), b"mine").unwrap();
        std::fs::write(dir.join("b.txt"), b"theirs").unwrap();
        let err = rename_without_replacing(&dir.join("a.txt"), &dir.join("b.txt")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(dir.join("b.txt")).unwrap(), b"theirs");
    }

    #[test]
    fn a_rename_that_may_not_replace_moves_a_node_to_a_free_name() {
        let dir = scratch("free-no-replace");
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        rename_without_replacing(&dir.join("a.txt"), &dir.join("b.txt")).unwrap();
        assert_eq!(names_in(&dir), ["b.txt"]);
    }
}
