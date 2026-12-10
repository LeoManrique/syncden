//! The user-visible text every client words identically: the label or the
//! sentence that goes with a contract enum or vocabulary, and the fixed words
//! of the app's frame (page names, headers, tooltips). The clients read the
//! generated `ContractCopy`, printed from this module by the
//! `ipc-contract-constants` bin.
//!
//! Only text lives here; colours, icons and layout are each client's own. The
//! functions over an enum are exhaustive matches, so a new variant does not
//! compile until it has its text. A text that carries a value names it in
//! braces, `{count}`, and each client fills it in with its own `fillCopy`.

use crate::activity::FileEventType;
use crate::files::{FailReason, FileStatus};
use crate::folders::ConfigDamageReason;

/// The Activity feed's label for a file event: what happened, past tense.
#[must_use]
pub const fn activity_label(event_type: FileEventType) -> &'static str {
    match event_type {
        FileEventType::Created => "Created",
        FileEventType::Modified => "Modified",
        FileEventType::Deleted => "Deleted",
        FileEventType::Renamed => "Renamed",
    }
}

/// The Sync details page's label for a queued upload: what is about to happen, as a
/// verb.
#[must_use]
pub const fn queue_verb(event_type: FileEventType) -> &'static str {
    match event_type {
        FileEventType::Created => "Create",
        FileEventType::Modified => "Modify",
        FileEventType::Deleted => "Delete",
        FileEventType::Renamed => "Rename",
    }
}

/// The Sync details page's label for a download row, which has no verb of its own.
pub const QUEUE_DOWNLOAD: &str = "Download";

/// The Files tab's label for a file's status. A deletion not yet announced
/// reads as pending, and the three error statuses read alike: which transfer
/// failed is the Sync details page's detail.
#[must_use]
pub const fn file_status_label(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Synced => "Synced",
        FileStatus::Pending | FileStatus::PendingDelete => "Pending",
        FileStatus::Uploading => "Uploading",
        FileStatus::Downloading => "Downloading",
        FileStatus::ErrorUpload | FileStatus::ErrorDownload | FileStatus::ErrorSave => "Error",
        FileStatus::Ignored => "Ignored",
    }
}

/// Why a transfer failed, on its Sync details row and in the Files
/// inspector. A file over the plan's per-file limit reads
/// [`TOO_LARGE_FOR_LIMIT`] instead while the limit is known.
#[must_use]
pub const fn fail_reason_label(reason: FailReason) -> &'static str {
    match reason {
        FailReason::FileTooLarge => "Too large for your plan",
        FailReason::StorageFull => "Storage full",
        FailReason::RelayRejected => "Refused by the relay",
        FailReason::Unreadable => "Couldn't read the file",
        FailReason::RelayUnavailable => "Relay unavailable",
        FailReason::DownloadFailed => "Couldn't save the download",
    }
}

/// A file over the plan's per-file limit, while the limit is known; `size`
/// is the limit, formatted.
pub const TOO_LARGE_FOR_LIMIT: &str = "Over the {size} limit for your plan";

/// The status pill of a Sync details row, and the Files tab's status, for a
/// file over the plan's per-file limit: it waits, it does not retry.
pub const TOO_LARGE: &str = "Too large";

/// A Sync details row's status pill. A failed transfer is one the core
/// retries, and the statuses a queue row never carries read as pending. A
/// file over the per-file limit reads [`TOO_LARGE`] instead.
#[must_use]
pub const fn queue_pill_label(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Uploading => "Uploading",
        FileStatus::Downloading => "Downloading",
        FileStatus::ErrorUpload | FileStatus::ErrorDownload => "Retrying...",
        FileStatus::Pending
        | FileStatus::PendingDelete
        | FileStatus::Synced
        | FileStatus::ErrorSave
        | FileStatus::Ignored => "Pending",
    }
}

/// The relay connection pill and the Settings connection box. Keyed by
/// [`crate::relay::relay_status`], [`crate::relay::offline_reason`] and
/// [`crate::relay::relay_error_code`]; a code outside those sets gets the
/// `*_OTHER` text, so an additive code never breaks a client.
pub mod relay {
    /// The pill for `connected`.
    pub const PILL_CONNECTED: &str = "Connected";
    /// The pill for `connecting`.
    pub const PILL_CONNECTING: &str = "Connecting...";
    /// The pill for any other status.
    pub const PILL_DISCONNECTED: &str = "Disconnected";

    /// The pill for `offline` with the `server` reason.
    pub const OFFLINE_PILL_SERVER: &str = "Relay unavailable";
    /// The pill for `offline` with any other reason.
    pub const OFFLINE_PILL_OTHER: &str = "Offline";
    /// The settings-box body for `offline` with the `server` reason.
    pub const OFFLINE_BODY_SERVER: &str = "The relay server is temporarily unavailable. Changes are tracked locally and will sync automatically once it recovers.";
    /// The settings-box body for `offline` with any other reason.
    pub const OFFLINE_BODY_OTHER: &str = "You're offline. Changes are tracked locally and will sync automatically when the connection returns.";

    /// The pill for the `unauthorized` error code.
    pub const ERROR_PILL_UNAUTHORIZED: &str = "Session expired";
    /// The pill for the `device_limit_exceeded` error code.
    pub const ERROR_PILL_DEVICE_LIMIT: &str = "Device limit reached";
    /// The pill for any other error code.
    pub const ERROR_PILL_OTHER: &str = "Sync error";

    /// The settings-box headline for the `unauthorized` error code.
    pub const ERROR_HEADLINE_UNAUTHORIZED: &str =
        "Your session has expired. Sign in again to resume syncing.";
    /// The settings-box headline for the `device_limit_exceeded` error code.
    pub const ERROR_HEADLINE_DEVICE_LIMIT: &str = "You've reached your device limit.";
    /// The settings-box headline for any other error code; the daemon's own
    /// message, when it sent one, goes under it.
    pub const ERROR_HEADLINE_OTHER: &str = "Something went wrong talking to the relay.";
}

/// The folder row's watch badge and the line under it. Keyed by
/// [`crate::folders::watch_status`] and [`crate::folders::error_reason`]. A
/// reason outside that set is shown as the daemon sent it.
pub mod watch {
    /// The badge for `watching`.
    pub const BADGE_WATCHING: &str = "Active";
    /// The badge for `paused`.
    pub const BADGE_PAUSED: &str = "Paused";
    /// The badge for `degraded`.
    pub const BADGE_DEGRADED: &str = "Degraded";
    /// The badge for `unarmed`.
    pub const BADGE_UNARMED: &str = "On demand";
    /// The badge for `on_demand`.
    pub const BADGE_ON_DEMAND: &str = "Scan-based";
    /// The badge for `error`.
    pub const BADGE_ERROR: &str = "Not syncing";

    /// The line under a `degraded` row.
    pub const EXPLAIN_DEGRADED: &str =
        "The live watcher couldn't start; changes are picked up by periodic scans.";
    /// The line under an `unarmed` row.
    pub const EXPLAIN_UNARMED: &str = "The live watcher couldn't start; this folder syncs when the app opens and when you sync it.";
    /// The line under an `error` row with no reason.
    pub const EXPLAIN_ERROR: &str = "Nothing is watching this folder.";
    /// The line under an `error` row with the `root missing` reason.
    pub const EXPLAIN_ROOT_MISSING: &str = "The folder's path can't be found. Reconnect the drive or put the folder back and syncing resumes.";
    /// The line under an `error` row with the `root is not a directory` reason.
    pub const EXPLAIN_ROOT_NOT_A_DIRECTORY: &str = "The folder's path is not a directory.";
    /// The line under an `error` row with the `root unreadable` reason.
    pub const EXPLAIN_ROOT_UNREADABLE: &str = "The folder can't be read. Check its permissions.";
    /// The line under an `error` row with the `folder marker missing` reason.
    pub const EXPLAIN_MARKER_MISSING: &str = "The folder is empty and its marker file is gone — a bare mount point or an empty directory in its place. Add a file to it, or remove and re-add the folder, to confirm it.";
}

/// The damaged configuration on Home's status card: the daemon found
/// `sync-folders.yaml`, could not use it, and kept it exactly as it is.
pub mod config_damage {
    use super::ConfigDamageReason;

    /// The card's title.
    pub const HEADLINE: &str = "Your folder configuration couldn't be read";
    /// What the daemon did not do: the file still holds the folder set and
    /// this device's identity.
    pub const PRESERVED: &str = "It has been left untouched: no folder is syncing and settings changes are refused until you repair it, or move it aside for a fresh start, and restart Syncden.";
    /// The card's button.
    pub const CTA: &str = "Open file";

    /// The line that says what is wrong with the file.
    #[must_use]
    pub const fn body(reason: ConfigDamageReason) -> &'static str {
        match reason {
            ConfigDamageReason::Unreadable => {
                "Syncden couldn't read the file. Check its permissions."
            }
            ConfigDamageReason::Unparseable => {
                "The file is not a valid configuration — the shape an interrupted write leaves behind."
            }
            ConfigDamageReason::Empty => {
                "The file is empty — the shape an interrupted write leaves behind."
            }
        }
    }
}

/// The app's frame: the page names, the page headers' subtitles, the
/// sidebar's tooltips and its storage meter.
pub mod shell {
    /// The Home page.
    pub const PAGE_HOME: &str = "Home";
    /// The Files page: every folder's files.
    pub const PAGE_FILES: &str = "Files";
    /// The Activity page.
    pub const PAGE_ACTIVITY: &str = "Activity";
    /// The Account page.
    pub const PAGE_ACCOUNT: &str = "Account";
    /// The Settings page.
    pub const PAGE_SETTINGS: &str = "Settings";

    /// The sidebar brand's tooltip: a click goes Home.
    pub const BRAND_HELP: &str = "Go to Home";
    /// The sidebar account row's tooltip.
    pub const ACCOUNT_HELP: &str = "Account and plan";
    /// The tooltip of a text one click selects whole: the install command,
    /// the sign-in link.
    pub const SELECT_TO_COPY_HELP: &str = "Click to select, then copy";
    /// Where the install command can't run (Windows, an unknown host): the
    /// link to the newer version's release page.
    pub const DOWNLOAD_RELEASE: &str = "Download from GitHub";

    /// The Account page's subtitle.
    pub const ACCOUNT_SUBTITLE: &str = "Your plan, storage and devices";
    /// The profile card's line under the email.
    pub const SIGNED_IN_WITH_GOOGLE: &str = "Signed in with Google";
    /// The Settings page's subtitle. Each client follows it with " · " and
    /// its Settings shortcut.
    pub const SETTINGS_SUBTITLE: &str = "Appearance, ignore patterns and troubleshooting";

    /// The storage meter at the sidebar's foot: its label.
    pub const STORAGE_LABEL: &str = "Storage";
    /// The meter's plan, beside the label.
    pub const STORAGE_PLAN: &str = "{plan} plan";
    /// The meter's line under the bar: two formatted sizes.
    pub const STORAGE_USED: &str = "{used} of {quota} used";
    /// The meter's tooltip: a click opens Account.
    pub const STORAGE_HELP: &str = "Storage on your plan";

    /// The page Home's status card opens: what is moving and what couldn't
    /// sync.
    pub const PAGE_SYNC_DETAILS: &str = "Sync details";
}

/// The work queue in a few words, the parts each client joins with " · ":
/// the status card while files move, and the Sync details header.
pub mod queue {
    /// Rows being uploaded.
    pub const UPLOADING: &str = "{count} uploading";
    /// Rows waiting their turn.
    pub const PENDING: &str = "{count} pending";
    /// Rows being downloaded.
    pub const DOWNLOADING: &str = "{count} downloading";
    /// Rows the sync service keeps retrying.
    pub const RETRYING: &str = "{count} retrying";
    /// Rows over the plan's per-file limit, which wait without retrying.
    pub const TOO_LARGE: &str = "{count} too large";
    /// No row listed.
    pub const EMPTY: &str = "All files synced";
}

/// Home's status card and the line at Home's foot. The card says the issue
/// the user focuses on (the most urgent unless they picked another from the
/// "Also" line) or, with none, what the app is doing. An issue's title
/// reuses the [`status`] line's words where they already make a sentence,
/// and a relay or configuration issue reuses the [`relay`] and
/// [`config_damage`] texts. A `{names}` is a list the client builds with the
/// `NAMES_*` texts.
pub mod home {
    /// No folder yet: the title.
    pub const NOTHING_YET_TITLE: &str = "Nothing is syncing yet";
    /// No folder yet: the body.
    pub const NOTHING_YET_BODY: &str =
        "Add a folder and its files stay the same on all your devices.";
    /// Connecting: the body under the relay's own "Connecting..." title.
    pub const CONNECTING_BODY: &str = "Reaching the relay. Changes are tracked locally meanwhile.";
    /// Not connected and not trying: the body under the relay's own
    /// "Disconnected" title.
    pub const DISCONNECTED_BODY: &str =
        "Syncden isn't connected to the relay. Changes are tracked locally meanwhile.";
    /// Files moving: the link to Sync details beside the bar.
    pub const DETAILS: &str = "Details";
    /// Nothing moving: the title.
    pub const UP_TO_DATE_TITLE: &str = "Everything is up to date";
    /// Nothing moving, one folder: the body.
    pub const UP_TO_DATE_BODY_ONE: &str = "Your folder matches your other devices.";
    /// Nothing moving, several folders: the body.
    pub const UP_TO_DATE_BODY_MANY: &str = "Your {count} folders match your other devices.";

    /// The app and its sync service are different builds: the title.
    pub const RELAUNCH_TITLE: &str = "Relaunch Syncden to finish updating";
    /// Different builds: the body, with both versions.
    pub const RELAUNCH_BODY: &str =
        "This app (v{app}) and its sync service (v{service}) are different versions.";
    /// Different builds: the action.
    pub const RELAUNCH_ACTION: &str = "Relaunch";

    /// The relay refused the session: the title.
    pub const SESSION_EXPIRED_TITLE: &str = "Your session has expired";
    /// The relay refused the session: the body.
    pub const SESSION_EXPIRED_BODY: &str = "Sign in again to resume syncing. Your files are safe; changes wait on this device until then.";
    /// The relay refused the session: the action, which signs out so the sign-in screen opens.
    pub const SIGN_IN_AGAIN: &str = "Sign in again";
    /// The plan's device limit: the body under the relay's headline.
    pub const DEVICE_LIMIT_BODY: &str = "Remove a device you no longer use, or upgrade your plan.";
    /// The plan's device limit: the action, which opens the web dashboard's devices.
    pub const MANAGE_DEVICES: &str = "Manage devices";
    /// The storage issues' action, and a too-large card's second one when a
    /// larger plan would take the files: opens the web dashboard's Plan &
    /// billing page.
    pub const MANAGE_PLAN: &str = "Manage plan";
    /// Any other relay error: the body under the relay's headline.
    pub const RELAY_ERROR_BODY: &str = "Syncing is stopped. Syncden keeps trying to reconnect.";
    /// Any other relay error: the action, which opens Settings, whose
    /// Connection card shows the error's details.
    pub const SHOW_CONNECTION: &str = "Connection details";

    /// Several folders can't be watched: the body.
    pub const FOLDERS_UNAVAILABLE_BODY: &str =
        "Nothing is watching these folders, so their changes don't sync.";

    /// Offline because the relay answers with an error: the title.
    pub const OFFLINE_TITLE_SERVER: &str = "The relay is unavailable";
    /// Offline for any other reason: the title.
    pub const OFFLINE_TITLE_OTHER: &str = "You're offline";
    /// Offline because the relay answers with an error: the body.
    pub const OFFLINE_BODY_SERVER: &str =
        "Changes are tracked locally and will sync automatically once it recovers.";
    /// Offline for any other reason: the body.
    pub const OFFLINE_BODY_OTHER: &str =
        "Changes are tracked locally and will sync automatically when the connection returns.";
    /// Offline: when it started, a local time.
    pub const OFFLINE_SINCE: &str = "Since {time}";
    /// Offline: one change waiting.
    pub const CHANGE_WAITING: &str = "1 change waiting";
    /// Offline: several changes waiting.
    pub const CHANGES_WAITING: &str = "{count} changes waiting";

    /// Files keep retrying: the body.
    pub const FAILED_BODY: &str = "Syncden keeps retrying on its own. If a file stays stuck, check that no other app has it open.";
    /// Files over the plan's per-file limit: the body when no plan allows
    /// more.
    pub const TOO_LARGE_BODY: &str =
        "Files larger than your plan allows wait on this device, and sync once they fit.";
    /// Files over the plan's per-file limit: the body when a larger plan
    /// would take them.
    pub const TOO_LARGE_BODY_UPGRADE: &str = "Files larger than your plan allows wait on this device, and sync once they fit or you upgrade.";
    /// Files over the plan's per-file limit: the sentence after the body
    /// while the limit is known; `size` is the limit, formatted.
    pub const TOO_LARGE_LIMIT: &str = "Your plan syncs files up to {size}.";
    /// The account's storage refused an upload: the title.
    pub const STORAGE_FULL_TITLE: &str = "Your storage is full";
    /// The account's storage refused an upload: the body.
    pub const STORAGE_FULL_BODY: &str = "New changes wait on this device until there is room. Free some up on any device, or upgrade your plan.";
    /// One file needs attention (it keeps retrying, or it is too large): the
    /// action, which opens Sync details.
    pub const SHOW_FILE: &str = "Show the file";
    /// Several files need attention: the action.
    pub const SHOW_FILES: &str = "Show the files";
    /// One folder isn't syncing: the action that opens its page.
    pub const SHOW_FOLDER: &str = "Show the folder";

    /// One paused folder: the title.
    pub const PAUSED_TITLE_ONE: &str = "{name} is paused";
    /// Several paused folders: the title.
    pub const PAUSED_TITLE_MANY: &str = "{count} folders are paused";
    /// One paused folder: the body.
    pub const PAUSED_BODY_ONE: &str =
        "Changes in this folder wait on this device until you resume it.";
    /// Several paused folders: the body.
    pub const PAUSED_BODY_MANY: &str =
        "Changes in {names} wait on this device until you resume them.";
    /// Paused folders: the action, which resumes each one.
    pub const RESUME: &str = "Resume";

    /// Storage at or above the warning: the title.
    pub const STORAGE_TITLE: &str = "Your storage is almost full";
    /// Storage at or above the warning: the body, with a formatted size and the plan's name.
    pub const STORAGE_BODY: &str = "You've used {percent}% of {quota} on the {plan} plan. New changes stop syncing when it's full.";

    /// The folders an issue touches, when it touches some but not all.
    pub const AFFECTS: &str = "Affects {names}";
    /// The label before the other issues, each one click from the card.
    pub const ALSO: &str = "Also";
    /// Two names.
    pub const NAMES_TWO: &str = "{first} and {second}";
    /// Three names.
    pub const NAMES_THREE: &str = "{first}, {second} and {third}";
    /// The first two names of a longer list.
    pub const NAMES_MORE: &str = "{first}, {second} and {count} more";

    /// The facts line: one folder.
    pub const FOLDER_COUNT_ONE: &str = "1 folder";
    /// The facts line: several folders, or none.
    pub const FOLDER_COUNT: &str = "{count} folders";
    /// The facts line: one file.
    pub const FILE_COUNT_ONE: &str = "1 file";
    /// The facts line: several files, or none.
    pub const FILE_COUNT: &str = "{count} files";

    /// The line at Home's foot: a newer version.
    pub const UPDATE_AVAILABLE: &str = "Syncden v{version} is available";
    /// The foot line: the link to Settings, where the install command is.
    pub const HOW_TO_UPDATE: &str = "How to update";
    /// The foot line: its close button's tooltip.
    pub const DISMISS: &str = "Dismiss";
    /// Settings: the line over the install command.
    pub const UPDATE_INSTALL: &str = "To install v{version}, run in Terminal:";
}

/// The app's one status line, under the sidebar's brand: the most urgent
/// issue in a few words, or what the app is doing. A relay issue reuses the
/// [`relay`] pill's words. A `{name}` is a folder's name, a `{count}` or a
/// `{percent}` a whole number; each client fills them in.
pub mod status {
    /// The configuration file is damaged.
    pub const CONFIG_DAMAGED: &str = "Configuration damaged";
    /// The app and its sync service are different builds.
    pub const RELAUNCH: &str = "Relaunch required";
    /// One folder whose location can't be watched.
    pub const FOLDER_UNAVAILABLE: &str = "{name} isn't syncing";
    /// Several folders whose location can't be watched.
    pub const FOLDERS_UNAVAILABLE: &str = "{count} folders aren't syncing";
    /// One file the sync service keeps retrying.
    pub const FILE_FAILED: &str = "1 file couldn't sync";
    /// Several files the sync service keeps retrying.
    pub const FILES_FAILED: &str = "{count} files couldn't sync";
    /// One file over the plan's per-file limit.
    pub const FILE_TOO_LARGE: &str = "1 file is too large to sync";
    /// Several files over the plan's per-file limit.
    pub const FILES_TOO_LARGE: &str = "{count} files are too large to sync";
    /// The account's storage refused an upload.
    pub const STORAGE_FULL: &str = "Storage full";
    /// One paused folder.
    pub const FOLDER_PAUSED: &str = "{name} paused";
    /// Several paused folders.
    pub const FOLDERS_PAUSED: &str = "{count} folders paused";
    /// The plan's storage is at or above the warning threshold.
    pub const STORAGE_ALMOST_FULL: &str = "Storage {percent}% full";
    /// The top issue's words, with how many other issues there are.
    pub const MORE: &str = "{status} +{count}";

    /// No issue and no folder.
    pub const NO_FOLDERS: &str = "No folders yet";
    /// No issue, and one file moving or waiting.
    pub const SYNCING_FILE: &str = "Syncing 1 file";
    /// No issue, and several files moving or waiting.
    pub const SYNCING_FILES: &str = "Syncing {count} files";
    /// No issue and nothing moving.
    pub const UP_TO_DATE: &str = "Up to date";
}

/// Home's folder list: the container's header, one row per folder of this
/// device and a row per folder only other devices sync. A row's state words
/// reuse the [`status`], [`home`], [`watch`] and [`relay`] texts where they
/// already say it; these are the rest. `{time}` is a relative time the client
/// formats ("19m ago").
pub mod folders {
    /// The container's title.
    pub const TITLE: &str = "Folders";
    /// The header button that pauses every folder.
    pub const PAUSE_ALL: &str = "Pause all";
    /// The header button once every folder is paused.
    pub const RESUME_ALL: &str = "Resume all";
    /// The header button that opens the Add folder sheet.
    pub const ADD_FOLDER: &str = "Add folder";
    /// No folder on this device.
    pub const EMPTY: &str = "No folders on this device yet.";
    /// The configuration couldn't be read, so no folder can be listed.
    pub const HIDDEN: &str = "Folders are hidden until the configuration file is repaired.";
    /// A folder whose location is gone.
    pub const MISSING: &str = "Folder is missing";
    /// Every folder, while the relay refuses this device.
    pub const STOPPED: &str = "Stopped";
    /// A folder with no file yet.
    pub const NO_FILES: &str = "No files yet";
    /// When the folder last changed.
    pub const CHANGED: &str = "Changed {time}";
    /// One other device has the folder, and it is online.
    pub const ALSO_ON: &str = "Also on {name}";
    /// One other device has the folder, and it is offline.
    pub const ALSO_ON_SEEN: &str = "Also on {name} · seen {time}";
    /// Two other devices have the folder.
    pub const ALSO_ON_TWO: &str = "Also on {first} and {second}";
    /// Three or more other devices have the folder.
    pub const ALSO_ON_MORE: &str = "Also on {first} and {count} more";
    /// The shortest form, when the names don't fit the row.
    pub const ALSO_ON_COUNT: &str = "Also on {count} devices";
    /// A device in the tooltip, online.
    pub const DEVICE_ONLINE: &str = "{name} ({os}, online)";
    /// A device in the tooltip, offline.
    pub const DEVICE_SEEN: &str = "{name} ({os}, last seen {time})";
    /// A device's system, for an `os` of `darwin`.
    pub const OS_MACOS: &str = "macOS";
    /// A device's system, for an `os` of `windows`.
    pub const OS_WINDOWS: &str = "Windows";
    /// A device's system, for an `os` of `linux`.
    pub const OS_LINUX: &str = "Linux";
    /// A device's system, for an `os` of `android`.
    pub const OS_ANDROID: &str = "Android";
    /// A device's system, for an `os` of `ios`.
    pub const OS_IOS: &str = "iOS";
    /// A device's system, when it never reported one.
    pub const OS_UNKNOWN: &str = "unknown system";
    /// A folder only other devices sync: where it is.
    pub const ONLY_ON: &str = "Only on {names}";
    /// A folder only other devices sync: the button that adds it here.
    pub const ADD_HERE: &str = "Add here";
    /// The row's menu item that pauses the folder.
    pub const PAUSE: &str = "Pause";
    /// The row's Pause button, as a tooltip.
    pub const PAUSE_HELP: &str = "Pause {name}";
    /// The row's Resume button, as a tooltip.
    pub const RESUME_HELP: &str = "Resume {name}";
    /// The row's "…" button, as a tooltip.
    pub const MORE_HELP: &str = "More for {name}";
    /// The menu item that opens the folder, on macOS.
    pub const OPEN_IN_FINDER: &str = "Open in Finder";
    /// The menu item that opens the folder, on Windows.
    pub const SHOW_IN_EXPLORER: &str = "Show in File Explorer";
    /// The menu item that opens the folder, on Linux.
    pub const OPEN_FOLDER: &str = "Open folder";
    /// An ignore list's text area, while empty.
    pub const PATTERN_PLACEHOLDER: &str = "e.g., *.log or node_modules";
    /// The button that saves an ignore list's text area.
    pub const PATTERN_SAVE: &str = "Save";
    /// The button that drops an ignore list's unsaved edits.
    pub const PATTERN_REVERT: &str = "Revert";
    /// A folder's mode choice: everything but the skip list syncs.
    pub const MODE_EXCEPT: &str = "Exclude";
    /// A folder's mode choice: only what the include list matches syncs.
    pub const MODE_ONLY: &str = "Include";
    /// In "Include": the label over the include list. Not just "Include",
    /// which other tools use for a line that overrides an exclude.
    pub const INCLUDE_LABEL: &str = "Only include";
    /// In "Include": the label over the skip list.
    pub const EXCEPT_LABEL: &str = "Exclude";
    /// The include list's text area, while empty.
    pub const INCLUDE_PLACEHOLDER: &str = "e.g., *.sav or saves";
    /// "Include" with no line naming what to sync (`!` lines alone name
    /// nothing): the daemon refuses the save with this sentence.
    pub const INCLUDE_EMPTY: &str = "Only include needs a line naming what to sync.";
    /// The "?" button beside the rules, as a tooltip and spoken label.
    pub const HELP: &str = "How it works";
    /// The help popup in "Exclude" (and for the list for all folders).
    pub const HELP_EXCEPT: &str = "Files that match a line don't sync.";
    /// The help popup in "Exclude": a whole list, one pattern per line.
    pub const HELP_EXCEPT_EXAMPLE: &str = "*.log\n!keep.log\nnode_modules";
    /// The help popup in "Exclude": what the example list does.
    pub const HELP_EXCEPT_MEANING: &str =
        "Skips every .log file and node_modules folder, but keep.log still syncs.";
    /// The help popup in "Include".
    pub const HELP_ONLY: &str =
        "Only what matches Only include syncs. Exclude then skips some of it.";
    /// The help popup in "Include": the example's Only include list.
    pub const HELP_ONLY_EXAMPLE_INCLUDE: &str = "saves\n*.sav";
    /// The help popup in "Include": the example's Exclude list.
    pub const HELP_ONLY_EXAMPLE_EXCEPT: &str = "*.bak";
    /// The help popup in "Include": what the two example lists do.
    pub const HELP_ONLY_MEANING: &str =
        "Syncs only the saves folders and .sav files, but not the .bak files among them.";
    /// The help popup, in both modes: the rules are shared and never delete.
    pub const HELP_SHARED: &str = "Applies on all your devices. Nothing is deleted.";
    /// The help popup's dismiss button, where the system needs one.
    pub const HELP_CLOSE: &str = "OK";
}

/// The Add folder sheet. With an ID already chosen ("Add here", or a chip in
/// the sheet's own list) it joins a folder another device syncs: the ID is
/// fixed and the title names it.
pub mod add_folder {
    /// A new folder: the title.
    pub const TITLE: &str = "Add a folder";
    /// A new folder: the subtitle.
    pub const SUBTITLE: &str = "Its files stay the same on all your devices";
    /// Joining a folder: the title.
    pub const TITLE_JOIN: &str = "Add \"{id}\" to this device";
    /// Joining a folder: the subtitle.
    pub const SUBTITLE_JOIN: &str = "Choose where to keep it on this device";
    /// The local path's label.
    pub const PATH_LABEL: &str = "Folder on this device";
    /// The local path's placeholder.
    pub const PATH_PLACEHOLDER: &str = "Choose a folder, or type its path";
    /// The button that opens the system's folder picker.
    pub const BROWSE: &str = "Browse…";
    /// The ID's label.
    pub const ID_LABEL: &str = "Folder ID";
    /// A new folder: under its ID.
    pub const ID_HINT: &str = "Proposed from the folder's name. Other devices join it by this ID.";
    /// Joining a folder: under its fixed ID.
    pub const ID_HINT_JOIN: &str = "Shared with your other devices, so it can't be changed here.";
    /// The ID's placeholder.
    pub const ID_PLACEHOLDER: &str = "my-folder";
    /// The name's label; the daemon keeps it as the folder's description.
    pub const NAME_LABEL: &str = "Name (optional)";
    /// The name's placeholder.
    pub const NAME_PLACEHOLDER: &str = "e.g., Thesis";
    /// Over the folders other devices sync and this one does not.
    pub const OTHER_DEVICES: &str = "Your other devices also sync";
    /// One of those folders, as a chip that switches the sheet to joining it.
    pub const JOIN_CHIP: &str = "{id} · Add here";
    /// The chip's tooltip: the devices that have it.
    pub const ON_DEVICES: &str = "On {names}";
    /// The ignore patterns' disclosure, with none staged.
    pub const PATTERNS: &str = "Ignore files in this folder";
    /// The ignore patterns' disclosure, with some staged.
    pub const PATTERNS_COUNT: &str = "Ignore files in this folder ({count})";
    /// The same disclosure in "Include", with no include line staged.
    pub const ONLY_PATTERNS: &str = "Sync only some files";
    /// The same disclosure in "Include", counting the include lines.
    pub const ONLY_PATTERNS_COUNT: &str = "Sync only some files ({count})";
    /// Joining a folder: in place of its rules while they load.
    pub const RULES_LOADING: &str = "Loading the folder's rules…";
    /// Joining a folder whose rules could not be loaded (offline, or the
    /// relay did not answer): under the empty rules.
    pub const RULES_UNKNOWN: &str = "Couldn't load the rules your other devices use for this folder. They still apply once it's added, and lines you add here join them.";
    /// The footer's dismiss button.
    pub const CANCEL: &str = "Cancel";
    /// The footer's submit button.
    pub const SUBMIT: &str = "Add Folder";
    /// The header's close button, as a tooltip.
    pub const CLOSE: &str = "Close";
}

/// A folder's page: its header, its tabs and the Options tab. The header's
/// state words, Pause, Resume and the open item reuse the [`folders`] and
/// [`home`] texts.
pub mod folder_page {
    /// The tab with the folder's files.
    pub const TAB_FILES: &str = "Files";
    /// The tab with the folder's latest changes, and the row menu item that
    /// opens it.
    pub const TAB_CHANGES: &str = "Changes";
    /// The tab with the folder's settings.
    pub const TAB_OPTIONS: &str = "Options";
    /// The row menu item that opens the folder's page on its Options tab.
    pub const OPTIONS: &str = "Options…";
    /// The banner under the header while one file keeps failing.
    pub const FAILED_ONE: &str = "1 file couldn't sync. Syncden keeps retrying on its own.";
    /// The banner under the header while several files keep failing.
    pub const FAILED: &str = "{count} files couldn't sync. Syncden keeps retrying on its own.";
    /// The banner under the header while one file is over the plan's
    /// per-file limit.
    pub const TOO_LARGE_ONE: &str = "1 file is too large for your plan. It waits on this device.";
    /// The banner under the header while several files are over the plan's
    /// per-file limit.
    pub const TOO_LARGE: &str =
        "{count} files are too large for your plan. They wait on this device.";
    /// The failed banner's link to Sync details.
    pub const SHOW: &str = "Show";
    /// The name field's label; the daemon keeps it as the folder's description.
    pub const NAME_LABEL: &str = "Name";
    /// The name field's button.
    pub const SAVE: &str = "Save";
    /// The folder's location, which can't be changed.
    pub const LOCATION_LABEL: &str = "Location";
    /// The devices card's title.
    pub const DEVICES_TITLE: &str = "Synced with";
    /// The devices card's subtitle while no other device has the folder.
    pub const DEVICES_ONLY_THIS: &str = "Only this device so far";
    /// The devices card's subtitle with other devices.
    pub const DEVICES_COUNT: &str = "{count} devices";
    /// The ignore card's title.
    pub const IGNORE_TITLE: &str = "Ignored here";
    /// The ignore card's subtitle.
    pub const IGNORE_SUBTITLE: &str = "Files matching these won't sync";
    /// The same card's title in "Include".
    pub const ONLY_TITLE: &str = "Synced here";
    /// The same card's subtitle in "Include".
    pub const ONLY_SUBTITLE: &str = "Only files matching these sync";
    /// The folder's rules in one line, in "Include": the include lines
    /// joined by ", ".
    pub const ONLY_SUMMARY: &str = "Only {patterns}";
    /// Under the patterns, with no pattern for all folders.
    pub const GLOBAL_PATTERNS_NONE: &str = "No patterns for all folders.";
    /// Under the patterns, with one pattern for all folders.
    pub const GLOBAL_PATTERNS_ONE: &str = "Plus 1 pattern for all folders.";
    /// Under the patterns, with several patterns for all folders.
    pub const GLOBAL_PATTERNS: &str = "Plus {count} patterns for all folders.";
    /// The link to the patterns for all folders.
    pub const EDIT: &str = "Edit";
    /// The remove card's title.
    pub const REMOVE_TITLE: &str = "Stop syncing on this device";
    /// The remove card's note when the devices list says no other device has
    /// the folder: the relay deletes its copy once the last device leaves.
    pub const REMOVE_NOTE_LAST: &str = "No other device syncs this folder. Syncden will delete its copy; the files on this device stay.";
    /// The remove card's note while the devices list is unknown (not loaded
    /// yet, or signed out): the relay decides, so the note is conditional.
    pub const REMOVE_NOTE_UNKNOWN: &str = "The files stay on this device. If no other device syncs this folder, Syncden deletes its copy.";
    /// The remove card's note when one other device has the folder.
    pub const REMOVE_NOTE_ONE: &str = "The files stay on this device and on your other device; this device just stops syncing them.";
    /// The remove card's note when several other devices have the folder.
    pub const REMOVE_NOTE_MANY: &str = "The files stay on this device and on your other {count} devices; this device just stops syncing them.";
    /// The remove card's button.
    pub const REMOVE: &str = "Remove from this device";
    /// A destructive action's confirm button.
    pub const CONFIRM: &str = "Confirm";
    /// A destructive action's cancel button.
    pub const CANCEL: &str = "Cancel";
}

/// The folder page's Files tab: the file browser and the inspector of the
/// file picked in it. A file count reuses [`home`]'s; the status words are
/// [`file_status_label`]'s.
pub mod files {
    /// The Files page's subtitle.
    pub const SUBTITLE_ALL: &str = "Every file your folders sync";
    /// The search field's placeholder.
    pub const SEARCH: &str = "Search this folder";
    /// The search field's placeholder on the Files page.
    pub const SEARCH_ALL: &str = "Search every folder";
    /// The search field's clear button, as its tooltip and accessible name.
    pub const CLEAR_SEARCH: &str = "Clear search";
    /// The filter chip that lists every file, as a tree.
    pub const FILTER_ALL: &str = "All";
    /// The filter chip for files waiting or moving.
    pub const FILTER_PENDING: &str = "Pending";
    /// The filter chip for files that keep failing.
    pub const FILTER_ERRORS: &str = "Errors";
    /// The tree toolbar's button that opens every directory.
    pub const EXPAND_ALL: &str = "Expand All";
    /// The tree toolbar's button that closes every directory.
    pub const COLLAPSE_ALL: &str = "Collapse All";
    /// The folder has no file yet: the title.
    pub const EMPTY_TITLE: &str = "No files yet";
    /// The folder has no file yet: the body.
    pub const EMPTY_BODY: &str =
        "Files you put in this folder appear here and sync to your other devices.";
    /// A search or a filter matched nothing.
    pub const NO_MATCH: &str = "No files match";
    /// The Errors filter matched nothing.
    pub const NO_ERRORS: &str = "No errors in this folder";
    /// The Errors filter matched nothing on the Files page.
    pub const NO_ERRORS_ALL: &str = "No errors in any folder";
    /// A folder's group on the Files page: how many of its files the
    /// Pending filter matches; fill {count}.
    pub const GROUP_PENDING: &str = "{count} pending";
    /// A folder's group on the Files page: how many of its files the Errors
    /// filter matches; fill {count}.
    pub const GROUP_ERRORS: &str = "{count} with errors";
    /// A folder's group on the Files page: the link that opens the folder's
    /// page.
    pub const FOLDER_DETAILS: &str = "Folder details";
    /// The Pending filter matched nothing, under its title.
    pub const NO_PENDING: &str = "Nothing is waiting to sync.";
    /// The list couldn't be read.
    pub const LOAD_FAILED: &str = "Couldn't load the files";
    /// The button that reads the list again.
    pub const RETRY: &str = "Retry";
    /// Where a file sits, when it is at the top of the folder.
    pub const TOP_OF_FOLDER: &str = "Top of the folder";
    /// The inspector's title.
    pub const DETAILS: &str = "Details";
    /// The inspector's close button, as a tooltip.
    pub const CLOSE: &str = "Close";
    /// The picked file left the list.
    pub const NOT_FOUND_TITLE: &str = "File not found";
    /// The picked file left the list: why.
    pub const NOT_FOUND_BODY: &str = "It was deleted or moved.";
    /// A failing file: the box's title.
    pub const FAILED_TITLE: &str = "Couldn't sync yet";
    /// A failing file: the box's body.
    pub const FAILED_BODY: &str =
        "Syncden keeps retrying on its own. Check that no other app has it open.";
    /// A file over the plan's per-file limit: the box's body, under the
    /// reason as its title.
    pub const TOO_LARGE_BODY: &str = "It waits on this device, and syncs once it fits your plan.";
    /// The group about this device's copy.
    pub const ON_THIS_DEVICE: &str = "On this device";
    /// The file's size.
    pub const SIZE: &str = "Size";
    /// When the file last changed on this device.
    pub const MODIFIED: &str = "Modified";
    /// The group about what this device last sent or received.
    pub const ON_THE_RELAY: &str = "On the relay";
    /// The content's short hash.
    pub const CONTENT_HASH: &str = "Content hash";
    /// When this device's record of the file last changed.
    pub const LAST_SYNCED: &str = "Last synced";
    /// The relay has no copy this device knows of.
    pub const NOT_ON_RELAY: &str = "Not on the relay yet";
    /// The button that shows the file in the file manager, on macOS.
    pub const REVEAL_IN_FINDER: &str = "Reveal in Finder";
    /// The button that shows the file in the file manager, on Windows.
    pub const SHOW_IN_EXPLORER: &str = "Show in File Explorer";
    /// The button that shows the file in the file manager, on Linux.
    pub const SHOW_IN_FOLDER: &str = "Show in folder";
    /// The button that deletes the file everywhere.
    pub const DELETE: &str = "Delete on every device";
    /// The delete's question while the folder's devices are not known.
    pub const DELETE_QUESTION: &str = "Delete \"{name}\" on every device that syncs this folder?";
    /// The delete's question when only this device has the folder.
    pub const DELETE_QUESTION_ONE: &str = "Delete \"{name}\" on this device?";
    /// The delete's question with several devices.
    pub const DELETE_QUESTION_MANY: &str = "Delete \"{name}\" on all {count} devices?";
    /// A refused delete, with the daemon's reason.
    pub const DELETE_FAILED: &str = "Couldn't delete \"{name}\": {detail}";
}

/// The Activity page and a folder's Changes tab: the changes as grouped
/// sentences ("Modified 2 files"), each verb [`activity_label`]'s. Two names
/// reuse [`home::NAMES_TWO`]; file and folder counts reuse [`home`]'s.
pub mod activity {
    /// The page's subtitle while it updates live.
    pub const SUBTITLE_LIVE: &str = "Real-time file changes";
    /// The page's subtitle while paused, and the paused line before anything new arrived.
    pub const PAUSED: &str = "Updates paused";
    /// The paused line once changes arrived while paused.
    pub const PAUSED_NEW: &str = "Updates paused · {count} new";
    /// The button that freezes the list.
    pub const PAUSE: &str = "Pause";
    /// The button that brings the list up to date again.
    pub const RESUME: &str = "Resume";
    /// The Pause button's tooltip.
    pub const PAUSE_HELP: &str = "Pause live updates";
    /// The Resume button's tooltip.
    pub const RESUME_HELP: &str = "Resume live updates";
    /// The button that empties the list (the filtered folder's rows only, under a filter).
    pub const CLEAR: &str = "Clear";
    /// The Clear button's tooltip with no folder filter.
    pub const CLEAR_HELP: &str = "Clear every folder's activity";
    /// The Clear button's tooltip under a folder filter.
    pub const CLEAR_FOLDER_HELP: &str = "Clear {name}'s activity";
    /// A refused Clear, under the header.
    pub const CLEAR_FAILED: &str = "Couldn't clear the activity: {detail}";
    /// The folder filter's chip that shows every folder.
    pub const ALL_FOLDERS: &str = "All folders";
    /// The empty list's title.
    pub const EMPTY_TITLE: &str = "No activity yet";
    /// The empty list's line.
    pub const EMPTY_BODY: &str = "File changes will appear here in real-time";
    /// A first read that failed, over a Retry button.
    pub const LOAD_FAILED: &str = "Couldn't load the changes";
    /// The heading over today's changes.
    pub const TODAY: &str = "Today";
    /// The heading over yesterday's changes.
    pub const YESTERDAY: &str = "Yesterday";
    /// A directory as a sentence's object: "Deleted folder drafts".
    pub const FOLDER_NAMED: &str = "folder {name}";
    /// Files and directories together, as a sentence's object (always two or
    /// more).
    pub const ITEM_COUNT: &str = "{count} items";
    /// Under a new or deleted directory, the one change inside it.
    pub const INSIDE_ONE: &str = "1 item inside";
    /// Under a new or deleted directory, the changes inside it.
    pub const INSIDE: &str = "{count} items inside";
    /// Under a group whose changes all touch one path, how many times it changed.
    pub const TIMES: &str = "{count} times";
    /// The first names of a group the sentence only counts, when there are more.
    pub const NAMES_MORE: &str = "{names}, …";
    /// A rename or a move: basenames when only the name changed, full paths for a move.
    pub const RENAME_PATH: &str = "{old} → {new}";
    /// Where a change happened, or where a file of the Files page's flat
    /// list sits: the folder, then the directory inside it.
    pub const LOCATION: &str = "{folder} › {directory}";
    /// A folder's Changes tab with no change.
    pub const CHANGES_EMPTY_TITLE: &str = "No changes yet";
    /// A folder's Changes tab with no change: the line under the title.
    pub const CHANGES_EMPTY_BODY: &str = "Changes to this folder, from any device, appear here.";
    /// Under a folder's Changes tab, the link to the Activity page, filtered to the folder.
    pub const SEE_ALL: &str = "See all in Activity";
}

/// The Details panel of one change, picked on the Activity page or a
/// folder's Changes tab: what the feed recorded of it. Its title and close
/// button, and the size row, are [`files`]'s.
pub mod change {
    /// When the change happened.
    pub const WHEN: &str = "When";
    /// The device that made the change.
    pub const DEVICE: &str = "Device";
    /// The synced folder the change happened in, on the Activity page.
    pub const FOLDER: &str = "Folder";
    /// A rename or a move: the path the item had before.
    pub const RENAMED_FROM: &str = "Renamed from";
    /// A rename or a move: the path the item has after it.
    pub const RENAMED_TO: &str = "To";
    /// The button that opens the file on its folder's Files tab.
    pub const SHOW_IN_FILES: &str = "Show in Files";
}

/// The Sync details page: transfers the sync service keeps retrying, then
/// those moving or waiting. The header reuses [`queue`]'s words, a row's verb
/// [`queue_verb`] or [`QUEUE_DOWNLOAD`].
pub mod sync_details {
    /// The card of transfers the sync service keeps retrying.
    pub const FAILED_TITLE: &str = "Couldn't sync";
    /// That card's subtitle.
    pub const FAILED_SUBTITLE: &str = "Syncden keeps retrying these on its own";
    /// The card of transfers moving or waiting their turn.
    pub const ACTIVE_TITLE: &str = "In progress";
    /// That card's title while the relay is not connected.
    pub const WAITING_TITLE: &str = "Waiting for the connection";
    /// That card's subtitle while offline, connecting or disconnected.
    pub const WAITING_SUBTITLE: &str = "These sync on their own once you're back online";
    /// The empty page's line, under the queue's empty words.
    pub const EMPTY_BODY: &str = "Pending uploads and downloads will appear here";
    /// A retrying row's direction: this device sends it.
    pub const UPLOAD: &str = "Upload";
    /// A retrying row's state, at the end of its line.
    pub const RETRYING: &str = "retrying";
    /// A retrying row's button: the file in its folder's Files tab.
    pub const SHOW_FILE: &str = "Show file";
    /// The card of uploads over the plan's per-file limit.
    pub const TOO_LARGE_TITLE: &str = "Too large to sync";
    /// That card's subtitle.
    pub const TOO_LARGE_SUBTITLE: &str = "These wait on this device until they fit your plan";
}

/// A device row of the account's devices, on a folder's Options tab and the
/// Account page.
pub mod devices {
    /// A devices list before the account's devices are known.
    pub const UNKNOWN: &str = "Shown once the relay answers.";
    /// The badge on this device's row.
    pub const THIS_DEVICE: &str = "This device";
    /// The badge on an online device's row.
    pub const ONLINE: &str = "Online";
    /// The badge on an offline device's row.
    pub const OFFLINE: &str = "Offline";
    /// An offline device's detail line, after its system.
    pub const LAST_SEEN: &str = "Last seen {time}";
    /// The Account page's folders line of a device that syncs none.
    pub const NO_FOLDERS: &str = "No folders";
}

/// The Account page: the profile, the plan and its usage with the way to the
/// web dashboard's Plan & billing page, and every device of the account.
pub mod account {
    /// The profile card's button.
    pub const SIGN_OUT: &str = "Sign Out";
    /// The plan card's title.
    pub const PLAN_TITLE: &str = "Current plan";
    /// The plan card's subtitle.
    pub const PLAN_SUBTITLE: &str = "Usage refreshes every minute";
    /// The plan card before the plan's first read lands.
    pub const PLAN_LOADING: &str = "Loading billing…";
    /// The plan card when the plan's first read failed, over the reason.
    pub const PLAN_FAILED: &str = "Failed to load billing";
    /// Beside the plan's name while its trial runs; `days` is "3 days".
    pub const TRIAL_ENDS: &str = "Trial ends in {days}";
    /// The storage meter's label.
    pub const STORAGE: &str = "Storage";
    /// The devices meter's label, and the devices card's title.
    pub const DEVICES: &str = "Devices";
    /// A meter's figures.
    pub const USAGE: &str = "{used} / {quota}";
    /// The plan card's line with the largest file the account may upload.
    pub const MAX_FILE_SIZE: &str = "Largest file";
    /// That line's value when the account has no per-file limit.
    pub const NO_FILE_SIZE_LIMIT: &str = "No limit";
    /// The plan card's button to the web dashboard's Plan & billing page.
    pub const MANAGE_PLAN: &str = "Manage plan";
    /// That button's tooltip.
    pub const MANAGE_PLAN_HELP: &str = "Upgrade, change or cancel your plan on the web dashboard";
    /// The devices card's subtitle.
    pub const DEVICES_SUBTITLE: &str = "{used} of {quota} on your plan";
    /// The devices card's button to the web dashboard.
    pub const DEVICES_MANAGE: &str = "Manage";
    /// That button's tooltip.
    pub const DEVICES_MANAGE_HELP: &str = "Remove devices on the web dashboard";
}

/// The Settings page: appearance and start at login, the ignore patterns of
/// every folder, the connection, and the version, logs and config file.
pub mod settings {
    /// The general card's title.
    pub const GENERAL_TITLE: &str = "General";
    /// The theme picker's label.
    pub const APPEARANCE: &str = "Appearance";
    /// The dark theme.
    pub const THEME_DARK: &str = "Dark";
    /// The light theme.
    pub const THEME_LIGHT: &str = "Light";
    /// The teal theme.
    pub const THEME_TEAL: &str = "Teal";
    /// The start-at-login switch.
    pub const AUTOSTART: &str = "Start at login";
    /// The line under the switch.
    pub const AUTOSTART_HINT: &str = "Run Syncden automatically when you sign in";
    /// The line under the switch once its read failed.
    pub const AUTOSTART_UNREADABLE: &str = "Couldn't read this setting";
    /// The general card's foot: the window is not the sync service.
    pub const BACKGROUND_NOTE: &str =
        "Closing the window never stops syncing: Syncden keeps running in the background.";

    /// The ignore card's title.
    pub const IGNORE_TITLE: &str = "Ignore patterns";
    /// The ignore card's subtitle: the patterns are the account's, so they
    /// reach every device.
    pub const IGNORE_SUBTITLE: &str =
        "Files matching these patterns won't sync, in any folder on any of your devices";
    /// The ignore card's foot.
    pub const IGNORE_FOLDER_NOTE: &str = "Each folder can ignore more files from its own page.";

    /// The connection card's title.
    pub const CONNECTION_TITLE: &str = "Connection";
    /// The connection card's subtitle.
    pub const CONNECTION_SUBTITLE: &str = "Sync files across devices";
    /// The relay's address.
    pub const SERVER: &str = "Server";
    /// Under the address: the relay can't be changed here.
    pub const SERVER_NOTE: &str = "Managed by Syncden.";
    /// This device's name.
    pub const DEVICE_NAME: &str = "This device";
    /// This device's id.
    pub const DEVICE_ID: &str = "Device ID";
    /// The relay's last successful sync.
    pub const LAST_SYNC: &str = "Last sync";
    /// Under the offline box's body; `time` is the hour and minute.
    pub const OFFLINE_SINCE: &str = "Offline since {time}";

    /// The about card's title.
    pub const ABOUT_TITLE: &str = "About and troubleshooting";
    /// The app's version.
    pub const VERSION: &str = "Version";
    /// The badge beside the version when a newer one is out.
    pub const UPDATE_AVAILABLE: &str = "v{version} available";
    /// The logs row's title.
    pub const LOGS: &str = "Logs";
    /// The logs row's detail: the sync service's and the app's log files.
    pub const LOGS_DETAIL: &str = "syncdend.log and syncden-gui.log";
    /// The logs row's button: the files in the system's file manager.
    pub const SHOW_LOGS: &str = "Show logs";
    /// The config file row's title.
    pub const CONFIG_FILE: &str = "Configuration file";
    /// The config file row's detail.
    pub const CONFIG_FILE_DETAIL: &str = "sync-folders.yaml";
    /// The config file row's button.
    pub const EDIT_CONFIG: &str = "Edit manually";
}

/// The screens that fill the window before the shell: the spinner while the
/// app starts, a sync service that won't run, a configuration the app couldn't
/// load, and sign-in. Sign-in's device limit reuses the [`relay`] pill's words
/// as its title and Home's "Manage devices"; its notices reuse Home's relaunch
/// and update texts.
pub mod gates {
    /// The spinner's line while the sync service starts.
    pub const STARTING: &str = "Starting sync service…";
    /// The spinner's line while the first loads run.
    pub const LOADING: &str = "Loading…";
    /// A failure screen: the disclosure over the raw reason.
    pub const DETAILS: &str = "Details";
    /// A failure screen: the button that runs the failed step again.
    pub const RETRY: &str = "Retry";
    /// The sync service couldn't be started or reached: the title.
    pub const SERVICE_TITLE: &str = "Sync service not running";
    /// The sync service couldn't be started or reached: the body.
    pub const SERVICE_BODY: &str = "Syncden couldn't start its background service. Your files are safe; syncing resumes once it runs again.";
    /// The configuration couldn't be loaded from the sync service: the title.
    pub const CONFIG_TITLE: &str = "Couldn't load your settings";
    /// The configuration couldn't be loaded: the body.
    pub const CONFIG_BODY: &str = "Syncden couldn't read its configuration from the sync service.";

    /// Sign-in: the title.
    pub const WELCOME_TITLE: &str = "Welcome to Syncden";
    /// Sign-in: the body.
    pub const WELCOME_BODY: &str = "Sign in with your Google account to start syncing your files.";
    /// Sign-in: the Google button.
    pub const SIGN_IN_WITH_GOOGLE: &str = "Sign in with Google";
    /// Sign-in: the Google button while the sign-in starts.
    pub const SIGNING_IN: &str = "Signing in…";
    /// The browser step: the title.
    pub const BROWSER_TITLE: &str = "Check your browser";
    /// The browser step: the body.
    pub const BROWSER_BODY: &str =
        "Finish signing in with Google in the browser window that just opened.";
    /// The browser step: the line over the sign-in link.
    pub const BROWSER_FALLBACK: &str = "Didn't open? Use this link:";
    /// The browser step: the button that ends the attempt.
    pub const CANCEL: &str = "Cancel";
    /// The device limit: the body, with the plan's counts.
    pub const DEVICE_LIMIT_BODY: &str = "You're using {current} of {max} devices. Remove one from the web dashboard, then sign in again.";
    /// The device limit: the button that starts a new sign-in.
    pub const TRY_AGAIN: &str = "Try signing in again";
    /// The line under the sign-in card: the relay's address.
    pub const RELAY: &str = "Relay: {url}";
    /// The relay line's address when none is set.
    pub const RELAY_NOT_CONFIGURED: &str = "Not configured";
}

#[cfg(test)]
mod tests {
    use super::{
        account, activity, add_folder, devices, files, folder_page, folders, gates, home, queue,
        settings, shell, status, sync_details,
    };
    use crate::client_policy::{DAEMON_LOG_FILE, GUI_LOG_FILE};

    /// The `{…}` names in `template`, in order.
    fn placeholders(template: &str) -> Vec<&str> {
        template
            .split('{')
            .skip(1)
            .map(|rest| rest.split_once('}').expect("an unclosed placeholder").0)
            .collect()
    }

    #[test]
    fn storage_meter_templates_name_their_values() {
        assert_eq!(placeholders(shell::STORAGE_PLAN), ["plan"]);
        assert_eq!(placeholders(shell::STORAGE_USED), ["used", "quota"]);
    }

    #[test]
    fn single_folder_issues_name_the_folder() {
        assert_eq!(placeholders(status::FOLDER_UNAVAILABLE), ["name"]);
        assert_eq!(placeholders(status::FOLDER_PAUSED), ["name"]);
    }

    #[test]
    fn plural_issues_count() {
        assert_eq!(placeholders(status::FOLDERS_UNAVAILABLE), ["count"]);
        assert_eq!(placeholders(status::FILES_FAILED), ["count"]);
        assert_eq!(placeholders(status::FOLDERS_PAUSED), ["count"]);
        assert_eq!(placeholders(status::SYNCING_FILES), ["count"]);
    }

    #[test]
    fn storage_issue_takes_a_percent() {
        assert_eq!(placeholders(status::STORAGE_ALMOST_FULL), ["percent"]);
    }

    #[test]
    fn more_wraps_the_top_issue() {
        assert_eq!(placeholders(status::MORE), ["status", "count"]);
    }

    #[test]
    fn fixed_status_lines_have_no_placeholder() {
        assert!(placeholders(status::CONFIG_DAMAGED).is_empty());
        assert!(placeholders(status::RELAUNCH).is_empty());
        assert!(placeholders(status::FILE_FAILED).is_empty());
        assert!(placeholders(status::SYNCING_FILE).is_empty());
        assert!(placeholders(status::NO_FOLDERS).is_empty());
        assert!(placeholders(status::UP_TO_DATE).is_empty());
    }

    #[test]
    fn fixed_meter_texts_have_no_placeholder() {
        assert!(placeholders(shell::STORAGE_LABEL).is_empty());
        assert!(placeholders(shell::STORAGE_HELP).is_empty());
    }

    #[test]
    fn queue_parts_count() {
        assert_eq!(placeholders(queue::UPLOADING), ["count"]);
        assert_eq!(placeholders(queue::PENDING), ["count"]);
        assert_eq!(placeholders(queue::DOWNLOADING), ["count"]);
        assert_eq!(placeholders(queue::RETRYING), ["count"]);
        assert!(placeholders(queue::EMPTY).is_empty());
    }

    #[test]
    fn relaunch_names_both_versions() {
        assert_eq!(placeholders(home::RELAUNCH_BODY), ["app", "service"]);
    }

    #[test]
    fn card_plurals_count() {
        assert_eq!(placeholders(home::UP_TO_DATE_BODY_MANY), ["count"]);
        assert_eq!(placeholders(home::CHANGES_WAITING), ["count"]);
        assert_eq!(placeholders(home::PAUSED_TITLE_MANY), ["count"]);
        assert_eq!(placeholders(home::FOLDER_COUNT), ["count"]);
        assert_eq!(placeholders(home::FILE_COUNT), ["count"]);
    }

    #[test]
    fn card_singulars_have_no_placeholder() {
        assert!(placeholders(home::UP_TO_DATE_BODY_ONE).is_empty());
        assert!(placeholders(home::CHANGE_WAITING).is_empty());
        assert!(placeholders(home::PAUSED_BODY_ONE).is_empty());
        assert!(placeholders(home::FOLDER_COUNT_ONE).is_empty());
        assert!(placeholders(home::FILE_COUNT_ONE).is_empty());
        assert!(placeholders(home::SHOW_FILE).is_empty());
    }

    #[test]
    fn one_paused_folder_is_named() {
        assert_eq!(placeholders(home::PAUSED_TITLE_ONE), ["name"]);
    }

    #[test]
    fn folder_lists_take_names() {
        assert_eq!(placeholders(home::PAUSED_BODY_MANY), ["names"]);
        assert_eq!(placeholders(home::AFFECTS), ["names"]);
    }

    #[test]
    fn name_lists_take_their_names() {
        assert_eq!(placeholders(home::NAMES_TWO), ["first", "second"]);
        assert_eq!(
            placeholders(home::NAMES_THREE),
            ["first", "second", "third"]
        );
        assert_eq!(placeholders(home::NAMES_MORE), ["first", "second", "count"]);
    }

    #[test]
    fn storage_card_takes_its_values() {
        assert_eq!(
            placeholders(home::STORAGE_BODY),
            ["percent", "quota", "plan"]
        );
    }

    #[test]
    fn offline_note_takes_a_time() {
        assert_eq!(placeholders(home::OFFLINE_SINCE), ["time"]);
    }

    #[test]
    fn update_texts_take_the_version() {
        assert_eq!(placeholders(home::UPDATE_AVAILABLE), ["version"]);
        assert_eq!(placeholders(home::UPDATE_INSTALL), ["version"]);
    }

    #[test]
    fn folder_facts_take_their_values() {
        assert_eq!(placeholders(folders::CHANGED), ["time"]);
        assert_eq!(placeholders(folders::ALSO_ON), ["name"]);
        assert_eq!(placeholders(folders::ALSO_ON_SEEN), ["name", "time"]);
        assert_eq!(placeholders(folders::ALSO_ON_TWO), ["first", "second"]);
        assert_eq!(placeholders(folders::ALSO_ON_MORE), ["first", "count"]);
        assert_eq!(placeholders(folders::ALSO_ON_COUNT), ["count"]);
    }

    #[test]
    fn device_tooltips_name_the_device() {
        assert_eq!(placeholders(folders::DEVICE_ONLINE), ["name", "os"]);
        assert_eq!(placeholders(folders::DEVICE_SEEN), ["name", "os", "time"]);
    }

    #[test]
    fn row_tooltips_name_the_folder() {
        assert_eq!(placeholders(folders::PAUSE_HELP), ["name"]);
        assert_eq!(placeholders(folders::RESUME_HELP), ["name"]);
        assert_eq!(placeholders(folders::MORE_HELP), ["name"]);
    }

    #[test]
    fn remote_folders_list_their_devices() {
        assert_eq!(placeholders(folders::ONLY_ON), ["names"]);
        assert_eq!(placeholders(add_folder::ON_DEVICES), ["names"]);
    }

    #[test]
    fn joining_names_the_folder() {
        assert_eq!(placeholders(add_folder::TITLE_JOIN), ["id"]);
        assert_eq!(placeholders(add_folder::JOIN_CHIP), ["id"]);
    }

    #[test]
    fn folder_page_counts() {
        assert_eq!(placeholders(folder_page::FAILED), ["count"]);
        assert_eq!(placeholders(folder_page::DEVICES_COUNT), ["count"]);
        assert_eq!(placeholders(folder_page::GLOBAL_PATTERNS), ["count"]);
        assert_eq!(placeholders(folder_page::REMOVE_NOTE_MANY), ["count"]);
        assert_eq!(placeholders(folder_page::ONLY_SUMMARY), ["patterns"]);
    }

    #[test]
    fn folder_page_singulars_have_no_placeholder() {
        assert!(placeholders(folder_page::FAILED_ONE).is_empty());
        assert!(placeholders(folder_page::GLOBAL_PATTERNS_ONE).is_empty());
        assert!(placeholders(folder_page::REMOVE_NOTE_LAST).is_empty());
        assert!(placeholders(folder_page::REMOVE_NOTE_UNKNOWN).is_empty());
        assert!(placeholders(folder_page::REMOVE_NOTE_ONE).is_empty());
    }

    #[test]
    fn last_seen_takes_a_time() {
        assert_eq!(placeholders(devices::LAST_SEEN), ["time"]);
    }

    #[test]
    fn delete_questions_name_the_file() {
        assert_eq!(placeholders(files::DELETE_QUESTION), ["name"]);
        assert_eq!(placeholders(files::DELETE_QUESTION_ONE), ["name"]);
        assert_eq!(placeholders(files::DELETE_QUESTION_MANY), ["name", "count"]);
    }

    #[test]
    fn refused_delete_names_the_file_and_the_reason() {
        assert_eq!(placeholders(files::DELETE_FAILED), ["name", "detail"]);
    }

    #[test]
    fn staged_patterns_count() {
        assert_eq!(placeholders(add_folder::PATTERNS_COUNT), ["count"]);
        assert!(placeholders(add_folder::PATTERNS).is_empty());
        assert_eq!(placeholders(add_folder::ONLY_PATTERNS_COUNT), ["count"]);
        assert!(placeholders(add_folder::ONLY_PATTERNS).is_empty());
    }

    #[test]
    fn activity_templates_name_their_values() {
        assert_eq!(placeholders(activity::PAUSED_NEW), ["count"]);
        assert_eq!(placeholders(activity::CLEAR_FOLDER_HELP), ["name"]);
        assert_eq!(placeholders(activity::CLEAR_FAILED), ["detail"]);
        assert_eq!(placeholders(activity::FOLDER_NAMED), ["name"]);
        assert_eq!(placeholders(activity::ITEM_COUNT), ["count"]);
        assert_eq!(placeholders(activity::INSIDE), ["count"]);
        assert_eq!(placeholders(activity::NAMES_MORE), ["names"]);
        assert_eq!(placeholders(activity::RENAME_PATH), ["old", "new"]);
        assert_eq!(placeholders(activity::LOCATION), ["folder", "directory"]);
    }

    #[test]
    fn fixed_activity_texts_have_no_placeholder() {
        assert!(placeholders(activity::INSIDE_ONE).is_empty());
        assert!(placeholders(activity::CLEAR_HELP).is_empty());
        assert!(placeholders(activity::SEE_ALL).is_empty());
    }

    #[test]
    fn sync_details_texts_have_no_placeholder() {
        assert!(placeholders(sync_details::FAILED_TITLE).is_empty());
        assert!(placeholders(sync_details::WAITING_SUBTITLE).is_empty());
        assert!(placeholders(sync_details::SHOW_FILE).is_empty());
    }

    #[test]
    fn account_meters_name_their_values() {
        assert_eq!(placeholders(account::USAGE), ["used", "quota"]);
        assert_eq!(placeholders(account::DEVICES_SUBTITLE), ["used", "quota"]);
        assert_eq!(placeholders(account::TRIAL_ENDS), ["days"]);
    }

    #[test]
    fn fixed_account_texts_have_no_placeholder() {
        assert!(placeholders(account::MANAGE_PLAN).is_empty());
        assert!(placeholders(account::MANAGE_PLAN_HELP).is_empty());
        assert!(placeholders(devices::NO_FOLDERS).is_empty());
        assert!(placeholders(devices::UNKNOWN).is_empty());
    }

    #[test]
    fn settings_texts_name_their_values() {
        assert_eq!(placeholders(settings::OFFLINE_SINCE), ["time"]);
        assert_eq!(placeholders(settings::UPDATE_AVAILABLE), ["version"]);
    }

    #[test]
    fn logs_detail_names_both_log_files() {
        assert!(settings::LOGS_DETAIL.contains(DAEMON_LOG_FILE));
        assert!(settings::LOGS_DETAIL.contains(GUI_LOG_FILE));
    }

    #[test]
    fn fixed_settings_texts_have_no_placeholder() {
        assert!(placeholders(settings::BACKGROUND_NOTE).is_empty());
        assert!(placeholders(settings::IGNORE_FOLDER_NOTE).is_empty());
        assert!(placeholders(settings::LOGS_DETAIL).is_empty());
    }

    #[test]
    fn gate_texts_name_their_values() {
        assert_eq!(placeholders(gates::DEVICE_LIMIT_BODY), ["current", "max"]);
        assert_eq!(placeholders(gates::RELAY), ["url"]);
    }

    #[test]
    fn fixed_gate_texts_have_no_placeholder() {
        assert!(placeholders(gates::SERVICE_BODY).is_empty());
        assert!(placeholders(gates::CONFIG_BODY).is_empty());
        assert!(placeholders(gates::BROWSER_BODY).is_empty());
        assert!(placeholders(gates::RELAY_NOT_CONFIGURED).is_empty());
    }
}
