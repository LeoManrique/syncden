//! Shared host state: the daemon phase latch, the live daemon client holder,
//! the socket path, and the build version. Every command that calls the daemon
//! first waits, bounded, for the phase to settle.

use std::path::PathBuf;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use syncden_ipc_contract::client_policy::{
    DAEMON_STOP_DEADLINE, SPAWN_DEADLINE, SPAWN_INITIAL_PING_TIMEOUT,
};
use tokio::sync::{Mutex, RwLock, watch};

use crate::ipc::IpcClient;
use crate::ipc::events::VersionMismatch;

/// Bounded wait on the phase latch before a command touches the client: the
/// longest `ensure_daemon_running` path (initial ping, retire a stale daemon,
/// cold spawn) plus a margin, so a slow cold spawn is never reported as down.
const STARTUP_WAIT: Duration = SPAWN_INITIAL_PING_TIMEOUT
    .saturating_add(DAEMON_STOP_DEADLINE)
    .saturating_add(SPAWN_DEADLINE)
    .saturating_add(Duration::from_secs(5));

/// The message a command rejects with when the daemon is unreachable; the
/// webview's `isDaemonUnreachable` matches it verbatim.
pub const ERR_DAEMON_NOT_RUNNING: &str = "syncdend is not running";

/// Where the host stands with the daemon. `Starting` is the only transient
/// phase: one service attempt is in flight (the launch, or a Retry). `Ready`
/// means a client that answered a compatible ping is stored. `Unavailable` is
/// the attempt's failure, with the reason the UI shows behind its disclosure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum DaemonPhase {
    Starting,
    Ready,
    Unavailable { detail: String },
}

impl DaemonPhase {
    fn is_settled(&self) -> bool {
        !matches!(self, Self::Starting)
    }
}

/// Host state managed by Tauri and injected into every command.
pub struct AppState {
    socket_path: PathBuf,
    version: String,
    client: RwLock<Option<IpcClient>>,
    /// The phase latch. Set with `send_replace`, which stores the value even
    /// with no receiver, so a phase set before any waiter exists is still seen.
    phase: watch::Sender<DaemonPhase>,
    /// One service attempt at a time: a Retry issued while an attempt is still
    /// running waits for it instead of spawning a second daemon.
    attempt: Mutex<()>,
    /// The SSE forwarder runs once per process, started by the first attempt
    /// that reaches `Ready`; a later Retry must not open a second stream.
    forwarder_started: AtomicBool,
    /// The mid-session version mismatch, latched for a webview that subscribes
    /// after the emit (`get_version_mismatch`).
    version_mismatch: std::sync::Mutex<Option<VersionMismatch>>,
}

impl AppState {
    pub fn new(socket_path: PathBuf, version: String) -> Self {
        Self {
            socket_path,
            version,
            client: RwLock::new(None),
            phase: watch::Sender::new(DaemonPhase::Starting),
            attempt: Mutex::new(()),
            forwarder_started: AtomicBool::new(false),
            version_mismatch: std::sync::Mutex::new(None),
        }
    }

    pub fn set_version_mismatch(&self, mismatch: VersionMismatch) {
        *self
            .version_mismatch
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(mismatch);
    }

    pub fn version_mismatch(&self) -> Option<VersionMismatch> {
        self.version_mismatch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn socket_path(&self) -> &PathBuf {
        &self.socket_path
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Stores the live client once the daemon is reachable.
    pub async fn set_client(&self, client: IpcClient) {
        *self.client.write().await = Some(client);
    }

    /// Publishes a phase; every waiter sees it, whether it exists yet or not.
    pub fn set_phase(&self, phase: DaemonPhase) {
        self.phase.send_replace(phase);
    }

    /// The lock a service attempt holds for its whole duration.
    pub fn attempt_lock(&self) -> &Mutex<()> {
        &self.attempt
    }

    /// Claims the one-per-process forwarder start; `true` for the first caller.
    pub fn claim_forwarder(&self) -> bool {
        !self.forwarder_started.swap(true, Ordering::AcqRel)
    }

    /// Waits up to `STARTUP_WAIT` for the phase to settle and returns it, at
    /// once when it already has. The bound passing reports as `Unavailable`.
    pub async fn await_settled(&self) -> DaemonPhase {
        let mut rx = self.phase.subscribe();
        let settled =
            tokio::time::timeout(STARTUP_WAIT, rx.wait_for(DaemonPhase::is_settled)).await;
        match settled {
            Ok(Ok(phase)) => phase.clone(),
            // The sender lives as long as this state, so only the bound passes.
            Ok(Err(_)) | Err(_) => DaemonPhase::Unavailable {
                detail: format!(
                    "the sync service did not finish starting within {} s",
                    STARTUP_WAIT.as_secs_f32()
                ),
            },
        }
    }

    /// Drops the stored client (a service attempt failed).
    pub async fn clear_client(&self) {
        *self.client.write().await = None;
    }

    /// Returns the live client if the daemon is reachable, else `None`. Used by
    /// the resolve-with-empty commands that must never reject.
    pub async fn client(&self) -> Option<IpcClient> {
        self.await_settled().await;
        self.client.read().await.clone()
    }

    /// Returns the live client or [`ERR_DAEMON_NOT_RUNNING`]. Used by the
    /// reject-on-missing-daemon commands.
    pub async fn require_client(&self) -> Result<IpcClient, String> {
        self.client()
            .await
            .ok_or_else(|| ERR_DAEMON_NOT_RUNNING.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A bound well under `STARTUP_WAIT`: a latch that works settles at once.
    const PROMPT: Duration = Duration::from_secs(1);

    fn state() -> AppState {
        AppState::new(PathBuf::from("/nonexistent/daemon.sock"), "0.0.0".into())
    }

    #[tokio::test]
    async fn a_phase_set_before_any_waiter_exists_is_seen_at_once() {
        let state = state();
        state
            .set_client(IpcClient::new(state.socket_path().clone()))
            .await;
        state.set_phase(DaemonPhase::Ready);

        let started = Instant::now();
        let client = state.client().await;
        assert!(client.is_some(), "the stored client is handed out");
        assert!(started.elapsed() < PROMPT, "no wait once the phase settled");
        assert_eq!(state.await_settled().await, DaemonPhase::Ready);
    }

    #[tokio::test]
    async fn unavailable_fails_fast_with_the_documented_message() {
        let state = state();
        state.set_phase(DaemonPhase::Unavailable {
            detail: "syncdend binary not found".into(),
        });

        let started = Instant::now();
        let Err(err) = state.require_client().await else {
            panic!("an unavailable daemon must reject")
        };
        assert_eq!(err, ERR_DAEMON_NOT_RUNNING);
        assert!(started.elapsed() < PROMPT);
    }

    /// The bound passing reads as `unavailable` with the documented reason:
    /// an attempt running past its own deadline never leaves the UI waiting.
    #[tokio::test(start_paused = true)]
    async fn the_bound_passing_reads_unavailable() {
        let state = state();
        let DaemonPhase::Unavailable { detail } = state.await_settled().await else {
            panic!("an unsettled phase must report unavailable once the bound passes")
        };
        assert_eq!(
            detail,
            "the sync service did not finish starting within 28.5 s"
        );
    }

    #[tokio::test]
    async fn a_waiter_wakes_when_the_phase_settles() {
        let state = std::sync::Arc::new(state());
        let setter = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            setter.set_phase(DaemonPhase::Ready);
        });

        let started = Instant::now();
        assert_eq!(state.await_settled().await, DaemonPhase::Ready);
        let waited = started.elapsed();
        assert!(
            waited >= Duration::from_millis(50),
            "the waiter blocked until the phase settled"
        );
        assert!(waited < PROMPT);
    }

    #[tokio::test]
    async fn a_retry_reopens_the_latch_until_it_settles_again() {
        let state = state();
        state.set_phase(DaemonPhase::Unavailable {
            detail: "spawn timed out".into(),
        });
        state.set_phase(DaemonPhase::Starting);
        assert_eq!(*state.phase.borrow(), DaemonPhase::Starting);

        state.set_phase(DaemonPhase::Ready);
        assert_eq!(state.await_settled().await, DaemonPhase::Ready);
        assert!(
            state.claim_forwarder(),
            "the first ready attempt starts the forwarder"
        );
        assert!(
            !state.claim_forwarder(),
            "a later attempt does not start a second one"
        );
    }
}
