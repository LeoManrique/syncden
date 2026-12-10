//! Prints the [`syncden_ipc_contract::client_policy`] constants, the
//! [`syncden_ipc_contract::client_layout`] tokens, the
//! [`syncden_ipc_contract::routes`] paths and the
//! [`syncden_ipc_contract::client_copy`] text as Swift, TypeScript or Kotlin
//! source files, the part of the contract `typeshare` cannot generate.
//! Invoked by `scripts/gen_ipc_contract.sh`, which names every output file, as
//! `ipc-contract-constants <swift|ts|kotlin> <policy|layout|routes|copy>`.
//! TypeScript has no routes file.
//!
//! Durations are rendered in each language's idiomatic unit: seconds
//! (`TimeInterval`) in Swift, integer milliseconds (`setTimeout` unit, name
//! suffixed `Ms`) in TypeScript, `kotlin.time.Duration` in Kotlin.

use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Duration;

use syncden_ipc_contract::activity::FileEventType;
use syncden_ipc_contract::auth::{LOGIN_FLOW_TIMEOUT, SIGN_IN_RELAY_TIMEOUT};
use syncden_ipc_contract::client_copy::{
    self, QUEUE_DOWNLOAD, TOO_LARGE, TOO_LARGE_FOR_LIMIT, activity_label, fail_reason_label,
    file_status_label, queue_pill_label, queue_verb,
};
use syncden_ipc_contract::client_layout::{
    CENTERED_CARD_WIDTH, FILE_BROWSER_HEIGHT, FILE_INSPECTOR_WIDTH, FILE_SEARCH_WIDTH,
    FOLDER_TABS_WIDTH, GATE_NOTICE_WIDTH, OPTIONS_COLUMN_MIN_WIDTH, PAGE_WIDTH, SHEET_WIDTH,
    SIDEBAR_WIDTH, TREE_INDENT_BASE, TREE_INDENT_STEP, WINDOW_DEFAULT_HEIGHT, WINDOW_DEFAULT_WIDTH,
    WINDOW_MIN_HEIGHT, WINDOW_MIN_WIDTH,
};
use syncden_ipc_contract::client_policy::{
    ACTIVITY_GROUP_WINDOW, ACTIVITY_RETENTION, ACTIVITY_RING_CAP, BILLING_POLL_INTERVAL,
    CHANGES_TAB_GROUPS, DAEMON_LOG_FILE, DAEMON_STOP_DEADLINE, DASHBOARD_DEVICES_PATH,
    DASHBOARD_PLAN_PATH, DEVICES_POLL_INTERVAL, FIRST_LOAD_DEADLINE, FIRST_LOAD_RETRY_INTERVAL,
    FLOW_GRACE, GUI_LOG_FILE, INSTALL_COMMAND, IPC_MAX_BODY_BYTES, MANAGED_RELAY_URL,
    MAX_LOG_BYTES, RELEASES_LATEST_URL, RELEASES_PAGE_URL, REQUEST_TIMEOUT, SPAWN_DEADLINE,
    SPAWN_INITIAL_PING_TIMEOUT, SPAWN_POLL_INTERVAL, SPAWN_POLL_PING_TIMEOUT, SPINNER_GRACE,
    SSE_IDLE_TIMEOUT, SSE_KEEPALIVE_INTERVAL, SSE_RECONNECT_BACKOFF, SSE_RECONNECT_BACKOFF_MAX,
    SSE_STABLE_AFTER, STORAGE_WARNING_PERCENT, STREAM_RESYNC_WINDOW, TICK_INTERVAL,
    TREE_EXPAND_ALL_LIMIT, UPDATE_HTTP_TIMEOUT, UPDATE_MAX_RECHECKS, URL_ALLOWED_SCHEMES,
    URL_UNSAFE_CHARS, id_token_sign_in_deadline, login_deadline,
};
use syncden_ipc_contract::files::{FailReason, FileStatus};
use syncden_ipc_contract::folders::ConfigDamageReason;
use syncden_ipc_contract::folders::folder_id::EXTRA_CHARS as FOLDER_ID_EXTRA_CHARS;
use syncden_ipc_contract::routes::{
    ACCOUNT_DEVICES, AUTH, AUTH_ID_TOKEN, AUTH_ID_TOKEN_CHALLENGE, AUTH_LOGIN, AUTH_LOGIN_CANCEL,
    AUTH_LOGOUT, AUTOSTART, BILLING_ME, CONFIG, CONFIG_IGNORE, DIAGNOSTICS, DOWNLOADS_PENDING,
    EVENTS, EVENTS_CLEAR, EVENTS_RECENT, FILES, FILES_REMOTE, FOLDER_STATUSES, FOLDERS,
    FolderAction, PING, QUERY_FOLDER, QUERY_LIMIT, RELAY, SHUTDOWN, STATS, SYNC_ACTIVITY,
    UPLOADS_PENDING,
};

/// The value kinds a constant table can export.
enum Value {
    /// A time span; seconds in Swift, milliseconds in TypeScript, a
    /// `Duration` in Kotlin.
    Duration(Duration),
    /// A plain integer (counts, byte sizes, pixel sizes).
    Int(i64),
    /// A string literal (names, URLs).
    Str(&'static str),
    /// A list of string literals.
    StrList(&'static [&'static str]),
}

/// One exported constant: name (camelCase, shared by every target; a
/// [`Value::Duration`] gains an `Ms` suffix in TypeScript), a one-line doc,
/// value. Durations are whole milliseconds so every language prints the same
/// quantity (see the `tables_are_renderable` test).
struct Entry {
    name: &'static str,
    doc: &'static str,
    value: Value,
}

/// A [`Value::Str`] entry on one line, for the table that holds nothing else.
const fn text(name: &'static str, doc: &'static str, value: &'static str) -> Entry {
    Entry {
        name,
        doc,
        value: Value::Str(value),
    }
}

/// A generated source file: the Swift `enum` / TypeScript `const` / Kotlin
/// `object` name and the doc lines printed above it.
struct Table {
    /// The Rust module the values come from (named in the generated header).
    source: &'static str,
    /// The Swift `enum` / TypeScript `export const` / Kotlin `object` name.
    name: &'static str,
    /// Doc lines printed above the declaration, without comment markers.
    doc: &'static [&'static str],
    /// The Swift type an [`Value::Int`] renders as: `Int` for counts and
    /// byte sizes, `CGFloat` for layout tokens (every `frame`/`NSSize`
    /// consumer takes one, so no call site casts).
    swift_int: &'static str,
    /// The Kotlin type an [`Value::Int`] renders as: `Long` for counts and
    /// byte sizes, `Int` for layout tokens (what `.dp` is applied to).
    kotlin_int: &'static str,
    entries: &'static [Entry],
}

impl Table {
    /// Whether the unit note for durations applies to this table.
    fn has_durations(&self) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e.value, Value::Duration(_)))
    }
}

const POLICY: Table = Table {
    source: "client_policy.rs, folders.rs",
    name: "ContractPolicy",
    swift_int: "Int",
    kotlin_int: "Long",
    doc: &[
        "Client-side policy shared verbatim with the Tauri host: the request",
        "deadlines, the daemon-owned sign-in bounds, and the spawn/reconnect timing.",
    ],
    entries: &[
        Entry {
            name: "requestTimeout",
            doc: "Default request/response deadline for every ordinary IPC call.",
            value: Value::Duration(REQUEST_TIMEOUT),
        },
        Entry {
            name: "loginFlowTimeout",
            doc: "How long the daemon holds POST /api/auth/login open (daemon-owned bound).",
            value: Value::Duration(LOGIN_FLOW_TIMEOUT),
        },
        Entry {
            name: "flowGrace",
            doc: "Extra client wait beyond a daemon-owned flow bound.",
            value: Value::Duration(FLOW_GRACE),
        },
        Entry {
            name: "signInRelayTimeout",
            doc: "How long a sign-in waits on the relay once it holds the ID token (daemon-owned bound).",
            value: Value::Duration(SIGN_IN_RELAY_TIMEOUT),
        },
        Entry {
            name: "loginDeadline",
            doc: "Client deadline for POST /api/auth/login (loginFlowTimeout + signInRelayTimeout + flowGrace).",
            value: Value::Duration(login_deadline()),
        },
        Entry {
            name: "idTokenSignInDeadline",
            doc: "Client deadline for POST /api/auth/id-token (signInRelayTimeout + flowGrace).",
            value: Value::Duration(id_token_sign_in_deadline()),
        },
        Entry {
            name: "sseReconnectBackoff",
            doc: "The SSE reconnect ladder's first ceiling, doubled per failed attempt (equal jitter over [ceiling/2, ceiling]).",
            value: Value::Duration(SSE_RECONNECT_BACKOFF),
        },
        Entry {
            name: "sseReconnectBackoffMax",
            doc: "The reconnect ladder's cap.",
            value: Value::Duration(SSE_RECONNECT_BACKOFF_MAX),
        },
        Entry {
            name: "sseStableAfter",
            doc: "A stream live this long (from its hello) is stable: when it ends the reconnect ladder restarts from its foot; a shorter one keeps climbing.",
            value: Value::Duration(SSE_STABLE_AFTER),
        },
        Entry {
            name: "streamResyncWindow",
            doc: "stream:resync requests inside this window after one collapse into a single trailing emit.",
            value: Value::Duration(STREAM_RESYNC_WINDOW),
        },
        Entry {
            name: "spawnInitialPingTimeout",
            doc: "The first liveness ping at launch, against a daemon that may already run.",
            value: Value::Duration(SPAWN_INITIAL_PING_TIMEOUT),
        },
        Entry {
            name: "spawnDeadline",
            doc: "How long a freshly spawned daemon may take to answer its first ping.",
            value: Value::Duration(SPAWN_DEADLINE),
        },
        Entry {
            name: "spawnPollPingTimeout",
            doc: "Per-attempt ping timeout while polling a spawning daemon.",
            value: Value::Duration(SPAWN_POLL_PING_TIMEOUT),
        },
        Entry {
            name: "spawnPollInterval",
            doc: "Sleep between spawn-poll attempts.",
            value: Value::Duration(SPAWN_POLL_INTERVAL),
        },
        Entry {
            name: "daemonStopDeadline",
            doc: "How long a retired daemon may take to release the socket before respawn.",
            value: Value::Duration(DAEMON_STOP_DEADLINE),
        },
        Entry {
            name: "firstLoadDeadline",
            doc: "How long the UI-gating first load keeps retrying a transport failure.",
            value: Value::Duration(FIRST_LOAD_DEADLINE),
        },
        Entry {
            name: "firstLoadRetryInterval",
            doc: "Sleep between first-load retries.",
            value: Value::Duration(FIRST_LOAD_RETRY_INTERVAL),
        },
        Entry {
            name: "sseKeepaliveInterval",
            doc: "The daemon writes an SSE comment frame this often on a quiet stream.",
            value: Value::Duration(SSE_KEEPALIVE_INTERVAL),
        },
        Entry {
            name: "sseIdleTimeout",
            doc: "A stream that delivers nothing for this long is closed and reconnected.",
            value: Value::Duration(SSE_IDLE_TIMEOUT),
        },
        Entry {
            name: "ipcMaxBodyBytes",
            doc: "The largest daemon reply a client reads; past it the call fails, never a truncated read.",
            value: Value::Int(IPC_MAX_BODY_BYTES.cast_signed()),
        },
        Entry {
            name: "tickInterval",
            doc: "The periodic UI refresh (relative timestamps).",
            value: Value::Duration(TICK_INTERVAL),
        },
        Entry {
            name: "billingPollInterval",
            doc: "How often the billing store re-pulls GET /api/billing/me while the window is in front and the user is signed in.",
            value: Value::Duration(BILLING_POLL_INTERVAL),
        },
        Entry {
            name: "devicesPollInterval",
            doc: "How often the account's device list is re-pulled while the folder list, a folder page, Activity or Account shows.",
            value: Value::Duration(DEVICES_POLL_INTERVAL),
        },
        Entry {
            name: "spinnerGrace",
            doc: "How long a load may take before the startup spinner is shown at all.",
            value: Value::Duration(SPINNER_GRACE),
        },
        Entry {
            name: "updateMaxRechecks",
            doc: "How many times the updater re-checks GitHub after an install before giving up.",
            value: Value::Int(UPDATE_MAX_RECHECKS),
        },
        Entry {
            name: "updateHttpTimeout",
            doc: "The HTTP deadline for one GitHub releases request.",
            value: Value::Duration(UPDATE_HTTP_TIMEOUT),
        },
        Entry {
            name: "storageWarningPercent",
            doc: "Storage use (percent of the plan quota) at which the storage issue shows.",
            value: Value::Int(STORAGE_WARNING_PERCENT),
        },
        Entry {
            name: "treeExpandAllLimit",
            doc: "The most entries a folder's file tree opens fully with; a bigger one opens collapsed.",
            value: Value::Int(TREE_EXPAND_ALL_LIMIT),
        },
        Entry {
            name: "activityGroupWindow",
            doc: "How far apart two changes of one kind, folder and device may be and still read as one sentence.",
            value: Value::Duration(ACTIVITY_GROUP_WINDOW),
        },
        Entry {
            name: "changesTabGroups",
            doc: "The grouped changes a folder's Changes tab shows; the rest are on the Activity page.",
            value: Value::Int(CHANGES_TAB_GROUPS),
        },
        Entry {
            name: "activityRingCap",
            doc: "The activity feed a client keeps and asks for on every resync.",
            value: Value::Int(ACTIVITY_RING_CAP),
        },
        Entry {
            name: "activityRetention",
            doc: "The rows the daemon keeps per folder in its durable activity ring.",
            value: Value::Int(ACTIVITY_RETENTION),
        },
        Entry {
            name: "daemonLogFile",
            doc: "The daemon's log file name, under the config dir (rolled to <name>.1).",
            value: Value::Str(DAEMON_LOG_FILE),
        },
        Entry {
            name: "guiLogFile",
            doc: "The GUI's log file name, beside the daemon's, same roll.",
            value: Value::Str(GUI_LOG_FILE),
        },
        Entry {
            name: "maxLogBytes",
            doc: "A log file larger than this at startup is rolled aside before it is opened.",
            value: Value::Int(MAX_LOG_BYTES.cast_signed()),
        },
        Entry {
            name: "releasesLatestUrl",
            doc: "The GitHub API endpoint the updater polls for the newest release.",
            value: Value::Str(RELEASES_LATEST_URL),
        },
        Entry {
            name: "releasesPageUrl",
            doc: "The human-facing releases page; a tag's page is <this>/tag/<tag>.",
            value: Value::Str(RELEASES_PAGE_URL),
        },
        Entry {
            name: "installCommand",
            doc: "The one-liner the app offers for a newer version, verbatim.",
            value: Value::Str(INSTALL_COMMAND),
        },
        Entry {
            name: "managedRelayUrl",
            doc: "The managed relay every build reaches unless SYNCDEN_RELAY_URL overrides it; the dashboard base.",
            value: Value::Str(MANAGED_RELAY_URL),
        },
        Entry {
            name: "dashboardDevicesPath",
            doc: "The web dashboard's Devices page under the relay URL, where \"Manage devices\" leads.",
            value: Value::Str(DASHBOARD_DEVICES_PATH),
        },
        Entry {
            name: "dashboardPlanPath",
            doc: "The web dashboard's Plan & billing page under the relay URL, where \"Manage plan\" leads.",
            value: Value::Str(DASHBOARD_PLAN_PATH),
        },
        Entry {
            name: "urlAllowedSchemes",
            doc: "The URL schemes a client hands to the OS browser (matched against the parsed scheme, case-insensitively); any other is refused.",
            value: Value::StrList(URL_ALLOWED_SCHEMES),
        },
        Entry {
            name: "urlUnsafeChars",
            doc: "The characters (besides whitespace) a URL may not carry to the OS browser: the Windows cmd line's syntax and expansion characters.",
            value: Value::Str(URL_UNSAFE_CHARS),
        },
        Entry {
            name: "folderIdExtraChars",
            doc: "The characters a folder id may carry besides ASCII letters and digits (the daemon enforces the rule; the add form's slug honours it).",
            value: Value::Str(FOLDER_ID_EXTRA_CHARS),
        },
    ],
};

const LAYOUT: Table = Table {
    source: "client_layout.rs",
    name: "ContractLayout",
    swift_int: "CGFloat",
    kotlin_int: "Int",
    doc: &[
        "Design tokens shared verbatim with the Tauri host: window geometry and",
        "the fixed widths of the shared screens. Every value is a logical pixel.",
    ],
    entries: &[
        Entry {
            name: "windowDefaultWidth",
            doc: "The main window's first-launch width; also the corrupt-geometry fallback.",
            value: Value::Int(widen(WINDOW_DEFAULT_WIDTH)),
        },
        Entry {
            name: "windowDefaultHeight",
            doc: "The main window's first-launch height; also the corrupt-geometry fallback.",
            value: Value::Int(widen(WINDOW_DEFAULT_HEIGHT)),
        },
        Entry {
            name: "windowMinWidth",
            doc: "The smallest width the main window can be resized or restored to.",
            value: Value::Int(widen(WINDOW_MIN_WIDTH)),
        },
        Entry {
            name: "windowMinHeight",
            doc: "The smallest height the main window can be resized or restored to.",
            value: Value::Int(widen(WINDOW_MIN_HEIGHT)),
        },
        Entry {
            name: "sidebarWidth",
            doc: "The navigation sidebar's fixed width.",
            value: Value::Int(widen(SIDEBAR_WIDTH)),
        },
        Entry {
            name: "treeIndentStep",
            doc: "Horizontal indent per tree nesting level.",
            value: Value::Int(widen(TREE_INDENT_STEP)),
        },
        Entry {
            name: "treeIndentBase",
            doc: "Horizontal indent of a root-level tree row.",
            value: Value::Int(widen(TREE_INDENT_BASE)),
        },
        Entry {
            name: "centeredCardWidth",
            doc: "The width of a centred card on a full-window screen (sign-in, startup failure).",
            value: Value::Int(widen(CENTERED_CARD_WIDTH)),
        },
        Entry {
            name: "gateNoticeWidth",
            doc: "The sign-in screen's notices over its card, wider than the card.",
            value: Value::Int(widen(GATE_NOTICE_WIDTH)),
        },
        Entry {
            name: "pageWidth",
            doc: "The widest a page's content column grows; a wider window leaves the rest as margin.",
            value: Value::Int(widen(PAGE_WIDTH)),
        },
        Entry {
            name: "sheetWidth",
            doc: "A sheet's panel (Add folder), centred over the shell.",
            value: Value::Int(widen(SHEET_WIDTH)),
        },
        Entry {
            name: "fileBrowserHeight",
            doc: "The Files tab's fixed height: the tree and the inspector each scroll inside it.",
            value: Value::Int(widen(FILE_BROWSER_HEIGHT)),
        },
        Entry {
            name: "fileInspectorWidth",
            doc: "The file inspector's width beside the file browser.",
            value: Value::Int(widen(FILE_INSPECTOR_WIDTH)),
        },
        Entry {
            name: "fileSearchWidth",
            doc: "The widest the file browser's search field grows.",
            value: Value::Int(widen(FILE_SEARCH_WIDTH)),
        },
        Entry {
            name: "folderTabsWidth",
            doc: "The widest the folder page's tab picker grows.",
            value: Value::Int(widen(FOLDER_TABS_WIDTH)),
        },
        Entry {
            name: "optionsColumnMinWidth",
            doc: "The narrowest a card column gets (the Options tab, Account, Settings); a narrower page stacks the cards in one column.",
            value: Value::Int(widen(OPTIONS_COLUMN_MIN_WIDTH)),
        },
    ],
};

/// Lift an `i32` layout token into the table's `i64` in a `const` context
/// (`i64::from` is not `const`); sign extension is lossless.
const fn widen(token: i32) -> i64 {
    token as i64
}

/// Every IPC route path and query-parameter name, for the Swift and Kotlin
/// clients, which build the parameterized paths themselves. The five action
/// segments are listed because `FolderAction` is an enum the value model
/// cannot export. The `*_PATTERN` axum templates stay out.
const ROUTES: Table = Table {
    source: "routes.rs",
    name: "ContractRoutes",
    doc: &[
        "Every IPC route path and query-parameter name, from the crate's",
        "`routes` module. Each client builds the parameterized paths from them.",
    ],
    swift_int: "Int",
    kotlin_int: "Long",
    entries: &[
        Entry {
            name: "ping",
            doc: "GET: liveness + the daemon build version.",
            value: Value::Str(PING),
        },
        Entry {
            name: "diagnostics",
            doc: "GET: non-contractual runtime counters.",
            value: Value::Str(DIAGNOSTICS),
        },
        Entry {
            name: "shutdown",
            doc: "POST: graceful daemon stop (the launch-time retire of another build).",
            value: Value::Str(SHUTDOWN),
        },
        Entry {
            name: "config",
            doc: "GET: folders + global ignore list.",
            value: Value::Str(CONFIG),
        },
        Entry {
            name: "configIgnore",
            doc: "PUT: replace the global or a folder's ignore list, one pattern per line.",
            value: Value::Str(CONFIG_IGNORE),
        },
        Entry {
            name: "folders",
            doc: "GET: the folder list; POST: add a folder; the base of the per-folder paths.",
            value: Value::Str(FOLDERS),
        },
        Entry {
            name: "folderStatuses",
            doc: "GET: every folder's watch status.",
            value: Value::Str(FOLDER_STATUSES),
        },
        Entry {
            name: "files",
            doc: "GET: the tracked-file ledger (optionally ?folder=).",
            value: Value::Str(FILES),
        },
        Entry {
            name: "filesRemote",
            doc: "GET: the confirmed-on-relay mirror (optionally ?folder=); DELETE: remove one file everywhere.",
            value: Value::Str(FILES_REMOTE),
        },
        Entry {
            name: "stats",
            doc: "GET: aggregate sync stats (optionally ?folder=).",
            value: Value::Str(STATS),
        },
        Entry {
            name: "uploadsPending",
            doc: "GET: every queued upload.",
            value: Value::Str(UPLOADS_PENDING),
        },
        Entry {
            name: "downloadsPending",
            doc: "GET: every in-flight or failed download.",
            value: Value::Str(DOWNLOADS_PENDING),
        },
        Entry {
            name: "syncActivity",
            doc: "GET: whether the daemon has sync work in hand.",
            value: Value::Str(SYNC_ACTIVITY),
        },
        Entry {
            name: "events",
            doc: "GET: the live SSE stream.",
            value: Value::Str(EVENTS),
        },
        Entry {
            name: "eventsRecent",
            doc: "GET: the durable recent-events ring (optionally ?limit= and ?folder=).",
            value: Value::Str(EVENTS_RECENT),
        },
        Entry {
            name: "eventsClear",
            doc: "POST: empty the ring, or one folder's rows with ?folder=.",
            value: Value::Str(EVENTS_CLEAR),
        },
        Entry {
            name: "auth",
            doc: "GET: auth status.",
            value: Value::Str(AUTH),
        },
        Entry {
            name: "authLogin",
            doc: "POST: the interactive OAuth login, bounded by the daemon's loginFlowTimeout.",
            value: Value::Str(AUTH_LOGIN),
        },
        Entry {
            name: "authLoginCancel",
            doc: "POST: cancel the in-flight login.",
            value: Value::Str(AUTH_LOGIN_CANCEL),
        },
        Entry {
            name: "authLogout",
            doc: "POST: clear the session.",
            value: Value::Str(AUTH_LOGOUT),
        },
        Entry {
            name: "authIdTokenChallenge",
            doc: "POST: start an ID-token sign-in (the OAuth client and relay nonce).",
            value: Value::Str(AUTH_ID_TOKEN_CHALLENGE),
        },
        Entry {
            name: "authIdToken",
            doc: "POST: finish an ID-token sign-in with the token Google issued.",
            value: Value::Str(AUTH_ID_TOKEN),
        },
        Entry {
            name: "relay",
            doc: "GET: relay connection state.",
            value: Value::Str(RELAY),
        },
        Entry {
            name: "accountDevices",
            doc: "GET: every device on the account.",
            value: Value::Str(ACCOUNT_DEVICES),
        },
        Entry {
            name: "autostart",
            doc: "GET/PATCH: launch-at-login.",
            value: Value::Str(AUTOSTART),
        },
        Entry {
            name: "billingMe",
            doc: "GET: this account's plan + usage.",
            value: Value::Str(BILLING_ME),
        },
        Entry {
            name: "queryFolder",
            doc: "The ?folder=<id> query parameter of the folder-scoped routes; absent or empty means all folders.",
            value: Value::Str(QUERY_FOLDER),
        },
        Entry {
            name: "queryLimit",
            doc: "The ?limit=N query parameter of eventsRecent.",
            value: Value::Str(QUERY_LIMIT),
        },
        Entry {
            name: "folderActionPause",
            doc: "POST <folders>/<id>/<this>: stop watching the folder.",
            value: Value::Str(FolderAction::Pause.as_str()),
        },
        Entry {
            name: "folderActionResume",
            doc: "POST <folders>/<id>/<this>: resume watching (and re-scan).",
            value: Value::Str(FolderAction::Resume.as_str()),
        },
        Entry {
            name: "folderActionSync",
            doc: "POST <folders>/<id>/<this>: trigger a reconcile now.",
            value: Value::Str(FolderAction::Sync.as_str()),
        },
        Entry {
            name: "folderActionStatus",
            doc: "GET <folders>/<id>/<this>: this folder's watch status.",
            value: Value::Str(FolderAction::Status.as_str()),
        },
        Entry {
            name: "folderActionRules",
            doc: "GET <folders>/<id>/<this>: the folder's stored rules, configured here or not.",
            value: Value::Str(FolderAction::Rules.as_str()),
        },
    ],
};

/// The user-visible text that goes with a contract enum or vocabulary. One
/// entry per enum variant, named `<group><Variant>`, so each client's own
/// exhaustive switch picks the entry of the same name (the
/// `copy_table_has_the_text_of_every_variant` test holds the table to it).
const COPY: Table = Table {
    source: "client_copy.rs",
    name: "ContractCopy",
    doc: &[
        "The user-visible text every client words identically: the label or the",
        "sentence that goes with a contract enum or vocabulary, and the fixed",
        "words of the app's frame. Colours, icons and the switch over the enum",
        "stay with each client. A `{name}` in a text is a value the client fills in.",
    ],
    swift_int: "Int",
    kotlin_int: "Long",
    entries: &[
        text(
            "activityCreated",
            "Activity feed: a created file.",
            activity_label(FileEventType::Created),
        ),
        text(
            "activityModified",
            "Activity feed: a modified file.",
            activity_label(FileEventType::Modified),
        ),
        text(
            "activityDeleted",
            "Activity feed: a deleted file.",
            activity_label(FileEventType::Deleted),
        ),
        text(
            "activityRenamed",
            "Activity feed: a renamed file.",
            activity_label(FileEventType::Renamed),
        ),
        text(
            "queueVerbCreated",
            "Sync details: an upload of a created file.",
            queue_verb(FileEventType::Created),
        ),
        text(
            "queueVerbModified",
            "Sync details: an upload of a modified file.",
            queue_verb(FileEventType::Modified),
        ),
        text(
            "queueVerbDeleted",
            "Sync details: a deletion to announce.",
            queue_verb(FileEventType::Deleted),
        ),
        text(
            "queueVerbRenamed",
            "Sync details: a rename to announce.",
            queue_verb(FileEventType::Renamed),
        ),
        text(
            "queueDownload",
            "Sync details: a download row, which has no verb of its own.",
            QUEUE_DOWNLOAD,
        ),
        text(
            "fileStatusPending",
            "Files: the pending status.",
            file_status_label(FileStatus::Pending),
        ),
        text(
            "fileStatusPendingDelete",
            "Files: the pending_delete status.",
            file_status_label(FileStatus::PendingDelete),
        ),
        text(
            "fileStatusUploading",
            "Files: the uploading status.",
            file_status_label(FileStatus::Uploading),
        ),
        text(
            "fileStatusDownloading",
            "Files: the downloading status.",
            file_status_label(FileStatus::Downloading),
        ),
        text(
            "fileStatusSynced",
            "Files: the synced status.",
            file_status_label(FileStatus::Synced),
        ),
        text(
            "fileStatusErrorUpload",
            "Files: the error_upload status.",
            file_status_label(FileStatus::ErrorUpload),
        ),
        text(
            "fileStatusErrorDownload",
            "Files: the error_download status.",
            file_status_label(FileStatus::ErrorDownload),
        ),
        text(
            "fileStatusErrorSave",
            "Files: the error_save status.",
            file_status_label(FileStatus::ErrorSave),
        ),
        text(
            "fileStatusIgnored",
            "Files: the ignored status.",
            file_status_label(FileStatus::Ignored),
        ),
        text(
            "queuePillPending",
            "Sync details pill: the pending status.",
            queue_pill_label(FileStatus::Pending),
        ),
        text(
            "queuePillPendingDelete",
            "Sync details pill: the pending_delete status.",
            queue_pill_label(FileStatus::PendingDelete),
        ),
        text(
            "queuePillUploading",
            "Sync details pill: the uploading status.",
            queue_pill_label(FileStatus::Uploading),
        ),
        text(
            "queuePillDownloading",
            "Sync details pill: the downloading status.",
            queue_pill_label(FileStatus::Downloading),
        ),
        text(
            "queuePillSynced",
            "Sync details pill: the synced status.",
            queue_pill_label(FileStatus::Synced),
        ),
        text(
            "queuePillErrorUpload",
            "Sync details pill: the error_upload status (a retry).",
            queue_pill_label(FileStatus::ErrorUpload),
        ),
        text(
            "queuePillErrorDownload",
            "Sync details pill: the error_download status (a retry).",
            queue_pill_label(FileStatus::ErrorDownload),
        ),
        text(
            "queuePillErrorSave",
            "Sync details pill: the error_save status.",
            queue_pill_label(FileStatus::ErrorSave),
        ),
        text(
            "queuePillIgnored",
            "Sync details pill: the ignored status.",
            queue_pill_label(FileStatus::Ignored),
        ),
        text(
            "failReasonFileTooLarge",
            "Why a transfer failed: the file_too_large reason.",
            fail_reason_label(FailReason::FileTooLarge),
        ),
        text(
            "failReasonStorageFull",
            "Why a transfer failed: the storage_full reason.",
            fail_reason_label(FailReason::StorageFull),
        ),
        text(
            "failReasonRelayRejected",
            "Why a transfer failed: the relay_rejected reason.",
            fail_reason_label(FailReason::RelayRejected),
        ),
        text(
            "failReasonUnreadable",
            "Why a transfer failed: the unreadable reason.",
            fail_reason_label(FailReason::Unreadable),
        ),
        text(
            "failReasonRelayUnavailable",
            "Why a transfer failed: the relay_unavailable reason.",
            fail_reason_label(FailReason::RelayUnavailable),
        ),
        text(
            "failReasonDownloadFailed",
            "Why a transfer failed: the download_failed reason.",
            fail_reason_label(FailReason::DownloadFailed),
        ),
        text(
            "tooLargeForLimit",
            "Why a transfer failed: over the plan's per-file limit while it is known; fill {size}.",
            TOO_LARGE_FOR_LIMIT,
        ),
        text(
            "tooLarge",
            "Sync details pill and Files tab status of a file over the plan's per-file limit.",
            TOO_LARGE,
        ),
        text(
            "relayPillConnected",
            "Relay pill: the connected status.",
            client_copy::relay::PILL_CONNECTED,
        ),
        text(
            "relayPillConnecting",
            "Relay pill: the connecting status.",
            client_copy::relay::PILL_CONNECTING,
        ),
        text(
            "relayPillDisconnected",
            "Relay pill: any other status.",
            client_copy::relay::PILL_DISCONNECTED,
        ),
        text(
            "relayOfflinePillServer",
            "Relay pill: offline with the server reason.",
            client_copy::relay::OFFLINE_PILL_SERVER,
        ),
        text(
            "relayOfflinePillOther",
            "Relay pill: offline with any other reason.",
            client_copy::relay::OFFLINE_PILL_OTHER,
        ),
        text(
            "relayOfflineBodyServer",
            "Settings connection box: offline with the server reason.",
            client_copy::relay::OFFLINE_BODY_SERVER,
        ),
        text(
            "relayOfflineBodyOther",
            "Settings connection box: offline with any other reason.",
            client_copy::relay::OFFLINE_BODY_OTHER,
        ),
        text(
            "relayErrorPillUnauthorized",
            "Relay pill: the unauthorized error code.",
            client_copy::relay::ERROR_PILL_UNAUTHORIZED,
        ),
        text(
            "relayErrorPillDeviceLimit",
            "Relay pill: the device_limit_exceeded error code.",
            client_copy::relay::ERROR_PILL_DEVICE_LIMIT,
        ),
        text(
            "relayErrorPillOther",
            "Relay pill: any other error code.",
            client_copy::relay::ERROR_PILL_OTHER,
        ),
        text(
            "relayErrorHeadlineUnauthorized",
            "Settings connection box: the unauthorized error code.",
            client_copy::relay::ERROR_HEADLINE_UNAUTHORIZED,
        ),
        text(
            "relayErrorHeadlineDeviceLimit",
            "Settings connection box: the device_limit_exceeded error code.",
            client_copy::relay::ERROR_HEADLINE_DEVICE_LIMIT,
        ),
        text(
            "relayErrorHeadlineOther",
            "Settings connection box: any other error code; the daemon's own message goes under it.",
            client_copy::relay::ERROR_HEADLINE_OTHER,
        ),
        text(
            "watchBadgeWatching",
            "Folder badge: the watching status.",
            client_copy::watch::BADGE_WATCHING,
        ),
        text(
            "watchBadgePaused",
            "Folder badge: the paused status.",
            client_copy::watch::BADGE_PAUSED,
        ),
        text(
            "watchBadgeDegraded",
            "Folder badge: the degraded status.",
            client_copy::watch::BADGE_DEGRADED,
        ),
        text(
            "watchBadgeUnarmed",
            "Folder badge: the unarmed status (only an app that walks folders on demand reports it).",
            client_copy::watch::BADGE_UNARMED,
        ),
        text(
            "watchBadgeOnDemand",
            "Folder badge: the on_demand status (only an app that runs no watcher by design reports it).",
            client_copy::watch::BADGE_ON_DEMAND,
        ),
        text(
            "watchBadgeError",
            "Folder badge: the error status.",
            client_copy::watch::BADGE_ERROR,
        ),
        text(
            "watchExplainDegraded",
            "The line under a degraded folder.",
            client_copy::watch::EXPLAIN_DEGRADED,
        ),
        text(
            "watchExplainUnarmed",
            "The line under an unarmed folder.",
            client_copy::watch::EXPLAIN_UNARMED,
        ),
        text(
            "watchExplainError",
            "The line under an error folder with no reason.",
            client_copy::watch::EXPLAIN_ERROR,
        ),
        text(
            "watchExplainRootMissing",
            "The line under an error folder: the root missing reason.",
            client_copy::watch::EXPLAIN_ROOT_MISSING,
        ),
        text(
            "watchExplainRootNotADirectory",
            "The line under an error folder: the root is not a directory reason.",
            client_copy::watch::EXPLAIN_ROOT_NOT_A_DIRECTORY,
        ),
        text(
            "watchExplainRootUnreadable",
            "The line under an error folder: the root unreadable reason.",
            client_copy::watch::EXPLAIN_ROOT_UNREADABLE,
        ),
        text(
            "watchExplainMarkerMissing",
            "The line under an error folder: the folder marker missing reason.",
            client_copy::watch::EXPLAIN_MARKER_MISSING,
        ),
        text(
            "configDamageHeadline",
            "Damaged configuration (Home's status card): the headline.",
            client_copy::config_damage::HEADLINE,
        ),
        text(
            "configDamagePreserved",
            "Damaged configuration (Home's status card): what the daemon left untouched.",
            client_copy::config_damage::PRESERVED,
        ),
        text(
            "configDamageCta",
            "Damaged configuration (Home's status card): the button.",
            client_copy::config_damage::CTA,
        ),
        text(
            "configDamageBodyUnreadable",
            "Damaged configuration (Home's status card): the unreadable reason.",
            client_copy::config_damage::body(ConfigDamageReason::Unreadable),
        ),
        text(
            "configDamageBodyUnparseable",
            "Damaged configuration (Home's status card): the unparseable reason.",
            client_copy::config_damage::body(ConfigDamageReason::Unparseable),
        ),
        text(
            "configDamageBodyEmpty",
            "Damaged configuration (Home's status card): the empty reason.",
            client_copy::config_damage::body(ConfigDamageReason::Empty),
        ),
        text(
            "shellPageHome",
            "The Home page's name.",
            client_copy::shell::PAGE_HOME,
        ),
        text(
            "shellPageFiles",
            "The Files page's name.",
            client_copy::shell::PAGE_FILES,
        ),
        text(
            "shellPageActivity",
            "The Activity page's name.",
            client_copy::shell::PAGE_ACTIVITY,
        ),
        text(
            "shellPageAccount",
            "The Account page's name.",
            client_copy::shell::PAGE_ACCOUNT,
        ),
        text(
            "shellPageSettings",
            "The Settings page's name.",
            client_copy::shell::PAGE_SETTINGS,
        ),
        text(
            "shellBrandHelp",
            "Sidebar: the brand's tooltip.",
            client_copy::shell::BRAND_HELP,
        ),
        text(
            "shellAccountHelp",
            "Sidebar: the account row's tooltip.",
            client_copy::shell::ACCOUNT_HELP,
        ),
        text(
            "shellSelectToCopyHelp",
            "Shell: the tooltip of a text one click selects whole (the install command, the sign-in link).",
            client_copy::shell::SELECT_TO_COPY_HELP,
        ),
        text(
            "shellDownloadRelease",
            "Shell: the link to a newer version's release page where the install command can't run.",
            client_copy::shell::DOWNLOAD_RELEASE,
        ),
        text(
            "shellAccountSubtitle",
            "Account page: the header's subtitle.",
            client_copy::shell::ACCOUNT_SUBTITLE,
        ),
        text(
            "shellSignedInWithGoogle",
            "Account page: the line under the email.",
            client_copy::shell::SIGNED_IN_WITH_GOOGLE,
        ),
        text(
            "shellSettingsSubtitle",
            "Settings page: the header's subtitle, before the shortcut.",
            client_copy::shell::SETTINGS_SUBTITLE,
        ),
        text(
            "shellStorageLabel",
            "Sidebar storage meter: the label.",
            client_copy::shell::STORAGE_LABEL,
        ),
        text(
            "shellStoragePlan",
            "Sidebar storage meter: the plan; fill {plan}.",
            client_copy::shell::STORAGE_PLAN,
        ),
        text(
            "shellStorageUsed",
            "Sidebar storage meter: the line under the bar; fill {used} and {quota}.",
            client_copy::shell::STORAGE_USED,
        ),
        text(
            "shellStorageHelp",
            "Sidebar storage meter: the tooltip.",
            client_copy::shell::STORAGE_HELP,
        ),
        text(
            "statusConfigDamaged",
            "Status line: the configuration file is damaged.",
            client_copy::status::CONFIG_DAMAGED,
        ),
        text(
            "statusRelaunch",
            "Status line: the app and its sync service are different builds.",
            client_copy::status::RELAUNCH,
        ),
        text(
            "statusFolderUnavailable",
            "Status line: one folder can't be watched; fill {name}.",
            client_copy::status::FOLDER_UNAVAILABLE,
        ),
        text(
            "statusFoldersUnavailable",
            "Status line: several folders can't be watched; fill {count}.",
            client_copy::status::FOLDERS_UNAVAILABLE,
        ),
        text(
            "statusFileFailed",
            "Status line: one file keeps retrying.",
            client_copy::status::FILE_FAILED,
        ),
        text(
            "statusFilesFailed",
            "Status line: several files keep retrying; fill {count}.",
            client_copy::status::FILES_FAILED,
        ),
        text(
            "statusFileTooLarge",
            "Status line: one file over the plan's per-file limit.",
            client_copy::status::FILE_TOO_LARGE,
        ),
        text(
            "statusFilesTooLarge",
            "Status line: several files over the plan's per-file limit; fill {count}.",
            client_copy::status::FILES_TOO_LARGE,
        ),
        text(
            "statusStorageFull",
            "Status line: the account's storage refused an upload.",
            client_copy::status::STORAGE_FULL,
        ),
        text(
            "statusFolderPaused",
            "Status line: one paused folder; fill {name}.",
            client_copy::status::FOLDER_PAUSED,
        ),
        text(
            "statusFoldersPaused",
            "Status line: several paused folders; fill {count}.",
            client_copy::status::FOLDERS_PAUSED,
        ),
        text(
            "statusStorageAlmostFull",
            "Status line: storage at or above the warning; fill {percent}.",
            client_copy::status::STORAGE_ALMOST_FULL,
        ),
        text(
            "statusMore",
            "Status line: the top issue and how many more; fill {status} and {count}.",
            client_copy::status::MORE,
        ),
        text(
            "statusNoFolders",
            "Status line: no issue and no folder.",
            client_copy::status::NO_FOLDERS,
        ),
        text(
            "statusSyncingFile",
            "Status line: one file moving or waiting.",
            client_copy::status::SYNCING_FILE,
        ),
        text(
            "statusSyncingFiles",
            "Status line: several files moving or waiting; fill {count}.",
            client_copy::status::SYNCING_FILES,
        ),
        text(
            "statusUpToDate",
            "Status line: no issue and nothing moving.",
            client_copy::status::UP_TO_DATE,
        ),
        text(
            "queueUploading",
            "Queue summary: rows being uploaded.",
            client_copy::queue::UPLOADING,
        ),
        text(
            "queuePending",
            "Queue summary: rows waiting their turn.",
            client_copy::queue::PENDING,
        ),
        text(
            "queueDownloading",
            "Queue summary: rows being downloaded.",
            client_copy::queue::DOWNLOADING,
        ),
        text(
            "queueRetrying",
            "Queue summary: rows the sync service keeps retrying.",
            client_copy::queue::RETRYING,
        ),
        text(
            "queueTooLarge",
            "Queue summary: rows over the plan's per-file limit; fill {count}.",
            client_copy::queue::TOO_LARGE,
        ),
        text(
            "queueEmpty",
            "Queue summary: no row listed.",
            client_copy::queue::EMPTY,
        ),
        text(
            "homeNothingYetTitle",
            "Home: no folder yet: the title.",
            client_copy::home::NOTHING_YET_TITLE,
        ),
        text(
            "homeNothingYetBody",
            "Home: no folder yet: the body.",
            client_copy::home::NOTHING_YET_BODY,
        ),
        text(
            "homeConnectingBody",
            "Home: connecting: the body under the relay's own \"Connecting...\" title.",
            client_copy::home::CONNECTING_BODY,
        ),
        text(
            "homeDisconnectedBody",
            "Home: not connected and not trying: the body under the relay's own \"Disconnected\" title.",
            client_copy::home::DISCONNECTED_BODY,
        ),
        text(
            "homeDetails",
            "Home: files moving: the link to Sync details beside the bar.",
            client_copy::home::DETAILS,
        ),
        text(
            "homeUpToDateTitle",
            "Home: nothing moving: the title.",
            client_copy::home::UP_TO_DATE_TITLE,
        ),
        text(
            "homeUpToDateBodyOne",
            "Home: nothing moving, one folder: the body.",
            client_copy::home::UP_TO_DATE_BODY_ONE,
        ),
        text(
            "homeUpToDateBodyMany",
            "Home: nothing moving, several folders: the body.",
            client_copy::home::UP_TO_DATE_BODY_MANY,
        ),
        text(
            "homeRelaunchTitle",
            "Home: the app and its sync service are different builds: the title.",
            client_copy::home::RELAUNCH_TITLE,
        ),
        text(
            "homeRelaunchBody",
            "Home: different builds: the body, with both versions.",
            client_copy::home::RELAUNCH_BODY,
        ),
        text(
            "homeRelaunchAction",
            "Home: different builds: the action.",
            client_copy::home::RELAUNCH_ACTION,
        ),
        text(
            "homeSessionExpiredTitle",
            "Home: the relay refused the session: the title.",
            client_copy::home::SESSION_EXPIRED_TITLE,
        ),
        text(
            "homeSessionExpiredBody",
            "Home: the relay refused the session: the body.",
            client_copy::home::SESSION_EXPIRED_BODY,
        ),
        text(
            "homeSignInAgain",
            "Home: the relay refused the session: the action, which signs out so the sign-in screen opens.",
            client_copy::home::SIGN_IN_AGAIN,
        ),
        text(
            "homeDeviceLimitBody",
            "Home: the plan's device limit: the body under the relay's headline.",
            client_copy::home::DEVICE_LIMIT_BODY,
        ),
        text(
            "homeManageDevices",
            "Home: the plan's device limit: the action, which opens the web dashboard's devices.",
            client_copy::home::MANAGE_DEVICES,
        ),
        text(
            "homeManagePlan",
            "Home: the storage issues' action, and a too-large card's second one when a larger plan would take the files: opens the web dashboard's Plan & billing page.",
            client_copy::home::MANAGE_PLAN,
        ),
        text(
            "homeRelayErrorBody",
            "Home: any other relay error: the body under the relay's headline.",
            client_copy::home::RELAY_ERROR_BODY,
        ),
        text(
            "homeShowConnection",
            "Home: any other relay error: the action, which opens Settings.",
            client_copy::home::SHOW_CONNECTION,
        ),
        text(
            "homeFoldersUnavailableBody",
            "Home: several folders can't be watched: the body.",
            client_copy::home::FOLDERS_UNAVAILABLE_BODY,
        ),
        text(
            "homeOfflineTitleServer",
            "Home: offline because the relay answers with an error: the title.",
            client_copy::home::OFFLINE_TITLE_SERVER,
        ),
        text(
            "homeOfflineTitleOther",
            "Home: offline for any other reason: the title.",
            client_copy::home::OFFLINE_TITLE_OTHER,
        ),
        text(
            "homeOfflineBodyServer",
            "Home: offline because the relay answers with an error: the body.",
            client_copy::home::OFFLINE_BODY_SERVER,
        ),
        text(
            "homeOfflineBodyOther",
            "Home: offline for any other reason: the body.",
            client_copy::home::OFFLINE_BODY_OTHER,
        ),
        text(
            "homeOfflineSince",
            "Home: offline: when it started, a local time.",
            client_copy::home::OFFLINE_SINCE,
        ),
        text(
            "homeChangeWaiting",
            "Home: offline: one change waiting.",
            client_copy::home::CHANGE_WAITING,
        ),
        text(
            "homeChangesWaiting",
            "Home: offline: several changes waiting.",
            client_copy::home::CHANGES_WAITING,
        ),
        text(
            "homeFailedBody",
            "Home: files keep retrying: the body.",
            client_copy::home::FAILED_BODY,
        ),
        text(
            "homeTooLargeBody",
            "Home: files over the plan's per-file limit: the body when no plan allows more.",
            client_copy::home::TOO_LARGE_BODY,
        ),
        text(
            "homeTooLargeBodyUpgrade",
            "Home: files over the plan's per-file limit: the body when a larger plan would take them.",
            client_copy::home::TOO_LARGE_BODY_UPGRADE,
        ),
        text(
            "homeTooLargeLimit",
            "Home: files over the plan's per-file limit: the sentence after the body while the limit is known; fill {size}.",
            client_copy::home::TOO_LARGE_LIMIT,
        ),
        text(
            "homeStorageFullTitle",
            "Home: the account's storage refused an upload: the title.",
            client_copy::home::STORAGE_FULL_TITLE,
        ),
        text(
            "homeStorageFullBody",
            "Home: the account's storage refused an upload: the body.",
            client_copy::home::STORAGE_FULL_BODY,
        ),
        text(
            "homeShowFile",
            "Home: one file needs attention (it keeps retrying, or it is too large): the action, which opens Sync details.",
            client_copy::home::SHOW_FILE,
        ),
        text(
            "homeShowFiles",
            "Home: several files need attention: the action.",
            client_copy::home::SHOW_FILES,
        ),
        text(
            "homeShowFolder",
            "Status card: one folder isn't syncing; the action that opens its page.",
            client_copy::home::SHOW_FOLDER,
        ),
        text(
            "homePausedTitleOne",
            "Home: one paused folder: the title.",
            client_copy::home::PAUSED_TITLE_ONE,
        ),
        text(
            "homePausedTitleMany",
            "Home: several paused folders: the title.",
            client_copy::home::PAUSED_TITLE_MANY,
        ),
        text(
            "homePausedBodyOne",
            "Home: one paused folder: the body.",
            client_copy::home::PAUSED_BODY_ONE,
        ),
        text(
            "homePausedBodyMany",
            "Home: several paused folders: the body.",
            client_copy::home::PAUSED_BODY_MANY,
        ),
        text(
            "homeResume",
            "Home: paused folders: the action, which resumes each one.",
            client_copy::home::RESUME,
        ),
        text(
            "homeStorageTitle",
            "Home: storage at or above the warning: the title.",
            client_copy::home::STORAGE_TITLE,
        ),
        text(
            "homeStorageBody",
            "Home: storage at or above the warning: the body, with a formatted size and the plan's name.",
            client_copy::home::STORAGE_BODY,
        ),
        text(
            "homeAffects",
            "Home: the folders an issue touches, when it touches some but not all.",
            client_copy::home::AFFECTS,
        ),
        text(
            "homeAlso",
            "Home: the label before the other issues, each one click from the card.",
            client_copy::home::ALSO,
        ),
        text(
            "homeNamesTwo",
            "Home: two names.",
            client_copy::home::NAMES_TWO,
        ),
        text(
            "homeNamesThree",
            "Home: three names.",
            client_copy::home::NAMES_THREE,
        ),
        text(
            "homeNamesMore",
            "Home: the first two names of a longer list.",
            client_copy::home::NAMES_MORE,
        ),
        text(
            "homeFolderCountOne",
            "Home: the facts line: one folder.",
            client_copy::home::FOLDER_COUNT_ONE,
        ),
        text(
            "homeFolderCount",
            "Home: the facts line: several folders, or none.",
            client_copy::home::FOLDER_COUNT,
        ),
        text(
            "homeFileCountOne",
            "Home: the facts line: one file.",
            client_copy::home::FILE_COUNT_ONE,
        ),
        text(
            "homeFileCount",
            "Home: the facts line: several files, or none.",
            client_copy::home::FILE_COUNT,
        ),
        text(
            "homeUpdateAvailable",
            "Home: the line at Home's foot: a newer version.",
            client_copy::home::UPDATE_AVAILABLE,
        ),
        text(
            "homeHowToUpdate",
            "Home: the foot line: the link to Settings, where the install command is.",
            client_copy::home::HOW_TO_UPDATE,
        ),
        text(
            "homeDismiss",
            "Home: the foot line: its close button's tooltip.",
            client_copy::home::DISMISS,
        ),
        text(
            "homeUpdateInstall",
            "Settings: the line over the install command.",
            client_copy::home::UPDATE_INSTALL,
        ),
        text(
            "shellPageSyncDetails",
            "Shell: the page Home's status card opens: what is moving and what couldn't sync.",
            client_copy::shell::PAGE_SYNC_DETAILS,
        ),
        text(
            "foldersTitle",
            "Folder list: the container's title.",
            client_copy::folders::TITLE,
        ),
        text(
            "foldersPauseAll",
            "Folder list: the header button that pauses every folder.",
            client_copy::folders::PAUSE_ALL,
        ),
        text(
            "foldersResumeAll",
            "Folder list: the header button once every folder is paused.",
            client_copy::folders::RESUME_ALL,
        ),
        text(
            "foldersAddFolder",
            "Folder list: the header button that opens the Add folder sheet.",
            client_copy::folders::ADD_FOLDER,
        ),
        text(
            "foldersEmpty",
            "Folder list: no folder on this device.",
            client_copy::folders::EMPTY,
        ),
        text(
            "foldersHidden",
            "Folder list: the configuration couldn't be read, so no folder can be listed.",
            client_copy::folders::HIDDEN,
        ),
        text(
            "foldersMissing",
            "Folder list: a folder whose location is gone.",
            client_copy::folders::MISSING,
        ),
        text(
            "foldersStopped",
            "Folder list: every folder, while the relay refuses this device.",
            client_copy::folders::STOPPED,
        ),
        text(
            "foldersNoFiles",
            "Folder list: a folder with no file yet.",
            client_copy::folders::NO_FILES,
        ),
        text(
            "foldersChanged",
            "Folder list: when the folder last changed.",
            client_copy::folders::CHANGED,
        ),
        text(
            "foldersAlsoOn",
            "Folder list: one other device has the folder, and it is online.",
            client_copy::folders::ALSO_ON,
        ),
        text(
            "foldersAlsoOnSeen",
            "Folder list: one other device has the folder, and it is offline.",
            client_copy::folders::ALSO_ON_SEEN,
        ),
        text(
            "foldersAlsoOnTwo",
            "Folder list: two other devices have the folder.",
            client_copy::folders::ALSO_ON_TWO,
        ),
        text(
            "foldersAlsoOnMore",
            "Folder list: three or more other devices have the folder.",
            client_copy::folders::ALSO_ON_MORE,
        ),
        text(
            "foldersAlsoOnCount",
            "Folder list: the shortest form, when the names don't fit the row.",
            client_copy::folders::ALSO_ON_COUNT,
        ),
        text(
            "foldersDeviceOnline",
            "Folder list: a device in the tooltip, online.",
            client_copy::folders::DEVICE_ONLINE,
        ),
        text(
            "foldersDeviceSeen",
            "Folder list: a device in the tooltip, offline.",
            client_copy::folders::DEVICE_SEEN,
        ),
        text(
            "foldersOsMacos",
            "Folder list: a device's system, for an `os` of `darwin`.",
            client_copy::folders::OS_MACOS,
        ),
        text(
            "foldersOsWindows",
            "Folder list: a device's system, for an `os` of `windows`.",
            client_copy::folders::OS_WINDOWS,
        ),
        text(
            "foldersOsLinux",
            "Folder list: a device's system, for an `os` of `linux`.",
            client_copy::folders::OS_LINUX,
        ),
        text(
            "foldersOsAndroid",
            "Folder list: a device's system, for an `os` of `android`.",
            client_copy::folders::OS_ANDROID,
        ),
        text(
            "foldersOsIos",
            "Folder list: a device's system, for an `os` of `ios`.",
            client_copy::folders::OS_IOS,
        ),
        text(
            "foldersOsUnknown",
            "Folder list: a device's system, when it never reported one.",
            client_copy::folders::OS_UNKNOWN,
        ),
        text(
            "foldersOnlyOn",
            "Folder list: a folder only other devices sync: where it is.",
            client_copy::folders::ONLY_ON,
        ),
        text(
            "foldersAddHere",
            "Folder list: a folder only other devices sync: the button that adds it here.",
            client_copy::folders::ADD_HERE,
        ),
        text(
            "foldersPause",
            "Folder list: the row's menu item that pauses the folder.",
            client_copy::folders::PAUSE,
        ),
        text(
            "foldersPauseHelp",
            "Folder list: the row's Pause button, as a tooltip.",
            client_copy::folders::PAUSE_HELP,
        ),
        text(
            "foldersResumeHelp",
            "Folder list: the row's Resume button, as a tooltip.",
            client_copy::folders::RESUME_HELP,
        ),
        text(
            "foldersMoreHelp",
            "Folder list: the row's more button, as a tooltip.",
            client_copy::folders::MORE_HELP,
        ),
        text(
            "foldersOpenInFinder",
            "Folder list: the menu item that opens the folder, on macOS.",
            client_copy::folders::OPEN_IN_FINDER,
        ),
        text(
            "foldersShowInExplorer",
            "Folder list: the menu item that opens the folder, on Windows.",
            client_copy::folders::SHOW_IN_EXPLORER,
        ),
        text(
            "foldersOpenFolder",
            "Folder list: the menu item that opens the folder, on Linux.",
            client_copy::folders::OPEN_FOLDER,
        ),
        text(
            "foldersPatternPlaceholder",
            "Folder list: an ignore list's text area, while empty.",
            client_copy::folders::PATTERN_PLACEHOLDER,
        ),
        text(
            "foldersPatternSave",
            "Folder list: the button that saves an ignore list's text area.",
            client_copy::folders::PATTERN_SAVE,
        ),
        text(
            "foldersPatternRevert",
            "Folder list: the button that drops an ignore list's unsaved edits.",
            client_copy::folders::PATTERN_REVERT,
        ),
        text(
            "foldersModeExcept",
            "Folder list: a folder's mode choice: everything but the skip list syncs.",
            client_copy::folders::MODE_EXCEPT,
        ),
        text(
            "foldersModeOnly",
            "Folder list: a folder's mode choice: only what the include list matches syncs.",
            client_copy::folders::MODE_ONLY,
        ),
        text(
            "foldersIncludeLabel",
            "Folder list: in Include, the label over the include list.",
            client_copy::folders::INCLUDE_LABEL,
        ),
        text(
            "foldersExceptLabel",
            "Folder list: in Include, the label over the skip list.",
            client_copy::folders::EXCEPT_LABEL,
        ),
        text(
            "foldersIncludePlaceholder",
            "Folder list: the include list's text area, while empty.",
            client_copy::folders::INCLUDE_PLACEHOLDER,
        ),
        text(
            "foldersIncludeEmpty",
            "Folder list: Include with no line naming what to sync; the daemon's refusal.",
            client_copy::folders::INCLUDE_EMPTY,
        ),
        text(
            "foldersHelp",
            "Folder list: the \"?\" button beside the rules, as a tooltip and spoken label.",
            client_copy::folders::HELP,
        ),
        text(
            "foldersHelpExcept",
            "Folder list: the help popup in Exclude, and for the list for all folders.",
            client_copy::folders::HELP_EXCEPT,
        ),
        text(
            "foldersHelpExceptExample",
            "Folder list: the help popup in Exclude: a whole list, one pattern per line.",
            client_copy::folders::HELP_EXCEPT_EXAMPLE,
        ),
        text(
            "foldersHelpExceptMeaning",
            "Folder list: the help popup in Exclude: what the example list does.",
            client_copy::folders::HELP_EXCEPT_MEANING,
        ),
        text(
            "foldersHelpOnly",
            "Folder list: the help popup in Include.",
            client_copy::folders::HELP_ONLY,
        ),
        text(
            "foldersHelpOnlyExampleInclude",
            "Folder list: the help popup in Include: the example's Only include list.",
            client_copy::folders::HELP_ONLY_EXAMPLE_INCLUDE,
        ),
        text(
            "foldersHelpOnlyExampleExcept",
            "Folder list: the help popup in Include: the example's Exclude list.",
            client_copy::folders::HELP_ONLY_EXAMPLE_EXCEPT,
        ),
        text(
            "foldersHelpOnlyMeaning",
            "Folder list: the help popup in Include: what the two example lists do.",
            client_copy::folders::HELP_ONLY_MEANING,
        ),
        text(
            "foldersHelpShared",
            "Folder list: the help popup, in both modes: the rules are shared and never delete.",
            client_copy::folders::HELP_SHARED,
        ),
        text(
            "foldersHelpClose",
            "Folder list: the help popup's dismiss button, where the system needs one.",
            client_copy::folders::HELP_CLOSE,
        ),
        text(
            "addFolderTitle",
            "Add folder sheet: a new folder: the title.",
            client_copy::add_folder::TITLE,
        ),
        text(
            "addFolderSubtitle",
            "Add folder sheet: a new folder: the subtitle.",
            client_copy::add_folder::SUBTITLE,
        ),
        text(
            "addFolderTitleJoin",
            "Add folder sheet: joining a folder: the title.",
            client_copy::add_folder::TITLE_JOIN,
        ),
        text(
            "addFolderSubtitleJoin",
            "Add folder sheet: joining a folder: the subtitle.",
            client_copy::add_folder::SUBTITLE_JOIN,
        ),
        text(
            "addFolderPathLabel",
            "Add folder sheet: the local path's label.",
            client_copy::add_folder::PATH_LABEL,
        ),
        text(
            "addFolderPathPlaceholder",
            "Add folder sheet: the local path's placeholder.",
            client_copy::add_folder::PATH_PLACEHOLDER,
        ),
        text(
            "addFolderBrowse",
            "Add folder sheet: the button that opens the system's folder picker.",
            client_copy::add_folder::BROWSE,
        ),
        text(
            "addFolderIdLabel",
            "Add folder sheet: the ID's label.",
            client_copy::add_folder::ID_LABEL,
        ),
        text(
            "addFolderIdHint",
            "Add folder sheet: a new folder: under its ID.",
            client_copy::add_folder::ID_HINT,
        ),
        text(
            "addFolderIdHintJoin",
            "Add folder sheet: joining a folder: under its fixed ID.",
            client_copy::add_folder::ID_HINT_JOIN,
        ),
        text(
            "addFolderIdPlaceholder",
            "Add folder sheet: the ID's placeholder.",
            client_copy::add_folder::ID_PLACEHOLDER,
        ),
        text(
            "addFolderNameLabel",
            "Add folder sheet: the name's label; the daemon keeps it as the folder's description.",
            client_copy::add_folder::NAME_LABEL,
        ),
        text(
            "addFolderNamePlaceholder",
            "Add folder sheet: the name's placeholder.",
            client_copy::add_folder::NAME_PLACEHOLDER,
        ),
        text(
            "addFolderOtherDevices",
            "Add folder sheet: over the folders other devices sync and this one does not.",
            client_copy::add_folder::OTHER_DEVICES,
        ),
        text(
            "addFolderJoinChip",
            "Add folder sheet: one of those folders, as a chip that switches the sheet to joining it.",
            client_copy::add_folder::JOIN_CHIP,
        ),
        text(
            "addFolderOnDevices",
            "Add folder sheet: the chip's tooltip: the devices that have it.",
            client_copy::add_folder::ON_DEVICES,
        ),
        text(
            "addFolderPatterns",
            "Add folder sheet: the ignore patterns' disclosure, with none staged.",
            client_copy::add_folder::PATTERNS,
        ),
        text(
            "addFolderPatternsCount",
            "Add folder sheet: the ignore patterns' disclosure, with some staged.",
            client_copy::add_folder::PATTERNS_COUNT,
        ),
        text(
            "addFolderOnlyPatterns",
            "Add folder sheet: the patterns disclosure in Include, with no include line staged.",
            client_copy::add_folder::ONLY_PATTERNS,
        ),
        text(
            "addFolderOnlyPatternsCount",
            "Add folder sheet: the patterns disclosure in Include, counting the include lines.",
            client_copy::add_folder::ONLY_PATTERNS_COUNT,
        ),
        text(
            "addFolderRulesLoading",
            "Add folder sheet, joining a folder: in place of its rules while they load.",
            client_copy::add_folder::RULES_LOADING,
        ),
        text(
            "addFolderRulesUnknown",
            "Add folder sheet, joining a folder whose rules could not be loaded: under the empty rules.",
            client_copy::add_folder::RULES_UNKNOWN,
        ),
        text(
            "addFolderCancel",
            "Add folder sheet: the footer's dismiss button.",
            client_copy::add_folder::CANCEL,
        ),
        text(
            "addFolderSubmit",
            "Add folder sheet: the footer's submit button.",
            client_copy::add_folder::SUBMIT,
        ),
        text(
            "addFolderClose",
            "Add folder sheet: the header's close button, as a tooltip.",
            client_copy::add_folder::CLOSE,
        ),
        text(
            "folderPageTabFiles",
            "Folder page: the tab with the folder's files.",
            client_copy::folder_page::TAB_FILES,
        ),
        text(
            "folderPageTabChanges",
            "Folder page: the tab with the folder's latest changes, and the row menu item that opens it.",
            client_copy::folder_page::TAB_CHANGES,
        ),
        text(
            "folderPageTabOptions",
            "Folder page: the tab with the folder's settings.",
            client_copy::folder_page::TAB_OPTIONS,
        ),
        text(
            "folderPageOptions",
            "Folder page: the row menu item that opens the folder's page on its Options tab.",
            client_copy::folder_page::OPTIONS,
        ),
        text(
            "folderPageFailedOne",
            "Folder page: the banner under the header while one file keeps failing.",
            client_copy::folder_page::FAILED_ONE,
        ),
        text(
            "folderPageFailed",
            "Folder page: the banner under the header while several files keep failing.",
            client_copy::folder_page::FAILED,
        ),
        text(
            "folderPageTooLargeOne",
            "Folder page: the banner under the header while one file is over the plan's per-file limit.",
            client_copy::folder_page::TOO_LARGE_ONE,
        ),
        text(
            "folderPageTooLarge",
            "Folder page: the banner under the header while several files are over the plan's per-file limit; fill {count}.",
            client_copy::folder_page::TOO_LARGE,
        ),
        text(
            "folderPageShow",
            "Folder page: the failed banner's link to Sync details.",
            client_copy::folder_page::SHOW,
        ),
        text(
            "folderPageNameLabel",
            "Folder page: the name field's label; the daemon keeps it as the folder's description.",
            client_copy::folder_page::NAME_LABEL,
        ),
        text(
            "folderPageSave",
            "Folder page: the name field's button.",
            client_copy::folder_page::SAVE,
        ),
        text(
            "folderPageLocationLabel",
            "Folder page: the folder's location, which can't be changed.",
            client_copy::folder_page::LOCATION_LABEL,
        ),
        text(
            "folderPageDevicesTitle",
            "Folder page: the devices card's title.",
            client_copy::folder_page::DEVICES_TITLE,
        ),
        text(
            "folderPageDevicesOnlyThis",
            "Folder page: the devices card's subtitle while no other device has the folder.",
            client_copy::folder_page::DEVICES_ONLY_THIS,
        ),
        text(
            "folderPageDevicesCount",
            "Folder page: the devices card's subtitle with other devices.",
            client_copy::folder_page::DEVICES_COUNT,
        ),
        text(
            "folderPageIgnoreTitle",
            "Folder page: the ignore card's title.",
            client_copy::folder_page::IGNORE_TITLE,
        ),
        text(
            "folderPageIgnoreSubtitle",
            "Folder page: the ignore card's subtitle.",
            client_copy::folder_page::IGNORE_SUBTITLE,
        ),
        text(
            "folderPageOnlyTitle",
            "Folder page: the ignore card's title in Include.",
            client_copy::folder_page::ONLY_TITLE,
        ),
        text(
            "folderPageOnlySubtitle",
            "Folder page: the ignore card's subtitle in Include.",
            client_copy::folder_page::ONLY_SUBTITLE,
        ),
        text(
            "folderPageOnlySummary",
            "Folder page: the folder's rules in one line in Include, the include lines joined by comma and space.",
            client_copy::folder_page::ONLY_SUMMARY,
        ),
        text(
            "folderPageGlobalPatternsNone",
            "Folder page: under the patterns, with no pattern for all folders.",
            client_copy::folder_page::GLOBAL_PATTERNS_NONE,
        ),
        text(
            "folderPageGlobalPatternsOne",
            "Folder page: under the patterns, with one pattern for all folders.",
            client_copy::folder_page::GLOBAL_PATTERNS_ONE,
        ),
        text(
            "folderPageGlobalPatterns",
            "Folder page: under the patterns, with several patterns for all folders.",
            client_copy::folder_page::GLOBAL_PATTERNS,
        ),
        text(
            "folderPageEdit",
            "Folder page: the link to the patterns for all folders.",
            client_copy::folder_page::EDIT,
        ),
        text(
            "folderPageRemoveTitle",
            "Folder page: the remove card's title.",
            client_copy::folder_page::REMOVE_TITLE,
        ),
        text(
            "folderPageRemoveNoteLast",
            "Folder page: the remove card's note when the devices list says no other device has the folder.",
            client_copy::folder_page::REMOVE_NOTE_LAST,
        ),
        text(
            "folderPageRemoveNoteUnknown",
            "Folder page: the remove card's note while the devices list is unknown.",
            client_copy::folder_page::REMOVE_NOTE_UNKNOWN,
        ),
        text(
            "folderPageRemoveNoteOne",
            "Folder page: the remove card's note when one other device has the folder.",
            client_copy::folder_page::REMOVE_NOTE_ONE,
        ),
        text(
            "folderPageRemoveNoteMany",
            "Folder page: the remove card's note when several other devices have the folder.",
            client_copy::folder_page::REMOVE_NOTE_MANY,
        ),
        text(
            "folderPageRemove",
            "Folder page: the remove card's button.",
            client_copy::folder_page::REMOVE,
        ),
        text(
            "folderPageConfirm",
            "Folder page: a destructive action's confirm button.",
            client_copy::folder_page::CONFIRM,
        ),
        text(
            "folderPageCancel",
            "Folder page: a destructive action's cancel button.",
            client_copy::folder_page::CANCEL,
        ),
        text(
            "filesSubtitleAll",
            "Files page: the page's subtitle.",
            client_copy::files::SUBTITLE_ALL,
        ),
        text(
            "filesSearch",
            "Files tab: the search field's placeholder.",
            client_copy::files::SEARCH,
        ),
        text(
            "filesSearchAll",
            "Files page: the search field's placeholder.",
            client_copy::files::SEARCH_ALL,
        ),
        text(
            "filesClearSearch",
            "Files tab: the search field's clear button, as its tooltip and accessible name.",
            client_copy::files::CLEAR_SEARCH,
        ),
        text(
            "filesFilterAll",
            "Files tab: the filter chip that lists every file, as a tree.",
            client_copy::files::FILTER_ALL,
        ),
        text(
            "filesFilterPending",
            "Files tab: the filter chip for files waiting or moving.",
            client_copy::files::FILTER_PENDING,
        ),
        text(
            "filesFilterErrors",
            "Files tab: the filter chip for files that keep failing.",
            client_copy::files::FILTER_ERRORS,
        ),
        text(
            "filesExpandAll",
            "Files tab: the tree toolbar's button that opens every directory.",
            client_copy::files::EXPAND_ALL,
        ),
        text(
            "filesCollapseAll",
            "Files tab: the tree toolbar's button that closes every directory.",
            client_copy::files::COLLAPSE_ALL,
        ),
        text(
            "filesEmptyTitle",
            "Files tab: the folder has no file yet: the title.",
            client_copy::files::EMPTY_TITLE,
        ),
        text(
            "filesEmptyBody",
            "Files tab: the folder has no file yet: the body.",
            client_copy::files::EMPTY_BODY,
        ),
        text(
            "filesNoMatch",
            "Files tab: a search or a filter matched nothing.",
            client_copy::files::NO_MATCH,
        ),
        text(
            "filesNoErrors",
            "Files tab: the Errors filter matched nothing.",
            client_copy::files::NO_ERRORS,
        ),
        text(
            "filesNoErrorsAll",
            "Files page: the Errors filter matched nothing.",
            client_copy::files::NO_ERRORS_ALL,
        ),
        text(
            "filesGroupPending",
            "Files page: a folder's group: its files the Pending filter matches; fill {count}.",
            client_copy::files::GROUP_PENDING,
        ),
        text(
            "filesGroupErrors",
            "Files page: a folder's group: its files the Errors filter matches; fill {count}.",
            client_copy::files::GROUP_ERRORS,
        ),
        text(
            "filesFolderDetails",
            "Files page: a folder's group: the link that opens the folder's page.",
            client_copy::files::FOLDER_DETAILS,
        ),
        text(
            "filesNoPending",
            "Files tab: the Pending filter matched nothing, under its title.",
            client_copy::files::NO_PENDING,
        ),
        text(
            "filesLoadFailed",
            "Files tab: the list couldn't be read.",
            client_copy::files::LOAD_FAILED,
        ),
        text(
            "filesRetry",
            "Files tab: the button that reads the list again.",
            client_copy::files::RETRY,
        ),
        text(
            "filesTopOfFolder",
            "Files tab: where a file sits, when it is at the top of the folder.",
            client_copy::files::TOP_OF_FOLDER,
        ),
        text(
            "filesDetails",
            "Files tab: the inspector's title.",
            client_copy::files::DETAILS,
        ),
        text(
            "filesClose",
            "Files tab: the inspector's close button, as a tooltip.",
            client_copy::files::CLOSE,
        ),
        text(
            "filesNotFoundTitle",
            "Files tab: the picked file left the list.",
            client_copy::files::NOT_FOUND_TITLE,
        ),
        text(
            "filesNotFoundBody",
            "Files tab: the picked file left the list: why.",
            client_copy::files::NOT_FOUND_BODY,
        ),
        text(
            "filesFailedTitle",
            "Files tab: a failing file: the box's title.",
            client_copy::files::FAILED_TITLE,
        ),
        text(
            "filesFailedBody",
            "Files tab: a failing file: the box's body.",
            client_copy::files::FAILED_BODY,
        ),
        text(
            "filesTooLargeBody",
            "Files tab: a file over the plan's per-file limit: the box's body, under the reason as its title.",
            client_copy::files::TOO_LARGE_BODY,
        ),
        text(
            "filesOnThisDevice",
            "Files tab: the group about this device's copy.",
            client_copy::files::ON_THIS_DEVICE,
        ),
        text(
            "filesSize",
            "Files tab: the file's size.",
            client_copy::files::SIZE,
        ),
        text(
            "filesModified",
            "Files tab: when the file last changed on this device.",
            client_copy::files::MODIFIED,
        ),
        text(
            "filesOnTheRelay",
            "Files tab: the group about what this device last sent or received.",
            client_copy::files::ON_THE_RELAY,
        ),
        text(
            "filesContentHash",
            "Files tab: the content's short hash.",
            client_copy::files::CONTENT_HASH,
        ),
        text(
            "filesLastSynced",
            "Files tab: when this device's record of the file last changed.",
            client_copy::files::LAST_SYNCED,
        ),
        text(
            "filesNotOnRelay",
            "Files tab: the relay has no copy this device knows of.",
            client_copy::files::NOT_ON_RELAY,
        ),
        text(
            "filesRevealInFinder",
            "Files tab: the button that shows the file in the file manager, on macOS.",
            client_copy::files::REVEAL_IN_FINDER,
        ),
        text(
            "filesShowInExplorer",
            "Files tab: the button that shows the file in the file manager, on Windows.",
            client_copy::files::SHOW_IN_EXPLORER,
        ),
        text(
            "filesShowInFolder",
            "Files tab: the button that shows the file in the file manager, on Linux.",
            client_copy::files::SHOW_IN_FOLDER,
        ),
        text(
            "filesDelete",
            "Files tab: the button that deletes the file everywhere.",
            client_copy::files::DELETE,
        ),
        text(
            "filesDeleteQuestion",
            "Files tab: the delete's question while the folder's devices are not known.",
            client_copy::files::DELETE_QUESTION,
        ),
        text(
            "filesDeleteQuestionOne",
            "Files tab: the delete's question when only this device has the folder.",
            client_copy::files::DELETE_QUESTION_ONE,
        ),
        text(
            "filesDeleteQuestionMany",
            "Files tab: the delete's question with several devices.",
            client_copy::files::DELETE_QUESTION_MANY,
        ),
        text(
            "filesDeleteFailed",
            "Files tab: a refused delete, with the daemon's reason.",
            client_copy::files::DELETE_FAILED,
        ),
        text(
            "activitySubtitleLive",
            "Activity: the page's subtitle while it updates live.",
            client_copy::activity::SUBTITLE_LIVE,
        ),
        text(
            "activityPaused",
            "Activity: the page's subtitle while paused, and the paused line before anything new arrived.",
            client_copy::activity::PAUSED,
        ),
        text(
            "activityPausedNew",
            "Activity: the paused line once changes arrived while paused.",
            client_copy::activity::PAUSED_NEW,
        ),
        text(
            "activityPause",
            "Activity: the button that freezes the list.",
            client_copy::activity::PAUSE,
        ),
        text(
            "activityResume",
            "Activity: the button that brings the list up to date again.",
            client_copy::activity::RESUME,
        ),
        text(
            "activityPauseHelp",
            "Activity: the Pause button's tooltip.",
            client_copy::activity::PAUSE_HELP,
        ),
        text(
            "activityResumeHelp",
            "Activity: the Resume button's tooltip.",
            client_copy::activity::RESUME_HELP,
        ),
        text(
            "activityClear",
            "Activity: the button that empties the list (the filtered folder's rows only, under a filter).",
            client_copy::activity::CLEAR,
        ),
        text(
            "activityClearHelp",
            "Activity: the Clear button's tooltip with no folder filter.",
            client_copy::activity::CLEAR_HELP,
        ),
        text(
            "activityClearFolderHelp",
            "Activity: the Clear button's tooltip under a folder filter.",
            client_copy::activity::CLEAR_FOLDER_HELP,
        ),
        text(
            "activityClearFailed",
            "Activity: a refused Clear, under the header.",
            client_copy::activity::CLEAR_FAILED,
        ),
        text(
            "activityAllFolders",
            "Activity: the folder filter's chip that shows every folder.",
            client_copy::activity::ALL_FOLDERS,
        ),
        text(
            "activityEmptyTitle",
            "Activity: the empty list's title.",
            client_copy::activity::EMPTY_TITLE,
        ),
        text(
            "activityEmptyBody",
            "Activity: the empty list's line.",
            client_copy::activity::EMPTY_BODY,
        ),
        text(
            "activityLoadFailed",
            "Activity: a first read that failed, over a Retry button.",
            client_copy::activity::LOAD_FAILED,
        ),
        text(
            "activityToday",
            "Activity: the heading over today's changes.",
            client_copy::activity::TODAY,
        ),
        text(
            "activityYesterday",
            "Activity: the heading over yesterday's changes.",
            client_copy::activity::YESTERDAY,
        ),
        text(
            "activityFolderNamed",
            "Activity: a directory as a sentence's object: \"Deleted folder drafts\".",
            client_copy::activity::FOLDER_NAMED,
        ),
        text(
            "activityItemCount",
            "Activity: files and directories together, as a sentence's object.",
            client_copy::activity::ITEM_COUNT,
        ),
        text(
            "activityInsideOne",
            "Activity: under a new or deleted directory, the one change inside it.",
            client_copy::activity::INSIDE_ONE,
        ),
        text(
            "activityInside",
            "Activity: under a new or deleted directory, the changes inside it.",
            client_copy::activity::INSIDE,
        ),
        text(
            "activityTimes",
            "Activity: under a group whose changes all touch one path, how many times it changed.",
            client_copy::activity::TIMES,
        ),
        text(
            "activityNamesMore",
            "Activity: the first names of a group the sentence only counts, when there are more.",
            client_copy::activity::NAMES_MORE,
        ),
        text(
            "activityRenamePath",
            "Activity: a rename or a move: basenames when only the name changed, full paths for a move.",
            client_copy::activity::RENAME_PATH,
        ),
        text(
            "activityLocation",
            "Activity, and the Files page's flat list: where a change happened or a file sits: the folder, then the directory inside it.",
            client_copy::activity::LOCATION,
        ),
        text(
            "activityChangesEmptyTitle",
            "Activity: a folder's Changes tab with no change.",
            client_copy::activity::CHANGES_EMPTY_TITLE,
        ),
        text(
            "activityChangesEmptyBody",
            "Activity: a folder's Changes tab with no change: the line under the title.",
            client_copy::activity::CHANGES_EMPTY_BODY,
        ),
        text(
            "activitySeeAll",
            "Activity: under a folder's Changes tab, the link to the Activity page, filtered to the folder.",
            client_copy::activity::SEE_ALL,
        ),
        text(
            "changeWhen",
            "Change details: when the change happened.",
            client_copy::change::WHEN,
        ),
        text(
            "changeDevice",
            "Change details: the device that made the change.",
            client_copy::change::DEVICE,
        ),
        text(
            "changeFolder",
            "Change details: the synced folder the change happened in, on the Activity page.",
            client_copy::change::FOLDER,
        ),
        text(
            "changeRenamedFrom",
            "Change details: a rename or a move, the path the item had before.",
            client_copy::change::RENAMED_FROM,
        ),
        text(
            "changeRenamedTo",
            "Change details: a rename or a move, the path the item has after it.",
            client_copy::change::RENAMED_TO,
        ),
        text(
            "changeShowInFiles",
            "Change details: the button that opens the file on its folder's Files tab.",
            client_copy::change::SHOW_IN_FILES,
        ),
        text(
            "syncDetailsFailedTitle",
            "Sync details: the card of transfers the sync service keeps retrying.",
            client_copy::sync_details::FAILED_TITLE,
        ),
        text(
            "syncDetailsFailedSubtitle",
            "Sync details: that card's subtitle.",
            client_copy::sync_details::FAILED_SUBTITLE,
        ),
        text(
            "syncDetailsActiveTitle",
            "Sync details: the card of transfers moving or waiting their turn.",
            client_copy::sync_details::ACTIVE_TITLE,
        ),
        text(
            "syncDetailsWaitingTitle",
            "Sync details: that card's title while the relay is not connected.",
            client_copy::sync_details::WAITING_TITLE,
        ),
        text(
            "syncDetailsWaitingSubtitle",
            "Sync details: that card's subtitle while offline, connecting or disconnected.",
            client_copy::sync_details::WAITING_SUBTITLE,
        ),
        text(
            "syncDetailsEmptyBody",
            "Sync details: the empty page's line, under the queue's empty words.",
            client_copy::sync_details::EMPTY_BODY,
        ),
        text(
            "syncDetailsUpload",
            "Sync details: a retrying row's direction: this device sends it.",
            client_copy::sync_details::UPLOAD,
        ),
        text(
            "syncDetailsRetrying",
            "Sync details: a retrying row's state, at the end of its line.",
            client_copy::sync_details::RETRYING,
        ),
        text(
            "syncDetailsShowFile",
            "Sync details: a retrying row's button: the file in its folder's Files tab.",
            client_copy::sync_details::SHOW_FILE,
        ),
        text(
            "syncDetailsTooLargeTitle",
            "Sync details: the card of uploads over the plan's per-file limit.",
            client_copy::sync_details::TOO_LARGE_TITLE,
        ),
        text(
            "syncDetailsTooLargeSubtitle",
            "Sync details: that card's subtitle.",
            client_copy::sync_details::TOO_LARGE_SUBTITLE,
        ),
        text(
            "devicesUnknown",
            "Devices: a devices list before the account's devices are known.",
            client_copy::devices::UNKNOWN,
        ),
        text(
            "devicesThisDevice",
            "Devices: the badge on this device's row.",
            client_copy::devices::THIS_DEVICE,
        ),
        text(
            "devicesOnline",
            "Devices: the badge on an online device's row.",
            client_copy::devices::ONLINE,
        ),
        text(
            "devicesOffline",
            "Devices: the badge on an offline device's row.",
            client_copy::devices::OFFLINE,
        ),
        text(
            "devicesLastSeen",
            "Devices: an offline device's detail line, after its system.",
            client_copy::devices::LAST_SEEN,
        ),
        text(
            "devicesNoFolders",
            "Devices: the Account page's folders line of a device that syncs none.",
            client_copy::devices::NO_FOLDERS,
        ),
        text(
            "accountSignOut",
            "Account: the profile card's button.",
            client_copy::account::SIGN_OUT,
        ),
        text(
            "accountPlanTitle",
            "Account: the plan card's title.",
            client_copy::account::PLAN_TITLE,
        ),
        text(
            "accountPlanSubtitle",
            "Account: the plan card's subtitle.",
            client_copy::account::PLAN_SUBTITLE,
        ),
        text(
            "accountPlanLoading",
            "Account: the plan card before the plan's first read lands.",
            client_copy::account::PLAN_LOADING,
        ),
        text(
            "accountPlanFailed",
            "Account: the plan card when the plan's first read failed, over the reason.",
            client_copy::account::PLAN_FAILED,
        ),
        text(
            "accountTrialEnds",
            "Account: beside the plan's name while its trial runs; `days` reads, for example, 3 days.",
            client_copy::account::TRIAL_ENDS,
        ),
        text(
            "accountStorage",
            "Account: the storage meter's label.",
            client_copy::account::STORAGE,
        ),
        text(
            "accountDevices",
            "Account: the devices meter's label, and the devices card's title.",
            client_copy::account::DEVICES,
        ),
        text(
            "accountUsage",
            "Account: a meter's figures.",
            client_copy::account::USAGE,
        ),
        text(
            "accountMaxFileSize",
            "Account: the plan card's line with the largest file the account may upload.",
            client_copy::account::MAX_FILE_SIZE,
        ),
        text(
            "accountNoFileSizeLimit",
            "Account: that line's value when the account has no per-file limit.",
            client_copy::account::NO_FILE_SIZE_LIMIT,
        ),
        text(
            "accountManagePlan",
            "Account: the plan card's button to the web dashboard's Plan & billing page.",
            client_copy::account::MANAGE_PLAN,
        ),
        text(
            "accountManagePlanHelp",
            "Account: that button's tooltip.",
            client_copy::account::MANAGE_PLAN_HELP,
        ),
        text(
            "accountDevicesSubtitle",
            "Account: the devices card's subtitle.",
            client_copy::account::DEVICES_SUBTITLE,
        ),
        text(
            "accountDevicesManage",
            "Account: the devices card's button to the web dashboard.",
            client_copy::account::DEVICES_MANAGE,
        ),
        text(
            "accountDevicesManageHelp",
            "Account: that button's tooltip.",
            client_copy::account::DEVICES_MANAGE_HELP,
        ),
        text(
            "settingsGeneralTitle",
            "Settings: the general card's title.",
            client_copy::settings::GENERAL_TITLE,
        ),
        text(
            "settingsAppearance",
            "Settings: the theme picker's label.",
            client_copy::settings::APPEARANCE,
        ),
        text(
            "settingsThemeDark",
            "Settings: the dark theme.",
            client_copy::settings::THEME_DARK,
        ),
        text(
            "settingsThemeLight",
            "Settings: the light theme.",
            client_copy::settings::THEME_LIGHT,
        ),
        text(
            "settingsThemeTeal",
            "Settings: the teal theme.",
            client_copy::settings::THEME_TEAL,
        ),
        text(
            "settingsAutostart",
            "Settings: the start-at-login switch.",
            client_copy::settings::AUTOSTART,
        ),
        text(
            "settingsAutostartHint",
            "Settings: the line under the switch.",
            client_copy::settings::AUTOSTART_HINT,
        ),
        text(
            "settingsAutostartUnreadable",
            "Settings: the line under the switch once its read failed.",
            client_copy::settings::AUTOSTART_UNREADABLE,
        ),
        text(
            "settingsBackgroundNote",
            "Settings: the general card's foot.",
            client_copy::settings::BACKGROUND_NOTE,
        ),
        text(
            "settingsIgnoreTitle",
            "Settings: the ignore card's title.",
            client_copy::settings::IGNORE_TITLE,
        ),
        text(
            "settingsIgnoreSubtitle",
            "Settings: the ignore card's subtitle.",
            client_copy::settings::IGNORE_SUBTITLE,
        ),
        text(
            "settingsIgnoreFolderNote",
            "Settings: the ignore card's foot.",
            client_copy::settings::IGNORE_FOLDER_NOTE,
        ),
        text(
            "settingsConnectionTitle",
            "Settings: the connection card's title.",
            client_copy::settings::CONNECTION_TITLE,
        ),
        text(
            "settingsConnectionSubtitle",
            "Settings: the connection card's subtitle.",
            client_copy::settings::CONNECTION_SUBTITLE,
        ),
        text(
            "settingsServer",
            "Settings: the relay's address.",
            client_copy::settings::SERVER,
        ),
        text(
            "settingsServerNote",
            "Settings: under the address, the relay can't be changed here.",
            client_copy::settings::SERVER_NOTE,
        ),
        text(
            "settingsDeviceName",
            "Settings: this device's name.",
            client_copy::settings::DEVICE_NAME,
        ),
        text(
            "settingsDeviceId",
            "Settings: this device's id.",
            client_copy::settings::DEVICE_ID,
        ),
        text(
            "settingsLastSync",
            "Settings: the relay's last successful sync.",
            client_copy::settings::LAST_SYNC,
        ),
        text(
            "settingsOfflineSince",
            "Settings: under the offline box's body; time is the hour and minute.",
            client_copy::settings::OFFLINE_SINCE,
        ),
        text(
            "settingsAboutTitle",
            "Settings: the about card's title.",
            client_copy::settings::ABOUT_TITLE,
        ),
        text(
            "settingsVersion",
            "Settings: the app's version.",
            client_copy::settings::VERSION,
        ),
        text(
            "settingsUpdateAvailable",
            "Settings: the badge beside the version when a newer one is out.",
            client_copy::settings::UPDATE_AVAILABLE,
        ),
        text(
            "settingsLogs",
            "Settings: the logs row's title.",
            client_copy::settings::LOGS,
        ),
        text(
            "settingsLogsDetail",
            "Settings: the logs row's detail, both log files.",
            client_copy::settings::LOGS_DETAIL,
        ),
        text(
            "settingsShowLogs",
            "Settings: the logs row's button.",
            client_copy::settings::SHOW_LOGS,
        ),
        text(
            "settingsConfigFile",
            "Settings: the config file row's title.",
            client_copy::settings::CONFIG_FILE,
        ),
        text(
            "settingsConfigFileDetail",
            "Settings: the config file row's detail.",
            client_copy::settings::CONFIG_FILE_DETAIL,
        ),
        text(
            "settingsEditConfig",
            "Settings: the config file row's button.",
            client_copy::settings::EDIT_CONFIG,
        ),
        text(
            "gatesStarting",
            "Gates: the spinner's line while the sync service starts.",
            client_copy::gates::STARTING,
        ),
        text(
            "gatesLoading",
            "Gates: the spinner's line while the first loads run.",
            client_copy::gates::LOADING,
        ),
        text(
            "gatesDetails",
            "Gates: a failure screen's disclosure over the raw reason.",
            client_copy::gates::DETAILS,
        ),
        text(
            "gatesRetry",
            "Gates: a failure screen's button that runs the failed step again.",
            client_copy::gates::RETRY,
        ),
        text(
            "gatesServiceTitle",
            "Gates: the sync service couldn't be started or reached: the title.",
            client_copy::gates::SERVICE_TITLE,
        ),
        text(
            "gatesServiceBody",
            "Gates: the sync service couldn't be started or reached: the body.",
            client_copy::gates::SERVICE_BODY,
        ),
        text(
            "gatesConfigTitle",
            "Gates: the configuration couldn't be loaded: the title.",
            client_copy::gates::CONFIG_TITLE,
        ),
        text(
            "gatesConfigBody",
            "Gates: the configuration couldn't be loaded: the body.",
            client_copy::gates::CONFIG_BODY,
        ),
        text(
            "gatesWelcomeTitle",
            "Sign-in: the title.",
            client_copy::gates::WELCOME_TITLE,
        ),
        text(
            "gatesWelcomeBody",
            "Sign-in: the body.",
            client_copy::gates::WELCOME_BODY,
        ),
        text(
            "gatesSignInWithGoogle",
            "Sign-in: the Google button.",
            client_copy::gates::SIGN_IN_WITH_GOOGLE,
        ),
        text(
            "gatesSigningIn",
            "Sign-in: the Google button while the sign-in starts.",
            client_copy::gates::SIGNING_IN,
        ),
        text(
            "gatesBrowserTitle",
            "Sign-in's browser step: the title.",
            client_copy::gates::BROWSER_TITLE,
        ),
        text(
            "gatesBrowserBody",
            "Sign-in's browser step: the body.",
            client_copy::gates::BROWSER_BODY,
        ),
        text(
            "gatesBrowserFallback",
            "Sign-in's browser step: the line over the sign-in link.",
            client_copy::gates::BROWSER_FALLBACK,
        ),
        text(
            "gatesCancel",
            "Sign-in's browser step: the button that ends the attempt.",
            client_copy::gates::CANCEL,
        ),
        text(
            "gatesDeviceLimitBody",
            "Sign-in's device limit: the body, with the plan's counts.",
            client_copy::gates::DEVICE_LIMIT_BODY,
        ),
        text(
            "gatesTryAgain",
            "Sign-in's device limit: the button that starts a new sign-in.",
            client_copy::gates::TRY_AGAIN,
        ),
        text(
            "gatesRelay",
            "Sign-in: the line under the card, the relay's address.",
            client_copy::gates::RELAY,
        ),
        text(
            "gatesRelayNotConfigured",
            "Sign-in: the relay line's address when none is set.",
            client_copy::gates::RELAY_NOT_CONFIGURED,
        ),
    ],
};

/// The tables the script can ask for, by their command-line name.
fn table(name: &str) -> Option<&'static Table> {
    match name {
        "policy" => Some(&POLICY),
        "layout" => Some(&LAYOUT),
        "routes" => Some(&ROUTES),
        "copy" => Some(&COPY),
        _ => None,
    }
}

/// The one-line `// GENERATED …` banner every generated file starts with.
fn banner(table: &Table) -> String {
    format!(
        "// GENERATED by `scripts/gen_ipc_contract.sh` from `syncden-ipc-contract` (`{}`). DO NOT EDIT.\n\n",
        table.source
    )
}

/// A quoted, escaped string literal valid in both Swift and TypeScript
/// (Rust's `Debug` form: double quotes, backslash escapes). A character that
/// form writes as `\u{…}` is valid in neither, so the tables hold none (see
/// the `tables_are_renderable` test).
fn quoted(s: &str) -> String {
    format!("{s:?}")
}

/// Render the Swift source: `public enum <name> { public static let … }`,
/// public because the shared package `SyncdenKit` holds it for both apps.
fn render_swift(table: &Table) -> String {
    let mut out = banner(table);
    out.push_str("import Foundation\n\n");
    for line in table.doc {
        let _ = writeln!(out, "/// {line}");
    }
    if table.has_durations() {
        out.push_str("/// Durations are seconds.\n");
    }
    let _ = writeln!(out, "public enum {} {{", table.name);
    for entry in table.entries {
        let _ = writeln!(out, "    /// {}", entry.doc);
        let decl = match &entry.value {
            // `Duration::as_secs_f64` is exact for the millisecond-granular
            // values exported here, and `{}` prints the shortest
            // round-tripping literal.
            Value::Duration(d) => format!("{}: TimeInterval = {}", entry.name, d.as_secs_f64()),
            Value::Int(i) => format!("{}: {} = {i}", entry.name, table.swift_int),
            Value::Str(s) => format!("{}: String = {}", entry.name, quoted(s)),
            Value::StrList(items) => {
                let items: Vec<String> = items.iter().map(|s| quoted(s)).collect();
                format!("{}: [String] = [{}]", entry.name, items.join(", "))
            }
        };
        let _ = writeln!(out, "    public static let {decl}");
    }
    out.push_str("}\n");
    out
}

/// Render the TypeScript source: `export const <name> = { … } as const`.
fn render_typescript(table: &Table) -> String {
    let mut out = banner(table);
    out.push_str("/**\n");
    for line in table.doc {
        let _ = writeln!(out, " * {line}");
    }
    if table.has_durations() {
        out.push_str(" * Durations are integer milliseconds (`Ms` suffix).\n");
    }
    out.push_str(" */\n");
    let _ = writeln!(out, "export const {} = {{", table.name);
    for entry in table.entries {
        let _ = writeln!(out, "\t/** {} */", entry.doc);
        let decl = match &entry.value {
            Value::Duration(d) => format!("{}Ms: {}", entry.name, d.as_millis()),
            Value::Int(i) => format!("{}: {i}", entry.name),
            Value::Str(s) => format!("{}: {}", entry.name, quoted(s)),
            Value::StrList(items) => {
                let items: Vec<String> = items.iter().map(|s| quoted(s)).collect();
                format!("{}: [{}]", entry.name, items.join(", "))
            }
        };
        let _ = writeln!(out, "\t{decl},");
    }
    out.push_str("} as const;\n");
    out
}

/// The package of the Android app's generated contract files; `typeshare`
/// writes the wire types into the same one (`scripts/gen_ipc_contract.sh`).
const KOTLIN_PACKAGE: &str = "app.syncden.contract";

/// A quoted, escaped Kotlin string literal: [`quoted`], plus the `$` that
/// would otherwise start a string template.
fn kotlin_quoted(s: &str) -> String {
    quoted(s).replace('$', "\\$")
}

/// Render the Kotlin source: `object <name> { const val … }`.
fn render_kotlin(table: &Table) -> String {
    let mut out = banner(table);
    let _ = writeln!(out, "package {KOTLIN_PACKAGE}\n");
    if table.has_durations() {
        out.push_str("import kotlin.time.Duration\n");
        out.push_str("import kotlin.time.Duration.Companion.milliseconds\n\n");
    }
    out.push_str("/**\n");
    for line in table.doc {
        let _ = writeln!(out, " * {line}");
    }
    out.push_str(" */\n");
    let _ = writeln!(out, "object {} {{", table.name);
    for entry in table.entries {
        let _ = writeln!(out, "    /** {} */", entry.doc);
        // `const val` takes a primitive or a String; anything built at run
        // time is a plain `val`.
        let decl = match &entry.value {
            Value::Duration(d) => format!(
                "val {}: Duration = {}.milliseconds",
                entry.name,
                d.as_millis()
            ),
            Value::Int(i) => format!("const val {}: {} = {i}", entry.name, table.kotlin_int),
            Value::Str(s) => format!("const val {}: String = {}", entry.name, kotlin_quoted(s)),
            Value::StrList(items) => {
                let items: Vec<String> = items.iter().map(|s| kotlin_quoted(s)).collect();
                format!(
                    "val {}: List<String> = listOf({})",
                    entry.name,
                    items.join(", ")
                )
            }
        };
        let _ = writeln!(out, "    {decl}");
    }
    out.push_str("}\n");
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rendered = match args.as_slice() {
        [lang, which] => match (lang.as_str(), table(which)) {
            ("swift", Some(t)) => Some(render_swift(t)),
            ("ts", Some(t)) => Some(render_typescript(t)),
            ("kotlin", Some(t)) => Some(render_kotlin(t)),
            _ => None,
        },
        _ => None,
    };
    let Some(source) = rendered else {
        eprintln!("usage: ipc-contract-constants <swift|ts|kotlin> <policy|layout|routes|copy>");
        return ExitCode::from(2);
    };
    print!("{source}");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table exercising every value kind, so the renderers are proved for
    /// variants the committed tables do not use yet.
    const SAMPLE: Table = Table {
        source: "sample.rs",
        name: "Sample",
        swift_int: "Int",
        kotlin_int: "Long",
        doc: &["Sample doc."],
        entries: &[
            Entry {
                name: "halfSecond",
                doc: "A duration.",
                value: Value::Duration(Duration::from_millis(500)),
            },
            Entry {
                name: "count",
                doc: "An int.",
                value: Value::Int(42),
            },
            Entry {
                name: "label",
                doc: "A string with a \"quote\".",
                value: Value::Str("say \"hi\""),
            },
            Entry {
                name: "oneLiner",
                doc: "Shell metacharacters that neither language may escape.",
                value: Value::Str("sh -c 'curl -fsSL $URL | sh' `x` \\ done"),
            },
            Entry {
                name: "codes",
                doc: "A list.",
                value: Value::StrList(&["AT", "BE"]),
            },
        ],
    };

    /// Every committed table (and the sample) must render into every
    /// language without truncation, a broken comment or an escape only Rust
    /// reads.
    #[test]
    fn tables_are_renderable() {
        for table in [&POLICY, &LAYOUT, &ROUTES, &COPY, &SAMPLE] {
            for line in table.doc {
                assert!(!line.contains("*/") && !line.contains('\n'), "{line}");
            }
            assert!(!render_swift(table).contains("\\u{"), "{}", table.name);
            let mut names: Vec<&str> = table.entries.iter().map(|e| e.name).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), table.entries.len(), "{}", table.name);
            for entry in table.entries {
                assert!(
                    !entry.doc.contains("*/") && !entry.doc.contains('\n'),
                    "{}",
                    entry.name
                );
                if let Value::Duration(d) = entry.value {
                    assert_eq!(
                        d.subsec_nanos() % 1_000_000,
                        0,
                        "{} is not whole ms",
                        entry.name
                    );
                }
            }
        }
    }

    #[test]
    fn swift_output_names_every_policy_entry_once() {
        let swift = render_swift(&POLICY);
        for entry in POLICY.entries {
            let decl = format!("static let {}:", entry.name);
            assert_eq!(swift.matches(&decl).count(), 1, "{}", entry.name);
        }
        assert!(swift.contains("enum ContractPolicy {\n"));
        assert!(swift.contains("static let requestTimeout: TimeInterval = 30\n"));
        assert!(swift.contains("static let spawnInitialPingTimeout: TimeInterval = 0.5\n"));
    }

    #[test]
    fn typescript_output_names_every_policy_entry_once_durations_in_milliseconds() {
        let ts = render_typescript(&POLICY);
        for entry in POLICY.entries {
            let suffix = if matches!(entry.value, Value::Duration(_)) {
                "Ms"
            } else {
                ""
            };
            let decl = format!("\t{}{suffix}: ", entry.name);
            assert_eq!(ts.matches(&decl).count(), 1, "{}", entry.name);
        }
        assert!(ts.contains("export const ContractPolicy = {\n"));
        assert!(ts.contains("\trequestTimeoutMs: 30000,\n"));
        assert!(ts.contains("\tspawnInitialPingTimeoutMs: 500,\n"));
        assert!(ts.contains("\tmaxLogBytes: 8388608,\n"));
        assert!(ts.contains("\turlAllowedSchemes: [\"http\", \"https\"],\n"));
        assert!(ts.contains("\turlUnsafeChars: \"&^<>|\\\"'`%\",\n"));
        assert!(ts.ends_with("} as const;\n"));
    }

    #[test]
    fn layout_output_names_every_entry_once_as_an_integer() {
        let swift = render_swift(&LAYOUT);
        let ts = render_typescript(&LAYOUT);
        for entry in LAYOUT.entries {
            assert!(matches!(entry.value, Value::Int(_)), "{}", entry.name);
            if let Value::Int(v) = entry.value {
                let swift_decl = format!("static let {}: CGFloat = {v}\n", entry.name);
                let ts_decl = format!("\t{}: {v},\n", entry.name);
                assert_eq!(swift.matches(&swift_decl).count(), 1, "{}", entry.name);
                assert_eq!(ts.matches(&ts_decl).count(), 1, "{}", entry.name);
            }
        }
        assert!(swift.contains("enum ContractLayout {\n"));
        assert!(ts.contains("export const ContractLayout = {\n"));
    }

    #[test]
    fn table_lookup_knows_every_table_and_nothing_else() {
        assert!(table("policy").is_some_and(|t| t.name == "ContractPolicy"));
        assert!(table("layout").is_some_and(|t| t.name == "ContractLayout"));
        assert!(table("routes").is_some_and(|t| t.name == "ContractRoutes"));
        assert!(table("copy").is_some_and(|t| t.name == "ContractCopy"));
        assert!(table("Policy").is_none());
    }

    /// `error_upload` → `ErrorUpload`: the suffix a variant's entry carries.
    fn pascal_case(wire_token: &str) -> String {
        wire_token
            .split('_')
            .map(|word| {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_ascii_uppercase().to_string() + chars.as_str()
                })
            })
            .collect()
    }

    fn assert_copy_entry(group: &str, wire_token: &str, expected: &str) {
        let name = format!("{group}{}", pascal_case(wire_token));
        let entry = COPY.entries.iter().find(|e| e.name == name);
        assert!(
            entry.is_some_and(|e| matches!(e.value, Value::Str(s) if s == expected)),
            "ContractCopy.{name} is missing or is not {expected:?}"
        );
    }

    /// A client's exhaustive switch maps each variant to the entry of the
    /// same name, so every variant has one and it holds that variant's text.
    #[test]
    fn copy_table_has_the_text_of_every_variant() {
        for event_type in FileEventType::ALL {
            let token = event_type.as_str();
            assert_copy_entry("activity", token, activity_label(event_type));
            assert_copy_entry("queueVerb", token, queue_verb(event_type));
        }
        for status in FileStatus::ALL {
            let token = status.as_str();
            assert_copy_entry("fileStatus", token, file_status_label(status));
            assert_copy_entry("queuePill", token, queue_pill_label(status));
        }
        for reason in FailReason::ALL {
            assert_copy_entry("failReason", reason.as_str(), fail_reason_label(reason));
        }
        for reason in ConfigDamageReason::ALL {
            assert_copy_entry(
                "configDamageBody",
                reason.as_str(),
                client_copy::config_damage::body(reason),
            );
        }
    }

    /// The watch statuses are strings, so no client switch fails to compile
    /// when one is added: this is what notices a status with no badge.
    #[test]
    fn copy_table_has_a_badge_for_every_watch_status() {
        for status in syncden_ipc_contract::folders::watch_status::ALL {
            let name = format!("watchBadge{}", pascal_case(status));
            assert!(
                COPY.entries.iter().any(|e| e.name == name),
                "ContractCopy.{name} is missing"
            );
        }
    }

    #[test]
    fn kotlin_output_is_an_object_in_the_contract_package() {
        let policy = render_kotlin(&POLICY);
        assert!(policy.contains("\npackage app.syncden.contract\n"));
        assert!(policy.contains("import kotlin.time.Duration.Companion.milliseconds\n"));
        assert!(policy.contains("object ContractPolicy {\n"));
        assert!(policy.contains("    val requestTimeout: Duration = 30000.milliseconds\n"));
        assert!(policy.contains("    const val maxLogBytes: Long = 8388608\n"));
        assert!(
            policy.contains(
                "    val urlAllowedSchemes: List<String> = listOf(\"http\", \"https\")\n"
            )
        );
        for entry in POLICY.entries {
            let decl = format!("val {}: ", entry.name);
            assert_eq!(policy.matches(&decl).count(), 1, "{}", entry.name);
        }

        let layout = render_kotlin(&LAYOUT);
        assert!(!layout.contains("import "), "no durations, no imports");
        assert!(layout.contains("    const val sidebarWidth: Int = 224\n"));

        let routes = render_kotlin(&ROUTES);
        assert!(routes.contains("    const val folders: String = \"/api/folders\"\n"));
        assert!(render_kotlin(&COPY).contains("    const val watchBadgeUnarmed: String = "));
    }

    /// `$` starts a string template in Kotlin and nowhere else.
    #[test]
    fn kotlin_strings_escape_the_template_sigil() {
        let kotlin = render_kotlin(&SAMPLE);
        assert!(kotlin.contains(
            "const val oneLiner: String = \"sh -c 'curl -fsSL \\$URL | sh' `x` \\\\ done\"\n"
        ));
        assert!(kotlin.contains("const val label: String = \"say \\\"hi\\\"\"\n"));
        assert!(kotlin.contains("val halfSecond: Duration = 500.milliseconds\n"));
        assert!(kotlin.contains("val codes: List<String> = listOf(\"AT\", \"BE\")\n"));
    }

    /// The route table is complete: every client-facing `pub const` in
    /// `routes.rs` reaches the Swift output, so a route added to the crate
    /// without a table entry fails here rather than 404ing on macOS.
    #[test]
    fn every_route_constant_reaches_the_swift_output() {
        let source = include_str!("../routes.rs");
        let swift = render_swift(&ROUTES);
        let mut seen = 0;
        for line in source.lines() {
            let Some(rest) = line.trim().strip_prefix("pub const ") else {
                continue;
            };
            if !rest.contains(": &str") {
                continue; // not a path (the enum, a Duration)
            }
            // A wrapped declaration (`= ` at the line end, the literal on
            // the next) would slip past the split below unseen, so a route
            // constant must fit on one line for this test to vouch for it.
            assert!(
                rest.ends_with(';'),
                "{rest}: keep the literal on the declaration's line"
            );
            let (name, tail) = rest
                .split_once(": &str = ")
                .expect("a route constant is a one-line `NAME: &str = \"…\";` declaration");
            if name.ends_with("_PATTERN") {
                continue; // axum templates, the daemon's alone
            }
            let literal = tail.trim_end_matches(';').trim();
            assert!(
                swift.contains(&format!(" = {literal}\n")),
                "{name} ({literal}) is missing from ContractRoutes"
            );
            seen += 1;
        }
        assert_eq!(seen, 28, "routes.rs gained or lost a client-facing route");
        for action in [
            FolderAction::Pause,
            FolderAction::Resume,
            FolderAction::Sync,
            FolderAction::Status,
        ] {
            assert!(swift.contains(&format!(" = \"{}\"\n", action.as_str())));
        }
        assert!(swift.contains("static let folders: String = \"/api/folders\"\n"));
        assert!(swift.contains("static let queryFolder: String = \"folder\"\n"));
    }

    #[test]
    fn every_value_kind_renders_in_both_languages() {
        let swift = render_swift(&SAMPLE);
        assert!(swift.contains("static let halfSecond: TimeInterval = 0.5\n"));
        assert!(swift.contains("static let count: Int = 42\n"));
        assert!(swift.contains("static let label: String = \"say \\\"hi\\\"\"\n"));
        assert!(swift.contains(
            "static let oneLiner: String = \"sh -c 'curl -fsSL $URL | sh' `x` \\\\ done\"\n"
        ));
        assert!(swift.contains("static let codes: [String] = [\"AT\", \"BE\"]\n"));

        let ts = render_typescript(&SAMPLE);
        assert!(ts.contains("\thalfSecondMs: 500,\n"));
        assert!(ts.contains("\tcount: 42,\n"));
        assert!(ts.contains("\tlabel: \"say \\\"hi\\\"\",\n"));
        assert!(ts.contains("\toneLiner: \"sh -c 'curl -fsSL $URL | sh' `x` \\\\ done\",\n"));
        assert!(ts.contains("\tcodes: [\"AT\", \"BE\"],\n"));
    }
}
