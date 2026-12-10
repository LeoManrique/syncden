//! The Syncden daemon core: configuration, the file ledger, scanning, watching,
//! sync with the relay, and the IPC API. The `syncdend` binary and the embedding
//! apps start it through [`run`] or [`embedded::EmbeddedCore`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

pub mod config;
pub mod embedded;
pub mod error;
pub mod logging;
pub mod tls;
pub mod wire;

mod account;
mod app;
mod auth_provider;
mod autostart;
mod crypto;
mod db;
#[cfg(feature = "e2e-remote")]
mod e2e_remote;
mod events;
mod folder_ops;
mod host_prefs;
mod ipc;
mod metrics;
mod netmon;
mod oauth;
mod os;
mod poll_cursor;
mod reconcile;
mod relay;
mod relay_state;
mod retry;
mod scan;
mod settings;
mod shutdown;
mod sync;
#[cfg(test)]
mod test_scratch;
mod timer;
mod token_store;
mod watch;

pub use error::{BootstrapError, IpcError};

/// What kind of process hosts the core. It decides which process-wide
/// resources the core may claim. Either kind claims its config dir with the
/// single-instance lock for the length of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    /// The `syncdend` process: the core owns it. It raises the open-file limit,
    /// reconciles launch-at-login, installs the termination-signal handlers
    /// and serves the IPC socket.
    Daemon,
    /// A library inside a host app's process (the mobile apps). The core claims
    /// none of the above, and the router is called as a function.
    Embedded,
}

/// How folders are watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchMode {
    /// The watcher is what finds local changes. A folder whose watch cannot arm
    /// degrades to a periodic scan and keeps retrying the arm.
    Live,
    /// The host decides when a folder is walked (`POST /api/folders/{id}/sync`).
    /// The watcher is only an accelerator: a folder whose watch cannot arm stays
    /// unarmed, with no periodic scan and no retry. Unhealthy roots are still probed.
    OnDemand,
    /// No watcher is armed: the host decides when a folder is walked, as under
    /// [`Self::OnDemand`]. A healthy folder reports `on_demand`; an unhealthy
    /// root is still held and probed.
    Off,
}

/// The launch arguments threaded in from the host. Every override is optional;
/// default resolution happens once inside [`config::Config::resolve`].
#[derive(Debug, Clone)]
pub struct RunArgs {
    /// `--config-dir` override (config + state directory).
    pub config_dir_override: Option<PathBuf>,
    /// `--socket` override (IPC unix socket path).
    pub socket_override: Option<PathBuf>,
    /// What kind of process hosts the core.
    pub host: HostKind,
    /// How folders are watched.
    pub watch_mode: WatchMode,
    /// Relay URL override, above `SYNCDEN_RELAY_URL`. For a host that has no
    /// environment to set.
    pub relay_url: Option<String>,
    /// Relay poll interval override, above `SYNCDEN_RELAY_POLL_INTERVAL`.
    pub poll_interval: Option<Duration>,
    /// What other devices call this one, above the machine's hostname. For a
    /// host whose hostname names nothing: every Android phone is "localhost".
    pub device_name: Option<String>,
    /// Each folder's root for this run, by folder id, above the path stored in
    /// `sync-folders.yaml`. Applied before the boot walk and written back; an
    /// unknown id is ignored and a folder left out keeps its stored path.
    pub folder_roots: HashMap<String, PathBuf>,
    /// The log file the binary actually opened, `None` when it logs to stderr
    /// alone. `GET /api/diagnostics` serves it as `log_file`.
    pub log_file: Option<PathBuf>,
}

impl RunArgs {
    /// The `syncdend` launch contract: both paths optional, everything else
    /// from the environment.
    #[must_use]
    pub fn daemon(config_dir_override: Option<PathBuf>, socket_override: Option<PathBuf>) -> Self {
        Self {
            config_dir_override,
            socket_override,
            host: HostKind::Daemon,
            watch_mode: WatchMode::Live,
            relay_url: None,
            poll_interval: None,
            device_name: None,
            folder_roots: HashMap::new(),
            log_file: None,
        }
    }

    /// The core inside a host app: `config_dir` is the app's private files
    /// directory (there is no home directory to derive one from).
    #[must_use]
    pub fn embedded(config_dir: PathBuf) -> Self {
        Self {
            config_dir_override: Some(config_dir),
            socket_override: None,
            host: HostKind::Embedded,
            watch_mode: WatchMode::OnDemand,
            relay_url: None,
            poll_interval: None,
            device_name: None,
            folder_roots: HashMap::new(),
            log_file: None,
        }
    }
}

/// Run the daemon to completion: boot, then serve the IPC socket.
///
/// Returns `Ok(())` on a graceful shutdown. This is the only public function
/// returning `anyhow`; an embedding app uses [`embedded::EmbeddedCore`] instead.
///
/// # Errors
///
/// A fatal bootstrap failure (config dir, ledger, or IPC socket bind).
pub async fn run(args: RunArgs) -> anyhow::Result<()> {
    app::run(args).await
}
