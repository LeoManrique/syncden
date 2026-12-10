//! Every IPC route path, plus the builders for the parameterized ones. The
//! `ipc-contract-constants` bin exports the constants to the Swift and Kotlin
//! clients; a constant added here without a table entry fails that bin's
//! tests. The `*_PATTERN` constants are the axum route templates; the
//! functions build concrete, percent-encoded request paths and are not
//! generated.

/// `GET`: liveness and the daemon build version ([`crate::control::PingResponse`]).
pub const PING: &str = "/api/ping";
/// `GET`: non-contractual runtime counters ([`crate::control::DiagnosticsResponse`]).
pub const DIAGNOSTICS: &str = "/api/diagnostics";
/// `POST`: graceful daemon stop. Sent by a GUI's launch-time retire of a
/// daemon from another build and by the macOS installer; no GUI action stops
/// the daemon.
pub const SHUTDOWN: &str = "/api/shutdown";

/// `GET`: folders and the global ignore list ([`crate::folders::ConfigResponse`]).
pub const CONFIG: &str = "/api/config";
/// `PUT`: replace the global or a folder's ignore list ([`crate::folders::IgnoreListRequest`]).
pub const CONFIG_IGNORE: &str = "/api/config/ignore";
/// `GET`: the folder list; `POST`: add a folder ([`crate::folders::AddFolderRequest`]).
pub const FOLDERS: &str = "/api/folders";
/// `GET`: every folder's watch status ([`crate::folders::FolderWatchStatusesResponse`]).
pub const FOLDER_STATUSES: &str = "/api/folders/statuses";
/// `PATCH`/`DELETE /api/folders/{id}`: the axum template; build a concrete
/// path with [`folder_by_id`].
pub const FOLDER_BY_ID_PATTERN: &str = "/api/folders/{id}";
/// `/api/folders/{id}/{action}`: the axum template for the per-folder actions;
/// build a concrete path with [`folder_action`].
pub const FOLDER_ACTION_PATTERN: &str = "/api/folders/{id}/{action}";

/// `GET`: the tracked-file ledger ([`crate::files::FilesResponse`]).
pub const FILES: &str = "/api/files";
/// `GET`: the confirmed-on-relay mirror ([`crate::files::RemoteFilesResponse`]).
/// `DELETE`: remove one file from the sync set on every device
/// ([`crate::files::DeleteRemoteFileRequest`]): the local copy goes to the
/// trash and the tombstone reaches the peers through the normal announce.
pub const FILES_REMOTE: &str = "/api/files/remote";
/// `GET`: aggregate sync stats ([`crate::files::StatsResponse`]).
pub const STATS: &str = "/api/stats";
/// `GET`: every queued upload ([`crate::queue::PendingUploadsResponse`]).
pub const UPLOADS_PENDING: &str = "/api/uploads/pending";
/// `GET`: every in-flight or failed download
/// ([`crate::queue::PendingDownloadsResponse`]).
pub const DOWNLOADS_PENDING: &str = "/api/downloads/pending";

/// `GET`: whether the daemon has sync work in hand
/// ([`crate::sync_activity::SyncActivity`]).
pub const SYNC_ACTIVITY: &str = "/api/sync/activity";

/// `GET`: the live SSE stream ([`crate::events`]).
pub const EVENTS: &str = "/api/events";
/// `GET`: the durable recent-events ring, every folder's rows or one's
/// ([`QUERY_FOLDER`]) ([`crate::activity::RecentEventsResponse`]).
pub const EVENTS_RECENT: &str = "/api/events/recent";
/// `POST`: empty the ring, or only one folder's rows ([`QUERY_FOLDER`]).
pub const EVENTS_CLEAR: &str = "/api/events/clear";

/// `GET`: auth status ([`crate::auth::AuthStatusInfo`]).
pub const AUTH: &str = "/api/auth";
/// `POST`: the interactive OAuth login ([`crate::auth::LoginResponse`]); a
/// long-blocking call bounded by [`crate::auth::LOGIN_FLOW_TIMEOUT`].
pub const AUTH_LOGIN: &str = "/api/auth/login";
/// `POST`: cancel the in-flight login: the blocking [`AUTH_LOGIN`] call
/// returns `cancelled: true` and its loopback listener closes. Always `200`
/// ([`crate::control::OkResponse`]); a no-op when nothing is in flight.
pub const AUTH_LOGIN_CANCEL: &str = "/api/auth/login/cancel";
/// `POST`: clear the session.
pub const AUTH_LOGOUT: &str = "/api/auth/logout";
/// `POST`: start an ID-token sign-in ([`crate::auth::IdTokenChallenge`]): the
/// OAuth client to ask Google for a token and the relay nonce it must carry.
pub const AUTH_ID_TOKEN_CHALLENGE: &str = "/api/auth/id-token/challenge";
/// `POST`: finish an ID-token sign-in ([`crate::auth::IdTokenSignIn`]) with
/// the token Google issued; answers [`crate::auth::LoginResponse`].
pub const AUTH_ID_TOKEN: &str = "/api/auth/id-token";

/// `GET`: relay connection state ([`crate::relay::RelayStatusInfo`]).
pub const RELAY: &str = "/api/relay";
/// `GET`: every device on the account ([`crate::relay::AccountDevicesResponse`]).
pub const ACCOUNT_DEVICES: &str = "/api/account/devices";
/// `GET`/`PATCH`: launch-at-login ([`crate::autostart::AutostartInfo`]).
pub const AUTOSTART: &str = "/api/autostart";

/// `GET`: this account's plan and usage ([`crate::billing::BillingMeResponse`]).
pub const BILLING_ME: &str = "/api/billing/me";

/// The `?folder=<id>` query parameter shared by the folder-scoped routes
/// ([`FILES`], [`STATS`], [`FILES_REMOTE`], [`EVENTS_RECENT`],
/// [`EVENTS_CLEAR`]). Absent or empty means "all folders".
pub const QUERY_FOLDER: &str = "folder";
/// The `?limit=N` query parameter of [`EVENTS_RECENT`].
pub const QUERY_LIMIT: &str = "limit";

/// The per-folder actions dispatched under [`FOLDER_ACTION_PATTERN`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderAction {
    /// `POST`: stop watching the folder.
    Pause,
    /// `POST`: resume watching (and re-scan).
    Resume,
    /// `POST`: trigger a reconcile now.
    Sync,
    /// `GET`: this folder's watch status ([`crate::folders::FolderWatchStatus`]).
    Status,
    /// `GET`: the folder's stored rules ([`crate::folders::FolderRulesResponse`]),
    /// for any folder ID, configured on this device or not.
    Rules,
}

impl FolderAction {
    /// The path segment.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Sync => "sync",
            Self::Status => "status",
            Self::Rules => "rules",
        }
    }

    /// Parse a path segment; `None` for an unknown action.
    #[must_use]
    pub fn parse(segment: &str) -> Option<Self> {
        match segment {
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "sync" => Some(Self::Sync),
            "status" => Some(Self::Status),
            "rules" => Some(Self::Rules),
            _ => None,
        }
    }
}

/// `/api/folders/<id>` with the id percent-encoded as a path segment.
#[must_use]
pub fn folder_by_id(id: &str) -> String {
    format!("{FOLDERS}/{}", urlencoding::encode(id))
}

/// `/api/folders/<id>/<action>` with the id percent-encoded as a path segment.
#[must_use]
pub fn folder_action(id: &str, action: FolderAction) -> String {
    format!("{}/{}", folder_by_id(id), action.as_str())
}

/// `<base>?folder=<id>` when `folder` is non-empty, else `base` unchanged (the
/// daemon treats an absent or empty filter as "all folders").
#[must_use]
pub fn with_folder(base: &str, folder: &str) -> String {
    if folder.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{QUERY_FOLDER}={}", urlencoding::encode(folder))
    }
}

/// `/api/events/recent` with `?limit=<n>` when `limit > 0` (the daemon
/// otherwise applies its default) and `folder=<id>` when `folder` is non-empty
/// (otherwise every folder's rows).
#[must_use]
pub fn events_recent(limit: i64, folder: &str) -> String {
    let mut query = Vec::new();
    if limit > 0 {
        query.push(format!("{QUERY_LIMIT}={limit}"));
    }
    if !folder.is_empty() {
        query.push(format!("{QUERY_FOLDER}={}", urlencoding::encode(folder)));
    }
    if query.is_empty() {
        EVENTS_RECENT.to_owned()
    } else {
        format!("{EVENTS_RECENT}?{}", query.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_paths_percent_encode_the_id() {
        assert_eq!(folder_by_id("my docs"), "/api/folders/my%20docs");
        assert_eq!(
            folder_action("a/b", FolderAction::Pause),
            "/api/folders/a%2Fb/pause"
        );
    }

    #[test]
    fn with_folder_omits_the_query_when_empty() {
        assert_eq!(with_folder(FILES, ""), "/api/files");
        assert_eq!(with_folder(FILES, "x y"), "/api/files?folder=x%20y");
    }

    #[test]
    fn folder_action_round_trips() {
        for action in [
            FolderAction::Pause,
            FolderAction::Resume,
            FolderAction::Sync,
            FolderAction::Status,
            FolderAction::Rules,
        ] {
            assert_eq!(FolderAction::parse(action.as_str()), Some(action));
        }
        assert_eq!(FolderAction::parse("nuke"), None);
    }

    #[test]
    fn events_recent_applies_limit_only_when_positive() {
        assert_eq!(events_recent(0, ""), EVENTS_RECENT);
        assert_eq!(events_recent(100, ""), "/api/events/recent?limit=100");
    }

    #[test]
    fn events_recent_applies_folder_only_when_non_empty() {
        assert_eq!(events_recent(0, "x y"), "/api/events/recent?folder=x%20y");
        assert_eq!(
            events_recent(200, "docs"),
            "/api/events/recent?limit=200&folder=docs"
        );
    }
}
