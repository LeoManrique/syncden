//! The activity feed: the live `file:event` payload and the durable ring
//! (`/api/events/recent`, `/api/events/clear`).

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::{Int64, UInt64};

/// The `event_type` vocabulary carried by `FileEventInfo` and
/// `PendingUpload`. The wire literal is the lower-case variant name, the same
/// one the daemon stores and announces to the relay.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileEventType {
    Created,
    Modified,
    Deleted,
    Renamed,
}

impl FileEventType {
    /// Every type, for exhaustive vocabulary tests.
    pub const ALL: [Self; 4] = [Self::Created, Self::Modified, Self::Deleted, Self::Renamed];

    /// The wire literal (identical to the `serde` `lowercase` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
        }
    }

    /// Parse a wire literal; `None` for anything outside the vocabulary.
    #[must_use]
    pub fn parse(literal: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == literal)
    }
}

/// One file activity event. Both the live `file:event` payload and a
/// `GET /api/events/recent` row: the live form has no `id` (the durable ring
/// assigns it when the row is persisted, off the watcher hot path).
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEventInfo {
    /// The ring row id; absent on the live event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<UInt64>,
    pub event_id: String,
    pub relative_path: String,
    /// The previous path of a rename; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub sync_folder: String,
    pub event_type: FileEventType,
    pub file_size: Int64,
    pub is_directory: bool,
    /// The originating peer of a remote-applied change; absent for a local one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_device: Option<String>,
    /// `RFC3339Nano` UTC.
    pub created_at: String,
}

/// `GET /api/events/recent[?limit=N]` body, newest first.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecentEventsResponse {
    pub events: Vec<FileEventInfo>,
}

/// The default (and floor) `?limit` of `/api/events/recent` when the query is
/// absent or non-positive; the ceiling is
/// [`crate::client_policy::ACTIVITY_RETENTION`], one folder's whole history.
pub const DEFAULT_RECENT_LIMIT: i64 = 50;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_event_omits_id_and_empty_optionals() {
        let live = FileEventInfo {
            id: None,
            event_id: "e1".to_owned(),
            relative_path: "a.txt".to_owned(),
            old_path: None,
            sync_folder: "docs".to_owned(),
            event_type: FileEventType::Created,
            file_size: 3,
            is_directory: false,
            from_device: None,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let json = serde_json::to_string(&live).unwrap();
        for absent in ["\"id\"", "old_path", "from_device"] {
            assert!(!json.contains(absent), "{json}");
        }
        assert!(json.contains(r#""is_directory":false"#), "{json}");
        assert!(json.contains(r#""event_type":"created""#), "{json}");
    }

    #[test]
    fn every_event_type_round_trips_through_serde_and_as_str() {
        for event_type in FileEventType::ALL {
            let json = serde_json::to_string(&event_type).unwrap();
            assert_eq!(json, format!("\"{}\"", event_type.as_str()));
            assert_eq!(FileEventType::parse(event_type.as_str()), Some(event_type));
            let back: FileEventType = serde_json::from_str(&json).unwrap();
            assert_eq!(back, event_type);
        }
        assert_eq!(FileEventType::parse("uploaded"), None);
    }
}
