//! The resolved daemon configuration, built once by [`Config::resolve`] from the
//! launch arguments and the environment (never mutated) and passed as `&Config`.
//! The folders config is attached later at boot through [`Config::with_folders`];
//! the relay JWT lives in `crate::token_store`, not here.

pub mod folders;
pub mod keystore;
pub mod paths;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::config::folders::Folders;
use crate::error::BootstrapError;
use crate::{HostKind, RunArgs, WatchMode};

/// The daemon version, stamped from the crate version (the workspace
/// `[workspace.package] version`) at compile time so it can't drift.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fallback poll interval when `SYNCDEN_RELAY_POLL_INTERVAL` is unset or
/// invalid.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Fallback interval between periodic safety-net reconciles of every folder
/// when `SYNCDEN_SAFETY_NET_INTERVAL` is unset or invalid (Syncthing's
/// `rescanIntervalS` default). `0` disables the sweep.
const DEFAULT_SAFETY_NET_INTERVAL: Duration = Duration::from_hours(1);

/// The default Google authorization endpoint.
const DEFAULT_GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// The default Google token endpoint.
const DEFAULT_GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// How close to its expiry the relay JWT is refreshed proactively when
/// `SYNCDEN_JWT_REFRESH_BUFFER` is unset or invalid.
const DEFAULT_JWT_REFRESH_BUFFER: Duration = Duration::from_mins(1);

/// Where the desktop sign-in goes and how the JWT renewal is tuned. Every
/// field has a production default; the environment overrides exist for tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    /// The Google authorization endpoint (`SYNCDEN_GOOGLE_AUTH_URL`).
    pub google_auth_url: String,
    /// The Google token endpoint (`SYNCDEN_GOOGLE_TOKEN_URL`), used only by
    /// the sign-in's code exchange.
    pub google_token_url: String,
    /// How close to its expiry the relay JWT is refreshed proactively
    /// (`SYNCDEN_JWT_REFRESH_BUFFER`, a Go-style duration).
    pub jwt_refresh_buffer: Duration,
    /// The command that opens a URL in place of the per-OS default
    /// (`SYNCDEN_BROWSER_CMD`, run as `<prog> <args...> <url>`) for the login
    /// flow.
    pub browser_cmd: Option<String>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            google_auth_url: DEFAULT_GOOGLE_AUTH_URL.to_owned(),
            google_token_url: DEFAULT_GOOGLE_TOKEN_URL.to_owned(),
            jwt_refresh_buffer: DEFAULT_JWT_REFRESH_BUFFER,
            browser_cmd: None,
        }
    }
}

impl AuthConfig {
    /// The defaults with each environment override applied. A blank value, or
    /// a refresh buffer that does not parse or is zero, keeps its default.
    fn from_env() -> Self {
        let defaults = Self::default();
        let non_blank = |key| read_env_non_empty(key).filter(|v: &String| !v.trim().is_empty());
        Self {
            google_auth_url: non_blank("SYNCDEN_GOOGLE_AUTH_URL")
                .unwrap_or(defaults.google_auth_url),
            google_token_url: non_blank("SYNCDEN_GOOGLE_TOKEN_URL")
                .unwrap_or(defaults.google_token_url),
            jwt_refresh_buffer: read_env_non_empty("SYNCDEN_JWT_REFRESH_BUFFER")
                .and_then(|raw| paths::parse_go_duration(&raw))
                .filter(|buffer| !buffer.is_zero())
                .unwrap_or(defaults.jwt_refresh_buffer),
            browser_cmd: non_blank("SYNCDEN_BROWSER_CMD").map(|cmd| cmd.trim().to_owned()),
        }
    }
}

/// The fully resolved configuration. Construct via [`Config::resolve`] and pass
/// `&Config` to consumers; never re-resolve independently.
#[derive(Debug, Clone)]
pub struct Config {
    dir: PathBuf,
    socket_path: PathBuf,
    relay_url: String,
    poll_interval: Duration,
    safety_net_interval: Duration,
    metrics_addr: Option<String>,
    /// Shared (`Arc`) because the token provider and the login routes each
    /// keep it for the life of the run.
    auth: Arc<AuthConfig>,
    host: HostKind,
    watch_mode: WatchMode,
    /// Test hook (`SYNCDEN_E2E_REACHABILITY_FILE`): when set, the network
    /// monitor reads `up`/`down` from this file each tick instead of probing
    /// the OS routing table. `None` in production.
    reachability_file: Option<PathBuf>,
    /// Test hook (`SYNCDEN_E2E_WATCH_FAULT_DIR`): when set, the watch module
    /// reads injected rescan requests and per-folder arm/mute faults from this
    /// directory. `None` in production.
    watch_fault_dir: Option<PathBuf>,
    /// What other devices call this one ([`resolve_device_name`]).
    device_name: String,
    version: &'static str,
    /// The loaded and provisioned sync-folders config, attached at boot via
    /// [`Config::with_folders`]. `None` until then, and after a load failure.
    folders: Option<Folders>,
}

impl Config {
    /// Resolve the configuration once from launch args and the process
    /// environment. Each launch argument wins over its environment variable;
    /// an invalid interval keeps its default.
    ///
    /// # Errors
    ///
    /// The home directory cannot be resolved for the platform default config dir.
    pub fn resolve(args: &RunArgs) -> Result<Self, BootstrapError> {
        let config_dir = paths::resolve_config_dir(args.config_dir_override.as_deref())?;

        let socket_path = match args.socket_override.as_deref() {
            Some(s) => s.to_path_buf(),
            None => paths::default_socket_path(&config_dir),
        };

        // Launch argument, then `SYNCDEN_RELAY_URL`, then the managed relay.
        let relay_url = args
            .relay_url
            .clone()
            .filter(|url| !url.is_empty())
            .or_else(|| read_env_non_empty("SYNCDEN_RELAY_URL"))
            .unwrap_or_else(default_relay_url);

        let poll_interval = match (
            args.poll_interval,
            read_env_non_empty("SYNCDEN_RELAY_POLL_INTERVAL"),
        ) {
            (Some(interval), _) => interval,
            (None, Some(raw)) => paths::parse_go_duration(&raw).unwrap_or_else(|| {
                tracing::warn!(
                    value = %raw,
                    "invalid SYNCDEN_RELAY_POLL_INTERVAL, keeping default"
                );
                DEFAULT_POLL_INTERVAL
            }),
            (None, None) => DEFAULT_POLL_INTERVAL,
        };

        let safety_net_interval = match read_env_non_empty("SYNCDEN_SAFETY_NET_INTERVAL") {
            Some(raw) => paths::parse_go_duration(&raw).unwrap_or_else(|| {
                tracing::warn!(
                    value = %raw,
                    "invalid SYNCDEN_SAFETY_NET_INTERVAL, keeping default"
                );
                DEFAULT_SAFETY_NET_INTERVAL
            }),
            None => DEFAULT_SAFETY_NET_INTERVAL,
        };

        let metrics_addr = read_env_non_empty("SYNCDEN_METRICS_ADDR");

        let reachability_file =
            read_env_non_empty("SYNCDEN_E2E_REACHABILITY_FILE").map(PathBuf::from);

        let watch_fault_dir = read_env_non_empty("SYNCDEN_E2E_WATCH_FAULT_DIR").map(PathBuf::from);

        Ok(Self {
            dir: config_dir,
            socket_path,
            relay_url,
            poll_interval,
            safety_net_interval,
            metrics_addr,
            auth: Arc::new(AuthConfig::from_env()),
            host: args.host,
            watch_mode: args.watch_mode,
            reachability_file,
            watch_fault_dir,
            device_name: resolve_device_name(args.device_name.as_deref()),
            version: VERSION,
            folders: None,
        })
    }

    /// Attach the loaded and provisioned [`Folders`], consuming and returning
    /// this `Config`.
    #[must_use]
    pub fn with_folders(mut self, folders: Folders) -> Self {
        self.folders = Some(folders);
        self
    }

    /// The attached sync-folders config, if boot loaded one successfully.
    #[must_use]
    pub fn folders(&self) -> Option<&Folders> {
        self.folders.as_ref()
    }

    /// The resolved config + state directory.
    #[must_use]
    pub fn config_dir(&self) -> &Path {
        &self.dir
    }

    /// The resolved IPC unix socket path.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// The relay base URL: the host's launch argument, else the
    /// `SYNCDEN_RELAY_URL` override, else the pinned managed relay
    /// (`default_relay_url`). Always set.
    #[must_use]
    pub fn relay_url(&self) -> &str {
        &self.relay_url
    }

    /// The relay poll interval (default 5s).
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        self.poll_interval
    }

    /// The interval between periodic safety-net reconciles of every folder
    /// (default 1 h, `SYNCDEN_SAFETY_NET_INTERVAL`; `0` disables the sweep).
    #[must_use]
    pub fn safety_net_interval(&self) -> Duration {
        self.safety_net_interval
    }

    /// The Prometheus metrics bind address, if `SYNCDEN_METRICS_ADDR` was set.
    #[must_use]
    pub fn metrics_addr(&self) -> Option<&str> {
        self.metrics_addr.as_deref()
    }

    /// The login and token-refresh endpoints and tuning.
    #[must_use]
    pub fn auth(&self) -> &Arc<AuthConfig> {
        &self.auth
    }

    /// What kind of process hosts the core.
    #[must_use]
    pub fn host(&self) -> HostKind {
        self.host
    }

    /// How folders are watched.
    #[must_use]
    pub fn watch_mode(&self) -> WatchMode {
        self.watch_mode
    }

    /// Test hook: the reachability-override file (`SYNCDEN_E2E_REACHABILITY_FILE`),
    /// read by the network monitor's probe. `None` in production.
    #[must_use]
    pub fn reachability_file(&self) -> Option<&Path> {
        self.reachability_file.as_deref()
    }

    /// Test hook: the watcher fault-injection directory
    /// (`SYNCDEN_E2E_WATCH_FAULT_DIR`). `None` in production.
    #[must_use]
    pub fn watch_fault_dir(&self) -> Option<&Path> {
        self.watch_fault_dir.as_deref()
    }

    /// What other devices call this one: the name it registers under and the
    /// label of its conflict copies. The host's launch argument, else the
    /// machine's hostname.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// The daemon version string surfaced over IPC.
    #[must_use]
    pub fn version(&self) -> &'static str {
        self.version
    }
}

/// The relay keeps a device name in a `VARCHAR(255)` column, and refuses the
/// whole registration when a name is longer.
const MAX_DEVICE_NAME_CHARS: usize = 255;

/// The host's `requested` name, trimmed and capped, else the machine's
/// hostname. Read once, at boot: renaming the machine takes effect on the next
/// start.
fn resolve_device_name(requested: Option<&str>) -> String {
    let name = requested
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(hostname, str::to_owned);
    name.chars().take(MAX_DEVICE_NAME_CHARS).collect()
}

/// The machine hostname, from `uname(2)`. An empty result is tolerated: the
/// relay keeps the prior value.
#[cfg(unix)]
fn hostname() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

/// Non-Unix hostname: best-effort via the platform env var.
#[cfg(not(unix))]
fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok().filter(|h| !h.is_empty()))
        .unwrap_or_default()
}

/// Read an environment variable, treating empty as absent.
fn read_env_non_empty(key: &str) -> Option<String> {
    match std::env::var(key) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

/// The managed relay, [`syncden_ipc_contract::client_policy::MANAGED_RELAY_URL`], in every build.
/// The caller applies the overrides.
fn default_relay_url() -> String {
    syncden_ipc_contract::client_policy::MANAGED_RELAY_URL.to_owned()
}

#[cfg(test)]
mod relay_url_tests {
    use super::*;
    use syncden_ipc_contract::client_policy::MANAGED_RELAY_URL;

    /// Every build resolves to the managed relay unless overridden at runtime.
    #[test]
    fn default_relay_url_is_the_managed_constant() {
        assert_eq!(
            default_relay_url(),
            MANAGED_RELAY_URL,
            "the daemon pins the managed relay"
        );
        assert!(
            MANAGED_RELAY_URL.starts_with("https://"),
            "the managed relay is reached over TLS"
        );
    }
}

#[cfg(test)]
mod device_name_tests {
    use super::*;

    #[test]
    fn the_hosts_name_wins_over_the_hostname_trimmed() {
        assert_eq!(resolve_device_name(Some("  Leo's phone \n")), "Leo's phone");
    }

    #[test]
    fn no_name_from_the_host_falls_back_to_the_hostname() {
        assert_eq!(resolve_device_name(None), hostname());
    }

    #[test]
    fn a_blank_name_from_the_host_falls_back_to_the_hostname() {
        assert_eq!(resolve_device_name(Some("   ")), hostname());
    }

    #[test]
    fn a_long_name_is_capped_to_what_the_relay_stores() {
        let name = resolve_device_name(Some(&"é".repeat(MAX_DEVICE_NAME_CHARS + 10)));
        assert_eq!(name.chars().count(), MAX_DEVICE_NAME_CHARS);
    }
}
