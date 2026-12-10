//! The shutdown signal of one run of the core. `POST /api/shutdown`, an OS stop
//! signal and an embedding app's stop all go through [`Shutdown::request`],
//! which fires one level-triggered token that every long-lived consumer
//! (servers, keepalive, status publisher, the SSE body) arms.

use tokio_util::sync::{CancellationToken, WaitForCancellationFuture};

use crate::ipc::auth::LoginSlot;
use crate::os::stop_signal::StopSignal;

/// What asked the daemon to stop, named in the INFO line each trigger logs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    /// The IPC route a GUI, an installer or `scripts/install_macos.sh` calls.
    Route,
    /// An OS stop signal: `SIGTERM`/`SIGINT` on Unix, a console control event
    /// on Windows ([`StopSignal`]).
    Signal(StopSignal),
    /// The app the core is embedded in stopped it
    /// ([`crate::embedded::EmbeddedCore::stop`]).
    Host,
}

impl Trigger {
    /// The trigger's name as the log line spells it.
    fn as_str(self) -> &'static str {
        match self {
            Self::Route => "POST /api/shutdown",
            Self::Signal(signal) => signal.as_str(),
            Self::Host => "a stop from the host app",
        }
    }
}

/// The shared shutdown signal. Cheap to clone (`CancellationToken` is an
/// `Arc` internally); held in an `Arc` by [`crate::ipc::AppState`] so every
/// handler and every spawned task reaches the same one.
#[derive(Default)]
pub struct Shutdown {
    token: CancellationToken,
    /// The single in-flight interactive login, which [`Self::request`] trips so
    /// a login waiting on its browser does not hold the graceful drain.
    login: LoginSlot,
}

impl Shutdown {
    /// A fresh, un-fired signal.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the daemon to stop: end a pending interactive login, log the
    /// trigger, then fire. Idempotent: a second trigger logs its own line and
    /// the token stays cancelled.
    pub fn request(&self, trigger: Trigger) {
        self.login.cancel();
        tracing::info!("received {}, shutting down", trigger.as_str());
        self.token.cancel();
    }

    /// Resolve once shutdown has been requested, at once if it already has.
    /// Safe to create per loop iteration: the token is level-triggered.
    pub fn cancelled(&self) -> WaitForCancellationFuture<'_> {
        self.token.cancelled()
    }

    /// The pending-login slot the auth routes claim and trip.
    pub(crate) fn login_slot(&self) -> &LoginSlot {
        &self.login
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An arm created after the signal fired still resolves.
    #[tokio::test]
    async fn an_arm_created_after_the_signal_still_resolves() {
        let shutdown = Shutdown::new();
        shutdown.request(Trigger::Host);
        // No timeout needed: a level-triggered token resolves on the first poll.
        shutdown.cancelled().await;
        assert!(shutdown.token.is_cancelled());
    }

    /// Every trigger reaches the same token, and firing twice is harmless.
    #[tokio::test]
    async fn every_trigger_fires_the_same_token_and_repeats_are_harmless() {
        let shutdown = Shutdown::new();
        shutdown.request(Trigger::Route);
        shutdown.request(Trigger::Host);
        shutdown.cancelled().await;
    }

    /// The entry point cancels the login slot for every trigger, so a signal
    /// never waits on a browser.
    #[tokio::test]
    async fn requesting_shutdown_trips_a_pending_login() {
        let shutdown = Shutdown::new();
        let attempt = shutdown
            .login_slot()
            .begin()
            .expect("a fresh slot is claimable");
        let handle = attempt.cancel().clone();
        assert!(!handle.is_cancelled());
        shutdown.request(Trigger::Host);
        assert!(
            handle.is_cancelled(),
            "a signal ends the interactive login that would hold the drain"
        );
    }
}
