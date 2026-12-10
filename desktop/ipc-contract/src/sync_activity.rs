//! Whether the daemon has sync work in hand (`GET /api/sync/activity`, pushed
//! as `sync:activity-changed`).
//!
//! A host that keeps the daemon alive only while it has work waits on this
//! signal. Only work the daemon can do now counts: an upload waiting on its
//! retry, a paused folder's queue and a folder held for its first reconcile
//! are waiting, not work in hand.

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

/// The three answers to "does the daemon have sync work in hand".
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    /// Work the daemon can do now is in hand: a reconcile pass running or
    /// requested, a folder rescan, an upload drain, a local change still in
    /// its settle window, or a queued upload the worker may send now. Read
    /// from the instant a request answers, before its pass has started.
    Busy,
    /// Nothing in hand: whatever is left waits on a retry, a pause or a hold.
    Idle,
    /// The relay cannot be reached (offline, a terminal error, or signed out),
    /// so nothing can move until it can. Wins over `Busy`.
    Stalled,
}

impl SyncState {
    /// Every state, for exhaustive vocabulary tests.
    pub const ALL: [Self; 3] = [Self::Busy, Self::Idle, Self::Stalled];

    /// The wire literal (identical to the `serde` `snake_case` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::Idle => "idle",
            Self::Stalled => "stalled",
        }
    }
}

/// `GET /api/sync/activity` body, and the payload of `sync:activity-changed`.
/// The push fires on every change of `state`; the route reads it fresh.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncActivity {
    pub state: SyncState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_str_matches_the_serde_rename_for_every_state() {
        for state in SyncState::ALL {
            let json = serde_json::to_value(state).unwrap();
            assert_eq!(json, serde_json::Value::String(state.as_str().to_owned()));
            let back: SyncState = serde_json::from_value(json).unwrap();
            assert_eq!(back, state);
        }
    }

    #[test]
    fn the_body_carries_the_state_by_its_literal() {
        let body = SyncActivity {
            state: SyncState::Stalled,
        };
        assert_eq!(
            serde_json::to_string(&body).unwrap(),
            r#"{"state":"stalled"}"#
        );
    }
}
