//! Single-instance enforcement through an exclusive advisory lock on
//! `<config-dir>/syncdend.lock`, released when the process dies (even by
//! `SIGKILL`) or the [`SingleInstance`] value drops. The pid file
//! `<config-dir>/syncdend.pid` is informational only, and is removed on a
//! graceful exit if it still holds this process's pid.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::PathBuf;

use crate::config::Config;
use crate::config::paths::{LOCK_FILE, PID_FILE};
use crate::error::BootstrapError;
// `os::set_mode` is only called inside `#[cfg(unix)]` blocks below.
#[cfg(unix)]
use crate::os;

/// A held single-instance claim. While this value lives, the advisory lock is
/// held; dropping it releases the lock and removes the pid file if it is still
/// ours.
pub struct SingleInstance {
    /// The locked file. Never read: it is held because closing it is what
    /// releases the lock.
    _lock_file: File,
    pid_path: PathBuf,
}

impl SingleInstance {
    /// Acquire the single-instance lock and write the pid file.
    ///
    /// Returns [`BootstrapError::AlreadyRunning`] when another live daemon
    /// already holds the lock for this config directory.
    pub fn acquire(cfg: &Config) -> Result<Self, BootstrapError> {
        let lock_path = cfg.config_dir().join(LOCK_FILE);
        let pid_path = cfg.config_dir().join(PID_FILE);
        let lock_failed = |source| BootstrapError::LockFile {
            path: lock_path.clone(),
            source,
        };

        let lock_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(lock_failed)?;

        #[cfg(unix)]
        os::set_mode(&lock_path, rustix::fs::Mode::from_bits_truncate(0o600))
            .map_err(lock_failed)?;

        match try_lock_exclusive(&lock_file) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(BootstrapError::AlreadyRunning { lock_path });
            }
            Err(TryLockError::Error(source)) => return Err(lock_failed(source)),
        }

        write_pid_file(&pid_path)?;

        Ok(Self {
            _lock_file: lock_file,
            pid_path,
        })
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // Remove the pid file only if it still holds our pid. The lock itself
        // needs nothing here: the file closes when this value's fields drop.
        if pid_file_is_ours(&self.pid_path) {
            let _ = fs::remove_file(&self.pid_path);
        }
    }
}

/// Take the exclusive advisory lock on `file` without waiting.
///
/// On Unix this is `flock(2)` via `rustix`, since std's `File::try_lock` is
/// unsupported on Android.
#[cfg(unix)]
fn try_lock_exclusive(file: &File) -> Result<(), TryLockError> {
    use rustix::fs::{FlockOperation, flock};
    use rustix::io::Errno;

    flock(file, FlockOperation::NonBlockingLockExclusive).map_err(|errno| {
        if errno == Errno::WOULDBLOCK {
            TryLockError::WouldBlock
        } else {
            TryLockError::Error(errno.into())
        }
    })
}

/// Take the exclusive advisory lock on `file` without waiting: `LockFileEx`
/// through std.
#[cfg(not(unix))]
fn try_lock_exclusive(file: &File) -> Result<(), TryLockError> {
    file.try_lock()
}

/// Write the pid file: bare decimal pid, no trailing newline, mode 0600.
fn write_pid_file(pid_path: &PathBuf) -> Result<(), BootstrapError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(pid_path)
        .map_err(BootstrapError::PidWrite)?;

    let pid = std::process::id();
    write!(file, "{pid}").map_err(BootstrapError::PidWrite)?;
    file.flush().map_err(BootstrapError::PidWrite)?;

    #[cfg(unix)]
    os::set_mode(pid_path, rustix::fs::Mode::from_bits_truncate(0o600))
        .map_err(BootstrapError::PidWrite)?;

    Ok(())
}

/// Report whether the pid file's contents match our own pid.
fn pid_file_is_ours(pid_path: &PathBuf) -> bool {
    match fs::read_to_string(pid_path) {
        Ok(contents) => contents.trim().parse::<u32>() == Ok(std::process::id()),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RunArgs;

    fn config_in_temp_dir(tag: &str) -> Config {
        let dir = std::env::temp_dir().join(format!(
            "syncden-single-instance-{tag}-{}",
            crate::test_scratch::unique()
        ));
        fs::create_dir_all(&dir).unwrap();
        Config::resolve(&RunArgs::daemon(Some(dir), None)).unwrap()
    }

    #[test]
    fn a_second_claim_is_refused_while_the_first_is_held() {
        let cfg = config_in_temp_dir("held");
        let _first = SingleInstance::acquire(&cfg).unwrap();
        assert!(matches!(
            SingleInstance::acquire(&cfg),
            Err(BootstrapError::AlreadyRunning { .. })
        ));
    }

    /// What lets the core start again inside one process: the claim ends with
    /// the value, not with the process.
    #[test]
    fn dropping_the_claim_releases_the_lock_and_the_pid_file() {
        let cfg = config_in_temp_dir("released");
        let first = SingleInstance::acquire(&cfg).unwrap();
        let pid_path = cfg.config_dir().join(PID_FILE);
        assert!(pid_path.exists());
        drop(first);
        assert!(!pid_path.exists(), "the pid file left with the claim");
        SingleInstance::acquire(&cfg).expect("the lock is free again");
    }
}
