//! Client-side policy every GUI applies identically: timeouts, intervals,
//! limits and URLs. The Tauri host reads these directly; the other clients read
//! the files the `ipc-contract-constants` bin generates from this module.

use std::time::Duration;

use crate::auth::{LOGIN_FLOW_TIMEOUT, SIGN_IN_RELAY_TIMEOUT};

/// The managed relay every build reaches by default. The `SYNCDEN_RELAY_URL`
/// env var is the only override (development and tests); the GUIs show
/// `RelayStatusInfo.relay_url` read-only.
pub const MANAGED_RELAY_URL: &str = "https://relay.syncden.app";

/// The web dashboard's Devices page, under the relay's URL: where "Manage
/// devices" (the device-limit sign-in card, the Devices page) sends the user to
/// free a slot. See [`dashboard_url`].
pub const DASHBOARD_DEVICES_PATH: &str = "/dashboard/devices";

/// The web dashboard's Plan & billing page, under the relay's URL: where
/// "Manage plan" (the Account page, the storage issues) sends the user to
/// compare plans, upgrade, or manage the subscription. See [`dashboard_url`].
pub const DASHBOARD_PLAN_PATH: &str = "/dashboard/plan";

/// The dashboard page `path` under `relay_url` (`RelayStatusInfo.relay_url`),
/// or under [`MANAGED_RELAY_URL`] when `relay_url` is empty. Trailing slashes
/// on the base are absorbed.
#[must_use]
pub fn dashboard_url(relay_url: &str, path: &str) -> String {
    let base = if relay_url.is_empty() {
        MANAGED_RELAY_URL
    } else {
        relay_url
    };
    format!("{}{path}", base.trim_end_matches('/'))
}

/// Default request/response deadline for every ordinary IPC call.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The extra wait a client allows on a daemon-bounded flow (sign-in) beyond
/// the daemon's own bound, so the daemon's answer, not the client's deadline,
/// ends the call. See [`login_deadline`] and [`id_token_sign_in_deadline`].
pub const FLOW_GRACE: Duration = Duration::from_mins(1);

/// The client deadline for `POST /api/auth/login`: the daemon's
/// [`LOGIN_FLOW_TIMEOUT`] for the browser step and [`SIGN_IN_RELAY_TIMEOUT`]
/// for the relay after it, plus [`FLOW_GRACE`].
#[must_use]
pub const fn login_deadline() -> Duration {
    LOGIN_FLOW_TIMEOUT
        .saturating_add(SIGN_IN_RELAY_TIMEOUT)
        .saturating_add(FLOW_GRACE)
}

/// The client deadline for `POST /api/auth/id-token`: the daemon's
/// [`SIGN_IN_RELAY_TIMEOUT`] plus [`FLOW_GRACE`]. The host already holds the
/// ID token, so the relay is all the daemon waits on.
#[must_use]
pub const fn id_token_sign_in_deadline() -> Duration {
    SIGN_IN_RELAY_TIMEOUT.saturating_add(FLOW_GRACE)
}

/// The floor of the SSE reconnect ladder: the ceiling of the first attempt
/// after a loss, doubled per further failed attempt up to
/// [`SSE_RECONNECT_BACKOFF_MAX`] ([`reconnect_ceiling`]). The attempt count
/// restarts only when a stream that stayed live for [`SSE_STABLE_AFTER`] ends.
pub const SSE_RECONNECT_BACKOFF: Duration = Duration::from_secs(2);
/// The ladder's ceiling: a daemon that comes back is noticed within it. Kept
/// under [`SSE_IDLE_TIMEOUT`].
pub const SSE_RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(30);
/// How long a stream must stay live (from its `daemon:hello`) to count as
/// stable: when such a stream ends, the reconnect ladder restarts from its
/// foot; a shorter one leaves the ladder where it is.
pub const SSE_STABLE_AFTER: Duration = Duration::from_secs(30);
/// The coalescing window of the synthetic `stream:resync`: a request lands
/// at once, and requests inside the window that follows collapse into one
/// trailing emit when it closes.
pub const STREAM_RESYNC_WINDOW: Duration = Duration::from_secs(1);

/// The ceiling for reconnect attempt `attempt` (0-based since the last live
/// stream): `SSE_RECONNECT_BACKOFF · 2^attempt`, capped at
/// [`SSE_RECONNECT_BACKOFF_MAX`].
#[must_use]
pub fn reconnect_ceiling(attempt: u32) -> Duration {
    let factor = 1u32.checked_shl(attempt).unwrap_or(u32::MAX);
    SSE_RECONNECT_BACKOFF
        .saturating_mul(factor)
        .min(SSE_RECONNECT_BACKOFF_MAX)
}

/// The delay before reconnect attempt `attempt`: equal jitter over
/// [`reconnect_ceiling`], landing in `[ceiling/2, ceiling]`. `fraction` is a
/// uniform `[0, 1]` sample the caller draws; a finite value outside it is
/// clamped, and a non-finite one lands mid-range.
#[must_use]
pub fn reconnect_delay(attempt: u32, fraction: f64) -> Duration {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let half = reconnect_ceiling(attempt) / 2;
    half + half.mul_f64(fraction)
}

/// The first liveness ping at launch, against a daemon that may already run.
pub const SPAWN_INITIAL_PING_TIMEOUT: Duration = Duration::from_millis(500);
/// How long a freshly spawned daemon may take to answer its first ping. The
/// first run of a new binary can be delayed by the OS (Gatekeeper on macOS).
pub const SPAWN_DEADLINE: Duration = Duration::from_secs(20);
/// Per-attempt ping timeout while polling a spawning daemon.
pub const SPAWN_POLL_PING_TIMEOUT: Duration = Duration::from_millis(300);
/// Sleep between spawn-poll attempts.
pub const SPAWN_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// How long a retired (version-mismatched) daemon may take to release the
/// socket after `POST /api/shutdown` before the GUI spawns its own build.
pub const DAEMON_STOP_DEADLINE: Duration = Duration::from_secs(3);
/// How long the UI-gating first load (`GET /api/config`) keeps retrying a
/// transport failure after the daemon answered its ping. A daemon-side error
/// (it answered with a failure) is never retried.
pub const FIRST_LOAD_DEADLINE: Duration = Duration::from_secs(8);
/// Sleep between first-load retries.
pub const FIRST_LOAD_RETRY_INTERVAL: Duration = Duration::from_millis(250);

/// How often the daemon writes an SSE comment frame (`: keep-alive`) on an
/// otherwise quiet stream, so a client can tell a quiet daemon from a hung one.
/// External tests depend on this value.
pub const SSE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// A client that receives nothing (events or keep-alives) for this long closes
/// the stream and re-enters its reconnect path. Three keep-alive periods, so a
/// single delayed frame never trips it.
pub const SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(45);

/// The largest response body a client reads from the daemon, a memory guard
/// rather than a product limit. A body past it is an error the caller shows,
/// never a truncated read.
pub const IPC_MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// The periodic UI refresh (relative timestamps, "time ago" labels).
pub const TICK_INTERVAL: Duration = Duration::from_secs(10);
/// How often the billing store re-pulls `GET /api/billing/me` while the window
/// is in front and the user is signed in.
pub const BILLING_POLL_INTERVAL: Duration = Duration::from_mins(1);
/// How often the account's device list (`GET /api/account/devices`) is
/// re-pulled while the folder list, a folder page, Activity or Account shows.
/// No event carries another device's presence.
pub const DEVICES_POLL_INTERVAL: Duration = Duration::from_mins(1);
/// How long a load may take before the startup spinner is shown at all, so a
/// warm launch never flashes one.
pub const SPINNER_GRACE: Duration = Duration::from_millis(400);
/// How many times the updater re-checks GitHub after an install before giving up.
pub const UPDATE_MAX_RECHECKS: i64 = 3;
/// The HTTP deadline for one GitHub releases request.
pub const UPDATE_HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Storage use (percent of the plan quota) at which the storage warning starts:
/// the storage issue and the meter's warning colour.
pub const STORAGE_WARNING_PERCENT: i64 = 90;

/// The most entries (files and directories) a folder's file tree opens fully
/// with: a bigger tree opens collapsed, down to the selected file only, so a
/// large folder never renders every row at once.
pub const TREE_EXPAND_ALL_LIMIT: i64 = 40;

/// How far apart two changes may be and still read as one sentence on
/// Activity and a folder's Changes tab ("Modified 3 files"): consecutive
/// changes of one kind, in one folder, by one device, each within this of the
/// one before.
pub const ACTIVITY_GROUP_WINDOW: Duration = Duration::from_mins(5);
/// The grouped changes a folder's Changes tab shows; the rest are on the
/// Activity page, filtered to the folder.
pub const CHANGES_TAB_GROUPS: i64 = 10;

/// The activity rows a client keeps and asks for: the local ring trims to it.
/// The daemon retains [`ACTIVITY_RETENTION`] rows per folder and serves at
/// least [`crate::activity::DEFAULT_RECENT_LIMIT`].
pub const ACTIVITY_RING_CAP: i64 = 200;
/// The rows the daemon keeps per folder in its durable `file_events` ring;
/// `GET /api/events/recent` clamps `?limit` to it. External tests depend on
/// this value.
pub const ACTIVITY_RETENTION: i64 = 1000;

/// The daemon's log file, under the config dir. The boot-time roll renames it
/// to `<name>.1`.
pub const DAEMON_LOG_FILE: &str = "syncdend.log";
/// The GUI's log file, beside [`DAEMON_LOG_FILE`], same roll.
pub const GUI_LOG_FILE: &str = "syncden-gui.log";
/// A log file larger than this at startup is rolled aside before the process
/// opens it, bounding disk to two files per process.
pub const MAX_LOG_BYTES: u64 = 8 * 1024 * 1024;

/// The boot-time roll, run before a process opens its log for appending: a
/// file past [`MAX_LOG_BYTES`] is renamed to `<path>.1`, overwriting the
/// previous roll. Best-effort: on error the file stays and is appended to.
pub fn roll_log_at_boot(path: &std::path::Path) {
    roll_if_larger_than(path, MAX_LOG_BYTES);
}

fn roll_if_larger_than(path: &std::path::Path, max: u64) {
    let too_big = std::fs::metadata(path).is_ok_and(|m| m.len() > max);
    if too_big {
        let mut rolled = path.as_os_str().to_owned();
        rolled.push(".1");
        let _ = std::fs::rename(path, std::path::PathBuf::from(rolled));
    }
}

// A macro rather than a const so `concat!` can splice it into the URLs below.
macro_rules! public_repo {
    () => {
        "LeoManrique/syncden"
    };
}
/// The public GitHub repository that hosts releases and the install script.
/// [`RELEASES_LATEST_URL`], [`RELEASES_PAGE_URL`] and [`INSTALL_COMMAND`] are
/// derived from it.
pub const PUBLIC_REPO: &str = public_repo!();
/// The GitHub API endpoint the updater polls for the newest release.
pub const RELEASES_LATEST_URL: &str = concat!(
    "https://api.github.com/repos/",
    public_repo!(),
    "/releases/latest"
);
/// The human-facing releases page; a tag's page is `<this>/tag/<tag>`.
pub const RELEASES_PAGE_URL: &str = concat!("https://github.com/", public_repo!(), "/releases");
/// The one-liner the app offers for a newer version, verbatim.
pub const INSTALL_COMMAND: &str = concat!(
    "curl -fsSL https://raw.githubusercontent.com/",
    public_repo!(),
    "/HEAD/scripts/install.sh | bash"
);

/// The URL schemes a client hands to the OS browser; any other scheme is
/// refused. Matched against the parsed scheme, case-insensitively. `http`
/// allows a plain-http relay in local development.
pub const URL_ALLOWED_SCHEMES: &[&str] = &["http", "https"];

/// The characters a URL may not carry to the OS browser, besides whitespace.
/// They are shell syntax to the Windows `cmd` opener, and the desktop hosts
/// refuse them on every platform alike.
pub const URL_UNSAFE_CHARS: &str = "&^<>|\"'`%";

/// The version handshake: a running daemon is adopted iff its
/// `GET /api/ping` version equals the GUI's own version. A GUI that cannot
/// determine its own version (an unbundled dev run) adopts any daemon.
#[must_use]
pub fn daemon_is_compatible(gui_version: Option<&str>, daemon_version: &str) -> bool {
    match gui_version {
        Some(expected) if !expected.is_empty() => expected == daemon_version,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_deadlines_exceed_the_daemon_bounds() {
        assert!(login_deadline() > LOGIN_FLOW_TIMEOUT);
    }

    #[test]
    fn the_login_deadline_covers_the_browser_and_the_relay() {
        assert!(login_deadline() > LOGIN_FLOW_TIMEOUT + SIGN_IN_RELAY_TIMEOUT);
    }

    #[test]
    fn the_id_token_sign_in_deadline_exceeds_the_relay_bound() {
        assert!(id_token_sign_in_deadline() > SIGN_IN_RELAY_TIMEOUT);
    }

    #[test]
    fn idle_timeout_is_three_keepalive_periods() {
        assert_eq!(SSE_IDLE_TIMEOUT, SSE_KEEPALIVE_INTERVAL.saturating_mul(3));
    }

    #[test]
    fn reconnect_ladder_doubles_then_caps_under_the_idle_timeout() {
        assert_eq!(reconnect_ceiling(0), SSE_RECONNECT_BACKOFF);
        assert_eq!(reconnect_ceiling(1), SSE_RECONNECT_BACKOFF * 2);
        assert_eq!(reconnect_ceiling(3), SSE_RECONNECT_BACKOFF * 8);
        assert_eq!(reconnect_ceiling(4), SSE_RECONNECT_BACKOFF_MAX);
        assert_eq!(reconnect_ceiling(40), SSE_RECONNECT_BACKOFF_MAX);
        assert!(SSE_RECONNECT_BACKOFF_MAX < SSE_IDLE_TIMEOUT);
    }

    #[test]
    fn reconnect_delay_is_equal_jitter_over_the_ceiling() {
        for attempt in [0, 1, 4, 9] {
            let ceiling = reconnect_ceiling(attempt);
            assert_eq!(reconnect_delay(attempt, 0.0), ceiling / 2);
            assert_eq!(reconnect_delay(attempt, 1.0), ceiling);
            let mid = reconnect_delay(attempt, 0.5);
            assert!(mid > ceiling / 2 && mid < ceiling, "{attempt}: {mid:?}");
            assert_eq!(reconnect_delay(attempt, f64::NAN), mid);
            assert_eq!(reconnect_delay(attempt, -3.0), ceiling / 2);
            assert_eq!(reconnect_delay(attempt, 7.0), ceiling);
        }
        assert_eq!(reconnect_delay(0, 0.0), Duration::from_secs(1));
    }

    /// A scratch dir under the OS temp dir, removed on drop.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "syncden-contract-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn boot_roll_moves_an_oversized_log_aside() {
        let scratch = Scratch::new("roll");
        let live = scratch.0.join(GUI_LOG_FILE);
        let rolled = scratch.0.join(format!("{GUI_LOG_FILE}.1"));
        std::fs::write(&rolled, b"older").unwrap();
        std::fs::write(&live, b"0123456789").unwrap();

        roll_if_larger_than(&live, 4);

        assert!(!live.exists(), "the live file starts fresh");
        assert_eq!(std::fs::read(&rolled).unwrap(), b"0123456789");
    }

    #[test]
    fn boot_roll_keeps_a_log_within_the_limit_and_tolerates_a_missing_one() {
        let scratch = Scratch::new("keep");
        let live = scratch.0.join(DAEMON_LOG_FILE);
        std::fs::write(&live, b"0123456789").unwrap();

        roll_if_larger_than(&live, 10);
        assert_eq!(std::fs::read(&live).unwrap(), b"0123456789");
        assert!(!scratch.0.join(format!("{DAEMON_LOG_FILE}.1")).exists());

        roll_if_larger_than(&scratch.0.join("absent.log"), 0);
    }

    #[test]
    fn install_command_downloads_from_the_public_repo() {
        assert!(INSTALL_COMMAND.starts_with("curl -fsSL https://raw.githubusercontent.com/"));
        assert!(INSTALL_COMMAND.contains(PUBLIC_REPO));
        assert!(INSTALL_COMMAND.ends_with("/scripts/install.sh | bash"));
        assert!(RELEASES_LATEST_URL.contains(PUBLIC_REPO));
        assert!(RELEASES_PAGE_URL.ends_with("/releases"));
    }

    #[test]
    fn dashboard_url_falls_back_to_the_managed_relay() {
        assert_eq!(
            dashboard_url("", DASHBOARD_DEVICES_PATH),
            format!("{MANAGED_RELAY_URL}{DASHBOARD_DEVICES_PATH}")
        );
    }

    #[test]
    fn dashboard_url_puts_the_page_under_the_relay() {
        assert_eq!(
            dashboard_url("http://localhost:9997", DASHBOARD_PLAN_PATH),
            "http://localhost:9997/dashboard/plan"
        );
    }

    #[test]
    fn dashboard_url_absorbs_every_trailing_slash() {
        assert_eq!(
            dashboard_url("http://localhost:9997//", DASHBOARD_DEVICES_PATH),
            "http://localhost:9997/dashboard/devices"
        );
    }

    #[test]
    fn handshake_is_permissive_only_without_a_gui_version() {
        assert!(daemon_is_compatible(None, "0.6.6"));
        assert!(daemon_is_compatible(Some(""), "0.6.6"));
        assert!(daemon_is_compatible(Some("0.6.6"), "0.6.6"));
        assert!(!daemon_is_compatible(Some("0.6.7"), "0.6.6"));
    }
}
