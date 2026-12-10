//! The push-event surface of `GET /api/events` (SSE).
//!
//! The daemon frames each event as `id: <n>\ndata: <json>\n\n` where the JSON
//! is an [`Event`] envelope. The first frame of every stream is a per-subscriber
//! [`EventKind::DaemonHello`] with no `id:` line; every later frame carries the
//! bus's monotonic `id`. A gap between consecutive ids (the hello's `head_id`
//! counts as the first) means events were dropped and the client must re-fetch
//! its baseline. `Last-Event-ID` is accepted but not replayed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use typeshare_annotation::typeshare;

use crate::UInt64;

/// Every event `type` the daemon emits. The serialized form is the wire string
/// a client subscribes by (`file:event`, ...); `as_str` returns the same
/// literal.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EventKind {
    /// First frame of every stream; payload `DaemonHello`.
    #[serde(rename = "daemon:hello")]
    DaemonHello,
    /// A folder or ignore mutation landed; payload is the full
    /// `ConfigResponse`.
    #[serde(rename = "config:changed")]
    ConfigChanged,
    /// The watcher state machine made a transition (pause, resume, a watch
    /// armed or fallen back, an unhealthy root); payload `FolderWatchStatus`.
    #[serde(rename = "folder:watch-status-changed")]
    FolderWatchStatusChanged,
    /// A local change was recorded; payload `FileEventInfo` (the live form
    /// omits `id`).
    #[serde(rename = "file:event")]
    FileEvent,
    /// A row entered the upload queue, or changed while waiting in it, and
    /// now waits to go (reads `pending` or `pending_delete`); payload
    /// `PendingUpload`.
    #[serde(rename = "upload:queued")]
    UploadQueued,
    /// A queued row is being sent (reads `uploading`); payload `PendingUpload`.
    #[serde(rename = "upload:started")]
    UploadStarted,
    /// An upload finished and its row settled (reads `synced`); payload
    /// `PendingUpload`.
    #[serde(rename = "upload:completed")]
    UploadCompleted,
    /// An upload attempt failed and is backing off (reads `error_upload`);
    /// payload `PendingUpload`.
    #[serde(rename = "upload:failed")]
    UploadFailed,
    /// A row left the upload queue without an upload finishing: a delete the
    /// relay recorded, an ignore, a peer's delete, a folder purge, a move to
    /// the download queue. Payload `PendingUpload` as the row was last listed.
    #[serde(rename = "upload:removed")]
    UploadRemoved,
    /// A fetch is in flight (reads `downloading`); payload `PendingDownload`.
    /// A re-attempt after a failure starts again with this event.
    #[serde(rename = "download:started")]
    DownloadStarted,
    /// A fetch was placed and its row settled (reads `synced`); payload
    /// `PendingDownload`.
    #[serde(rename = "download:completed")]
    DownloadCompleted,
    /// A fetch failed, or was halted after an earlier failure, and its row
    /// waits for its retry (reads `error_download`); payload `PendingDownload`.
    #[serde(rename = "download:failed")]
    DownloadFailed,
    /// A row left the download queue without a fetch being placed: a halted
    /// fetch (a first one, or a re-download a pause put back to `synced`), a
    /// superseded one, a peer's delete. Payload `PendingDownload` as the row
    /// was last listed.
    #[serde(rename = "download:removed")]
    DownloadRemoved,
    /// Either queue's depth changed; payload `QueueStats`. A client whose list
    /// length disagrees re-pulls that list.
    #[serde(rename = "queue:stats-changed")]
    QueueStatsChanged,
    /// Login, logout or credential invalidation; no payload. Always accompanied by
    /// a `relay:status-changed` carrying the new `authenticated` flag.
    #[serde(rename = "auth:changed")]
    AuthChanged,
    /// The interactive login reached its browser step: the authorization URL
    /// is known and the daemon is waiting for the redirect; payload
    /// `LoginStartedInfo`. A client may cancel with `POST /api/auth/login/cancel`.
    #[serde(rename = "auth:login-started")]
    AuthLoginStarted,
    /// The relay connection state moved; payload is the full
    /// `RelayStatusInfo`.
    #[serde(rename = "relay:status-changed")]
    RelayStatusChanged,
    /// Whether the daemon has sync work in hand changed; payload
    /// `SyncActivity`.
    #[serde(rename = "sync:activity-changed")]
    SyncActivityChanged,
}

impl EventKind {
    /// Every kind, for exhaustive host-side registration and tests.
    pub const ALL: [Self; 18] = [
        Self::DaemonHello,
        Self::ConfigChanged,
        Self::FolderWatchStatusChanged,
        Self::FileEvent,
        Self::UploadQueued,
        Self::UploadStarted,
        Self::UploadCompleted,
        Self::UploadFailed,
        Self::UploadRemoved,
        Self::DownloadStarted,
        Self::DownloadCompleted,
        Self::DownloadFailed,
        Self::DownloadRemoved,
        Self::QueueStatsChanged,
        Self::AuthChanged,
        Self::AuthLoginStarted,
        Self::RelayStatusChanged,
        Self::SyncActivityChanged,
    ];

    /// The wire literal (identical to the `serde` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DaemonHello => "daemon:hello",
            Self::ConfigChanged => "config:changed",
            Self::FolderWatchStatusChanged => "folder:watch-status-changed",
            Self::FileEvent => "file:event",
            Self::UploadQueued => "upload:queued",
            Self::UploadStarted => "upload:started",
            Self::UploadCompleted => "upload:completed",
            Self::UploadFailed => "upload:failed",
            Self::UploadRemoved => "upload:removed",
            Self::DownloadStarted => "download:started",
            Self::DownloadCompleted => "download:completed",
            Self::DownloadFailed => "download:failed",
            Self::DownloadRemoved => "download:removed",
            Self::QueueStatsChanged => "queue:stats-changed",
            Self::AuthChanged => "auth:changed",
            Self::AuthLoginStarted => "auth:login-started",
            Self::RelayStatusChanged => "relay:status-changed",
            Self::SyncActivityChanged => "sync:activity-changed",
        }
    }
}

/// The payload of the stream-opening `daemon:hello` event.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonHello {
    /// The daemon build version (`CARGO_PKG_VERSION`, the same value
    /// `GET /api/ping` reports). A GUI compares it with its own version.
    pub version: String,
    /// The last id the bus assigned when this subscriber attached; 0 on a bus
    /// that has published nothing. A GUI seeds its last-seen id from it and
    /// treats every later jump as a drop.
    pub head_id: UInt64,
}

/// The SSE envelope: `{"id":<u64>,"type":"<kind>","payload":<json>}`.
///
/// Rust-only (the payload is untyped here; each [`EventKind`] documents its
/// payload type). `id` is absent on the per-subscriber hello frame; `payload`
/// is omitted when null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// The bus's monotonic id; `None` only on [`EventKind::DaemonHello`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    /// The event kind, serialized under the wire key `type`.
    #[serde(rename = "type")]
    pub kind: EventKind,
    /// The kind-specific payload; omitted when null.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub payload: Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_str_matches_the_serde_rename_for_every_kind() {
        for kind in EventKind::ALL {
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, Value::String(kind.as_str().to_owned()), "{kind:?}");
            let back: EventKind = serde_json::from_value(json).unwrap();
            assert_eq!(back, kind);
        }
    }

    #[test]
    fn envelope_omits_absent_id_and_null_payload() {
        let hello = Event {
            id: None,
            kind: EventKind::DaemonHello,
            payload: serde_json::to_value(DaemonHello {
                version: "1.2.3".to_owned(),
                head_id: 41,
            })
            .unwrap(),
        };
        // The payload is a `Value`, whose map sorts its keys.
        assert_eq!(
            serde_json::to_string(&hello).unwrap(),
            r#"{"type":"daemon:hello","payload":{"head_id":41,"version":"1.2.3"}}"#
        );
        let bare = Event {
            id: Some(7),
            kind: EventKind::AuthChanged,
            payload: Value::Null,
        };
        assert_eq!(
            serde_json::to_string(&bare).unwrap(),
            r#"{"id":7,"type":"auth:changed"}"#
        );
    }
}
