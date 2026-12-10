//! The platform trash: a propagated delete moves the local file to the OS
//! trash (macOS Trash, Windows Recycle Bin, the freedesktop trash on Linux)
//! so it stays recoverable. When the trash refuses, the file is removed for
//! good with a warning. Only regular files are trashed. Android and iOS have
//! no reachable trash, so there the file is removed directly.

use std::io;
use std::path::Path;
use std::time::Duration;

/// How long a trash call may take before the caller stops waiting for it (the
/// call itself cannot be cancelled).
const TRASH_TIMEOUT: Duration = Duration::from_secs(30);

/// How a tombstoned local file was disposed of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposal {
    /// Moved to the platform trash: recoverable by the user.
    #[cfg_attr(
        all(any(target_os = "android", target_os = "ios"), not(test)),
        expect(
            dead_code,
            reason = "Android and iOS have no platform trash to move a file to"
        )
    )]
    Trashed,
    /// Removed for good, because the platform trash was unavailable or the
    /// path was not a regular file.
    Removed,
    /// Already gone.
    Absent,
}

/// Move the regular file at `path` to the platform trash, falling back to a
/// permanent delete (warned) when the trash is unavailable. A missing path is
/// [`Disposal::Absent`]; a directory or a symlink goes through `remove_file`.
/// Runs on the blocking pool, bounded by [`TRASH_TIMEOUT`].
pub async fn dispose_file(path: &Path) -> io::Result<Disposal> {
    let target = path.to_path_buf();
    let task = tokio::task::spawn_blocking(move || dispose_file_blocking(&target));
    match tokio::time::timeout(TRASH_TIMEOUT, task).await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) => {
            // The trash task panicked or was cancelled: the delete still lands.
            tracing::warn!(path = %path.display(), error = %e, "platform trash task failed; removing the file permanently");
            remove_permanently(path)
        }
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "platform trash did not answer within {}s",
                TRASH_TIMEOUT.as_secs()
            ),
        )),
    }
}

fn dispose_file_blocking(path: &Path) -> io::Result<Disposal> {
    let meta = match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Disposal::Absent),
        Err(e) => return Err(e),
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        tracing::warn!(path = %path.display(), "tombstoned path is not a regular file; not trashing it");
        return remove_permanently(path);
    }
    dispose_regular_file(path)
}

/// Trash the regular file at `path`, removing it for good (warned) when the
/// platform trash refuses.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn dispose_regular_file(path: &Path) -> io::Result<Disposal> {
    match move_to_trash(path) {
        Ok(()) => Ok(Disposal::Trashed),
        Err(e) => {
            tracing::warn!(path = %path.display(), error = %e, "platform trash unavailable; removing the file permanently");
            remove_permanently(path)
        }
    }
}

/// Android and iOS: removal is the expected outcome, so it is not warned about.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn dispose_regular_file(path: &Path) -> io::Result<Disposal> {
    remove_permanently(path)
}

fn remove_permanently(path: &Path) -> io::Result<Disposal> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(Disposal::Removed),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Disposal::Absent),
        Err(e) => Err(e),
    }
}

/// The one call into the `trash` crate: move `path` to the platform trash.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn move_to_trash(path: &Path) -> Result<(), trash::Error> {
    trash_context().delete(path)
}

/// macOS: `NSFileManager`'s `trashItemAtURL`, which needs no GUI session
/// (the crate's default drives Finder over `AppleScript`).
#[cfg(target_os = "macos")]
fn trash_context() -> trash::TrashContext {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};
    let mut ctx = trash::TrashContext::default();
    ctx.set_delete_method(DeleteMethod::NsFileManager);
    ctx
}

#[cfg(not(any(target_os = "macos", target_os = "android", target_os = "ios")))]
fn trash_context() -> trash::TrashContext {
    trash::TrashContext::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tempdir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "syncden-trash-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// The directories the platform trash may hold a trashed item in, for the
    /// platforms whose trash is a directory: macOS (the home volume's
    /// `~/.Trash`) and Linux (the freedesktop home trash and a per-mount
    /// `.Trash-<uid>` at the top of the mount holding `path`).
    #[cfg(target_os = "macos")]
    fn trash_dirs(_path: &Path) -> Vec<PathBuf> {
        std::env::var_os("HOME")
            .map(|home| vec![PathBuf::from(home).join(".Trash")])
            .unwrap_or_default()
    }

    #[cfg(target_os = "linux")]
    fn trash_dirs(path: &Path) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            dirs.push(PathBuf::from(xdg).join("Trash").join("files"));
        } else if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/Trash/files"));
        }
        let uid = rustix::process::getuid().as_raw();
        let mut dir = path.parent();
        while let Some(d) = dir {
            dirs.push(d.join(format!(".Trash-{uid}")).join("files"));
            dirs.push(d.join(".Trash").join(uid.to_string()).join("files"));
            dir = d.parent();
        }
        dirs
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    fn trash_dirs(_path: &Path) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Find by content (the trash renames on collision) and remove the trashed
    /// copy and its freedesktop `.trashinfo` sidecar.
    fn take_from_trash(dirs: &[PathBuf], content: &[u8]) -> Option<PathBuf> {
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if entry.file_type().is_ok_and(|t| t.is_file())
                    && std::fs::read(&p).is_ok_and(|bytes| bytes == content)
                {
                    let _ = std::fs::remove_file(&p);
                    if let (Some(files), Some(name)) = (p.parent(), p.file_name()) {
                        let mut info = name.to_os_string();
                        info.push(".trashinfo");
                        let _ = std::fs::remove_file(files.with_file_name("info").join(info));
                    }
                    return Some(p);
                }
            }
        }
        None
    }

    #[tokio::test]
    async fn a_missing_file_is_absent_not_an_error() {
        let gone = tempdir("absent").join("nope.txt");
        assert_eq!(dispose_file(&gone).await.unwrap(), Disposal::Absent);
    }

    #[tokio::test]
    async fn a_directory_is_not_trashed() {
        let dir = tempdir("dir");
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("inner.txt"), b"keep").unwrap();
        // `remove_file` refuses a directory: the subtree is untouched.
        assert!(dispose_file(&sub).await.is_err());
        assert!(sub.join("inner.txt").exists(), "the subtree survived");
    }

    /// An unwritable parent blocks both the trash and the permanent fallback,
    /// so `dispose_file` reports the error.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_whose_parent_is_unwritable_is_an_error() {
        use rustix::fs::Mode;
        let dir = tempdir("unwritable");
        let file = dir.join("doc.txt");
        std::fs::write(&file, b"held").unwrap();
        crate::os::set_mode(&dir, Mode::from_bits_truncate(0o500)).unwrap();
        let err = dispose_file(&file).await.unwrap_err();
        // Restore before asserting, or a failure leaves an unremovable temp dir.
        crate::os::set_mode(&dir, Mode::from_bits_truncate(0o700)).unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        assert!(file.exists(), "the file stayed on disk");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_file_leaves_its_directory_for_the_platform_trash() {
        let dir = tempdir("trashed");
        let file = dir.join("doomed.txt");
        let content = format!(
            "syncden trash test {} {}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        );
        std::fs::write(&file, &content).unwrap();
        let disposal = dispose_file(&file).await.unwrap();
        assert!(!file.exists(), "the file left its directory");
        assert_ne!(disposal, Disposal::Absent);
        // `Removed` is the fallback for a session with no platform trash.
        if disposal == Disposal::Trashed {
            let found = take_from_trash(&trash_dirs(&file), content.as_bytes());
            assert!(
                found.is_some() || trash_dirs(&file).is_empty(),
                "the copy is in the platform trash"
            );
        }
    }
}
