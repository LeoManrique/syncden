//! Network reachability: whether the OS has a route toward the relay, checked
//! with a UDP `connect()` that sends no traffic. A loopback relay is always
//! reachable, an IP-literal relay is checked directly, and a hostname relay is
//! checked against public DNS anchors. The result is a hint: `Down` marks the
//! relay offline and short-circuits polls, but only a successful poll sets
//! `connected`, and [`VERIFY_WHILE_DOWN`] bounds a false `Down`.
//!
//! Test hook: inert unless `SYNCDEN_E2E_REACHABILITY_FILE` is set; then the
//! file's `up`/`down` replaces the probe.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::relay_state::{OfflineReason, RelayState, RelayStatus};

/// Whether the OS currently has a network path toward the relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reachability {
    /// A route exists, or the relay is local.
    Up,
    /// No route: attempts would fail, so the relay shows offline.
    Down,
}

impl Reachability {
    /// Stable lowercase token for logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
        }
    }
}

/// How often the monitor re-probes.
const MONITOR_INTERVAL: Duration = Duration::from_secs(2);

/// While `Down`, the poll loop still makes one real attempt per this interval,
/// which bounds how long a false `Down` can delay reconnection.
pub const VERIFY_WHILE_DOWN: Duration = Duration::from_secs(30);

/// The public DNS anchors probed when the relay host is a hostname: a route to
/// either one means a network exists. The port is irrelevant.
const ANCHOR_V4: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), 53);
const ANCHOR_V6: SocketAddr = SocketAddr::new(
    IpAddr::V6(Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888)),
    53,
);

/// What the OS probe checks, derived once from the configured relay URL.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbeTarget {
    /// Loopback or localhost relay: reachable with no network, never probed.
    AlwaysUp,
    /// Check the routing table for a route to any of these addresses.
    Route(Vec<SocketAddr>),
}

impl ProbeTarget {
    /// Run the route check. Fails open: `Down` only when every address reports
    /// no route; an `Unknown` probe counts as `Up`.
    fn probe(&self) -> Reachability {
        match self {
            Self::AlwaysUp => Reachability::Up,
            Self::Route(targets) => {
                let mut any_unknown = false;
                for t in targets {
                    match route_check(*t) {
                        RouteCheck::Reachable => return Reachability::Up,
                        RouteCheck::Unknown => any_unknown = true,
                        RouteCheck::NoRoute => {}
                    }
                }
                if any_unknown {
                    Reachability::Up
                } else {
                    Reachability::Down
                }
            }
        }
    }
}

/// The outcome of one anchor's route check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RouteCheck {
    /// The OS has a route toward the target (`connect` succeeded).
    Reachable,
    /// The kernel reported no route (`connect` failed).
    NoRoute,
    /// The probe could not run (socket `bind` failed); reachability is undetermined.
    Unknown,
}

/// Ask the OS routing table for a route toward `target`; UDP `connect()` sends
/// nothing. A `bind` failure is `Unknown`, not `NoRoute`.
fn route_check(target: SocketAddr) -> RouteCheck {
    let bind: SocketAddr = if target.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    match UdpSocket::bind(bind) {
        Err(_) => RouteCheck::Unknown,
        Ok(sock) => {
            if sock.connect(target).is_ok() {
                RouteCheck::Reachable
            } else {
                RouteCheck::NoRoute
            }
        }
    }
}

/// Derive the probe target from the configured relay URL. An unparsable URL
/// falls back to the public anchors.
fn probe_target(relay_url: &str) -> ProbeTarget {
    let default = ProbeTarget::Route(vec![ANCHOR_V4, ANCHOR_V6]);
    let Some(authority) = authority_of(relay_url) else {
        return default;
    };
    let host = host_of(authority);
    if host.eq_ignore_ascii_case("localhost") {
        return ProbeTarget::AlwaysUp;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) if ip.is_loopback() => ProbeTarget::AlwaysUp,
        // IP-literal relay: probe the route to it directly; the port is irrelevant.
        Ok(ip) => ProbeTarget::Route(vec![SocketAddr::new(ip, 80)]),
        Err(_) => default,
    }
}

/// The authority (`host[:port]`) component of a URL, without a URL crate:
/// strip the scheme, cut at the first `/`.
fn authority_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let end = rest.find('/').unwrap_or(rest.len());
    let auth = &rest[..end];
    if auth.is_empty() { None } else { Some(auth) }
}

/// The host part of an authority: unwrap a bracketed IPv6 literal, else strip
/// a trailing `:port` (only when what follows the last `:` is all digits, so a
/// bare unbracketed IPv6 literal is left intact).
fn host_of(authority: &str) -> &str {
    if let Some(rest) = authority.strip_prefix('[')
        && let Some((host, _)) = rest.split_once(']')
    {
        return host;
    }
    match authority.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty()
                && port.bytes().all(|b| b.is_ascii_digit())
                && !host.contains(':') =>
        {
            host
        }
        _ => authority,
    }
}

/// Read the test override file: `down` means `Down`; anything else, including
/// a read failure, means `Up`.
fn read_override(path: &Path) -> Reachability {
    match std::fs::read_to_string(path) {
        Ok(s) if s.trim().eq_ignore_ascii_case("down") => Reachability::Down,
        Ok(_) => Reachability::Up,
        Err(e) => {
            tracing::debug!(path = %path.display(), error = %e, "reachability override unreadable; assuming up");
            Reachability::Up
        }
    }
}

/// The reachability probe: the [`ProbeTarget`] derived once from the relay
/// URL, plus the optional test override file.
#[derive(Debug, Clone)]
pub struct ProbeHandle {
    target: ProbeTarget,
    override_file: Option<Arc<Path>>,
}

impl ProbeHandle {
    /// Build a handle from the configured relay URL and optional test override file.
    #[must_use]
    pub fn new(relay_url: &str, override_file: Option<PathBuf>) -> Self {
        Self {
            target: probe_target(relay_url),
            override_file: override_file.map(Arc::from),
        }
    }

    /// Probe once: the test override file when set, which wins over every
    /// target, else the OS route check.
    #[must_use]
    fn probe(&self) -> Reachability {
        match &self.override_file {
            Some(path) => read_override(path),
            None => self.target.probe(),
        }
    }
}

/// The spawned reachability poller. Its watch channel changes only on a
/// transition, so subscribers wake once per flip.
#[derive(Debug)]
pub struct NetworkMonitor {
    rx: watch::Receiver<Reachability>,
}

impl NetworkMonitor {
    /// Probe once synchronously, so [`Self::current`] is correct at once, then
    /// spawn the periodic re-probe loop.
    #[must_use]
    pub fn spawn(relay_url: &str, override_file: Option<PathBuf>) -> Self {
        Self::spawn_with_handle(ProbeHandle::new(relay_url, override_file))
    }

    /// Spawn over a prepared handle.
    fn spawn_with_handle(probe: ProbeHandle) -> Self {
        let (tx, rx) = watch::channel(probe.probe());
        tokio::spawn(async move {
            let mut tick = crate::timer::every(MONITOR_INTERVAL);
            // The immediate first tick re-probes harmlessly.
            loop {
                tick.tick().await;
                let now = probe.probe();
                tx.send_if_modified(|cur| {
                    if *cur == now {
                        false
                    } else {
                        tracing::info!(reachability = now.as_str(), "network reachability changed");
                        *cur = now;
                        true
                    }
                });
            }
        });
        Self { rx }
    }

    /// A receiver for `changed()`-wakes (the relay poll loop selects on it).
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Reachability> {
        self.rx.clone()
    }

    /// The latest probed reachability.
    #[must_use]
    pub fn current(&self) -> Reachability {
        *self.rx.borrow()
    }
}

/// Enter `connecting` when a network path exists, otherwise mark the relay
/// offline for `network` at once (`now` stamps `offline_since`).
pub fn mark_connecting_or_offline(rs: &RelayState, reach: Reachability, now: String) {
    match reach {
        Reachability::Up => rs.set_status(RelayStatus::Connecting),
        Reachability::Down => rs.mark_offline(OfflineReason::Network, now),
    }
}

/// Whether the poll loop should make a real poll. Always when `Up` or when the
/// last attempt succeeded; otherwise only once [`VERIFY_WHILE_DOWN`] has passed.
#[must_use]
pub fn should_attempt(
    reach: Reachability,
    since_last_attempt: Duration,
    last_attempt_ok: bool,
) -> bool {
    match reach {
        Reachability::Up => true,
        Reachability::Down if last_attempt_ok => true,
        Reachability::Down => since_last_attempt >= VERIFY_WHILE_DOWN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_target_carves_out_loopback_and_localhost() {
        for url in [
            "http://localhost:9997",
            "http://LOCALHOST",
            "http://127.0.0.1:9997",
            "https://[::1]:8443",
        ] {
            assert_eq!(probe_target(url), ProbeTarget::AlwaysUp, "{url}");
        }
    }

    #[test]
    fn probe_target_probes_ip_literal_relays_directly() {
        let t = probe_target("http://192.168.1.10:9997");
        assert_eq!(
            t,
            ProbeTarget::Route(vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)),
                80
            )])
        );
        let t6 = probe_target("http://[2001:db8::1]:9997/api");
        assert_eq!(
            t6,
            ProbeTarget::Route(vec![SocketAddr::new(
                "2001:db8::1".parse::<IpAddr>().unwrap(),
                80
            )])
        );
    }

    #[test]
    fn probe_target_uses_public_anchors_for_hostnames_and_no_url() {
        let anchors = ProbeTarget::Route(vec![ANCHOR_V4, ANCHOR_V6]);
        assert_eq!(probe_target("https://relay.syncden.app"), anchors);
        assert_eq!(probe_target("https://relay.syncden.app/v1/"), anchors);
        assert_eq!(probe_target(""), anchors);
        assert_eq!(probe_target("not a url"), anchors);
        assert_eq!(probe_target("http://"), anchors);
    }

    #[test]
    fn host_of_splits_ports_but_not_bare_ipv6() {
        assert_eq!(host_of("example.com:9997"), "example.com");
        assert_eq!(host_of("example.com"), "example.com");
        assert_eq!(host_of("[::1]:8443"), "::1");
        assert_eq!(host_of("::1"), "::1");
        assert_eq!(host_of("example.com:"), "example.com:");
    }

    #[test]
    fn should_attempt_matrix() {
        let fresh = Duration::ZERO;
        let stale = VERIFY_WHILE_DOWN;
        let just_under = VERIFY_WHILE_DOWN
            .checked_sub(Duration::from_secs(1))
            .unwrap();

        // Up: always attempt, freshness/last-outcome irrelevant.
        assert!(should_attempt(Reachability::Up, fresh, false));
        assert!(should_attempt(
            Reachability::Up,
            Duration::from_hours(1),
            true
        ));

        // Down and the last attempt failed: short-circuit until the verify window.
        assert!(!should_attempt(Reachability::Down, fresh, false));
        assert!(!should_attempt(Reachability::Down, just_under, false));
        // Down, last attempt failed, window passed: one verify poll.
        assert!(should_attempt(Reachability::Down, stale, false));
        assert!(should_attempt(
            Reachability::Down,
            Duration::from_hours(1),
            false
        ));

        // Down but the last attempt succeeded: the probe is wrong, so keep polling.
        assert!(should_attempt(Reachability::Down, fresh, true));
        assert!(should_attempt(Reachability::Down, just_under, true));
    }

    #[test]
    fn probe_handle_derives_its_target_from_the_relay_url() {
        let h = ProbeHandle::new("http://192.168.1.10:9997", None);
        assert!(
            matches!(h.target, ProbeTarget::Route(_)),
            "IP-literal → Route"
        );
        let h = ProbeHandle::new("http://localhost:9997", None);
        assert_eq!(h.target, ProbeTarget::AlwaysUp, "localhost → AlwaysUp");
        let h = ProbeHandle::new("not a url", None);
        assert_eq!(
            h.target,
            ProbeTarget::Route(vec![ANCHOR_V4, ANCHOR_V6]),
            "an unparsable URL → public anchors"
        );
    }

    #[test]
    fn probe_handle_override_file_wins_over_target() {
        // The override wins even for a localhost relay.
        let path = std::env::temp_dir().join(format!("syncden-netmon-ovr-{}", std::process::id()));
        std::fs::write(&path, "down").unwrap();
        let h = ProbeHandle::new("http://localhost:9997", Some(path.clone()));
        assert_eq!(h.probe(), Reachability::Down, "override beats AlwaysUp");
        std::fs::write(&path, "up").unwrap();
        assert_eq!(h.probe(), Reachability::Up);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn mark_connecting_or_offline_is_honest_in_both_directions() {
        let rs = RelayState::new();
        mark_connecting_or_offline(&rs, Reachability::Up, "2026-01-01T00:00:00Z".to_owned());
        let s = rs.snapshot();
        assert_eq!(s.status, RelayStatus::Connecting);
        assert!(s.offline_reason.is_none() && s.offline_since.is_none() && s.error.is_none());

        mark_connecting_or_offline(&rs, Reachability::Down, "2026-01-01T00:00:01Z".to_owned());
        let s = rs.snapshot();
        assert_eq!(s.status, RelayStatus::Offline);
        assert_eq!(s.offline_reason, Some(OfflineReason::Network));
        assert_eq!(s.offline_since.as_deref(), Some("2026-01-01T00:00:01Z"));
        assert!(s.error.is_none());
    }

    #[test]
    fn read_override_parses_down_up_and_fails_open() {
        let path = std::env::temp_dir().join(format!("syncden-netmon-test-{}", std::process::id()));
        std::fs::write(&path, "down\n").unwrap();
        assert_eq!(read_override(&path), Reachability::Down);
        std::fs::write(&path, "UP").unwrap();
        assert_eq!(read_override(&path), Reachability::Up);
        std::fs::write(&path, "garbage").unwrap();
        assert_eq!(read_override(&path), Reachability::Up);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            read_override(&path),
            Reachability::Up,
            "missing file fails open"
        );
    }

    /// Transitions bump the watch channel exactly once; steady state never does.
    #[tokio::test(start_paused = true)]
    async fn monitor_bumps_watch_on_transitions_only() {
        let path = std::env::temp_dir().join(format!("syncden-netmon-mon-{}", std::process::id()));
        std::fs::write(&path, "up").unwrap();
        let mon = NetworkMonitor::spawn_with_handle(ProbeHandle::new("", Some(path.clone())));
        let mut rx = mon.subscribe();
        assert_eq!(mon.current(), Reachability::Up, "initial synchronous probe");
        assert_eq!(*rx.borrow_and_update(), Reachability::Up);

        // Steady Up: many ticks, no bump.
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert!(
            !rx.has_changed().unwrap(),
            "steady state must not bump the channel"
        );

        // Up → Down: exactly one wake.
        std::fs::write(&path, "down").unwrap();
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow_and_update(), Reachability::Down);
        assert_eq!(mon.current(), Reachability::Down);

        // Down → Up again.
        std::fs::write(&path, "up").unwrap();
        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow_and_update(), Reachability::Up);

        std::fs::remove_file(&path).unwrap();
    }
}
