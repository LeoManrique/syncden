//! The in-process event bus behind `GET /api/events`: monotonic ids and
//! drop-on-full fan-out, so the publisher never blocks and a slow subscriber
//! only misses events (counted in its `dropped` counter).

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::Value;
pub use syncden_ipc_contract::events::{Event, EventKind};
use tokio::sync::mpsc;

/// The per-subscriber send half held by the bus: the bounded channel + that
/// subscriber's drop counter.
struct Subscriber {
    id: u64,
    tx: mpsc::Sender<Arc<Event>>,
    dropped: Arc<AtomicU64>,
    /// A daemon-internal reader (the relay status publisher pairing
    /// `auth:changed`), excluded from the client-facing diagnostics counts.
    internal: bool,
    /// The kinds this reader takes; `None` means every kind.
    only: Option<&'static [EventKind]>,
}

/// The mutable bus state behind the lock.
#[derive(Default)]
struct BusInner {
    next_event_id: u64,
    next_sub_id: u64,
    subscribers: Vec<Subscriber>,
}

/// The shared event bus. Cheap to clone (`Arc`); held by the engine (publisher)
/// and the IPC layer (SSE subscriber + diagnostics reader).
#[derive(Default)]
pub struct EventBus {
    inner: Mutex<BusInner>,
}

/// The capacity of each subscriber's buffer. A full buffer drops the newest
/// event (the publisher never blocks).
const SUBSCRIBER_BUFFER: usize = 256;

impl EventBus {
    /// A fresh empty bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Lock the inner state, recovering a poisoned guard (no panic).
    fn lock(&self) -> std::sync::MutexGuard<'_, BusInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Publish an event: assign the next monotonic id, then fan it out to every
    /// subscriber non-blocking (a full buffer increments that subscriber's
    /// `dropped` counter). Returns the assigned id. A payload that fails to
    /// serialize is logged and the event goes out without one.
    pub fn publish(&self, kind: EventKind, payload: impl Serialize) -> u64 {
        let payload = serde_json::to_value(payload).unwrap_or_else(|e| {
            tracing::warn!(kind = kind.as_str(), error = %e, "event payload failed to serialize");
            Value::Null
        });
        let event = {
            let mut inner = self.lock();
            inner.next_event_id += 1;
            let id = inner.next_event_id;
            let event = Arc::new(Event {
                id: Some(id),
                kind,
                payload,
            });
            // `try_send` never blocks, so fanning out under the lock is safe.
            for sub in &inner.subscribers {
                if sub.only.is_some_and(|only| !only.contains(&kind)) {
                    continue;
                }
                if sub.tx.try_send(Arc::clone(&event)).is_err() {
                    sub.dropped.fetch_add(1, Ordering::Relaxed);
                    if sub.internal {
                        // Internal readers are not counted in diagnostics.
                        tracing::warn!(
                            kind = kind.as_str(),
                            "internal event reader overflowed; dropped"
                        );
                    }
                }
            }
            event
        };
        event.id.unwrap_or_default()
    }

    /// The last id the bus assigned (0 before the first publish).
    #[must_use]
    pub fn head_id(&self) -> u64 {
        self.lock().next_event_id
    }

    /// Register a new subscriber, returning the streaming [`Subscription`]. The
    /// SSE route drains it; dropping it unsubscribes.
    #[must_use]
    pub fn subscribe(self: &Arc<Self>) -> Subscription {
        self.subscribe_with(false, None)
    }

    /// A daemon-internal subscription narrowed to `kinds`: delivered like any
    /// other, but excluded from [`Self::subscriber_count`] and
    /// [`Self::total_dropped`], which report the client-facing
    /// `GET /api/events` readers only (an overflow is logged instead).
    #[must_use]
    pub fn subscribe_internal(self: &Arc<Self>, kinds: &'static [EventKind]) -> Subscription {
        self.subscribe_with(true, Some(kinds))
    }

    fn subscribe_with(
        self: &Arc<Self>,
        internal: bool,
        only: Option<&'static [EventKind]>,
    ) -> Subscription {
        let (tx, rx) = mpsc::channel(SUBSCRIBER_BUFFER);
        // Stamp the head and attach under the publish lock, so no event lands
        // between them.
        let (sub_id, head_id) = {
            let mut inner = self.lock();
            inner.next_sub_id += 1;
            let id = inner.next_sub_id;
            inner.subscribers.push(Subscriber {
                id,
                tx,
                dropped: Arc::new(AtomicU64::new(0)),
                internal,
                only,
            });
            (id, inner.next_event_id)
        };
        Subscription {
            sub_id,
            rx,
            bus: Arc::clone(self),
            head_id,
        }
    }

    /// Remove a subscriber by id (called from [`Subscription`]'s `Drop`).
    fn unsubscribe(&self, sub_id: u64) {
        let mut inner = self.lock();
        inner.subscribers.retain(|s| s.id != sub_id);
    }

    /// The current subscriber count (`diagnostics.subscribers`).
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.lock()
            .subscribers
            .iter()
            .filter(|s| !s.internal)
            .count()
    }

    /// The total dropped-event count across all current subscribers
    /// (`diagnostics.events_dropped`).
    #[must_use]
    pub fn total_dropped(&self) -> u64 {
        self.lock()
            .subscribers
            .iter()
            .filter(|s| !s.internal)
            .map(|s| s.dropped.load(Ordering::Relaxed))
            .sum()
    }
}

/// A live subscription to the [`EventBus`]. The SSE handler awaits [`recv`] and
/// frames each event; dropping the subscription unsubscribes from the bus.
///
/// [`recv`]: Subscription::recv
pub struct Subscription {
    sub_id: u64,
    rx: mpsc::Receiver<Arc<Event>>,
    bus: Arc<EventBus>,
    head_id: u64,
}

impl Subscription {
    /// Await the next event, or `None` once the bus is gone.
    pub async fn recv(&mut self) -> Option<Arc<Event>> {
        self.rx.recv().await
    }

    /// The bus head (the last assigned id) the instant this subscription
    /// attached; 0 on a bus that has published nothing. The first event
    /// [`recv`](Self::recv) yields is `head_id + 1` unless it was dropped.
    #[must_use]
    pub fn head_id(&self) -> u64 {
        self.head_id
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.bus.unsubscribe(self.sub_id);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn publish_assigns_monotonic_ids_and_delivers() {
        let bus = Arc::new(EventBus::new());
        let mut sub = bus.subscribe();
        let id1 = bus.publish(EventKind::FileEvent, json!({"path": "a.txt"}));
        let id2 = bus.publish(EventKind::AuthChanged, ());
        assert_eq!(id1, 1);
        assert_eq!(id2, 2);
        let e1 = sub.recv().await.unwrap();
        assert_eq!(e1.id, Some(1));
        assert_eq!(e1.kind, EventKind::FileEvent);
        let e2 = sub.recv().await.unwrap();
        assert_eq!(e2.id, Some(2));
        assert!(e2.payload.is_null(), "a unit payload serializes to null");
    }

    /// The subscription's head is the last id assigned before it attached, so
    /// the next published event is `head_id + 1`.
    #[tokio::test]
    async fn subscribe_stamps_the_head_and_the_next_event_is_head_plus_one() {
        let bus = Arc::new(EventBus::new());
        assert_eq!(bus.subscribe().head_id(), 0, "a fresh bus has no head");
        bus.publish(EventKind::FileEvent, json!({"path": "a.txt"}));
        bus.publish(EventKind::FileEvent, json!({"path": "b.txt"}));
        let mut sub = bus.subscribe();
        assert_eq!(sub.head_id(), 2);
        let next = bus.publish(EventKind::AuthChanged, ());
        assert_eq!(next, sub.head_id() + 1);
        assert_eq!(sub.recv().await.unwrap().id, Some(3));
    }

    /// The head is stamped atomically with the attach, even under a publisher
    /// on another thread.
    #[tokio::test]
    async fn the_head_is_stamped_atomically_with_the_attach_under_a_live_publisher() {
        let bus = Arc::new(EventBus::new());
        let stop = Arc::new(AtomicBool::new(false));
        let publisher = {
            let (bus, stop) = (Arc::clone(&bus), Arc::clone(&stop));
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    bus.publish(EventKind::FileEvent, ());
                }
            })
        };
        for _ in 0..1_000 {
            let mut sub = bus.subscribe();
            let head = sub.head_id();
            assert_eq!(sub.recv().await.unwrap().id, Some(head + 1));
        }
        stop.store(true, Ordering::Relaxed);
        publisher.join().unwrap();
    }

    /// An internal reader receives everything but is invisible to the
    /// client-facing counts (`GET /api/diagnostics` reports readers of the
    /// stream, not the daemon's own).
    #[tokio::test]
    async fn internal_subscriber_is_delivered_but_not_counted() {
        let bus = Arc::new(EventBus::new());
        let mut internal = bus.subscribe_internal(&[EventKind::AuthChanged]);
        assert_eq!(bus.subscriber_count(), 0);
        let _client = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        bus.publish(EventKind::FileEvent, ());
        bus.publish(EventKind::AuthChanged, ());
        let got = internal.recv().await.unwrap();
        assert_eq!(
            got.kind,
            EventKind::AuthChanged,
            "the internal reader sees only its kinds"
        );
        // The client holds both events, so a further burst overflows it by 5;
        // the internal reader filters the burst out.
        for _ in 0..(SUBSCRIBER_BUFFER + 3) {
            bus.publish(EventKind::FileEvent, ());
        }
        assert_eq!(
            bus.total_dropped(),
            5,
            "only the client's overflow counts; the internal reader's does not"
        );
    }

    #[tokio::test]
    async fn full_buffer_drops_newest_and_counts() {
        let bus = Arc::new(EventBus::new());
        let _sub = bus.subscribe();
        // Fill the buffer past capacity without draining.
        for _ in 0..(SUBSCRIBER_BUFFER + 5) {
            bus.publish(EventKind::FileEvent, ());
        }
        assert_eq!(bus.total_dropped(), 5, "exactly the overflow is dropped");
    }

    #[tokio::test]
    async fn drop_unsubscribes() {
        let bus = Arc::new(EventBus::new());
        let sub = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        drop(sub);
        assert_eq!(bus.subscriber_count(), 0);
    }
}
