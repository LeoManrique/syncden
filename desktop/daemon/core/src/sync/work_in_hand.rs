//! The sync work the engine has in hand: every task doing sync work, or asked
//! to and not yet started, holds a [`WorkGuard`] for as long as it does.
//!
//! The count feeds the sync activity signal ([`crate::ipc::sync_activity`]). A
//! guard is taken where the work is requested, before any spawn, and released
//! on drop, including when its task is cancelled.

use std::sync::Arc;

use tokio::sync::watch;

/// The shared count of held [`WorkGuard`]s, and the channel that wakes the
/// activity publisher whenever it may have to answer differently.
#[derive(Debug)]
pub struct WorkInHand {
    /// How many guards are held. A watch so the publisher wakes (coalesced)
    /// on every change without the engine ever waiting on it.
    held: watch::Sender<usize>,
}

impl Default for WorkInHand {
    fn default() -> Self {
        Self {
            held: watch::Sender::new(0),
        }
    }
}

impl WorkInHand {
    /// Take a guard: the work it stands for is in hand until it drops.
    #[must_use = "the work is in hand only while the guard is held"]
    pub fn begin(self: &Arc<Self>) -> WorkGuard {
        self.held.send_modify(|held| *held += 1);
        WorkGuard {
            work: Arc::clone(self),
        }
    }

    /// Whether any guard is held.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        *self.held.borrow() > 0
    }

    /// Wake the publisher without taking a guard: something happened that
    /// may have changed what the upload worker can send now (a row queued).
    pub fn nudge(&self) {
        self.held.send_modify(|_| {});
    }

    /// Subscribe to every change of the count and every nudge.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<usize> {
        self.held.subscribe()
    }
}

/// One piece of work in hand; dropping it releases it.
#[derive(Debug)]
pub struct WorkGuard {
    work: Arc<WorkInHand>,
}

impl Drop for WorkGuard {
    fn drop(&mut self) {
        self.work
            .held
            .send_modify(|held| *held = held.saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_in_hand_while_a_guard_is_held() {
        let work = Arc::new(WorkInHand::default());
        assert!(!work.is_busy());
        let first = work.begin();
        let second = work.begin();
        assert!(work.is_busy());
        drop(first);
        assert!(work.is_busy(), "the second guard still holds work");
        drop(second);
        assert!(!work.is_busy());
    }

    #[tokio::test]
    async fn a_guard_taken_and_released_wakes_a_subscriber() {
        let work = Arc::new(WorkInHand::default());
        let mut rx = work.subscribe();
        let guard = work.begin();
        assert!(rx.has_changed().unwrap(), "taking a guard wakes");
        rx.borrow_and_update();
        drop(guard);
        assert!(rx.has_changed().unwrap(), "releasing it wakes");
    }

    #[tokio::test]
    async fn a_nudge_wakes_a_subscriber_without_taking_work() {
        let work = Arc::new(WorkInHand::default());
        let mut rx = work.subscribe();
        rx.borrow_and_update();
        work.nudge();
        assert!(rx.has_changed().unwrap());
        assert!(!work.is_busy());
    }

    #[tokio::test]
    async fn a_cancelled_task_releases_its_guard() {
        let work = Arc::new(WorkInHand::default());
        let guard = work.begin();
        let task = tokio::spawn(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        });
        tokio::task::yield_now().await;
        assert!(work.is_busy());
        task.abort();
        let _ = task.await;
        assert!(!work.is_busy());
    }
}
