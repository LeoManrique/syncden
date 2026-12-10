//! Durable, atomic writes of the daemon's state files (`sync-folders.yaml`,
//! `auth.json`, `host-prefs.json`): a sibling `<file>.tmp` is written and
//! fsynced, renamed over the target, then the parent directory is fsynced, so
//! a crash or power loss never leaves a state file truncated.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::e2e_hold::HoldSeam;

/// Test hook: inert unless `SYNCDEN_E2E_WRITE_HOLD_FILE` is set. While its
/// marker exists, it holds a state-file write after the temp is fsynced and
/// before the rename; the marker's content names the file to hold.
static WRITE_HOLD: LazyLock<HoldSeam> = LazyLock::new(|| {
    HoldSeam::read(
        "SYNCDEN_E2E_WRITE_HOLD_FILE",
        "SYNCDEN_E2E_WRITE_HOLD_FILE is set: state-file write holding is ACTIVE (test-only)",
        "SYNCDEN_E2E_WRITE_HOLD_FILE: holding the write of a state file (test-only seam)",
    )
});

/// Write `bytes` to `path` durably and atomically, at mode `mode` on Unix (the
/// bits do not apply on Windows). The directory must exist; no temp file is
/// left behind on any path.
///
/// # Errors
///
/// The temp cannot be written or fsynced, the rename fails, or the parent
/// directory cannot be fsynced.
pub fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    write_atomic_syncing(path, bytes, mode, sync_directory)
}

/// [`write_atomic`] with the parent-directory fsync injected, for tests.
fn write_atomic_syncing(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    sync_parent: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let tmp = temp_path(path);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));

    if let Err(e) = write_temp(&tmp, bytes, mode) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    hold_before_rename(path);

    if let Err(e) = std::fs::rename(&tmp, path) {
        // The target still holds its previous content; drop the temp.
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }

    sync_parent(parent)
}

/// The sibling temp for `path`: its file name plus `.tmp`, in the same
/// directory (so the rename stays within one filesystem).
fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Create (or overwrite a stale) temp at `tmp`, write `bytes` and fsync it.
fn write_temp(tmp: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    use std::io::Write as _;

    let mut opts = std::fs::OpenOptions::new();
    // `truncate` overwrites a temp left behind by an earlier crash.
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    {
        // POSIX mode bits do not apply on Windows; the file inherits the default ACL.
        let _ = mode;
    }
    let mut file = opts.open(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Flush a directory's entries to the disk, so a rename (or a create) into it
/// survives a power loss.
///
/// Unix only: on Windows NTFS journals the entry itself.
#[cfg(unix)]
pub fn sync_directory(dir: &Path) -> io::Result<()> {
    std::fs::File::open(dir)?.sync_all()
}

/// Non-Unix directory fsync: a no-op.
#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the signature mirrors the Unix twin, whose fsync can fail"
)]
pub fn sync_directory(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// The [`WRITE_HOLD`] test hook, keyed on the target's file name.
fn hold_before_rename(path: &Path) {
    let name = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    WRITE_HOLD.hold_blocking(name);
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-atomic-write-{name}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_the_bytes_and_leaves_no_temp() {
        let dir = scratch_dir("basic");
        let target = dir.join("state.json");
        write_atomic(&target, b"{\"a\":1}", 0o644).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{\"a\":1}");
        assert!(
            !dir.join("state.json.tmp").exists(),
            "the temp must be renamed away, not left behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_temp_is_a_sibling_named_after_the_target() {
        assert_eq!(
            temp_path(Path::new("/cfg/sync-folders.yaml")),
            PathBuf::from("/cfg/sync-folders.yaml.tmp"),
            "same directory, so the rename is atomic"
        );
        assert_eq!(
            temp_path(Path::new("/cfg/auth.json")),
            PathBuf::from("/cfg/auth.json.tmp"),
            "the name token_store already used"
        );
    }

    #[test]
    fn a_stale_temp_from_an_earlier_crash_is_overwritten() {
        let dir = scratch_dir("stale-temp");
        let target = dir.join("state.json");
        // A crash between the temp write and the rename leaves this behind.
        std::fs::write(dir.join("state.json.tmp"), b"half a document").unwrap();
        write_atomic(&target, b"whole", 0o644).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "whole");
        assert!(!dir.join("state.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_parent_directory_is_fsynced_after_the_rename() {
        let dir = scratch_dir("parent-fsync");
        let target = dir.join("state.json");
        let synced: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
        write_atomic_syncing(&target, b"x", 0o644, |d| {
            synced.lock().unwrap().push(d.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            *synced.lock().unwrap(),
            vec![dir.clone()],
            "the target's own directory is fsynced exactly once"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_parent_fsync_failure_is_a_failed_write() {
        let dir = scratch_dir("fsync-fails");
        let target = dir.join("state.json");
        let err = write_atomic_syncing(&target, b"x", 0o644, |_| {
            Err(io::Error::other("directory fsync refused"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("directory fsync refused"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_rename_keeps_the_old_content_and_removes_the_temp() {
        let dir = scratch_dir("rename-fails");
        // A directory where the target should be makes the rename fail.
        let target = dir.join("state.json");
        std::fs::create_dir(&target).unwrap();
        let err = write_atomic(&target, b"x", 0o644).unwrap_err();
        assert!(target.is_dir(), "the existing entry is untouched: {err}");
        assert!(
            !dir.join("state.json.tmp").exists(),
            "a failed rename leaves no temp behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_temp_that_cannot_be_created_leaves_nothing_behind() {
        let dir = scratch_dir("no-temp");
        let missing = dir.join("gone").join("state.json");
        assert!(write_atomic(&missing, b"x", 0o644).is_err());
        assert!(!dir.join("gone").exists(), "no directory is created");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_mode_bits_are_the_ones_asked_for() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch_dir("mode");
        let private = dir.join("auth.json");
        let shared = dir.join("sync-folders.yaml");
        write_atomic(&private, b"{}", 0o600).unwrap();
        write_atomic(&shared, b"{}", 0o644).unwrap();
        let mode_of = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode_of(&private), 0o600, "tokens stay owner-only");
        assert_eq!(mode_of(&shared), 0o644);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_directory_needs_a_real_directory() {
        let dir = scratch_dir("sync-dir");
        sync_directory(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
