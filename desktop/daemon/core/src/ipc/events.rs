//! The activity-feed routes: `GET /api/events/recent` and
//! `POST /api/events/clear` over the durable ring of `file_events` rows, kept
//! per folder, and `GET /api/events`, the live SSE stream of bus events.
//! `Last-Event-ID` is ignored: the recent ring covers the gap on reconnect.

use std::convert::Infallible;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::stream::{Stream, StreamExt as _};
use serde::Deserialize;
use syncden_ipc_contract::activity::{DEFAULT_RECENT_LIMIT, FileEventInfo, RecentEventsResponse};
use syncden_ipc_contract::client_policy::{ACTIVITY_RETENTION, SSE_KEEPALIVE_INTERVAL};
use syncden_ipc_contract::control::OkResponse;
use syncden_ipc_contract::events::{DaemonHello, Event, EventKind};

use crate::db::file_events::FileEventRow;
use crate::db::time::nanos_to_wire;
use crate::events::Subscription;
use crate::ipc::response::ApiError;
use crate::ipc::{AppState, non_empty};
use crate::shutdown::Shutdown;

/// `?limit=N` and `?folder=<id>` for `GET /api/events/recent`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct RecentQuery {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    folder: Option<String>,
}

/// `?folder=<id>` for `POST /api/events/clear`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ClearQuery {
    #[serde(default)]
    folder: Option<String>,
}

/// An absent or empty `?folder=` means every folder, as on the other
/// folder-scoped routes.
fn folder_filter(folder: Option<String>) -> Option<String> {
    folder.filter(|f| !f.is_empty())
}

impl RecentQuery {
    /// The rows to serve: the default for an absent or non-positive `?limit`,
    /// never more than the ring retains of one folder.
    fn effective_limit(&self) -> i64 {
        self.limit
            .filter(|&l| l > 0)
            .unwrap_or(DEFAULT_RECENT_LIMIT)
            .min(ACTIVITY_RETENTION)
    }
}

/// `GET /api/events/recent`: the persisted ring, newest first, of every folder
/// or one. A 500 on a DB failure.
pub(crate) async fn recent(
    State(state): State<AppState>,
    Query(query): Query<RecentQuery>,
) -> Result<Json<RecentEventsResponse>, ApiError> {
    let limit = query.effective_limit();
    let db = state
        .db()
        .ok_or_else(|| ApiError::internal("database unavailable"))?;
    let rows = db
        .recent_events(limit, folder_filter(query.folder))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(RecentEventsResponse {
        events: rows.into_iter().map(project_event).collect(),
    }))
}

/// `POST /api/events/clear`: empty the ring, or only one folder's rows. A 500
/// on a DB failure.
pub(crate) async fn clear(
    State(state): State<AppState>,
    Query(query): Query<ClearQuery>,
) -> Result<Json<OkResponse>, ApiError> {
    let db = state
        .db()
        .ok_or_else(|| ApiError::internal("database unavailable"))?;
    db.clear_events(folder_filter(query.folder))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(OkResponse::OK))
}

/// `GET /api/events`: the SSE stream. Sends a `: ok` comment, the hello frame
/// with the daemon version and the bus head, then each bus event with its id,
/// and `: keep-alive` after every [`SSE_KEEPALIVE_INTERVAL`] of silence. It ends
/// on a client disconnect or on shutdown, so a stop never waits on an open stream.
pub(crate) async fn stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let subscription = state.bus().subscribe();
    let hello = hello_frame(state.version, subscription.head_id());
    // The hello frame carries no id.
    let preamble = futures_util::stream::iter([
        Ok(SseEvent::default().comment("ok")),
        Ok(SseEvent::default().data(hello)),
    ]);
    let events = event_stream(subscription, Arc::clone(state.shutdown()));
    Sse::new(preamble.chain(events)).keep_alive(
        KeepAlive::new()
            .interval(SSE_KEEPALIVE_INTERVAL)
            .text("keep-alive"),
    )
}

/// The live half of the stream: each published event framed with its id and
/// JSON data, ending when the subscription does or when shutdown is requested.
/// The per-iteration shutdown arm relies on the signal being level-triggered.
fn event_stream(
    subscription: Subscription,
    shutdown: Arc<Shutdown>,
) -> impl Stream<Item = Result<SseEvent, Infallible>> {
    futures_util::stream::unfold((subscription, shutdown), |(mut sub, shutdown)| async move {
        let event = tokio::select! {
            biased;
            () = shutdown.cancelled() => None,
            event = sub.recv() => event,
        }?;
        let mut frame = SseEvent::default().data(event_json(&event));
        if let Some(id) = event.id {
            frame = frame.id(id.to_string());
        }
        Some((Ok(frame), (sub, shutdown)))
    })
}

/// The JSON of one bus event's envelope: what a client receives, whether as an
/// SSE `data:` line or through an embedded host's event feed.
pub(crate) fn event_json(event: &Event) -> String {
    serde_json::to_string(event).unwrap_or_default()
}

/// The JSON of the stream-opening hello envelope: this daemon build and the
/// bus head the subscriber attached at.
pub(crate) fn hello_frame(version: &str, head_id: u64) -> String {
    let hello = Event {
        id: None,
        kind: EventKind::DaemonHello,
        payload: serde_json::to_value(DaemonHello {
            version: version.to_owned(),
            head_id,
        })
        .unwrap_or_default(),
    };
    serde_json::to_string(&hello).unwrap_or_default()
}

/// Project a [`FileEventRow`] into the wire DTO (empty values absent).
fn project_event(row: FileEventRow) -> FileEventInfo {
    FileEventInfo {
        id: Some(u64::try_from(row.id).unwrap_or(0)),
        event_id: row.event_id,
        relative_path: row.relative_path,
        old_path: non_empty(row.old_path),
        sync_folder: row.sync_folder,
        event_type: row.event_type,
        file_size: row.file_size,
        is_directory: row.is_directory,
        from_device: non_empty(row.from_device),
        created_at: nanos_to_wire(row.created_at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{EventBus, EventKind as BusEventKind};
    use crate::shutdown::Trigger;

    #[test]
    fn recent_limit_has_a_default_floor_and_the_retention_ceiling() {
        let limit = |l: Option<i64>| {
            RecentQuery {
                limit: l,
                folder: None,
            }
            .effective_limit()
        };
        assert_eq!(limit(None), DEFAULT_RECENT_LIMIT);
        assert_eq!(limit(Some(0)), DEFAULT_RECENT_LIMIT);
        assert_eq!(limit(Some(-5)), DEFAULT_RECENT_LIMIT);
        assert_eq!(limit(Some(7)), 7);
        assert_eq!(limit(Some(ACTIVITY_RETENTION)), ACTIVITY_RETENTION);
        assert_eq!(limit(Some(ACTIVITY_RETENTION * 10)), ACTIVITY_RETENTION);
    }

    #[test]
    fn an_absent_or_empty_folder_means_every_folder() {
        assert_eq!(folder_filter(None), None);
        assert_eq!(folder_filter(Some(String::new())), None);
        assert_eq!(
            folder_filter(Some("docs".to_owned())),
            Some("docs".to_owned())
        );
    }

    #[test]
    fn hello_frame_carries_the_version_and_the_head_and_no_id() {
        let frame = hello_frame("1.2.3", 41);
        // The payload is a `Value`, whose map sorts its keys.
        assert_eq!(
            frame,
            r#"{"type":"daemon:hello","payload":{"head_id":41,"version":"1.2.3"}}"#
        );
        let parsed: Event = serde_json::from_str(&frame).unwrap();
        assert_eq!(parsed.kind, EventKind::DaemonHello);
        assert_eq!(
            parsed.id, None,
            "the head goes in the payload, never on the id line"
        );
        let hello: DaemonHello = serde_json::from_value(parsed.payload).unwrap();
        assert_eq!(hello.head_id, 41);
    }

    /// Shutdown fires while no `recv()` is pending, between one frame and the
    /// next await, and the body still ends.
    #[tokio::test]
    async fn shutdown_between_two_frames_ends_the_body() {
        let bus = Arc::new(EventBus::new());
        let shutdown = Arc::new(Shutdown::new());
        let mut stream = Box::pin(event_stream(bus.subscribe(), Arc::clone(&shutdown)));

        bus.publish(BusEventKind::FileEvent, ());
        assert!(
            stream.next().await.is_some(),
            "the first published event is framed"
        );

        // No `recv()` is pending at this instant: the unfold is between two
        // iterations, with its next arm not yet created.
        shutdown.request(Trigger::Host);
        assert!(
            stream.next().await.is_none(),
            "the body ends on the arm created AFTER the signal fired"
        );
    }

    /// A stream opened after shutdown was requested still answers, but its
    /// live half ends at once.
    #[tokio::test]
    async fn a_stream_opened_after_shutdown_ends_at_once() {
        let bus = Arc::new(EventBus::new());
        let shutdown = Arc::new(Shutdown::new());
        shutdown.request(Trigger::Route);
        let mut stream = Box::pin(event_stream(bus.subscribe(), shutdown));
        // Publishing first proves the end is the shutdown arm winning under
        // `biased`, not an empty bus.
        bus.publish(BusEventKind::FileEvent, ());
        assert!(stream.next().await.is_none());
    }

    /// The ordinary end: a client that disconnects drops the subscription and
    /// the body ends without any shutdown involved.
    #[tokio::test]
    async fn a_live_stream_frames_events_until_the_bus_subscriber_is_gone() {
        let bus = Arc::new(EventBus::new());
        let shutdown = Arc::new(Shutdown::new());
        let mut stream = Box::pin(event_stream(bus.subscribe(), shutdown));
        bus.publish(BusEventKind::FileEvent, ());
        assert!(stream.next().await.is_some());
        assert_eq!(bus.subscriber_count(), 1, "the stream holds the subscriber");
        drop(stream);
        assert_eq!(bus.subscriber_count(), 0, "dropping it unsubscribes");
    }
}
