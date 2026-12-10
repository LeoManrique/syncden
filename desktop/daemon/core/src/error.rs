//! The two crate-wide boundary errors: [`BootstrapError`], every fatal startup
//! path, and [`IpcError`], the local IPC serve boundary. Other modules own their
//! own `thiserror` enums.

use std::io;
use std::path::PathBuf;

/// Fatal bootstrap failures. Every variant maps to process exit code 1 at the
/// binary edge. These are the only conditions that abort startup.
#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    /// The user's home directory could not be resolved, so the platform-
    /// canonical config directory cannot be derived.
    #[error("could not resolve user home directory")]
    HomeDir,

    /// Creating the config + state directory failed.
    #[error("could not create config directory {path}")]
    CreateConfigDir {
        /// The directory that could not be created.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// Another live daemon already holds the single-instance lock for this
    /// config directory.
    #[error("another syncdend instance is already running (lock held: {lock_path})")]
    AlreadyRunning {
        /// The advisory lock file whose write-lock could not be acquired.
        lock_path: PathBuf,
    },

    /// The single-instance lock file could not be opened or locked, for a
    /// reason other than another daemon holding it.
    #[error("could not lock {path}")]
    LockFile {
        /// The advisory lock file.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// The observability pid file could not be written.
    #[error("could not write pid file")]
    PidWrite(#[source] io::Error),

    /// Binding the local IPC endpoint (Unix socket / Windows named pipe) failed.
    #[error("could not bind IPC endpoint {path}")]
    SocketBind {
        /// The socket path that could not be bound.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// Restricting the IPC endpoint's permissions failed (Unix only; Windows
    /// named pipes carry a default DACL set at creation).
    #[error("could not set IPC endpoint permissions on {path}")]
    SocketChmod {
        /// The socket path that could not be chmod'd.
        path: PathBuf,
        /// The underlying I/O error.
        source: io::Error,
    },

    /// The IPC server died spontaneously rather than via graceful shutdown.
    #[error(transparent)]
    Ipc(#[from] IpcError),
}

/// The local IPC serve boundary (a Unix socket on Unix, a Windows named pipe on
/// Windows). Surfaces as a [`BootstrapError::Ipc`] (exit 1) when the listener
/// dies unexpectedly during startup or serving.
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// Binding the IPC endpoint failed (`UnixListener::bind` on Unix, named-pipe
    /// `ServerOptions::create` on Windows).
    #[error("bind IPC endpoint: {0}")]
    Bind(#[source] io::Error),

    /// Restricting the socket permissions failed (Unix only).
    #[error("set IPC endpoint permissions: {0}")]
    Chmod(#[source] io::Error),

    /// `axum::serve` returned an error rather than shutting down gracefully.
    #[error("serve: {0}")]
    Serve(#[source] io::Error),
}
