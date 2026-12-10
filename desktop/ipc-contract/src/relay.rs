//! Relay connection state and the account's devices (`/api/relay`,
//! `/api/account/devices`).

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::Int64;

/// The vocabulary of [`RelayStatusInfo::status`].
pub mod relay_status {
    /// Not connected (boot default, or after logout).
    pub const DISCONNECTED: &str = "disconnected";
    /// A connection attempt is in flight (no poll confirmed yet).
    pub const CONNECTING: &str = "connecting";
    /// The last poll or register succeeded.
    pub const CONNECTED: &str = "connected";
    /// The last poll failed with a retryable error; see `offline_reason`.
    pub const OFFLINE: &str = "offline";
    /// The last poll failed with a terminal error; see `error`.
    pub const ERROR: &str = "error";
    /// Unauthenticated, pinned regardless of the observed state.
    pub const NEEDS_LOGIN: &str = "needs_login";
}

/// The vocabulary of [`RelayStatusInfo::offline_reason`].
pub mod offline_reason {
    /// A transport failure: the daemon cannot reach the relay at all.
    pub const NETWORK: &str = "network";
    /// The relay answered with a retryable status (429 or 5xx).
    pub const SERVER: &str = "server";
}

/// The vocabulary of [`RelayErrorInfo::code`].
pub mod relay_error_code {
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const DEVICE_LIMIT_EXCEEDED: &str = "device_limit_exceeded";
    pub const PROTOCOL: &str = "protocol";
}

/// The structured terminal relay error, present only under the `error`
/// status. `code` is a stable machine token the GUI maps to copy; `message` is
/// a concise human sentence; `detail` is the raw underlying error, for
/// diagnostics only.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RelayErrorInfo {
    pub code: String,
    pub message: String,
    pub detail: String,
}

/// `GET /api/relay` body, and the payload of `relay:status-changed`.
/// The connectivity detail is emitted only under its status:
/// `offline_reason` and `offline_since` under `offline`, `error` under `error`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RelayStatusInfo {
    /// One of the `relay_status` values.
    pub status: String,
    pub device_id: String,
    pub relay_url: String,
    /// `RFC3339Nano` UTC of the last successful poll; absent until one succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync: Option<String>,
    /// One of the `offline_reason` values; present only under `offline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_reason: Option<String>,
    /// `RFC3339Nano` UTC of the offline transition; present only under `offline`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_since: Option<String>,
    /// Present only under `error`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RelayErrorInfo>,
    pub peer_count: Int64,
    pub authenticated: bool,
    /// The largest file the relay takes from this account, in bytes, as its
    /// last poll answer published it; `0` is no limit. Absent until a poll has
    /// carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_file_size: Option<Int64>,
    /// Whether another plan would let a larger file through, so a client offers
    /// an upgrade for a file over `max_file_size` only when one would help.
    pub upgrade_raises_max_file_size: bool,
    /// Absent when unauthenticated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_email: Option<String>,
    /// Absent when unauthenticated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
}

/// One device on the account, in `GET /api/account/devices`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccountDevice {
    pub device_id: String,
    /// Absent for a device that never reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// The device's `GOOS` token (`darwin`, `windows`, `linux`, `android`, `ios`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    /// The device's `GOARCH` token (`arm64`, `amd64`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    /// Whether the relay heard from the device within its online window.
    pub online: bool,
    /// RFC3339 UTC.
    pub last_seen: String,
    /// The folders the device syncs, sorted; empty for a device with none.
    pub folder_ids: Vec<String>,
    /// Whether this is the device the daemon runs on.
    pub this_device: bool,
}

/// `GET /api/account/devices` body: every device on the account, with or
/// without folders. This device comes first, then the others from the most
/// recently seen.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccountDevicesResponse {
    pub this_device_id: String,
    pub devices: Vec<AccountDevice>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_status_omits_every_absent_optional() {
        let json = serde_json::to_string(&RelayStatusInfo::default()).unwrap();
        for absent in [
            "last_sync",
            "offline_reason",
            "offline_since",
            "\"error\"",
            "user_email",
            "user_name",
        ] {
            assert!(!json.contains(absent), "{json}");
        }
        assert!(
            !json.contains("managed"),
            "no managed flag on the wire: {json}"
        );
        assert!(
            !json.contains("enabled"),
            "no enable toggle on the wire: {json}"
        );
    }
}
