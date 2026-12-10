//! Test hook: inert unless `SYNCDEN_E2E_WATCH_FAULT_DIR` is set. It injects
//! watcher faults through files in that directory (an armed daemon logs one
//! WARN at boot):
//!
//! - `rescan-<reason>-<folder_id>`: consumed and sent as a
//!   [`RescanRequest`](super::RescanRequest), as a backend `need_rescan` would;
//!   `<reason>` is `overflow`, `watcher_error` or `unreadable`.
//! - `arm-fail-<folder_id>`: every watcher arm attempt for the folder fails.
//! - `mute-<folder_id>`: the folder's recursive watcher is armed but its events
//!   are dropped; the parent sentinel still delivers.
//!
//! The two markers are read at every arm attempt, so they can be raised and
//! cleared while the daemon runs. `all` in place of a folder id marks every
//! folder.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::RescanSender;
use crate::metrics::WatchRescanReason;

/// How often the request inbox is scanned.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The rescan-request file prefix: `rescan-<reason>-<folder_id>`.
const REQUEST_PREFIX: &str = "rescan-";

/// The arm-failure marker prefix: `arm-fail-<folder_id>`.
const ARM_FAIL_PREFIX: &str = "arm-fail-";

/// The mute marker prefix: `mute-<folder_id>`.
const MUTE_PREFIX: &str = "mute-";

/// The marker suffix that applies a fault to every folder.
const ALL_FOLDERS: &str = "all";

/// The reasons a [`RescanRequest`](super::RescanRequest) can carry. `rearm`
/// and `degraded_tick` never travel as a request, so they are not injectable.
const REQUEST_REASONS: [WatchRescanReason; 3] = [
    WatchRescanReason::Overflow,
    WatchRescanReason::WatcherError,
    WatchRescanReason::Unreadable,
];

/// A request file's folder and reason, before it is sent as a request.
#[derive(Debug)]
struct ParsedRequest {
    folder_id: String,
    reason: WatchRescanReason,
}

/// Parse a request file name into the request it stands for, or `None` when it
/// is not one. The reason is matched first, so a folder id may contain `-`.
fn parse_request(file_name: &str) -> Option<ParsedRequest> {
    let rest = file_name.strip_prefix(REQUEST_PREFIX)?;
    for reason in REQUEST_REASONS {
        let Some(folder_id) = rest
            .strip_prefix(reason.label())
            .and_then(|r| r.strip_prefix('-'))
        else {
            continue;
        };
        if folder_id.is_empty() {
            return None;
        }
        return Some(ParsedRequest {
            folder_id: folder_id.to_owned(),
            reason,
        });
    }
    None
}

/// Whether a `<prefix><folder_id>` (or `<prefix>all`) marker file exists in the
/// fault directory right now.
fn marker_present(dir: &Path, prefix: &str, folder_id: &str) -> bool {
    dir.join(format!("{prefix}{folder_id}")).exists()
        || dir.join(format!("{prefix}{ALL_FOLDERS}")).exists()
}

/// Whether this folder's watcher arm must fail (`arm-fail-<folder_id>`).
pub(super) fn arm_fails(dir: &Path, folder_id: &str) -> bool {
    marker_present(dir, ARM_FAIL_PREFIX, folder_id)
}

/// Whether this folder's watcher must deliver nothing (`mute-<folder_id>`):
/// armed, alive, and silent.
pub(super) fn is_muted(dir: &Path, folder_id: &str) -> bool {
    marker_present(dir, MUTE_PREFIX, folder_id)
}

/// Whether a file in the inbox is one of the level-triggered markers, which
/// the poller must leave alone (only requests are consumed).
fn is_marker(file_name: &str) -> bool {
    file_name.starts_with(ARM_FAIL_PREFIX) || file_name.starts_with(MUTE_PREFIX)
}

/// Spawn the request poller: every [`POLL_INTERVAL`], consume each request file
/// in the inbox and send it on the overflow channel, as a backend request is.
pub(super) fn spawn_request_poller(dir: Arc<Path>, overflow_tx: RescanSender) {
    tokio::spawn(async move {
        let mut tick = crate::timer::every(POLL_INTERVAL);
        loop {
            tick.tick().await;
            drain_inbox(&dir, &overflow_tx);
        }
    });
}

/// One inbox pass: consume every request file, leave the markers. A file is
/// deleted before its request is sent, so its absence acknowledges it.
fn drain_inbox(dir: &Path, overflow_tx: &RescanSender) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return; // the directory does not exist yet
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if is_marker(name) {
            continue;
        }
        let parsed = parse_request(name);
        let path = entry.path();
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %e, "e2e watch fault: request file could not be consumed");
            continue;
        }
        match parsed {
            Some(req) => {
                tracing::warn!(folder = %req.folder_id, reason = req.reason.label(), "e2e watch fault: injecting a rescan request");
                overflow_tx.send(req.folder_id, req.reason);
            }
            None => {
                tracing::warn!(file = %name, "e2e watch fault: unrecognized file in the fault directory; deleted");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique temp dir.
    fn tempdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "syncden-watch-fault-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn a_request_file_parses_to_its_reason_and_folder() {
        let req = parse_request("rescan-overflow-folder1-ccca7b60").unwrap();
        assert_eq!(req.folder_id, "folder1-ccca7b60");
        assert_eq!(req.reason, WatchRescanReason::Overflow);
    }

    #[test]
    fn every_request_reason_parses() {
        for reason in REQUEST_REASONS {
            let name = format!("rescan-{}-f1", reason.label());
            let req = parse_request(&name).unwrap();
            assert_eq!(req.reason, reason, "{name}");
            assert_eq!(req.folder_id, "f1", "{name}");
        }
    }

    #[test]
    fn a_reason_the_watcher_never_requests_does_not_parse() {
        // `rearm` and `degraded_tick` are never requests, so not injectable.
        assert!(parse_request("rescan-rearm-f1").is_none());
        assert!(parse_request("rescan-degraded_tick-f1").is_none());
    }

    #[test]
    fn a_request_with_no_folder_does_not_parse() {
        assert!(parse_request("rescan-overflow-").is_none());
        assert!(parse_request("rescan-overflow").is_none());
    }

    #[test]
    fn a_marker_is_not_a_request() {
        assert!(parse_request("arm-fail-f1").is_none());
        assert!(parse_request("mute-f1").is_none());
        assert!(is_marker("arm-fail-f1"));
        assert!(is_marker("mute-f1"));
        assert!(!is_marker("rescan-overflow-f1"));
    }

    #[test]
    fn arm_fails_only_for_the_marked_folder() {
        let dir = tempdir("arm");
        assert!(!arm_fails(&dir, "f1"), "no marker: the arm proceeds");
        std::fs::write(dir.join("arm-fail-f1"), b"").unwrap();
        assert!(arm_fails(&dir, "f1"));
        assert!(!arm_fails(&dir, "f2"), "another folder is unaffected");
        std::fs::remove_file(dir.join("arm-fail-f1")).unwrap();
        assert!(
            !arm_fails(&dir, "f1"),
            "clearing the marker re-enables arming"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_all_marker_covers_every_folder() {
        let dir = tempdir("all");
        std::fs::write(dir.join("arm-fail-all"), b"").unwrap();
        assert!(arm_fails(&dir, "f1"));
        assert!(arm_fails(&dir, "f2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mute_is_read_from_its_own_marker() {
        let dir = tempdir("mute");
        assert!(!is_muted(&dir, "f1"));
        std::fs::write(dir.join("mute-f1"), b"").unwrap();
        assert!(is_muted(&dir, "f1"));
        assert!(!arm_fails(&dir, "f1"), "a muted folder still arms");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_fault_directory_is_not_a_fault() {
        let dir = std::path::Path::new("/nonexistent-syncden-fault-dir");
        assert!(!arm_fails(dir, "f1"));
        assert!(!is_muted(dir, "f1"));
    }

    #[tokio::test]
    async fn the_poller_consumes_a_request_and_leaves_the_markers() {
        let dir = tempdir("inbox");
        std::fs::write(dir.join("rescan-overflow-f1"), b"").unwrap();
        std::fs::write(dir.join("arm-fail-f1"), b"").unwrap();
        std::fs::write(dir.join("junk"), b"").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

        drain_inbox(
            &dir,
            &RescanSender::new(tx, std::sync::Arc::new(crate::sync::WorkInHand::default())),
        );

        let req = rx.try_recv().unwrap();
        assert_eq!(req.folder_id, "f1");
        assert_eq!(req.reason, WatchRescanReason::Overflow);
        assert!(!dir.join("rescan-overflow-f1").exists(), "consumed");
        assert!(!dir.join("junk").exists(), "unrecognized files are deleted");
        assert!(dir.join("arm-fail-f1").exists(), "markers survive a pass");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
