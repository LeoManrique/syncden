//! The relay connection-state holder: status, peer count, last sync and fault
//! detail, behind a `std::sync::RwLock` never held across an `.await`. The
//! `needs_login` status is not stored here; the IPC route overlays it. A
//! [`watch`] channel is bumped on every state transition (not on every write),
//! and [`crate::ipc::relay::spawn_status_publisher`] turns each bump into a
//! `relay:status-changed` event.

use std::sync::RwLock;

use tokio::sync::watch;

/// The observed relay connection status (the wire `status` without the
/// `needs_login` overlay). A retryable failure is [`Self::Offline`], a normal
/// state; a terminal one is [`Self::Error`], which needs the user's attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RelayStatus {
    /// Not connected (boot default, or after a clean stop).
    #[default]
    Disconnected,
    /// A connection attempt is in flight (first poll not yet confirmed).
    Connecting,
    /// The last poll/register succeeded.
    Connected,
    /// The last poll failed with a retryable error. Carries an
    /// [`OfflineReason`] and `offline_since`; changes queue locally meanwhile.
    Offline,
    /// The last poll failed with a terminal error, described by a
    /// [`RelayErrorInfo`].
    Error,
}

impl RelayStatus {
    /// The wire `status` string.
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Disconnected => "disconnected",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Offline => "offline",
            Self::Error => "error",
        }
    }
}

/// Why the relay is [`RelayStatus::Offline`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineReason {
    /// A transport error (DNS, connect, timeout or reset).
    Network,
    /// The relay answered with a retryable status or kept the call throttled.
    Server,
}

impl OfflineReason {
    /// The wire string (`offline_reason`).
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Server => "server",
        }
    }
}

/// A structured terminal relay error: a stable machine `code`, a human
/// `message`, and the raw `detail` for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayErrorInfo {
    /// A stable machine token: `unauthorized` | `device_limit_exceeded` |
    /// `protocol`.
    pub code: &'static str,
    /// A concise, human-readable sentence describing the failure.
    pub message: String,
    /// The raw underlying error, for diagnostics only (never the primary UI copy).
    pub detail: String,
}

/// A poll failure classified into a relay-state update by
/// [`crate::relay::RelayError::state_update`]. The caller stamps `offline_since`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayStateUpdate {
    /// A retryable failure: [`RelayStatus::Offline`] with this reason.
    Offline(OfflineReason),
    /// A terminal failure: [`RelayStatus::Error`] with this structured info.
    Error(RelayErrorInfo),
}

/// The per-file upload limit the relay publishes for this account on every
/// poll answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadLimit {
    /// The largest file the relay takes, in plaintext bytes; `0` is no limit.
    pub max_file_size: i64,
    /// Whether another plan would let a larger file through.
    pub upgrade_raises: bool,
}

impl UploadLimit {
    /// Whether the relay would refuse a file of `size` plaintext bytes.
    #[must_use]
    pub const fn refuses(self, size: i64) -> bool {
        self.max_file_size > 0 && size > self.max_file_size
    }

    /// Whether this limit may admit a file `before` refused: it is the first
    /// one learned, or it is higher (no limit being the highest). Only then can
    /// a row parked as too large fit now.
    #[must_use]
    pub const fn may_admit_more_than(self, before: Option<Self>) -> bool {
        match before {
            None => true,
            Some(before) => {
                before.max_file_size > 0
                    && (self.max_file_size == 0 || self.max_file_size > before.max_file_size)
            }
        }
    }
}

/// An immutable snapshot of the connection state.
#[derive(Debug, Clone, Default)]
pub struct RelaySnapshot {
    /// The observed status (the route overlays `needs_login`).
    pub status: RelayStatus,
    /// The last-known peer count: the account's devices sharing at least one of
    /// this device's folders, itself included (0 until the first poll answers).
    pub peer_count: i64,
    /// The RFC3339 timestamp of the last successful poll, if any.
    pub last_sync: Option<String>,
    /// Why the relay is offline; `Some` only when `status == Offline`.
    pub offline_reason: Option<OfflineReason>,
    /// The RFC3339 start of the current outage; `Some` only when
    /// `status == Offline`.
    pub offline_since: Option<String>,
    /// The structured terminal error; `Some` only when `status == Error`.
    pub error: Option<RelayErrorInfo>,
    /// The per-file limit the last poll answer published; `None` until one has.
    pub upload_limit: Option<UploadLimit>,
}

/// The shared, mutable connection-state holder.
#[derive(Debug)]
pub struct RelayState {
    inner: RwLock<RelaySnapshot>,
    /// Bumped on every observed-state transition.
    changed: watch::Sender<u64>,
}

impl Default for RelayState {
    fn default() -> Self {
        Self {
            inner: RwLock::default(),
            changed: watch::Sender::new(0),
        }
    }
}

impl RelayState {
    /// A fresh holder in the boot-default (`disconnected`) state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe to transition bumps (coalesced); the subscriber re-reads
    /// [`Self::snapshot`].
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Bump the transition channel (lock-free; fine with zero receivers).
    fn notify(&self) {
        self.changed.send_modify(|v| *v = v.wrapping_add(1));
    }

    /// Read-lock the inner snapshot, recovering a poisoned guard (no panic).
    fn read(&self) -> std::sync::RwLockReadGuard<'_, RelaySnapshot> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Write-lock the inner snapshot, recovering a poisoned guard (no panic).
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, RelaySnapshot> {
        self.inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A clone of the current snapshot.
    #[must_use]
    pub fn snapshot(&self) -> RelaySnapshot {
        self.read().clone()
    }

    /// Mark a successful poll: status `connected`, record `last_sync`, clear any
    /// fault. Bumps only on the transition into the healthy state.
    pub fn mark_connected(&self, last_sync: String) {
        let transition = {
            let mut g = self.write();
            let transition = g.status != RelayStatus::Connected
                || g.error.is_some()
                || g.offline_reason.is_some();
            g.status = RelayStatus::Connected;
            g.last_sync = Some(last_sync);
            clear_fault(&mut g);
            transition
        };
        if transition {
            self.notify();
        }
    }

    /// Mark a retryable poll failure: status `offline` with `reason`, replacing
    /// any terminal error. `offline_since` is stamped only on entering offline.
    /// Bumps on entering offline or when the reason changes.
    pub fn mark_offline(&self, reason: OfflineReason, now: String) {
        let transition = {
            let mut g = self.write();
            let entering = g.status != RelayStatus::Offline;
            let transition = entering || g.offline_reason != Some(reason);
            g.status = RelayStatus::Offline;
            g.offline_reason = Some(reason);
            if entering {
                g.offline_since = Some(now);
            }
            g.error = None;
            transition
        };
        if transition {
            self.notify();
        }
    }

    /// Mark a terminal poll failure: status `error` with `error`, replacing any
    /// offline state and keeping `peer_count` and `last_sync`. Bumps on entering
    /// the error state or when the error changes.
    pub fn mark_error(&self, error: RelayErrorInfo) {
        let transition = {
            let mut g = self.write();
            let transition = g.status != RelayStatus::Error || g.error.as_ref() != Some(&error);
            g.status = RelayStatus::Error;
            g.error = Some(error);
            g.offline_reason = None;
            g.offline_since = None;
            transition
        };
        if transition {
            self.notify();
        }
    }

    /// Update the last-known peer count from a poll answer. Bumps only when the
    /// count changed.
    pub fn set_peer_count(&self, count: i64) {
        let transition = {
            let mut g = self.write();
            let transition = g.peer_count != count;
            g.peer_count = count;
            transition
        };
        if transition {
            self.notify();
        }
    }

    /// Record the per-file limit a poll answer published, returning the one it
    /// replaces. Bumps only on a change.
    pub fn set_upload_limit(&self, limit: UploadLimit) -> Option<UploadLimit> {
        let before = {
            let mut g = self.write();
            g.upload_limit.replace(limit)
        };
        if before != Some(limit) {
            self.notify();
        }
        before
    }

    /// Forget the per-file limit, as at sign-out: it belonged to the account
    /// that published it. Bumps only when one was known.
    pub fn forget_upload_limit(&self) {
        let before = self.write().upload_limit.take();
        if before.is_some() {
            self.notify();
        }
    }

    /// The per-file limit the last poll answer published; `None` until one has.
    #[must_use]
    pub fn upload_limit(&self) -> Option<UploadLimit> {
        self.read().upload_limit
    }

    /// Set the status directly (e.g. `Connecting` on start, `Disconnected` on
    /// stop). A status other than `Error` or `Offline` clears the fault detail.
    /// Bumps only on a change.
    pub fn set_status(&self, status: RelayStatus) {
        let transition = {
            let mut g = self.write();
            let clear =
                status != RelayStatus::Error && status != RelayStatus::Offline && has_fault(&g);
            let transition = g.status != status || clear;
            g.status = status;
            if clear {
                clear_fault(&mut g);
            }
            transition
        };
        if transition {
            self.notify();
        }
    }
}

/// Whether the snapshot carries any fault detail (offline or terminal error).
fn has_fault(snap: &RelaySnapshot) -> bool {
    snap.error.is_some() || snap.offline_reason.is_some() || snap.offline_since.is_some()
}

/// Clear every fault field (offline reason and since, terminal error).
fn clear_fault(snap: &mut RelaySnapshot) {
    snap.offline_reason = None;
    snap.offline_since = None;
    snap.error = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn limit(max_file_size: i64) -> UploadLimit {
        UploadLimit {
            max_file_size,
            upgrade_raises: true,
        }
    }

    #[test]
    fn a_limit_refuses_only_a_file_over_it() {
        assert!(!limit(100).refuses(100));
        assert!(limit(100).refuses(101));
        assert!(!limit(0).refuses(i64::MAX), "0 is no limit");
    }

    #[test]
    fn the_first_limit_learned_may_admit_a_parked_file() {
        assert!(limit(100).may_admit_more_than(None));
    }

    #[test]
    fn a_raised_limit_may_admit_a_parked_file() {
        assert!(limit(200).may_admit_more_than(Some(limit(100))));
        assert!(
            limit(0).may_admit_more_than(Some(limit(100))),
            "no limit is the highest"
        );
    }

    #[test]
    fn an_unchanged_limit_requeues_nothing() {
        assert!(!limit(100).may_admit_more_than(Some(limit(100))));
        assert!(!limit(0).may_admit_more_than(Some(limit(0))));
    }

    #[test]
    fn a_lowered_limit_requeues_nothing() {
        assert!(!limit(50).may_admit_more_than(Some(limit(100))));
        assert!(!limit(100).may_admit_more_than(Some(limit(0))));
    }

    #[test]
    fn a_changed_limit_bumps_the_status_once() {
        let state = RelayState::new();
        let rx = state.subscribe();
        assert_eq!(state.set_upload_limit(limit(100)), None);
        assert!(rx.has_changed().unwrap());
        let seen = *rx.borrow();
        assert_eq!(state.set_upload_limit(limit(100)), Some(limit(100)));
        assert_eq!(*rx.borrow(), seen, "a repeated limit is no transition");
        assert_eq!(state.upload_limit(), Some(limit(100)));
    }

    #[test]
    fn a_forgotten_limit_reads_as_unknown_and_the_next_one_is_first() {
        let state = RelayState::new();
        state.set_upload_limit(limit(100));
        let rx = state.subscribe();
        let seen = *rx.borrow();
        state.forget_upload_limit();
        assert_ne!(
            *rx.borrow(),
            seen,
            "forgetting a known limit bumps the status"
        );
        assert_eq!(state.upload_limit(), None);
        assert_eq!(state.set_upload_limit(limit(50)), None);
    }

    fn err(code: &'static str) -> RelayErrorInfo {
        RelayErrorInfo {
            code,
            message: format!("{code} happened"),
            detail: format!("raw {code} detail"),
        }
    }

    #[test]
    fn status_wire_strings_are_complete() {
        assert_eq!(RelayStatus::Disconnected.as_wire(), "disconnected");
        assert_eq!(RelayStatus::Connecting.as_wire(), "connecting");
        assert_eq!(RelayStatus::Connected.as_wire(), "connected");
        assert_eq!(RelayStatus::Offline.as_wire(), "offline");
        assert_eq!(RelayStatus::Error.as_wire(), "error");
        assert_eq!(OfflineReason::Network.as_wire(), "network");
        assert_eq!(OfflineReason::Server.as_wire(), "server");
    }

    #[test]
    fn default_is_disconnected_zeroed() {
        let s = RelayState::new().snapshot();
        assert_eq!(s.status, RelayStatus::Disconnected);
        assert_eq!(s.peer_count, 0);
        assert!(s.last_sync.is_none());
        assert!(s.error.is_none());
        assert!(s.offline_reason.is_none());
        assert!(s.offline_since.is_none());
    }

    #[test]
    fn mark_connected_then_error_transitions() {
        let st = RelayState::new();
        st.mark_connected("2026-06-06T12:00:00Z".to_owned());
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Connected);
        assert_eq!(s.last_sync.as_deref(), Some("2026-06-06T12:00:00Z"));
        assert!(s.error.is_none());

        st.mark_error(err("unauthorized"));
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Error);
        assert_eq!(s.error.as_ref().map(|e| e.code), Some("unauthorized"));
        // last_sync is retained across an error.
        assert_eq!(s.last_sync.as_deref(), Some("2026-06-06T12:00:00Z"));
    }

    #[test]
    fn mark_offline_stamps_since_once_and_reason_flip_keeps_it() {
        let st = RelayState::new();
        st.mark_offline(OfflineReason::Network, "t-start".to_owned());
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Offline);
        assert_eq!(s.offline_reason, Some(OfflineReason::Network));
        assert_eq!(s.offline_since.as_deref(), Some("t-start"));
        assert!(s.error.is_none());

        // A repeat with the same reason keeps since and does not restamp.
        st.mark_offline(OfflineReason::Network, "t-later".to_owned());
        assert_eq!(st.snapshot().offline_since.as_deref(), Some("t-start"));

        // A reason flip (network→server) within the same outage keeps since.
        st.mark_offline(OfflineReason::Server, "t-even-later".to_owned());
        let s = st.snapshot();
        assert_eq!(s.offline_reason, Some(OfflineReason::Server));
        assert_eq!(s.offline_since.as_deref(), Some("t-start"));
    }

    #[test]
    fn healthy_and_terminal_transitions_clear_offline_fields() {
        // connected clears a prior offline stretch.
        let st = RelayState::new();
        st.mark_offline(OfflineReason::Network, "t0".to_owned());
        st.mark_connected("t1".to_owned());
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Connected);
        assert!(s.offline_reason.is_none() && s.offline_since.is_none());

        // error supersedes offline (and vice-versa).
        st.mark_offline(OfflineReason::Server, "t2".to_owned());
        st.mark_error(err("protocol"));
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Error);
        assert!(s.offline_reason.is_none() && s.offline_since.is_none());
        assert!(s.error.is_some());

        st.mark_offline(OfflineReason::Network, "t3".to_owned());
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Offline);
        assert!(
            s.error.is_none(),
            "offline supersedes a prior terminal error"
        );
    }

    #[test]
    fn set_status_clears_stale_offline_mid_outage() {
        // An explicit Disconnected must not strand a stale offline
        // reason/since.
        let st = RelayState::new();
        st.mark_offline(OfflineReason::Network, "t0".to_owned());
        st.set_status(RelayStatus::Disconnected);
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Disconnected);
        assert!(
            s.offline_reason.is_none() && s.offline_since.is_none(),
            "leaving offline must clear its reason/since"
        );
    }

    #[test]
    fn set_peer_count_and_status() {
        let st = RelayState::new();
        st.set_peer_count(3);
        st.set_status(RelayStatus::Connecting);
        let s = st.snapshot();
        assert_eq!(s.peer_count, 3);
        assert_eq!(s.status, RelayStatus::Connecting);
    }

    /// Drain the watch receiver: true iff at least one bump arrived since the
    /// last drain (watch coalesces, so this observes "fired", not a count).
    fn bumped(rx: &mut tokio::sync::watch::Receiver<u64>) -> bool {
        let changed = rx.has_changed().unwrap_or(false);
        rx.mark_unchanged();
        changed
    }

    #[test]
    fn transitions_bump_the_watch_channel() {
        let st = RelayState::new();
        let mut rx = st.subscribe();
        assert!(!bumped(&mut rx), "fresh holder has no pending bump");

        st.set_status(RelayStatus::Connecting);
        assert!(bumped(&mut rx), "disconnected→connecting is a transition");

        st.mark_connected("t1".to_owned());
        assert!(bumped(&mut rx), "connecting→connected is a transition");

        st.mark_offline(OfflineReason::Network, "t-off".to_owned());
        assert!(bumped(&mut rx), "connected→offline is a transition");

        st.mark_error(err("unauthorized"));
        assert!(bumped(&mut rx), "offline→error is a transition");

        st.mark_connected("t2".to_owned());
        assert!(
            bumped(&mut rx),
            "error→connected (recovery) is a transition"
        );

        st.set_peer_count(2);
        assert!(bumped(&mut rx), "peer count change is a transition");
    }

    #[test]
    fn steady_state_writes_do_not_bump() {
        let st = RelayState::new();
        st.mark_connected("t1".to_owned());
        let mut rx = st.subscribe();
        rx.mark_unchanged();

        // A healthy poll loop refreshes last_sync every tick without a bump.
        st.mark_connected("t2".to_owned());
        st.mark_connected("t3".to_owned());
        assert!(!bumped(&mut rx), "steady connected ticks must not bump");
        assert_eq!(st.snapshot().last_sync.as_deref(), Some("t3"));

        // An identically failing offline loop: one bump on entry, then quiet.
        st.mark_offline(OfflineReason::Network, "t-a".to_owned());
        rx.mark_unchanged();
        st.mark_offline(OfflineReason::Network, "t-b".to_owned());
        assert!(
            !bumped(&mut rx),
            "identical repeated offline ticks must not bump"
        );
        st.mark_offline(OfflineReason::Server, "t-c".to_owned());
        assert!(
            bumped(&mut rx),
            "a DIFFERENT offline reason is a transition"
        );

        // Identical repeated terminal errors: one bump on entry, then quiet.
        st.mark_error(err("unauthorized"));
        rx.mark_unchanged();
        st.mark_error(err("unauthorized"));
        assert!(!bumped(&mut rx), "identical repeated errors must not bump");
        st.mark_error(err("protocol"));
        assert!(bumped(&mut rx), "a DIFFERENT error code is a transition");

        // Same status and same peer count: no bump.
        st.set_peer_count(0);
        assert!(!bumped(&mut rx), "no-op peer-count write must not bump");
    }

    #[test]
    fn explicit_non_error_status_clears_stale_error() {
        let st = RelayState::new();
        st.mark_error(err("unauthorized"));
        st.set_status(RelayStatus::Connecting);
        let s = st.snapshot();
        assert_eq!(s.status, RelayStatus::Connecting);
        assert!(
            s.error.is_none(),
            "leaving the error state must clear its structured error"
        );
    }
}
