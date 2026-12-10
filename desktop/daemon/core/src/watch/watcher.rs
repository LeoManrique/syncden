//! The `notify` watcher construction and event-drain loop for one folder: a
//! recursive watch on the root plus a non-recursive sentinel on its parent.
//! The caller owns the returned watchers; dropping one stops its delivery.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};

use super::{RawKind, RescanSender, WatchError, WatchEvent, classify, is_dir_create, relativize};
use crate::metrics::WatchRescanReason;
use crate::scan::ignore::Ignorer;

type NotifyReceiver = tokio::sync::mpsc::UnboundedReceiver<notify::Result<Event>>;

/// Build and arm a recursive watcher for one folder and start its drain thread.
///
/// `sink` receives the mapped events; `overflow` receives a
/// [`RescanRequest`](super::RescanRequest) on a `need_rescan()` event or a
/// watcher error. Dropping the returned watcher stops the backend and ends the
/// drain thread.
pub fn spawn_folder_watch(
    folder_id: String,
    root: PathBuf,
    sink: tokio::sync::mpsc::UnboundedSender<WatchEvent>,
    overflow: RescanSender,
) -> Result<Arc<RecommendedWatcher>, WatchError> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<notify::Result<Event>>();
    let mut watcher = notify::recommended_watcher(tx).map_err(WatchError::Build)?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(WatchError::Watch)?;
    let watcher = Arc::new(watcher);
    let barrier = Arc::downgrade(&watcher);
    std::thread::Builder::new()
        .name("syncden-watch".to_owned())
        .spawn(move || drain(&folder_id, &root, rx, &barrier, &sink, &overflow))
        .map_err(WatchError::Drain)?;
    Ok(watcher)
}

/// Drain the backend's events in batches. A batch that may list a new
/// directory first takes one watch barrier (`watched_paths()`), so every new
/// directory is watched before it is listed and no file under it is missed.
fn drain(
    folder_id: &str,
    root: &Path,
    mut rx: NotifyReceiver,
    barrier: &Weak<RecommendedWatcher>,
    sink: &tokio::sync::mpsc::UnboundedSender<WatchEvent>,
    overflow: &RescanSender,
) {
    let mut batch = Vec::new();
    while let Some(first) = rx.blocking_recv() {
        batch.push(first);
        while let Ok(item) = rx.try_recv() {
            batch.push(item);
        }
        if batch
            .iter()
            .any(|item| item.as_ref().is_ok_and(may_list_a_new_dir))
        {
            // Gone: the folder is being torn down and its events with it.
            let Some(watcher) = barrier.upgrade() else {
                return;
            };
            if let Err(e) = watcher.watched_paths() {
                tracing::warn!(folder = %folder_id, error = %e, "watch barrier failed; listing new directories without it");
            }
        }
        for item in batch.drain(..) {
            match item {
                Ok(ev) if ev.need_rescan() => {
                    // Dropped events: the overflow trigger.
                    overflow.send(folder_id.to_owned(), WatchRescanReason::Overflow);
                }
                Ok(ev) => dispatch_event(folder_id, root, &ev, sink),
                Err(e) => {
                    // A watcher error may have missed events: treat it as overflow.
                    tracing::warn!(folder = %folder_id, error = %e, "watcher error item; triggering rescan");
                    overflow.send(folder_id.to_owned(), WatchRescanReason::WatcherError);
                }
            }
        }
    }
}

/// Arm a non-recursive sentinel watch on the parent of `root` that detects the
/// root directory itself being replaced (a swap silences the recursive watch);
/// each create, delete or rename of the root sends a re-arm request on `rearm`.
///
/// Returns `None` when `root` has no parent (a volume root).
pub fn spawn_parent_sentinel(
    folder_id: String,
    root: PathBuf,
    rearm: tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<Option<RecommendedWatcher>, WatchError> {
    let Some(parent) = root.parent().map(Path::to_path_buf) else {
        return Ok(None);
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<notify::Result<Event>>();
    let mut watcher = notify::recommended_watcher(tx).map_err(WatchError::Build)?;
    watcher
        .watch(&parent, RecursiveMode::NonRecursive)
        .map_err(WatchError::Watch)?;

    tokio::spawn(async move {
        while let Some(item) = rx.recv().await {
            let Ok(ev) = item else { continue };
            // Only a create, delete or rename of the root itself signals a swap;
            // a Modify of the root and sibling changes are ignored.
            let is_root_lifecycle = matches!(
                classify(ev.kind),
                Some(RawKind::Created | RawKind::Deleted | RawKind::Renamed)
            );
            if is_root_lifecycle && ev.paths.iter().any(|p| paths_match_root(p, &root)) {
                let _ = rearm.send(folder_id.clone());
            }
        }
    });

    Ok(Some(watcher))
}

/// Whether `candidate` (a path reported by the parent sentinel) names the folder
/// root: the parent must match exactly and the final component ASCII
/// case-insensitively, since the Windows backend may report the on-disk casing.
fn paths_match_root(candidate: &Path, root: &Path) -> bool {
    match (candidate.file_name(), root.file_name()) {
        (Some(c), Some(r)) => {
            candidate.parent() == root.parent()
                && c.to_string_lossy()
                    .eq_ignore_ascii_case(&r.to_string_lossy())
        }
        // No basename on one side (a volume root): fall back to an exact match.
        _ => candidate == root,
    }
}

/// Whether `ev` may report a directory that appeared, created or renamed into
/// place, which [`dispatch_event`] lists.
fn may_list_a_new_dir(ev: &Event) -> bool {
    match classify(ev.kind) {
        Some(RawKind::Created) => is_dir_create(ev.kind),
        Some(RawKind::Renamed) => true,
        _ => false,
    }
}

/// Decode one `Event` into [`WatchEvent`]s and forward them. A directory that
/// appeared (created or renamed into place) also gets a one-shot listing of its
/// subtree; the caller has taken the watch barrier first ([`drain`]).
fn dispatch_event(
    folder_id: &str,
    root: &Path,
    ev: &Event,
    sink: &tokio::sync::mpsc::UnboundedSender<WatchEvent>,
) {
    let Some(kind) = classify(ev.kind) else {
        return;
    };

    // A new directory: list it once and emit each node under it as Created.
    if may_list_a_new_dir(ev) {
        let created_dir = kind == RawKind::Created;
        for abs in &ev.paths {
            if created_dir || std::fs::symlink_metadata(abs).is_ok_and(|m| m.is_dir()) {
                scan_new_dir(folder_id, root, abs, sink);
            }
        }
        // Fall through: the directory's own event is still forwarded below, so
        // the engine's directory-rename expansion can run.
    }

    for abs in &ev.paths {
        let Some(rel) = relativize(root, abs) else {
            continue;
        };
        if rel.is_empty() {
            continue; // the root itself
        }
        let _ = sink.send(build_event(folder_id, kind, rel));
    }
}

/// Emit every node under a newly appeared directory as a Created event. Only
/// the system-ignore patterns apply here; the folder's own apply later.
fn scan_new_dir(
    folder_id: &str,
    root: &Path,
    dir_abs: &Path,
    sink: &tokio::sync::mpsc::UnboundedSender<WatchEvent>,
) {
    let Some(dir_rel) = relativize(root, dir_abs) else {
        return;
    };
    if dir_rel.is_empty() {
        return; // the root itself: its own re-arm rescans it
    }
    let ignorer = Ignorer::system_only();
    let (rows, _stats) = crate::scan::scanner::list_under(root, &dir_rel, &ignorer);
    for row in rows {
        let _ = sink.send(WatchEvent::Created {
            folder_id: folder_id.to_owned(),
            rel: row.relative_path,
        });
    }
}

/// Build the typed [`WatchEvent`] for a mapped raw kind. Every variant carries
/// one path, so a rename arrives as one unpaired event per path.
fn build_event(folder_id: &str, kind: RawKind, rel: String) -> WatchEvent {
    match kind {
        RawKind::Created => WatchEvent::Created {
            folder_id: folder_id.to_owned(),
            rel,
        },
        RawKind::Modified => WatchEvent::Modified {
            folder_id: folder_id.to_owned(),
            rel,
        },
        RawKind::Deleted => WatchEvent::Deleted {
            folder_id: folder_id.to_owned(),
            rel,
        },
        RawKind::Renamed => WatchEvent::Renamed {
            folder_id: folder_id.to_owned(),
            rel,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::paths_match_root;

    /// The contract the drain's barrier rests on: once `watched_paths()`
    /// returns, the kernel watches every directory whose creation `notify`
    /// reported (checked against the kernel's own list of watched inodes).
    #[test]
    #[cfg(target_os = "linux")]
    fn a_reported_directory_is_watched_once_the_barrier_returns() {
        use std::os::unix::fs::MetadataExt as _;

        use notify::{EventKind, Watcher as _, event::CreateKind};

        let root = std::env::temp_dir().join(format!(
            "syncden-watch-barrier-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watcher = notify::recommended_watcher(tx).unwrap();
        watcher
            .watch(&root, notify::RecursiveMode::Recursive)
            .unwrap();
        let maker = {
            let root = root.clone();
            std::thread::spawn(move || {
                for tree in 0..50 {
                    std::fs::create_dir_all(root.join(format!("t{tree}/x/y/z"))).unwrap();
                }
            })
        };
        let mut checked = 0;
        while let Ok(item) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
            let ev = item.unwrap();
            if ev.kind != EventKind::Create(CreateKind::Folder) {
                continue;
            }
            watcher.watched_paths().unwrap();
            let kernel_watches = inotify_watched_inodes();
            for dir in &ev.paths {
                let ino = std::fs::metadata(dir).unwrap().ino();
                assert!(
                    kernel_watches.contains(&ino),
                    "{} is reported but not watched",
                    dir.display()
                );
                checked += 1;
            }
        }
        maker.join().unwrap();
        assert!(checked >= 50, "only {checked} directories reported");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The inodes this process's `inotify` instances watch, from the kernel's
    /// `fdinfo` (`inotify wd:… ino:<hex> …`).
    #[cfg(target_os = "linux")]
    fn inotify_watched_inodes() -> std::collections::HashSet<u64> {
        let mut inodes = std::collections::HashSet::new();
        for fd in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
            let is_inotify = std::fs::read_link(fd.path())
                .is_ok_and(|target| target.as_os_str() == "anon_inode:inotify");
            if !is_inotify {
                continue;
            }
            let info = std::fs::read_to_string(format!(
                "/proc/self/fdinfo/{}",
                fd.file_name().to_string_lossy()
            ))
            .unwrap_or_default();
            inodes.extend(
                info.split_whitespace()
                    .filter_map(|field| u64::from_str_radix(field.strip_prefix("ino:")?, 16).ok()),
            );
        }
        inodes
    }

    /// Every file written into directories made in one burst (as `tar x` or
    /// `git clone` do) reaches the sink, as an event or a listing row, with no
    /// overflow, while another file in the folder keeps changing.
    #[test]
    #[cfg(target_os = "linux")]
    fn every_file_written_into_new_directories_at_once_reaches_the_sink() {
        use std::collections::BTreeSet;
        use std::time::{Duration, Instant};

        use crate::watch::{RescanSender, WatchEvent};

        const ROUNDS: usize = 20;
        const TREES: usize = 10;
        const FILES: usize = 5;
        let mut missed = Vec::new();
        for round in 0..ROUNDS {
            let root = std::env::temp_dir().join(format!(
                "syncden-watch-burst-{round}-{}",
                crate::test_scratch::unique()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
            let (overflow_tx, mut overflow) = tokio::sync::mpsc::unbounded_channel();
            let overflow_tx = RescanSender::new(
                overflow_tx,
                std::sync::Arc::new(crate::sync::WorkInHand::default()),
            );
            let watcher =
                super::spawn_folder_watch("f1".to_owned(), root.clone(), sink, overflow_tx)
                    .unwrap();

            let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
            let noise = {
                let busy = std::sync::Arc::clone(&busy);
                let path = root.join("busy.txt");
                std::thread::spawn(move || {
                    while busy.load(std::sync::atomic::Ordering::Relaxed) {
                        std::fs::write(&path, b"x").unwrap();
                        std::thread::sleep(Duration::from_micros(200));
                    }
                })
            };
            let mut written = BTreeSet::new();
            for tree in 0..TREES {
                let deepest = format!("t{tree}/x/y/z");
                std::fs::create_dir_all(root.join(&deepest)).unwrap();
                for level in [format!("t{tree}"), format!("t{tree}/x"), deepest] {
                    for file in 0..FILES {
                        let rel = format!("{level}/f{file}");
                        std::fs::write(root.join(&rel), b"x").unwrap();
                        written.insert(rel);
                    }
                }
            }
            let flat = "flat";
            std::fs::create_dir(root.join(flat)).unwrap();
            for file in 0..4 * FILES {
                let rel = format!("{flat}/item_{file:02}.md");
                std::fs::write(root.join(&rel), b"x").unwrap();
                written.insert(rel);
            }
            busy.store(false, std::sync::atomic::Ordering::Relaxed);
            noise.join().unwrap();

            let mut seen = BTreeSet::new();
            let mut quiet_since = Instant::now();
            while quiet_since.elapsed() < Duration::from_millis(300) {
                match events.try_recv() {
                    Ok(
                        WatchEvent::Created { rel, .. }
                        | WatchEvent::Modified { rel, .. }
                        | WatchEvent::Deleted { rel, .. }
                        | WatchEvent::Renamed { rel, .. },
                    ) => {
                        seen.insert(rel);
                        quiet_since = Instant::now();
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            assert!(
                overflow.try_recv().is_err(),
                "round {round}: the watcher overflowed"
            );
            missed.extend(written.difference(&seen).cloned());
            drop(watcher);
            let _ = std::fs::remove_dir_all(&root);
        }
        assert!(
            missed.is_empty(),
            "files no event or listing reported: {missed:?}"
        );
    }

    #[test]
    fn root_matches_exact_basename() {
        // A save-slot directory named "0": no casing ambiguity.
        let parent = std::path::Path::new("save").join("0000000000000001");
        let root = parent.join("0");
        let reported = parent.join("0");
        assert!(paths_match_root(&reported, &root));
    }

    #[test]
    fn root_matches_basename_case_insensitively() {
        // Windows may report the basename in its on-disk casing.
        let parent = std::path::Path::new("sync");
        let root = parent.join("MyGameSaves");
        let reported = parent.join("mygamesaves");
        assert!(paths_match_root(&reported, &root));
    }

    #[test]
    fn different_basename_does_not_match() {
        let parent = std::path::Path::new("sync");
        let root = parent.join("Folder1");
        let sibling = parent.join("Folder2");
        assert!(!paths_match_root(&sibling, &root));
    }

    #[test]
    fn different_parent_does_not_match() {
        let root = std::path::Path::new("a").join("Folder1");
        let elsewhere = std::path::Path::new("b").join("Folder1");
        assert!(!paths_match_root(&elsewhere, &root));
    }
}
