//! Whether the daemon has sync work in hand: `GET /api/sync/activity`, and the
//! publisher that pushes `sync:activity-changed` on every change of it.
//!
//! The answer, in order:
//!
//! 1. **stalled** while the effective relay status is `offline`, `error` or
//!    `needs_login`;
//! 2. **busy** while the engine holds work ([`crate::sync::WorkInHand`]) or
//!    the upload worker could send a row now
//!    ([`crate::sync::SyncEngine::has_sendable_upload`]);
//! 3. **idle** otherwise, and with no engine at all.
//!
//! `connecting` and a signed-in `disconnected` are not stalled. The publisher wakes on work changes, nudges and `relay:status-changed`, and
//! rechecks on a timer while busy on the upload queue alone.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use syncden_ipc_contract::events::EventKind;
use syncden_ipc_contract::relay::relay_status;
use syncden_ipc_contract::sync_activity::{SyncActivity, SyncState};

use crate::events::Subscription;
use crate::ipc::AppState;
use crate::ipc::relay::effective_status;
use crate::shutdown::Shutdown;

/// How soon the publisher looks again while it reads busy on the upload queue
/// alone.
const QUEUE_RECHECK: Duration = Duration::from_secs(1);

/// `GET /api/sync/activity`: read fresh on every call; never fails.
pub(crate) async fn get_sync_activity(State(state): State<AppState>) -> Json<SyncActivity> {
    let stalled = is_stalled(&effective_status(&state));
    let (state, _) = read_state(&state, stalled).await;
    Json(SyncActivity { state })
}

/// Whether an effective relay status leaves nothing able to move.
fn is_stalled(relay_status: &str) -> bool {
    matches!(
        relay_status,
        relay_status::OFFLINE | relay_status::ERROR | relay_status::NEEDS_LOGIN
    )
}

/// The current state, and whether it reads busy on the upload queue alone
/// (the publisher rechecks that one on a timer).
async fn read_state(state: &AppState, stalled: bool) -> (SyncState, bool) {
    if stalled {
        return (SyncState::Stalled, false);
    }
    let Some(engine) = state.engine() else {
        return (SyncState::Idle, false);
    };
    if engine.work_in_hand().is_busy() {
        return (SyncState::Busy, false);
    }
    if engine.has_sendable_upload().await {
        return (SyncState::Busy, true);
    }
    (SyncState::Idle, false)
}

/// Spawn the activity publisher; runs until the [`Shutdown`] signal fires.
/// `relay_events` is an internal subscription to `relay:status-changed`,
/// opened by the caller before anything could publish one.
pub(crate) fn spawn_activity_publisher(
    state: AppState,
    shutdown: Arc<Shutdown>,
    mut relay_events: Subscription,
) {
    tokio::spawn(async move {
        let mut work = state.engine().map(|e| e.work_in_hand().subscribe());
        let mut stalled = is_stalled(&effective_status(&state));
        let mut last = None;
        loop {
            if let Some(rx) = work.as_mut() {
                rx.borrow_and_update();
            }
            let (now, queue_only) = read_state(&state, stalled).await;
            // Work that changed during the read makes an idle answer stale.
            if now == SyncState::Idle
                && work
                    .as_ref()
                    .is_some_and(|rx| rx.has_changed().unwrap_or(false))
            {
                continue;
            }
            if last != Some(now) {
                last = Some(now);
                state
                    .bus()
                    .publish(EventKind::SyncActivityChanged, SyncActivity { state: now });
            }
            let recheck = async {
                if queue_only {
                    tokio::time::sleep(QUEUE_RECHECK).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let work_changed = async {
                match work.as_mut() {
                    Some(rx) => rx.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = shutdown.cancelled() => return,
                alive = work_changed => {
                    if !alive {
                        return; // The engine is gone: the process is shutting down.
                    }
                }
                event = relay_events.recv() => {
                    if event.is_none() {
                        return; // The bus is gone: the process is shutting down.
                    }
                    stalled = is_stalled(&effective_status(&state));
                }
                () = recheck => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_error_and_signed_out_are_stalled() {
        assert!(is_stalled(relay_status::OFFLINE));
        assert!(is_stalled(relay_status::ERROR));
        assert!(is_stalled(relay_status::NEEDS_LOGIN));
    }

    #[test]
    fn a_link_being_made_or_made_is_not_stalled() {
        assert!(!is_stalled(relay_status::CONNECTED));
        assert!(!is_stalled(relay_status::CONNECTING));
        assert!(!is_stalled(relay_status::DISCONNECTED));
    }
}
