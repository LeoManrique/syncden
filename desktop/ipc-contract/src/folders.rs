//! Folder configuration and watch status (`/api/config`, `/api/folders*`,
//! `/api/config/ignore`).

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

/// One configured sync folder. `ignore` is the folder's own skip list (the
/// global list is `global_ignore` on `ConfigResponse`); `mode` says whether the
/// folder syncs everything but that list or only what `include` matches.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FolderInfo {
    pub id: String,
    pub path: String,
    pub description: String,
    pub ignore: Vec<String>,
    pub mode: FolderMode,
    pub include: Vec<String>,
}

/// Which of a folder's files sync. The global list has no mode: an
/// allow-list is always about one folder's content.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderMode {
    /// Everything syncs except what the skip list matches.
    #[default]
    Except,
    /// Only what the include list matches syncs, except what the skip list
    /// matches. An include line written `!name` takes back what an earlier
    /// include line brought.
    Only,
}

impl FolderMode {
    /// Every mode, for exhaustive vocabulary tests.
    pub const ALL: [Self; 2] = [Self::Except, Self::Only];

    /// The wire literal (identical to the `serde` `snake_case` rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Except => "except",
            Self::Only => "only",
        }
    }

    /// Whether this is the default mode, for leaving it off a document.
    #[must_use]
    pub fn is_except(&self) -> bool {
        *self == Self::Except
    }
}

/// Why the daemon could not read `sync-folders.yaml` at boot (the `reason` of
/// `ConfigDamage`).
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigDamageReason {
    /// The file is there but could not be read at all: a permission or an I/O
    /// error.
    Unreadable,
    /// The file was read but is not a valid configuration document.
    Unparseable,
    /// The file is zero-length. A fresh install has no file, so an empty one
    /// is an interrupted write.
    Empty,
}

impl ConfigDamageReason {
    /// Every reason, for exhaustive vocabulary tests.
    pub const ALL: [Self; 3] = [Self::Unreadable, Self::Unparseable, Self::Empty];

    /// The wire token (the `snake_case` serde rename).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Unparseable => "unparseable",
            Self::Empty => "empty",
        }
    }
}

/// The daemon's folder configuration is on disk but unusable, and is kept
/// as is: no folder syncs and every configuration write is refused (`409`)
/// until the file is repaired or removed and the daemon restarted. `path` is
/// the file the user must fix; `detail` is the raw daemon error, for
/// diagnostics only.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigDamage {
    pub path: String,
    pub reason: ConfigDamageReason,
    pub detail: String,
}

/// `GET /api/config` body, and the payload of `config:changed`. Folders are
/// sorted by id.
///
/// `damage` is present only when the daemon could not read
/// `sync-folders.yaml` at boot; the folder list is then empty.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ConfigResponse {
    pub folders: Vec<FolderInfo>,
    pub global_ignore: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub damage: Option<ConfigDamage>,
}

/// `GET /api/folders` body: the folder list, sorted by id.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FoldersListResponse {
    pub folders: Vec<FolderInfo>,
}

/// The folder id vocabulary (`POST /api/folders`): ASCII letters and digits
/// plus [`folder_id::EXTRA_CHARS`] only. The daemon rejects any other id with
/// a 400.
pub mod folder_id {
    /// The characters an id may carry besides ASCII letters and digits.
    pub const EXTRA_CHARS: &str = "._-";

    /// Whether `c` may appear in a folder id.
    #[must_use]
    pub fn is_id_char(c: char) -> bool {
        c.is_ascii_alphanumeric() || EXTRA_CHARS.contains(c)
    }
}

/// The watch-status vocabulary carried by [`FolderWatchStatus::status`].
pub mod watch_status {
    /// The live watcher is armed.
    pub const WATCHING: &str = "watching";
    /// The watcher could not arm; the folder falls back to periodic scans.
    pub const DEGRADED: &str = "degraded";
    /// The watcher could not arm and the host walks folders on demand (a mobile
    /// app): the folder syncs when the host asks for it, and nothing looks for
    /// local changes in between. A daemon never reports it.
    pub const UNARMED: &str = "unarmed";
    /// No watcher by the host's design (the iPhone app): the folder syncs when
    /// the host asks for it, as with [`UNARMED`], but nothing failed. A daemon
    /// never reports it.
    pub const ON_DEMAND: &str = "on_demand";
    /// Nothing is watching and nothing syncs: the engine is not running, the
    /// folder is unknown, or its root is unhealthy, in which case
    /// [`super::FolderWatchStatus::reason`] says why (one of
    /// [`super::error_reason`]).
    pub const ERROR: &str = "error";
    /// Paused by the user.
    pub const PAUSED: &str = "paused";

    /// Every status, for exhaustive vocabulary tests.
    pub const ALL: [&str; 6] = [WATCHING, DEGRADED, UNARMED, ON_DEMAND, ERROR, PAUSED];
}

/// The reasons an `error` watch status carries in [`FolderWatchStatus::reason`]
/// when the folder's root is unhealthy. The daemon holds the folder (no scan,
/// no pull, no tombstones) and probes the root until it is healthy again.
pub mod error_reason {
    /// The root path does not exist (moved, renamed, an unmounted volume).
    pub const ROOT_MISSING: &str = "root missing";
    /// The root path exists but is not a directory.
    pub const ROOT_NOT_A_DIRECTORY: &str = "root is not a directory";
    /// The root cannot be listed (permissions, an I/O error).
    pub const ROOT_UNREADABLE: &str = "root unreadable";
    /// The root is empty and has lost its `.syncden-folder` marker while other
    /// devices hold the folder's files. A new file in the root, a recreated
    /// marker, or removing and re-adding the folder resumes it.
    pub const MARKER_MISSING: &str = "folder marker missing";
}

/// One folder's watch status: `GET /api/folders/{id}/status`, one element of
/// `FolderWatchStatusesResponse`, and the payload of
/// `folder:watch-status-changed`. `status` is one of the `watch_status` values;
/// `reason` is present only with `error` and is one of the `error_reason`
/// values.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FolderWatchStatus {
    pub folder_id: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `GET /api/folders/statuses` body: one entry per folder, sorted by id.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FolderWatchStatusesResponse {
    pub statuses: Vec<FolderWatchStatus>,
}

/// `POST /api/folders` body: add a folder. `ignore`, `mode` and `include` are
/// the folder's own rules, each list in the user's order. Without `replace`,
/// for a folder another device already syncs, the lines join its lists and
/// `only` switches it to an allow-list; with `replace`, they become the
/// folder's whole rules on every device.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AddFolderRequest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default)]
    pub mode: FolderMode,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replace: bool,
}

/// `GET /api/folders/{id}/rules` body: a folder's stored rules, for any
/// folder id, including one only another device syncs. `known` is false when
/// this device has never learned the folder's rules; the rules are then empty.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FolderRulesResponse {
    pub mode: FolderMode,
    pub include: Vec<String>,
    pub ignore: Vec<String>,
    pub known: bool,
}

/// `PATCH /api/folders/{id}` body: the description, the one field the route
/// changes. A folder's id and path are immutable once registered; unknown keys
/// are ignored.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UpdateFolderRequest {
    #[serde(default)]
    pub description: String,
}

/// `PUT /api/config/ignore` body: `patterns`, in the user's order, becomes the
/// whole skip list; the last line that matches a path decides it. An absent or
/// empty `folder_id` targets the global list, which takes no `mode` or
/// `include`; a folder's update requires `mode`.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IgnoreListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub patterns: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<FolderMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
}

impl IgnoreListRequest {
    /// The folder scope, with an empty id collapsed to "global" (`None`).
    #[must_use]
    pub fn folder_scope(&self) -> Option<&str> {
        self.folder_id.as_deref().filter(|id| !id.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_add_request_without_ignore_carries_no_patterns() {
        let req: AddFolderRequest =
            serde_json::from_str(r#"{"id":"docs","path":"/Users/me/Docs"}"#).unwrap();
        assert!(req.ignore.is_empty());
    }

    #[test]
    fn an_add_request_keeps_its_patterns_in_order() {
        let req: AddFolderRequest = serde_json::from_str(
            r#"{"id":"docs","path":"/Users/me/Docs","ignore":["*.nds","build/","*.log"]}"#,
        )
        .unwrap();
        assert_eq!(req.ignore, ["*.nds", "build/", "*.log"]);
    }

    #[test]
    fn ignore_request_collapses_empty_folder_to_global() {
        let global: IgnoreListRequest = serde_json::from_str(r#"{"patterns":["*.tmp"]}"#).unwrap();
        assert_eq!(global.folder_scope(), None);
        let empty: IgnoreListRequest =
            serde_json::from_str(r#"{"folder_id":"","patterns":["*.tmp"]}"#).unwrap();
        assert_eq!(empty.folder_scope(), None);
        let scoped: IgnoreListRequest =
            serde_json::from_str(r#"{"folder_id":"docs","patterns":["*.tmp"]}"#).unwrap();
        assert_eq!(scoped.folder_scope(), Some("docs"));
    }

    #[test]
    fn an_ignore_list_keeps_its_lines_in_order() {
        let req: IgnoreListRequest =
            serde_json::from_str(r#"{"patterns":["*","!*.sav","*"]}"#).unwrap();
        assert_eq!(req.patterns, ["*", "!*.sav", "*"]);
        let cleared: IgnoreListRequest = serde_json::from_str(r#"{"folder_id":"docs"}"#).unwrap();
        assert!(cleared.patterns.is_empty());
    }

    #[test]
    fn a_request_without_a_mode_has_no_includes() {
        let add: AddFolderRequest =
            serde_json::from_str(r#"{"id":"docs","path":"/Users/me/Docs"}"#).unwrap();
        assert_eq!(add.mode, FolderMode::Except);
        assert!(add.include.is_empty());
        let list: IgnoreListRequest =
            serde_json::from_str(r#"{"folder_id":"docs","patterns":["*.tmp"]}"#).unwrap();
        assert_eq!(
            list.mode, None,
            "the daemon tells a folder's missing mode apart"
        );
        assert!(list.include.is_empty());
    }

    #[test]
    fn a_sync_only_request_keeps_its_include_lines_in_order() {
        let req: IgnoreListRequest = serde_json::from_str(
            r#"{"folder_id":"docs","mode":"only","include":["*.doc","!test.doc"],"patterns":["old/"]}"#,
        )
        .unwrap();
        assert_eq!(req.mode, Some(FolderMode::Only));
        assert_eq!(req.include, ["*.doc", "!test.doc"]);
        assert_eq!(req.patterns, ["old/"]);
    }

    #[test]
    fn folder_modes_render_as_their_wire_literals() {
        for mode in FolderMode::ALL {
            assert_eq!(
                serde_json::to_string(&mode).unwrap(),
                format!("\"{}\"", mode.as_str())
            );
        }
    }

    #[test]
    fn update_request_ignores_the_former_id_and_path_keys() {
        let req: UpdateFolderRequest =
            serde_json::from_str(r#"{"new_id":"other","path":"/elsewhere","description":"d"}"#)
                .unwrap();
        assert_eq!(req.description, "d");
        let bare: UpdateFolderRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(bare.description, "");
    }

    #[test]
    fn folder_id_chars_are_ascii_alphanumerics_and_the_three_extras() {
        for c in ['a', 'Z', '0', '9', '.', '-', '_'] {
            assert!(folder_id::is_id_char(c), "{c:?}");
        }
        for c in [' ', '/', '?', '\t', 'ü', '(', '\\'] {
            assert!(!folder_id::is_id_char(c), "{c:?}");
        }
    }

    #[test]
    fn a_healthy_config_carries_no_damage_key() {
        let body = serde_json::to_string(&ConfigResponse::default()).unwrap();
        assert_eq!(body, r#"{"folders":[],"global_ignore":[]}"#);
    }

    #[test]
    fn damage_renders_its_reason_as_the_wire_token() {
        let body = serde_json::to_string(&ConfigResponse {
            damage: Some(ConfigDamage {
                path: "/cfg/sync-folders.yaml".to_owned(),
                reason: ConfigDamageReason::Unparseable,
                detail: "parse sync-folders.yaml: invalid type".to_owned(),
            }),
            ..ConfigResponse::default()
        })
        .unwrap();
        assert!(body.contains(r#""reason":"unparseable""#), "{body}");
        assert_eq!(ConfigDamageReason::Unparseable.as_str(), "unparseable");
        assert_eq!(ConfigDamageReason::Unreadable.as_str(), "unreadable");
        assert_eq!(ConfigDamageReason::Empty.as_str(), "empty");
    }

    #[test]
    fn ignore_request_omits_absent_folder_id_on_the_wire() {
        let req = IgnoreListRequest {
            folder_id: None,
            patterns: vec!["*.log".to_owned()],
            ..IgnoreListRequest::default()
        };
        assert_eq!(
            serde_json::to_string(&req).unwrap(),
            r#"{"patterns":["*.log"]}"#
        );
    }
}
