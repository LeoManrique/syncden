//! Boot, diagnostics and generic reply shapes (`/api/ping`, `/api/diagnostics`,
//! and the `{"ok":true}` and `{"error":"..."}` bodies every route shares).

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::{Int64, UInt64};

/// `GET /api/ping` body. `version` is the daemon build (`CARGO_PKG_VERSION`);
/// a GUI compares it with its own version before adopting a running daemon,
/// and retires a mismatched one.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PingResponse {
    pub ok: bool,
    pub version: String,
}

/// `GET /api/diagnostics` body: runtime counters for humans and support
/// tooling. Not consumed by the GUIs.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiagnosticsResponse {
    pub version: String,
    pub uptime_seconds: Int64,
    /// Live `GET /api/events` subscribers.
    pub subscribers: Int64,
    /// Events dropped across all subscribers (drop-on-full buffers).
    pub events_dropped: UInt64,
    pub pending_uploads: Int64,
    /// Rows in the durable `file_events` ring across every folder (each
    /// folder bounded by `ACTIVITY_RETENTION`).
    #[serde(default)]
    pub activity_rows: Int64,
    pub relay_connected: bool,
    /// The daemon log file path, when file logging is active. Absent when the
    /// daemon could not open a log file and writes to stderr alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_file: Option<String>,
}

/// The bare-success body of every void mutation: `{"ok":true}`.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OkResponse {
    pub ok: bool,
}

impl OkResponse {
    /// The one value the daemon ever sends.
    pub const OK: Self = Self { ok: true };
}

/// The body of every non-2xx reply: `{"error":"<message>"}`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_response_renders_the_contract_body() {
        assert_eq!(
            serde_json::to_string(&OkResponse::OK).unwrap(),
            r#"{"ok":true}"#
        );
    }

    #[test]
    fn diagnostics_omits_absent_log_file() {
        let body = serde_json::to_string(&DiagnosticsResponse::default()).unwrap();
        assert!(!body.contains("log_file"), "{body}");
    }
}
