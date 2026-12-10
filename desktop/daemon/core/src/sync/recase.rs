//! Recasing a node: making its directory entry spell a name that differs from
//! the one it has by case alone.
//!
//! One rename is tried first and the spelling read back. When the volume kept
//! the old spelling or refused, the node goes through a temp name in the same
//! directory, `.syncden-recase.<8 hex>.<name>.tmp`, which the watcher and walks
//! ignore and [`restore_stranded`] puts back after a crash.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::rel_to_native;
use crate::os::rename::{names_one_node, refuse_to_replace, spelling_on_disk};

/// What every recase temp name starts with.
const TEMP_PREFIX: &str = ".syncden-recase.";

/// What every recase temp name ends with.
const TEMP_SUFFIX: &str = ".tmp";

/// How many hex digits keep two temp names in one directory apart.
const NONCE_LEN: usize = 8;

/// The longest name a directory entry can take on the volumes the daemon
/// runs on (255 bytes on each of them).
const NAME_MAX: usize = 255;

/// The waits before each attempt of a rename out of the temp name, to outlast
/// a stale case alias on a folding volume.
const TEMP_RENAME_WAITS: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(10),
    Duration::from_millis(20),
    Duration::from_millis(40),
    Duration::from_millis(80),
    Duration::from_millis(160),
];

/// How two paths whose spellings differ by case alone stand on this disk,
/// when one node answers for both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CaseAlias {
    /// The node's entry does not spell the new path's last component yet.
    /// `from` is the path to recase it from: the new path's directory, as the
    /// new path spells it, and the name the entry holds.
    Unrecased { from: String },
    /// The node's entry already spells the new path's last component (an
    /// ancestor's recase, a crash after the rename, or a volume whose rename
    /// over it took the new spelling).
    Recased,
}

/// Whether `old` and `new`, two paths under `root` whose spellings fold
/// together, name one node on this disk, and whether its entry spells `new`'s
/// last component yet. `None` when they are two nodes or either is missing.
pub(crate) fn case_alias(root: &Path, old: &str, new: &str) -> Option<CaseAlias> {
    if old == new || old.to_lowercase() != new.to_lowercase() {
        return None;
    }
    let new_abs = root.join(rel_to_native(new));
    if !names_one_node(&root.join(rel_to_native(old)), &new_abs) {
        return None;
    }
    let held = spelling_on_disk(&new_abs)?.into_string().ok()?;
    let (dir, name) = new.rsplit_once('/').map_or(("", new), |(d, n)| (d, n));
    if held == name {
        return Some(CaseAlias::Recased);
    }
    let from = if dir.is_empty() {
        held
    } else {
        format!("{dir}/{held}")
    };
    Some(CaseAlias::Unrecased { from })
}

/// Rename the node at `from` to `to`, two paths under `root` in one directory
/// whose last components differ by case alone, so that the directory entry
/// ends spelled `to`.
///
/// # Errors
/// When the node cannot be moved to a temp name, the name is too long, or no attempt took the new
/// spelling. The node is then at `from`, or failing that at a conflict-copy name or its temp name.
pub(crate) async fn recase(root: &Path, from: &str, to: &str) -> io::Result<()> {
    recase_with(root, from, to, crate::os::rename::rename).await
}

/// [`recase`] through `rename`, which the tests replace with volumes that
/// ignore or refuse a rename by case alone.
async fn recase_with(
    root: &Path,
    from: &str,
    to: &str,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let from_abs = root.join(rel_to_native(from));
    let to_abs = root.join(rel_to_native(to));
    match rename(&from_abs, &to_abs) {
        Ok(()) if spelled_as(&to_abs) => return Ok(()),
        Ok(()) => {}
        Err(e) => {
            tracing::debug!(from = %from, to = %to, error = %e, "recase: the volume refused the rename by case alone; recasing through a temp name");
        }
    }
    let temp_abs = temp_path(&from_abs)?;
    rename(&from_abs, &temp_abs)?;
    if leave_temp(&temp_abs, &to_abs, &rename).await {
        tracing::info!(from = %from, to = %to, "recased through a temp name: the volume kept the old spelling of a rename by case alone");
        return Ok(());
    }
    if !leave_temp(&temp_abs, &from_abs, &rename).await {
        keep_in_sight(root, from, &temp_abs, &rename);
    }
    Err(io::Error::other(format!(
        "the volume kept the old spelling of {from} through every rename to {to}"
    )))
}

/// Move the node under `temp_abs` to `dest_abs`, retried on
/// [`TEMP_RENAME_WAITS`], never over a node something else put there. Answers
/// whether the entry ends spelled `dest_abs` with the temp name gone.
async fn leave_temp(
    temp_abs: &Path,
    dest_abs: &Path,
    rename: &impl Fn(&Path, &Path) -> io::Result<()>,
) -> bool {
    let left = || spelled_as(dest_abs) && std::fs::symlink_metadata(temp_abs).is_err();
    for wait in TEMP_RENAME_WAITS {
        tokio::time::sleep(wait).await;
        if !left() {
            let _ = refuse_to_replace(temp_abs, dest_abs).and_then(|()| rename(temp_abs, dest_abs));
        }
        if left() {
            return true;
        }
    }
    false
}

/// Put the node a recase could take to neither spelling of `from` at the
/// first free conflict-copy name beside it, so it is not left hidden under its
/// temp name. Logged either way.
fn keep_in_sight(
    root: &Path,
    from: &str,
    temp_abs: &Path,
    rename: &impl Fn(&Path, &Path) -> io::Result<()>,
) {
    let mtime = std::fs::symlink_metadata(temp_abs)
        .and_then(|meta| meta.modified())
        .map_or(0, crate::db::time::system_time_to_nanos);
    for n in 1..=super::conflict::MAX_CONFLICT_COPY_NAMES {
        let kept = super::conflict::conflict_copy_rel(from, "", mtime, n);
        let kept_abs = root.join(rel_to_native(&kept));
        if std::fs::symlink_metadata(&kept_abs).is_ok() {
            continue;
        }
        if rename(temp_abs, &kept_abs).is_ok() && std::fs::symlink_metadata(temp_abs).is_err() {
            tracing::warn!(from = %from, kept = %kept, "recase: the node could take neither spelling of its name; kept it beside it under a conflict-copy name");
            return;
        }
    }
    tracing::error!(from = %from, temp = %temp_abs.display(), "recase: the node is left under its temp name; the next boot scan or rescan puts it back");
}

/// Whether the entry answering for `abs` spells its last component exactly.
fn spelled_as(abs: &Path) -> bool {
    spelling_on_disk(abs).as_deref() == abs.file_name()
}

/// A fresh temp name beside `from_abs`, naming its old name.
fn temp_path(from_abs: &Path) -> io::Result<PathBuf> {
    let name = from_abs
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "a node to recase has a name")
        })?;
    let temp = temp_name(
        name,
        &uuid::Uuid::new_v4().simple().to_string()[..NONCE_LEN],
    );
    if temp.len() > NAME_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidFilename,
            format!("{name} is too long to recase through a temp name"),
        ));
    }
    Ok(from_abs.with_file_name(temp))
}

/// The temp name for a node named `name`.
fn temp_name(name: &str, nonce: &str) -> String {
    format!("{TEMP_PREFIX}{nonce}.{name}{TEMP_SUFFIX}")
}

/// The old name a recase temp name holds, or `None` when `temp` is not one.
pub(crate) fn stranded_name(temp: &str) -> Option<&str> {
    let rest = temp.strip_prefix(TEMP_PREFIX)?;
    let (nonce, rest) = rest.split_at_checked(NONCE_LEN)?;
    if !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    rest.strip_prefix('.')?
        .strip_suffix(TEMP_SUFFIX)
        .filter(|name| !name.is_empty())
}

/// Put back every node a recase left under a temp name (`temps`, as a walk of
/// `root` found them), at the old name the temp name holds, when nothing else
/// has taken that name since. A temp whose old name `busy` answers for belongs
/// to a recase still running and is left to it. Returns how many were put back.
pub(crate) fn restore_stranded(
    root: &Path,
    folder_id: &str,
    temps: &[String],
    busy: impl Fn(&str) -> bool,
) -> usize {
    let mut restored = 0;
    for temp in temps {
        let (dir, temp_name) = temp.rsplit_once('/').unwrap_or(("", temp));
        let Some(name) = stranded_name(temp_name) else {
            continue;
        };
        let old = if dir.is_empty() {
            name.to_owned()
        } else {
            format!("{dir}/{name}")
        };
        if busy(&old) {
            continue;
        }
        let temp_abs = root.join(rel_to_native(temp));
        let old_abs = root.join(rel_to_native(&old));
        match crate::os::rename::rename_without_replacing(&temp_abs, &old_abs) {
            Ok(()) => {
                tracing::info!(folder = %folder_id, path = %old, "recase: put back a node a stop left under its temp name");
                restored += 1;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                tracing::warn!(folder = %folder_id, temp = %temp, path = %old, "recase: a node is under a temp name and something else holds its old name; leaving it");
            }
            Err(e) => {
                tracing::warn!(folder = %folder_id, temp = %temp, path = %old, error = %e, "recase: could not put back a node left under its temp name");
            }
        }
    }
    restored
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Ignorer;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-recase-{name}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The names the directory at `dir` holds, as its entries spell them.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Whether the volume holding `dir` folds case: another spelling of an
    /// entry answers for it.
    fn folds_case(dir: &Path) -> bool {
        std::fs::write(dir.join("probe"), b"").unwrap();
        let folds = std::fs::symlink_metadata(dir.join("PROBE")).is_ok();
        std::fs::remove_file(dir.join("probe")).unwrap();
        folds
    }

    #[tokio::test]
    async fn a_file_is_recased() {
        let root = scratch("file");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        recase(&root, "readme.txt", "README.txt").await.unwrap();
        assert_eq!(names(&root), vec!["README.txt"]);
    }

    #[tokio::test]
    async fn a_directory_is_recased_with_what_is_under_it() {
        let root = scratch("dir");
        std::fs::create_dir_all(root.join("Docs/sub")).unwrap();
        std::fs::write(root.join("Docs/sub/a.txt"), b"x").unwrap();
        recase(&root, "Docs", "docs").await.unwrap();
        assert_eq!(names(&root), vec!["docs"]);
        assert_eq!(names(&root.join("docs/sub")), vec!["a.txt"]);
    }

    /// Whether two paths are two spellings of one name in one directory.
    fn case_only(from: &Path, to: &Path) -> bool {
        from.parent() == to.parent()
            && from != to
            && from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase()
    }

    /// A rename on a volume that ignores a rename by case alone.
    fn folding_rename(from: &Path, to: &Path) -> io::Result<()> {
        if case_only(from, to) {
            return Ok(());
        }
        std::fs::rename(from, to)
    }

    #[tokio::test]
    async fn a_file_the_volume_would_not_recase_goes_through_a_temp_name() {
        let root = scratch("folding-file");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        recase_with(&root, "readme.txt", "README.txt", folding_rename)
            .await
            .unwrap();
        assert_eq!(names(&root), vec!["README.txt"]);
    }

    #[tokio::test]
    async fn a_directory_the_volume_would_not_recase_goes_through_a_temp_name() {
        let root = scratch("folding-dir");
        std::fs::create_dir_all(root.join("Docs")).unwrap();
        std::fs::write(root.join("Docs/a.txt"), b"x").unwrap();
        recase_with(&root, "Docs", "docs", folding_rename)
            .await
            .unwrap();
        assert_eq!(names(&root), vec!["docs"]);
        assert_eq!(names(&root.join("docs")), vec!["a.txt"]);
    }

    #[tokio::test]
    async fn a_file_the_volume_refuses_to_recase_goes_through_a_temp_name() {
        let root = scratch("refusing");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        let refusing = |from: &Path, to: &Path| {
            if case_only(from, to) {
                return Err(io::Error::from(io::ErrorKind::InvalidInput));
            }
            std::fs::rename(from, to)
        };
        recase_with(&root, "readme.txt", "README.txt", refusing)
            .await
            .unwrap();
        assert_eq!(names(&root), vec!["README.txt"]);
    }

    /// A stale alias: the new name keeps resolving to the node under its temp
    /// name for the first two tries of the second rename, which then do nothing.
    #[tokio::test]
    async fn a_second_rename_a_stale_alias_ignored_is_tried_again() {
        let root = scratch("stale");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        let ignored = std::cell::Cell::new(0);
        let stale = |from: &Path, to: &Path| {
            let into_temp = to.to_string_lossy().contains(TEMP_PREFIX);
            let from_temp = from.to_string_lossy().contains(TEMP_PREFIX);
            if from_temp && ignored.get() < 2 {
                ignored.set(ignored.get() + 1);
                return Ok(());
            }
            if into_temp || from_temp {
                return std::fs::rename(from, to);
            }
            folding_rename(from, to)
        };
        recase_with(&root, "readme.txt", "README.txt", stale)
            .await
            .unwrap();
        assert_eq!(names(&root), vec!["README.txt"]);
        assert_eq!(ignored.get(), 2);
    }

    #[tokio::test]
    async fn a_node_the_volume_never_recases_goes_back_to_its_old_name() {
        let root = scratch("never");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        let never = |from: &Path, to: &Path| {
            if from.to_string_lossy().contains(TEMP_PREFIX)
                && to.file_name() == Some(std::ffi::OsStr::new("README.txt"))
            {
                return Ok(());
            }
            folding_rename(from, to)
        };
        assert!(
            recase_with(&root, "readme.txt", "README.txt", never)
                .await
                .is_err()
        );
        assert_eq!(names(&root), vec!["readme.txt"]);
    }

    /// The way back is read back too: its first try does nothing, as a stale
    /// alias of the old name would make it.
    #[tokio::test]
    async fn a_way_back_a_stale_alias_ignored_is_tried_again() {
        let root = scratch("back");
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        let ignored_back = std::cell::Cell::new(false);
        let stale_back = |from: &Path, to: &Path| {
            if from.to_string_lossy().contains(TEMP_PREFIX) {
                if to.file_name() == Some(std::ffi::OsStr::new("README.txt")) {
                    return Ok(());
                }
                if !ignored_back.replace(true) {
                    return Ok(());
                }
            }
            folding_rename(from, to)
        };
        assert!(
            recase_with(&root, "readme.txt", "README.txt", stale_back)
                .await
                .is_err()
        );
        assert!(ignored_back.get());
        assert_eq!(names(&root), vec!["readme.txt"]);
    }

    /// A file made at the new name while the node is under its temp name (an
    /// app saving it, say) is never replaced by the node.
    #[tokio::test]
    async fn a_file_made_at_the_new_name_meanwhile_is_not_replaced() {
        let root = scratch("made");
        std::fs::write(root.join("readme.txt"), b"ours").unwrap();
        let made = std::cell::Cell::new(false);
        let with_a_writer = |from: &Path, to: &Path| {
            let result = folding_rename(from, to);
            if to.to_string_lossy().contains(TEMP_PREFIX) && !made.replace(true) {
                std::fs::write(root.join("README.txt"), b"theirs").unwrap();
            }
            result
        };
        assert!(
            recase_with(&root, "readme.txt", "README.txt", with_a_writer)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(root.join("README.txt")).unwrap(), b"theirs");
        let names: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.starts_with(TEMP_PREFIX)),
            "our node is not left under a temp name: {names:?}"
        );
        assert!(
            names
                .iter()
                .any(|n| std::fs::read(root.join(n)).unwrap() == b"ours"),
            "our node is kept in sight: {names:?}"
        );
    }

    #[test]
    fn a_file_spelled_the_old_way_is_unrecased() {
        let root = scratch("alias-old");
        if !folds_case(&root) {
            return;
        }
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        assert_eq!(
            case_alias(&root, "readme.txt", "README.txt"),
            Some(CaseAlias::Unrecased {
                from: "readme.txt".to_owned()
            })
        );
    }

    #[test]
    fn a_file_spelled_the_new_way_is_recased() {
        let root = scratch("alias-new");
        if !folds_case(&root) {
            return;
        }
        std::fs::write(root.join("README.txt"), b"x").unwrap();
        assert_eq!(
            case_alias(&root, "readme.txt", "README.txt"),
            Some(CaseAlias::Recased)
        );
    }

    /// Its folder was recased first, so the old path spells neither the
    /// folder nor the file as the disk does.
    #[test]
    fn a_file_under_a_recased_folder_is_recased_from_its_entry() {
        let root = scratch("alias-parent");
        if !folds_case(&root) {
            return;
        }
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/readme.txt"), b"x").unwrap();
        assert_eq!(
            case_alias(&root, "Docs/readme.txt", "docs/README.txt"),
            Some(CaseAlias::Unrecased {
                from: "docs/readme.txt".to_owned()
            })
        );
    }

    #[test]
    fn a_file_whose_folder_alone_changed_spelling_is_recased() {
        let root = scratch("alias-folder-only");
        if !folds_case(&root) {
            return;
        }
        std::fs::create_dir(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/readme.txt"), b"x").unwrap();
        assert_eq!(
            case_alias(&root, "Docs/readme.txt", "docs/readme.txt"),
            Some(CaseAlias::Recased)
        );
    }

    #[test]
    fn two_files_spelled_apart_are_no_alias() {
        let root = scratch("alias-two");
        if folds_case(&root) {
            return;
        }
        std::fs::write(root.join("readme.txt"), b"x").unwrap();
        std::fs::write(root.join("README.txt"), b"y").unwrap();
        assert_eq!(case_alias(&root, "readme.txt", "README.txt"), None);
    }

    #[test]
    fn two_names_that_do_not_fold_together_are_no_alias() {
        let root = scratch("alias-names");
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        assert_eq!(case_alias(&root, "a.txt", "b.txt"), None);
    }

    #[test]
    fn a_temp_name_holds_the_old_name() {
        let temp = temp_name("notes v2.final.txt", "0123abcd");
        assert_eq!(stranded_name(&temp), Some("notes v2.final.txt"));
    }

    #[test]
    fn a_temp_name_holds_a_name_that_is_not_ascii() {
        let temp = temp_name("résumé ñ.txt", "0123abcd");
        assert_eq!(stranded_name(&temp), Some("résumé ñ.txt"));
    }

    #[test]
    fn a_download_temp_is_no_recase_temp() {
        assert_eq!(stranded_name(".syncden.notes.txt.tmp"), None);
    }

    #[test]
    fn a_name_without_the_nonce_is_no_recase_temp() {
        assert_eq!(stranded_name(".syncden-recase.notes.txt.tmp"), None);
    }

    #[test]
    fn a_temp_name_is_ignored_everywhere() {
        let ignorer = Ignorer::system_only();
        let temp = temp_name("Docs", "0123abcd");
        assert!(ignorer.is_ignored_path(&temp, false));
        assert!(ignorer.is_ignored_path(&format!("a/b/{temp}"), true));
        assert!(ignorer.is_ignored_path(&format!("a/{temp}/b.txt"), false));
    }

    #[test]
    fn a_name_too_long_for_a_temp_name_is_refused() {
        let root = scratch("long");
        let name = "n".repeat(NAME_MAX - 10);
        let err = temp_path(&root.join(name)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidFilename);
    }

    #[test]
    fn a_stranded_node_is_put_back_at_its_old_name() {
        let root = scratch("strand");
        std::fs::create_dir_all(root.join("dir")).unwrap();
        let temp = format!("dir/{}", temp_name("readme.txt", "0123abcd"));
        std::fs::write(root.join(&temp), b"x").unwrap();
        assert_eq!(restore_stranded(&root, "f", &[temp], |_| false), 1);
        assert_eq!(names(&root.join("dir")), vec!["readme.txt"]);
    }

    #[test]
    fn a_temp_a_running_recase_holds_is_left_to_it() {
        let root = scratch("running");
        let temp = temp_name("readme.txt", "0123abcd");
        std::fs::write(root.join(&temp), b"x").unwrap();
        let busy = |rel: &str| rel == "readme.txt";
        assert_eq!(
            restore_stranded(&root, "f", std::slice::from_ref(&temp), busy),
            0
        );
        assert_eq!(names(&root), vec![temp]);
    }

    #[test]
    fn a_stranded_node_whose_name_was_taken_is_left_alone() {
        let root = scratch("taken");
        let temp = temp_name("readme.txt", "0123abcd");
        std::fs::write(root.join(&temp), b"x").unwrap();
        std::fs::write(root.join("readme.txt"), b"y").unwrap();
        assert_eq!(
            restore_stranded(&root, "f", std::slice::from_ref(&temp), |_| false),
            0
        );
        assert_eq!(names(&root), vec![temp, "readme.txt".to_owned()]);
    }
}
