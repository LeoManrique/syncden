//! The apply task's settle state: how long a watcher event waits before it is
//! applied. A tracked path waits [`SETTLE_DELAY`], an unknown one
//! [`NEW_PATH_SETTLE`], a path applied again within [`HOT_WINDOW`] backs off
//! from [`HOT_DELAY_MIN`] to [`HOT_DELAY_MAX`], and a disappearance waits
//! [`DELETE_COALESCE_DELAY`]. Each later event pushes the settle out, but never
//! past [`SETTLE_CEILING`] from the run's first event.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;

use super::WatchEvent;
use crate::sync::LocalPending;

/// The cold-edit window of a tracked path, long enough that a
/// truncate-then-write rewrite is hashed once, at its final bytes.
pub(super) const SETTLE_DELAY: Duration = Duration::from_secs(1);

/// The first-apply hold of a path the ledger does not know. A file that
/// appears and vanishes inside it leaves no trace. External tests depend on
/// this value.
pub(super) const NEW_PATH_SETTLE: Duration = Duration::from_secs(2);

/// The hold of a disappearance (a delete, or the from-half of a rename). It must
/// exceed [`NEW_PATH_SETTLE`] and [`SETTLE_DELAY`], so a rename's create-half
/// settles first and claims the source row's identity.
pub(super) const DELETE_COALESCE_DELAY: Duration = Duration::from_millis(2500);

/// An event within this much of the path's last apply makes the path hot.
pub(super) const HOT_WINDOW: Duration = Duration::from_secs(5);

/// The first hot delay; doubles per hot apply up to [`HOT_DELAY_MAX`].
pub(super) const HOT_DELAY_MIN: Duration = Duration::from_secs(1);

/// The hot delay's cap: a path that keeps changing is applied at most this
/// far apart.
pub(super) const HOT_DELAY_MAX: Duration = Duration::from_secs(10);

/// No event waits longer than this from the first pending event of its run,
/// however often the path keeps changing.
pub(super) const SETTLE_CEILING: Duration = Duration::from_mins(1);

/// The bound on the per-path heat map. Past it, entries older than
/// [`HOT_WINDOW`] are dropped, and if that is not enough the map is cleared.
const HEAT_CAP: usize = 4096;

/// A `(folder_id, relative path)` key: an event for a path supersedes any
/// earlier pending event for the same path (last-writer-wins).
pub(super) type PathKey = (String, String);

/// The settle window an event takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettleClass {
    /// A tracked path after a quiet spell.
    Cold,
    /// A path the ledger does not know.
    NewPath,
    /// A path applied within [`HOT_WINDOW`], with the delay this event takes.
    Hot(Duration),
    /// A path gone from disk.
    Disappearance,
}

impl SettleClass {
    /// The window this class waits from the latest event.
    pub(super) fn delay(self) -> Duration {
        match self {
            Self::Cold => SETTLE_DELAY,
            Self::NewPath => NEW_PATH_SETTLE,
            Self::Hot(d) => d,
            Self::Disappearance => DELETE_COALESCE_DELAY,
        }
    }

    fn is_presence(self) -> bool {
        !matches!(self, Self::Disappearance)
    }
}

/// One coalesced event awaiting its settle: the latest event seen for its path,
/// when it is due, when its run began, the class that priced it, and how many
/// transient-unreadable retries it has taken.
pub(super) struct PendingEvent {
    pub(super) ev: WatchEvent,
    pub(super) due: Instant,
    /// When the first event of this pending run was queued; the ceiling is
    /// measured from here and survives every push-out and retry.
    pub(super) first_seen: Instant,
    pub(super) class: SettleClass,
    /// Transient-unreadable retries taken so far (0 for a fresh event); bounds
    /// the retry loop via the caller's maximum.
    pub(super) attempts: u32,
}

/// A path's recent apply: when, and the hot delay its next hot event takes.
struct Heat {
    last_apply: Instant,
    delay: Duration,
}

/// The apply task's state: the pending events by path, the per-path heat, and
/// the engine-shared mirror of the pending paths the reconcile consults.
pub(super) struct Settle {
    pending: HashMap<PathKey, PendingEvent>,
    heat: HashMap<PathKey, Heat>,
    shared: Arc<LocalPending>,
}

impl Settle {
    /// An empty state whose pending paths are mirrored into `shared`.
    pub(super) fn new(shared: Arc<LocalPending>) -> Self {
        Self {
            pending: HashMap::new(),
            heat: HashMap::new(),
            shared,
        }
    }

    /// Bring the shared mirror up to date for `key` after its event was handled:
    /// the path stays published only while an event is still pending for it.
    /// Returns `true` when the path left the shared set and a reconcile pass had
    /// deferred an entry for it, so the caller re-plans the folder.
    pub(super) fn finish(&self, key: &PathKey) -> bool {
        if self.pending.contains_key(key) {
            return false;
        }
        self.shared.finish(key)
    }
    /// The hot delay for `key` when it was applied within [`HOT_WINDOW`] of
    /// `now`; `None` for a cold path.
    pub(super) fn hot_delay(&self, key: &PathKey, now: Instant) -> Option<Duration> {
        self.heat
            .get(key)
            .filter(|h| now.duration_since(h.last_apply) < HOT_WINDOW)
            .map(|h| h.delay)
    }

    /// The class of a path already waiting as present, if any: it carries over
    /// to the next event without a fresh ledger probe.
    pub(super) fn pending_presence(&self, key: &PathKey) -> Option<SettleClass> {
        self.pending
            .get(key)
            .map(|p| p.class)
            .filter(|c| c.is_presence())
    }

    /// Queue `ev` under `class`: replaces any earlier pending event for the
    /// path, pushes its settle out to `now` plus the class delay, and clamps
    /// that to the ceiling from the run's first event. Returns the due instant.
    pub(super) fn queue(
        &mut self,
        key: PathKey,
        ev: WatchEvent,
        class: SettleClass,
        now: Instant,
    ) -> Instant {
        self.shared.insert(key.clone());
        self.enqueue(key, ev, class, now)
    }

    /// [`Self::queue`] for an event whose path holds what the engine itself
    /// last left there: it does not publish the path as a pending local change
    /// (a path already published stays published).
    pub(super) fn queue_unpublished(
        &mut self,
        key: PathKey,
        ev: WatchEvent,
        class: SettleClass,
        now: Instant,
    ) -> Instant {
        self.enqueue(key, ev, class, now)
    }

    fn enqueue(
        &mut self,
        key: PathKey,
        ev: WatchEvent,
        class: SettleClass,
        now: Instant,
    ) -> Instant {
        let first_seen = self.pending.get(&key).map_or(now, |p| p.first_seen);
        let due = (now + class.delay()).min(first_seen + SETTLE_CEILING);
        self.pending.insert(
            key,
            PendingEvent {
                ev,
                due,
                first_seen,
                class,
                attempts: 0,
            },
        );
        due
    }

    /// Put back an event whose apply found its file transiently unreadable;
    /// the caller has set its retry due and bumped `attempts`.
    pub(super) fn requeue(&mut self, key: PathKey, p: PendingEvent) {
        self.pending.insert(key, p);
    }

    /// Record that `key` was applied under `class`: an event within
    /// [`HOT_WINDOW`] is now hot, at [`HOT_DELAY_MIN`] after a cold or new
    /// apply and at double the previous hot delay (capped) after a hot one.
    pub(super) fn note_applied(&mut self, key: PathKey, class: SettleClass, now: Instant) {
        let delay = match class {
            SettleClass::Hot(d) => (d * 2).min(HOT_DELAY_MAX),
            SettleClass::Cold | SettleClass::NewPath | SettleClass::Disappearance => HOT_DELAY_MIN,
        };
        if self.heat.len() >= HEAT_CAP && !self.heat.contains_key(&key) {
            self.heat
                .retain(|_, h| now.duration_since(h.last_apply) < HOT_WINDOW);
            if self.heat.len() >= HEAT_CAP {
                self.heat.clear();
            }
        }
        self.heat.insert(
            key,
            Heat {
                last_apply: now,
                delay,
            },
        );
    }

    /// The earliest pending due instant, or `None` when nothing is pending.
    pub(super) fn next_due(&self) -> Option<Instant> {
        self.pending.values().map(|p| p.due).min()
    }

    /// Remove and return every event due at `fire`, in key order (a stable
    /// apply order); the rest stay pending.
    pub(super) fn take_due(&mut self, fire: Instant) -> Vec<(PathKey, PendingEvent)> {
        let mut keys: Vec<PathKey> = self
            .pending
            .iter()
            .filter(|(_, p)| p.due <= fire)
            .map(|(k, _)| k.clone())
            .collect();
        keys.sort();
        keys.into_iter()
            .filter_map(|k| self.pending.remove(&k).map(|p| (k, p)))
            .collect()
    }

    #[cfg(test)]
    fn heat_len(&self) -> usize {
        self.heat.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(rel: &str) -> PathKey {
        ("f".to_owned(), rel.to_owned())
    }

    fn modified(rel: &str) -> WatchEvent {
        WatchEvent::Modified {
            folder_id: "f".to_owned(),
            rel: rel.to_owned(),
        }
    }

    fn settle() -> Settle {
        Settle::new(Arc::default())
    }

    #[test]
    fn the_shared_mirror_holds_a_path_exactly_while_it_is_pending() {
        let shared = Arc::new(LocalPending::default());
        let mut s = Settle::new(shared.clone());
        let now = Instant::now();
        s.queue(key("a"), modified("a"), SettleClass::Cold, now);
        assert!(shared.is_pending("f", "a"), "queued: published");
        // Re-queued (a later event) it stays published.
        s.queue(key("a"), modified("a"), SettleClass::Cold, now);
        assert!(shared.is_pending("f", "a"));

        let (k, mut p) = s.take_due(now + SETTLE_DELAY).pop().expect("due");
        assert!(
            shared.is_pending("f", "a"),
            "taken but not yet finished: still published"
        );
        p.due = now + Duration::from_secs(2);
        p.attempts += 1;
        s.requeue(k.clone(), p);
        s.finish(&k);
        assert!(shared.is_pending("f", "a"), "a retry keeps it published");

        let (k, _) = s
            .take_due(now + Duration::from_secs(2))
            .pop()
            .expect("retry due");
        s.finish(&k);
        assert!(!shared.is_pending("f", "a"), "applied: cleared");
        assert!(shared.is_empty());
    }

    #[test]
    fn an_unpublished_event_is_applied_without_publishing_its_path() {
        let shared = Arc::new(LocalPending::default());
        let mut s = Settle::new(shared.clone());
        let now = Instant::now();
        s.queue_unpublished(key("a"), modified("a"), SettleClass::Cold, now);
        assert!(
            !shared.is_pending("f", "a"),
            "the engine's echo: unpublished"
        );

        let due = s.take_due(now + SETTLE_DELAY);
        assert_eq!(due.len(), 1, "still applied at its settle");
        let (k, _) = due.into_iter().next().expect("due");
        assert!(!s.finish(&k), "no deferred reconcile to re-plan");
    }

    #[test]
    fn an_unpublished_event_keeps_a_path_an_earlier_event_published() {
        let shared = Arc::new(LocalPending::default());
        let mut s = Settle::new(shared.clone());
        let now = Instant::now();
        s.queue(key("a"), modified("a"), SettleClass::Cold, now);
        s.queue_unpublished(key("a"), modified("a"), SettleClass::Cold, now);
        assert!(
            shared.is_pending("f", "a"),
            "the user's earlier event holds it"
        );
    }

    #[test]
    fn the_windows_are_strictly_ordered() {
        // A rename's create-half (new path, or a tracked target) must settle
        // before its remove-half; a hot wait is never shorter than a cold one;
        // the hot cap stays under the ceiling.
        assert!(DELETE_COALESCE_DELAY > NEW_PATH_SETTLE);
        assert!(DELETE_COALESCE_DELAY > SETTLE_DELAY);
        assert!(NEW_PATH_SETTLE > SETTLE_DELAY);
        assert!(HOT_DELAY_MIN >= SETTLE_DELAY);
        assert!(HOT_DELAY_MAX > HOT_DELAY_MIN);
        assert!(SETTLE_CEILING > HOT_DELAY_MAX);
    }

    #[test]
    fn each_class_waits_its_window_from_the_latest_event() {
        let mut s = settle();
        let now = Instant::now();
        assert_eq!(
            s.queue(key("a"), modified("a"), SettleClass::Cold, now),
            now + SETTLE_DELAY
        );
        assert_eq!(
            s.queue(key("b"), modified("b"), SettleClass::NewPath, now),
            now + NEW_PATH_SETTLE
        );
        assert_eq!(
            s.queue(key("c"), modified("c"), SettleClass::Disappearance, now),
            now + DELETE_COALESCE_DELAY
        );
        assert_eq!(
            s.queue(
                key("d"),
                modified("d"),
                SettleClass::Hot(Duration::from_secs(4)),
                now
            ),
            now + Duration::from_secs(4)
        );
        assert_eq!(s.next_due(), Some(now + SETTLE_DELAY));
    }

    #[test]
    fn a_path_is_hot_only_within_the_window_of_its_last_apply() {
        let mut s = settle();
        let t0 = Instant::now();
        assert_eq!(s.hot_delay(&key("a"), t0), None, "never applied: cold");

        s.note_applied(key("a"), SettleClass::Cold, t0);
        assert_eq!(
            s.hot_delay(&key("a"), t0 + Duration::from_secs(3)),
            Some(HOT_DELAY_MIN),
            "applied 3 s ago: hot at the first hot delay"
        );
        assert_eq!(
            s.hot_delay(&key("a"), t0 + HOT_WINDOW),
            None,
            "the window is exclusive: quiet for HOT_WINDOW is cold again"
        );
    }

    #[test]
    fn the_hot_delay_doubles_per_hot_apply_and_caps() {
        let mut s = settle();
        let mut t = Instant::now();
        s.note_applied(key("a"), SettleClass::Cold, t);
        let mut seen = Vec::new();
        for _ in 0..6 {
            t += Duration::from_secs(1);
            let d = s.hot_delay(&key("a"), t).expect("hot");
            seen.push(d.as_secs());
            s.note_applied(key("a"), SettleClass::Hot(d), t);
        }
        assert_eq!(seen, [1, 2, 4, 8, 10, 10]);

        // A cold apply after the window resets the ladder.
        t += HOT_WINDOW;
        assert_eq!(s.hot_delay(&key("a"), t), None);
        s.note_applied(key("a"), SettleClass::Cold, t);
        assert_eq!(
            s.hot_delay(&key("a"), t + Duration::from_secs(1)),
            Some(HOT_DELAY_MIN)
        );
    }

    #[test]
    fn later_events_push_the_settle_out_but_never_past_the_ceiling() {
        let mut s = settle();
        let t0 = Instant::now();
        let mut t = t0;
        let mut due = s.queue(key("a"), modified("a"), SettleClass::Cold, t);
        assert_eq!(due, t0 + SETTLE_DELAY);
        // A write every 500 ms: each one pushes the settle out by the window...
        for _ in 0..200 {
            t += Duration::from_millis(500);
            let next = s.queue(key("a"), modified("a"), SettleClass::Cold, t);
            assert!(next >= due, "the settle never moves earlier");
            assert!(
                next <= t0 + SETTLE_CEILING,
                "…but never past the ceiling from the first event"
            );
            due = next;
        }
        assert_eq!(
            due,
            t0 + SETTLE_CEILING,
            "100 s of writes: due at the ceiling"
        );
        assert_eq!(s.next_due(), Some(due));
    }

    #[test]
    fn a_pending_present_path_keeps_its_class_and_a_pending_delete_does_not() {
        let mut s = settle();
        let now = Instant::now();
        s.queue(key("a"), modified("a"), SettleClass::NewPath, now);
        assert_eq!(s.pending_presence(&key("a")), Some(SettleClass::NewPath));
        s.queue(key("a"), modified("a"), SettleClass::Disappearance, now);
        assert_eq!(
            s.pending_presence(&key("a")),
            None,
            "a path waiting as gone is re-classified when it is present again"
        );
        assert_eq!(s.pending_presence(&key("b")), None, "not pending");
    }

    #[test]
    fn take_due_returns_due_events_in_key_order_and_keeps_the_rest() {
        let mut s = settle();
        let now = Instant::now();
        s.queue(key("z"), modified("z"), SettleClass::Cold, now);
        s.queue(key("a"), modified("a"), SettleClass::Cold, now);
        s.queue(key("m"), modified("m"), SettleClass::NewPath, now);
        let due = s.take_due(now + SETTLE_DELAY);
        let keys: Vec<&str> = due.iter().map(|(k, _)| k.1.as_str()).collect();
        assert_eq!(keys, ["a", "z"]);
        assert_eq!(s.next_due(), Some(now + NEW_PATH_SETTLE), "m still pending");
        assert!(s.take_due(now).is_empty());
    }

    #[test]
    fn a_requeued_retry_keeps_its_run_and_class() {
        let mut s = settle();
        let t0 = Instant::now();
        s.queue(key("a"), modified("a"), SettleClass::NewPath, t0);
        let (k, mut p) = s.take_due(t0 + NEW_PATH_SETTLE).pop().expect("due");
        p.due = t0 + Duration::from_secs(3);
        p.attempts += 1;
        s.requeue(k, p);
        let (_, again) = s
            .take_due(t0 + Duration::from_secs(3))
            .pop()
            .expect("retry due");
        assert_eq!(again.first_seen, t0);
        assert_eq!(again.class, SettleClass::NewPath);
        assert_eq!(again.attempts, 1);
    }

    #[test]
    fn the_heat_map_stays_bounded() {
        let mut s = settle();
        let t0 = Instant::now();
        for i in 0..HEAT_CAP {
            s.note_applied(key(&format!("old/{i}")), SettleClass::Cold, t0);
        }
        assert_eq!(s.heat_len(), HEAT_CAP);
        // Past the cap with every entry stale: the stale ones go first.
        let later = t0 + HOT_WINDOW;
        s.note_applied(key("fresh"), SettleClass::Cold, later);
        assert_eq!(s.heat_len(), 1, "stale entries dropped, the new one kept");
        // Past the cap with every entry fresh: the map is cleared instead of
        // growing without bound (the insert that hit the cap survives alone).
        for i in 0..HEAT_CAP {
            s.note_applied(key(&format!("hot/{i}")), SettleClass::Cold, later);
            assert!(s.heat_len() <= HEAT_CAP);
        }
        assert_eq!(s.heat_len(), 1);
        s.note_applied(key("one-more"), SettleClass::Cold, later);
        assert_eq!(s.heat_len(), 2);
    }
}
