//! Delivering the leaves a folder remove records ([`crate::db::folder_leaves`]).
//!
//! A leave tells the relay this device stopped syncing a folder; the last
//! device to leave empties it there. Leaves go out one at a time in the
//! announce turn, are kept on a failure that may pass, and are forgotten once
//! the relay takes or refuses them. A folder configured again cancels its leave.

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::SyncEngine;
use crate::db::folder_leaves::PendingLeave;
use crate::relay::client::FolderLeaveAnswer;
use crate::relay::{RelayClient, RelayError};

/// The leave being sent, if any.
pub(crate) struct LeaveInFlight {
    sending: watch::Sender<Option<Sending>>,
}

/// A leave on its way to the relay, and how to stop it.
struct Sending {
    folder_id: String,
    cancel: CancellationToken,
}

impl Default for LeaveInFlight {
    fn default() -> Self {
        Self {
            sending: watch::Sender::new(None),
        }
    }
}

impl LeaveInFlight {
    /// Mark `folder_id`'s leave as being sent, until the guard drops. The
    /// token is cancelled when the folder is configured again meanwhile.
    fn begin(&self, folder_id: &str) -> (SendingGuard<'_>, CancellationToken) {
        let cancel = CancellationToken::new();
        self.sending.send_replace(Some(Sending {
            folder_id: folder_id.to_owned(),
            cancel: cancel.clone(),
        }));
        (SendingGuard(self), cancel)
    }

    /// Stop the leave of `folder_id` if it is being sent.
    fn cancel(&self, folder_id: &str) {
        if let Some(sending) = self.sending.borrow().as_ref()
            && sending.folder_id == folder_id
        {
            sending.cancel.cancel();
        }
    }

    /// Wait until no leave of `folder_id` is being sent.
    async fn settled(&self, folder_id: &str) {
        let mut sending = self.sending.subscribe();
        // The sender lives as long as `self`, so the wait cannot fail.
        let _ = sending
            .wait_for(|s| s.as_ref().is_none_or(|s| s.folder_id != folder_id))
            .await;
    }
}

/// Clears the leave in flight when the send ends, however it ends.
struct SendingGuard<'a>(&'a LeaveInFlight);

impl Drop for SendingGuard<'_> {
    fn drop(&mut self) {
        self.0.sending.send_replace(None);
    }
}

/// Whether the drain goes on to the next leave after one.
enum Next {
    /// The next leave may be sent.
    Continue,
    /// The relay cannot take leaves now; the rest wait for the next drain.
    Stop,
}

impl SyncEngine {
    /// Deliver every pending leave, in the announce turn. Nothing is sent
    /// with no relay client installed (offline or signed out).
    pub async fn deliver_leaves(&self) {
        let _turn = self.announce_lock.lock().await;
        if let Some(relay) = self.relay() {
            self.deliver_leaves_in_turn(&relay).await;
        }
    }

    /// [`Self::deliver_leaves`]' work, for a caller that holds the announce
    /// turn.
    pub(super) async fn deliver_leaves_in_turn(&self, relay: &RelayClient) {
        let leaves = match self.db.due_folder_leaves().await {
            Ok(leaves) => leaves,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the folder leaves to deliver; the next drain retries");
                return;
            }
        };
        for leave in leaves {
            if matches!(self.deliver_leave(relay, &leave).await, Next::Stop) {
                break;
            }
        }
    }

    /// Send one leave and settle it by the relay's answer.
    async fn deliver_leave(&self, relay: &RelayClient, leave: &PendingLeave) -> Next {
        let folder = leave.folder_id.as_str();
        // Marked before the check below: a re-add that lands after the check
        // finds the mark and cancels the send.
        let (_sending, cancel) = self.leaves_in_flight.begin(folder);
        if self.root_of(folder).is_some() {
            tracing::info!(
                folder,
                "folder leave dropped: the folder is configured again"
            );
            self.forget_leave(leave).await;
            return Next::Continue;
        }
        let answer = tokio::select! {
            answer = relay.leave_folder(folder) => answer,
            () = cancel.cancelled() => {
                tracing::info!(folder, "folder leave stopped: the folder was added again while it was sent");
                return Next::Continue;
            }
        };
        match answer {
            Ok(FolderLeaveAnswer::Left(left)) => {
                if left.purged {
                    tracing::info!(
                        folder,
                        generation = left.generation,
                        "folder leave delivered: no other device syncs the folder, so the relay emptied it"
                    );
                    self.record_emptied_generation(folder, left.generation)
                        .await;
                } else {
                    tracing::info!(
                        folder,
                        remaining_devices = left.remaining_devices,
                        "folder leave delivered: other devices still sync the folder"
                    );
                }
                self.forget_leave(leave).await;
                Next::Continue
            }
            Ok(FolderLeaveAnswer::NoRoute) => {
                tracing::debug!(
                    folder,
                    "folder leave kept: the relay has no leave route yet"
                );
                Next::Stop
            }
            Err(e) if refused_for_good(&e) => {
                tracing::warn!(folder, error = %e, "folder leave dropped: the relay refused it");
                self.forget_leave(leave).await;
                Next::Continue
            }
            Err(e) => {
                tracing::debug!(folder, error = %e, "folder leave kept: the next drain sends it again");
                Next::Stop
            }
        }
    }

    /// Record the generation a leave emptied the folder to: the remove
    /// already forgot the folder's rows, so they belong to it, and a folder
    /// added again later is not reset for it.
    async fn record_emptied_generation(&self, folder: &str, generation: i64) {
        if let Err(e) = self
            .db
            .record_folder_generation(folder.to_owned(), generation)
            .await
        {
            tracing::warn!(folder, error = %e,
                "could not record the emptied folder's generation; a folder added again is reset once");
        }
    }

    /// Forget a settled leave.
    async fn forget_leave(&self, leave: &PendingLeave) {
        if let Err(e) = self.db.forget_folder_leave(leave.clone()).await {
            tracing::warn!(folder = %leave.folder_id, error = %e,
                "could not forget the delivered folder leave; the next drain sends it again");
        }
    }

    /// Cancel the leave of a folder configured again: the one being sent, if
    /// any, and the one recorded. Called once the folder's runtime is
    /// installed, so a drain that reads the leave after this finds the folder
    /// configured and drops it.
    pub(crate) async fn cancel_leave(&self, folder_id: &str) {
        self.leaves_in_flight.cancel(folder_id);
        match self.db.cancel_folder_leave(folder_id.to_owned()).await {
            Ok(true) => {
                tracing::info!(
                    folder = folder_id,
                    "folder leave cancelled: the folder was added again"
                );
            }
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(folder = folder_id, error = %e,
                    "could not cancel the folder leave; the drain drops it while the folder is configured");
            }
        }
    }

    /// Wait until no leave of `folder_id` is being sent.
    pub(crate) async fn leave_settled(&self, folder_id: &str) {
        self.leaves_in_flight.settled(folder_id).await;
    }
}

/// Whether the relay answered the leave with a refusal that sending it again
/// cannot change: a `4xx` other than a refused sign-in or a missing route.
fn refused_for_good(e: &RelayError) -> bool {
    matches!(
        e,
        RelayError::Terminal4xx { .. }
            | RelayError::DeviceLimitExceeded { .. }
            | RelayError::ParentUnknown
            | RelayError::FileTooLarge
            | RelayError::StorageQuotaExceeded
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_cancel_stops_only_the_leave_of_its_folder() {
        let in_flight = LeaveInFlight::default();
        let (_sending, cancel) = in_flight.begin("a");
        in_flight.cancel("b");
        assert!(!cancel.is_cancelled());
        in_flight.cancel("a");
        assert!(cancel.is_cancelled());
    }

    #[tokio::test]
    async fn settled_waits_for_the_leave_of_its_folder_only() {
        let in_flight = Arc::new(LeaveInFlight::default());
        let (sending, _cancel) = in_flight.begin("a");
        tokio::time::timeout(Duration::from_secs(1), in_flight.settled("b"))
            .await
            .expect("another folder's leave is not waited for");
        let waiter = {
            let in_flight = Arc::clone(&in_flight);
            tokio::spawn(async move { in_flight.settled("a").await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiter.is_finished(), "the leave is still being sent");
        drop(sending);
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("the wait ends with the send")
            .unwrap();
    }

    #[test]
    fn only_a_refusal_drops_a_leave() {
        assert!(refused_for_good(&RelayError::Terminal4xx {
            code: 403,
            body: String::new()
        }));
        assert!(!refused_for_good(&RelayError::Unauthorized));
        assert!(!refused_for_good(&RelayError::DeviceRemoved));
        assert!(!refused_for_good(&RelayError::RetryableStatus {
            code: 503
        }));
    }
}
