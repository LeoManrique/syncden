//! The paths whose watcher event is still waiting to be applied (the ledger
//! does not yet know what disk holds there), and the paths a reconcile pass
//! deferred because of it.
//!
//! A reconcile pass leaves every manifest entry whose local path is pending
//! here for a later pass, and the watcher re-plans the folder when a deferred
//! path's wait ends.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use super::work_in_hand::{WorkGuard, WorkInHand};

/// A `(folder_id, relative path)` key.
type PathKey = (String, String);

#[derive(Debug, Default)]
struct State {
    /// Paths waiting for their apply.
    pending: HashSet<PathKey>,
    /// Paths whose next apply re-plans the folder: pending paths a reconcile
    /// pass deferred an entry for, and paths a peer's rename waits on.
    deferred: HashSet<PathKey>,
    /// Held while any path waits: a local change in its settle window is
    /// sync work in hand ([`WorkInHand`]).
    in_hand: Option<WorkGuard>,
}

/// The shared registry: the watcher's apply task maintains it, the reconcile
/// consults it. Both sets share one mutex so check-and-mark and finish are
/// each one atomic step.
#[derive(Debug, Default)]
pub struct LocalPending {
    state: Mutex<State>,
    work: Arc<WorkInHand>,
}

impl LocalPending {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A registry whose waiting paths count as the engine's work in hand.
    #[must_use]
    pub fn new(work: Arc<WorkInHand>) -> Self {
        Self {
            state: Mutex::default(),
            work,
        }
    }

    /// Mark a path as waiting for its apply.
    pub fn insert(&self, key: PathKey) {
        let mut state = self.lock();
        state.pending.insert(key);
        if state.in_hand.is_none() {
            state.in_hand = Some(self.work.begin());
        }
    }

    /// Clear a path once its event was applied, dropped or exhausted, and
    /// report whether a reconcile pass had deferred an entry for it (the
    /// mark is cleared with it): `true` means the folder must be re-planned.
    pub fn finish(&self, key: &PathKey) -> bool {
        let (deferred, released) = {
            let mut state = self.lock();
            state.pending.remove(key);
            let released = if state.pending.is_empty() {
                state.in_hand.take()
            } else {
                None
            };
            (state.deferred.remove(key), released)
        };
        // Released outside the lock: the release wakes the activity publisher.
        drop(released);
        deferred
    }

    /// Whether a path is waiting for a local apply (the reconcile uses the
    /// check-and-mark [`Self::defer_if_pending`] instead; this is the tests'
    /// plain read).
    #[cfg(test)]
    #[must_use]
    pub fn is_pending(&self, folder_id: &str, rel: &str) -> bool {
        self.lock()
            .pending
            .contains(&(folder_id.to_owned(), rel.to_owned()))
    }

    /// The reconcile's check-and-mark: `true` iff the path is still pending,
    /// in which case the caller defers its entry and the path is marked so
    /// the end of its wait re-plans the folder. A path whose apply landed in
    /// the meantime is not deferred (its row is current now).
    #[must_use]
    pub fn defer_if_pending(&self, folder_id: &str, rel: &str) -> bool {
        let key = (folder_id.to_owned(), rel.to_owned());
        let mut state = self.lock();
        if !state.pending.contains(&key) {
            return false;
        }
        state.deferred.insert(key);
        true
    }

    /// Mark a path so the end of its next local apply re-plans the folder,
    /// whether or not an event is waiting for it now. Used when a peer's
    /// rename waits on an unsent change at this path.
    pub fn replan_on_next_apply(&self, folder_id: &str, rel: &str) {
        self.lock()
            .deferred
            .insert((folder_id.to_owned(), rel.to_owned()));
    }

    /// Whether nothing is waiting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lock().pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_path_is_reported_until_it_is_finished() {
        let p = LocalPending::default();
        assert!(p.is_empty());
        p.insert(("f".to_owned(), "a.txt".to_owned()));
        assert!(p.is_pending("f", "a.txt"));
        assert!(!p.is_pending("f", "b.txt"), "another path");
        assert!(!p.is_pending("g", "a.txt"), "another folder");
        assert!(!p.is_empty());
        assert!(
            !p.finish(&("f".to_owned(), "a.txt".to_owned())),
            "nothing deferred an entry for it"
        );
        assert!(!p.is_pending("f", "a.txt"));
        assert!(p.is_empty());
    }

    #[test]
    fn a_waiting_path_is_work_in_hand_until_the_last_one_is_finished() {
        let work = Arc::new(WorkInHand::default());
        let p = LocalPending::new(Arc::clone(&work));
        let a = ("f".to_owned(), "a.txt".to_owned());
        let b = ("f".to_owned(), "b.txt".to_owned());
        p.insert(a.clone());
        p.insert(b.clone());
        assert!(work.is_busy());
        let _ = p.finish(&a);
        assert!(work.is_busy(), "b still waits");
        let _ = p.finish(&b);
        assert!(!work.is_busy());
    }

    #[test]
    fn a_path_marked_for_a_replan_asks_for_it_on_its_next_apply() {
        let p = LocalPending::default();
        p.replan_on_next_apply("f", "b.txt");
        assert!(p.is_empty(), "the mark does not make the path pending");
        assert!(
            !p.defer_if_pending("f", "b.txt"),
            "nor does it defer the path's entries"
        );
        let key = ("f".to_owned(), "b.txt".to_owned());
        assert!(p.finish(&key), "its next apply re-plans the folder");
        assert!(!p.finish(&key), "once");
    }

    #[test]
    fn a_deferred_path_asks_for_a_replan_when_its_wait_ends() {
        let p = LocalPending::default();
        assert!(
            !p.defer_if_pending("f", "a.txt"),
            "a path that is not pending is not deferred"
        );
        p.insert(("f".to_owned(), "a.txt".to_owned()));
        assert!(p.defer_if_pending("f", "a.txt"));
        assert!(p.defer_if_pending("f", "a.txt"), "marking twice is fine");
        assert!(
            p.finish(&("f".to_owned(), "a.txt".to_owned())),
            "the end of the wait reports the deferral once"
        );
        assert!(
            !p.finish(&("f".to_owned(), "a.txt".to_owned())),
            "the mark is cleared with it"
        );
        assert!(!p.is_pending("f", "a.txt"));
    }
}
