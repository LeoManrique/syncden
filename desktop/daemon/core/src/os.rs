//! OS integration boundary: crash-safe file writes, renames, trash, file
//! identity, single-instance locking and stop signals.
//!
//! This is the only module where `unsafe` may live, behind a documented
//! `#[allow(unsafe_code)]`; today that is the Windows code in `file_info`.
//! Unix syscalls go through `rustix`.

pub mod atomic_write;
pub mod e2e_hold;
#[cfg(windows)]
pub mod file_info;
pub mod open_files;
pub mod rename;
pub mod single_instance;
pub mod stop_signal;
pub mod trash;

#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::path::Path;

/// Set the permission bits of a path.
///
/// Callers pass a typed [`rustix::fs::Mode`], for example
/// `Mode::from_bits_truncate(0o600)`.
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: rustix::fs::Mode) -> io::Result<()> {
    rustix::fs::chmod(path, mode)?;
    Ok(())
}

// Windows has no `set_mode`: POSIX mode bits do not apply there.
