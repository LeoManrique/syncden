//! The daemon's own writes to its sync folders, told apart from the user's by
//! what they leave on disk and by what the ledger records, never by how soon a
//! watcher event follows them.
//!
//! Every engine mutation of a synced path is bracketed by an [`OwnWrite`]:
//! begun before the disk changes, carrying the state it leaves there, and
//! dropped once the ledger records that state. The watcher asks whether a write
//! is in flight at a path, and whether the path holds what the latest write left.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long the state an ended write left is remembered.
const REMEMBERED_FOR: Duration = Duration::from_mins(1);

/// What a path holds, as far as recognizing the echo of a write needs: a
/// file's length and modification time (a rename carries both), or its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskState {
    /// Nothing is at the path.
    Absent,
    /// A directory.
    Directory,
    /// A regular file.
    File { len: u64, mtime: i64 },
    /// A symlink, a special file, or a path that cannot be read: nothing the
    /// engine leaves, so it matches no write.
    Other,
}

impl DiskState {
    /// What `path` holds now (not following a symlink).
    #[must_use]
    pub fn of(path: &Path) -> Self {
        match std::fs::symlink_metadata(path) {
            Ok(meta) => Self::from_metadata(&meta),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::Absent,
            Err(_) => Self::Other,
        }
    }

    /// The state `meta` describes.
    #[must_use]
    pub fn from_metadata(meta: &std::fs::Metadata) -> Self {
        let kind = meta.file_type();
        if kind.is_dir() {
            Self::Directory
        } else if kind.is_file() {
            Self::File {
                len: meta.len(),
                mtime: meta
                    .modified()
                    .map_or(0, crate::db::time::system_time_to_nanos),
            }
        } else {
            Self::Other
        }
    }
}

/// One path's writes: how many are in flight, what the latest one leaves, and
/// when the last one ended.
#[derive(Debug)]
struct Entry {
    in_flight: usize,
    leaves: DiskState,
    /// `None` while a write is in flight.
    ended: Option<Instant>,
}

/// The registry of the engine's writes, by folder and then relative path. A
/// plain mutex held only for the map edits, never across an await.
#[derive(Debug, Default)]
pub struct OwnWrites {
    folders: Mutex<HashMap<String, HashMap<String, Entry>>>,
    /// Woken each time a path's last write in flight ends, for
    /// [`Self::until_idle`].
    ended: tokio::sync::Notify,
}

impl OwnWrites {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, HashMap<String, Entry>>> {
        self.folders.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begin a write that leaves `leaves` at `rel`. It ends when the answer is
    /// dropped, which the caller does once the ledger records that state.
    #[must_use = "the write ends when this is dropped"]
    pub fn begin(&self, folder_id: &str, rel: &str, leaves: DiskState) -> OwnWrite<'_> {
        let mut folders = self.lock();
        let entry = folders
            .entry(folder_id.to_owned())
            .or_default()
            .entry(rel.to_owned())
            .or_insert(Entry {
                in_flight: 0,
                leaves,
                ended: None,
            });
        entry.in_flight += 1;
        entry.leaves = leaves;
        entry.ended = None;
        OwnWrite {
            writes: self,
            folder_id: folder_id.to_owned(),
            rel: rel.to_owned(),
        }
    }

    /// Whether one of the engine's writes is in flight at `rel` or at a
    /// directory above it: a directory's move carries its whole subtree.
    #[must_use]
    pub fn in_flight(&self, folder_id: &str, rel: &str) -> bool {
        let folders = self.lock();
        let Some(paths) = folders.get(folder_id) else {
            return false;
        };
        std::iter::successors(Some(rel), |p| p.rfind('/').map(|i| &p[..i]))
            .any(|p| paths.get(p).is_some_and(|e| e.in_flight > 0))
    }

    /// Wait until none of the engine's writes is in flight at any of `paths`
    /// (or above one), for at most `cap`. Answers whether they all ended; a
    /// write still in flight at `cap` answers `false`.
    pub async fn until_idle(&self, folder_id: &str, paths: &[String], cap: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + cap;
        loop {
            // Registered before the check, so a write that ends between the
            // check and the wait still wakes it.
            let ended = self.ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            if !paths.iter().any(|rel| self.in_flight(folder_id, rel)) {
                return true;
            }
            if tokio::time::timeout_at(deadline, ended).await.is_err() {
                return false;
            }
        }
    }

    /// Whether `rel` holds exactly what the engine's latest write there
    /// leaves (`now` is what it holds).
    #[must_use]
    pub fn left(&self, folder_id: &str, rel: &str, now: DiskState) -> bool {
        self.lock()
            .get(folder_id)
            .and_then(|paths| paths.get(rel))
            .is_some_and(|e| e.leaves == now)
    }

    /// Forget the writes that ended more than [`REMEMBERED_FOR`] ago (the
    /// engine's cleanup task runs this every [`crate::sync::CLEANUP_EVERY`]).
    pub fn cleanup(&self) {
        let now = Instant::now();
        let mut folders = self.lock();
        for paths in folders.values_mut() {
            paths.retain(|_, e| {
                e.ended
                    .is_none_or(|t| now.duration_since(t) < REMEMBERED_FOR)
            });
        }
        folders.retain(|_, paths| !paths.is_empty());
    }
}

/// A walk's question to the engine's writes, asked inside the ledger's writer
/// right before each write made from the walk: is one of the engine's writes
/// in flight at a path this write touches? If so, the walk's write is deferred
/// and the path recorded for the caller to recheck. Asked after the writer's
/// own disk probe of the path.
#[derive(Debug, Clone)]
pub struct BusyProbe {
    writes: Arc<OwnWrites>,
    folder_id: String,
    deferred: Arc<Mutex<BTreeSet<String>>>,
}

impl BusyProbe {
    /// The probe of a walk of `folder_id` that runs beside the engine's
    /// `writes`.
    #[must_use]
    pub fn of(writes: Arc<OwnWrites>, folder_id: &str) -> Self {
        Self {
            writes,
            folder_id: folder_id.to_owned(),
            deferred: Arc::default(),
        }
    }

    /// The probe of a walk nothing writes beside (a unit test's).
    #[cfg(test)]
    #[must_use]
    pub fn idle() -> Self {
        Self::of(Arc::default(), "")
    }

    /// Whether one of the engine's writes is in flight at any of `paths` (or
    /// above one), or any of them was deferred already; if so, every one of
    /// `paths` (all the paths one walk write touches) is recorded as deferred.
    pub fn defers<'p>(&self, paths: impl IntoIterator<Item = &'p str>) -> bool {
        let paths: Vec<&str> = paths.into_iter().collect();
        let mut deferred = self.deferred.lock().unwrap_or_else(PoisonError::into_inner);
        if !paths
            .iter()
            .any(|rel| deferred.contains(*rel) || self.writes.in_flight(&self.folder_id, rel))
        {
            return false;
        }
        deferred.extend(paths.into_iter().map(str::to_owned));
        true
    }

    /// Record `rel` as deferred although no engine write is in flight there:
    /// the walk's reading of it was not written for another reason that a
    /// later look settles.
    pub fn defer(&self, rel: &str) {
        self.deferred
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rel.to_owned());
    }

    /// Every path a write was deferred at so far, sorted.
    #[must_use]
    pub fn deferred(&self) -> Vec<String> {
        self.deferred
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }
}

/// A write of the engine's in flight: it ends when this is dropped.
#[derive(Debug)]
pub struct OwnWrite<'a> {
    writes: &'a OwnWrites,
    folder_id: String,
    rel: String,
}

impl Drop for OwnWrite<'_> {
    fn drop(&mut self) {
        let mut folders = self.writes.lock();
        if let Some(e) = folders
            .get_mut(&self.folder_id)
            .and_then(|paths| paths.get_mut(&self.rel))
        {
            e.in_flight = e.in_flight.saturating_sub(1);
            if e.in_flight == 0 {
                e.ended = Some(Instant::now());
                self.writes.ended.notify_waiters();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: DiskState = DiskState::File { len: 5, mtime: 7 };

    #[test]
    fn a_write_is_in_flight_until_it_is_dropped() {
        let writes = OwnWrites::default();
        assert!(!writes.in_flight("f", "a.txt"), "nothing begun");
        let write = writes.begin("f", "a.txt", FILE);
        assert!(writes.in_flight("f", "a.txt"));
        assert!(!writes.in_flight("f", "b.txt"), "another path");
        assert!(!writes.in_flight("g", "a.txt"), "another folder");
        drop(write);
        assert!(!writes.in_flight("f", "a.txt"), "ended");
    }

    #[test]
    fn a_directory_s_write_covers_its_subtree() {
        let writes = OwnWrites::default();
        let _moved = writes.begin("f", "docs/drafts", DiskState::Directory);
        assert!(writes.in_flight("f", "docs/drafts"));
        assert!(writes.in_flight("f", "docs/drafts/a.txt"));
        assert!(writes.in_flight("f", "docs/drafts/sub/b.txt"));
        assert!(!writes.in_flight("f", "docs"), "not the parent");
        assert!(
            !writes.in_flight("f", "docs/drafts-old/a.txt"),
            "not a sibling sharing the prefix"
        );
    }

    #[test]
    fn overlapping_writes_end_with_the_last_one() {
        let writes = OwnWrites::default();
        let first = writes.begin("f", "a.txt", DiskState::Absent);
        let second = writes.begin("f", "a.txt", FILE);
        drop(first);
        assert!(
            writes.in_flight("f", "a.txt"),
            "the second is still landing"
        );
        assert!(writes.left("f", "a.txt", FILE), "the latest write decides");
        drop(second);
        assert!(!writes.in_flight("f", "a.txt"));
    }

    #[test]
    fn a_path_holding_what_the_write_left_is_its_echo_and_any_other_state_is_not() {
        let writes = OwnWrites::default();
        drop(writes.begin("f", "a.txt", FILE));
        assert!(writes.left("f", "a.txt", FILE), "remembered after it ended");
        assert!(
            !writes.left("f", "a.txt", DiskState::File { len: 5, mtime: 8 }),
            "a save of the same length a moment later"
        );
        assert!(
            !writes.left("f", "a.txt", DiskState::File { len: 6, mtime: 7 }),
            "other bytes"
        );
        assert!(!writes.left("f", "a.txt", DiskState::Absent), "a delete");
        assert!(!writes.left("f", "b.txt", FILE), "a path it never wrote");
    }

    #[test]
    fn cleanup_forgets_only_writes_that_ended_long_ago() {
        let writes = OwnWrites::default();
        let landing = writes.begin("f", "landing.txt", FILE);
        drop(writes.begin("f", "old.txt", FILE));
        drop(writes.begin("f", "recent.txt", FILE));
        writes
            .lock()
            .get_mut("f")
            .and_then(|paths| paths.get_mut("old.txt"))
            .expect("tracked")
            .ended = Instant::now().checked_sub(REMEMBERED_FOR + Duration::from_secs(1));
        writes.cleanup();
        assert!(!writes.left("f", "old.txt", FILE), "forgotten");
        assert!(writes.left("f", "recent.txt", FILE), "still remembered");
        assert!(
            writes.in_flight("f", "landing.txt"),
            "a write in flight is kept"
        );
        drop(landing);
    }

    #[tokio::test(start_paused = true)]
    async fn until_idle_answers_at_once_when_no_write_is_in_flight() {
        let writes = OwnWrites::default();
        let _elsewhere = writes.begin("f", "b.txt", FILE);
        assert!(
            writes
                .until_idle("f", &["a.txt".to_owned()], Duration::from_secs(1))
                .await
        );
    }

    #[tokio::test(start_paused = true)]
    async fn until_idle_wakes_when_the_last_write_ends() {
        let writes = OwnWrites::default();
        let first = writes.begin("f", "a.txt", FILE);
        let second = writes.begin("f", "docs", DiskState::Directory);
        let paths = ["a.txt".to_owned(), "docs/b.txt".to_owned()];
        let (idle, ()) = tokio::join!(
            writes.until_idle("f", &paths, Duration::from_mins(1)),
            async {
                tokio::task::yield_now().await;
                drop(first);
                tokio::task::yield_now().await;
                drop(second);
            }
        );
        assert!(idle, "woken by the end of the last write, not the cap");
    }

    #[tokio::test(start_paused = true)]
    async fn until_idle_gives_up_at_its_cap() {
        let writes = OwnWrites::default();
        let _stuck = writes.begin("f", "a.txt", FILE);
        let started = tokio::time::Instant::now();
        assert!(
            !writes
                .until_idle("f", &["a.txt".to_owned()], Duration::from_secs(5))
                .await
        );
        assert_eq!(started.elapsed(), Duration::from_secs(5));
    }

    #[test]
    fn a_busy_probe_defers_the_paths_under_a_write_in_flight() {
        let writes = Arc::new(OwnWrites::default());
        let _moving = writes.begin("f", "docs", DiskState::Directory);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        assert!(busy.defers(["docs/a.txt"]));
        assert!(busy.defers(["docs"]));
        assert_eq!(busy.deferred(), ["docs", "docs/a.txt"]);
    }

    #[test]
    fn a_busy_probe_defers_every_path_asked_with_a_busy_one() {
        // A move the walk found whose destination one of the engine's
        // writes holds: its source is not written from the walk either.
        let writes = Arc::new(OwnWrites::default());
        let _landing = writes.begin("f", "papers/a.txt", FILE);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        assert!(busy.defers(["docs/a.txt", "papers/a.txt"]));
        assert_eq!(busy.deferred(), ["docs/a.txt", "papers/a.txt"]);
    }

    #[test]
    fn a_path_deferred_once_stays_deferred() {
        let writes = Arc::new(OwnWrites::default());
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        let landing = writes.begin("f", "papers/a.txt", FILE);
        assert!(busy.defers(["docs/a.txt", "papers/a.txt"]));
        drop(landing);
        assert!(
            busy.defers(["docs/a.txt"]),
            "the walk's source of a move it did not make is not tombstoned"
        );
    }

    #[test]
    fn a_busy_probe_defers_nothing_while_no_write_is_in_flight_there() {
        let writes = Arc::new(OwnWrites::default());
        let _elsewhere = writes.begin("g", "a.txt", FILE);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        assert!(!busy.defers(["a.txt"]), "another folder's write");
        assert!(busy.deferred().is_empty());
    }

    #[test]
    fn the_idle_probe_defers_nothing() {
        let busy = BusyProbe::idle();
        assert!(!busy.defers(["a.txt"]));
        assert!(busy.deferred().is_empty());
    }

    #[test]
    fn a_path_deferred_by_hand_joins_the_busy_ones_once() {
        let writes = Arc::new(OwnWrites::default());
        let _landing = writes.begin("f", "b.txt", FILE);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        busy.defer("a.txt");
        assert!(busy.defers(["b.txt"]));
        busy.defer("b.txt");
        assert_eq!(busy.deferred(), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_busy_probe_s_clones_share_what_they_deferred() {
        let writes = Arc::new(OwnWrites::default());
        let _landing = writes.begin("f", "a.txt", FILE);
        let busy = BusyProbe::of(Arc::clone(&writes), "f");
        let inside_the_writer = busy.clone();
        assert!(inside_the_writer.defers(["a.txt"]));
        assert_eq!(busy.deferred(), ["a.txt"]);
    }

    #[test]
    fn disk_state_reads_what_the_path_holds() {
        let dir = std::env::temp_dir().join(format!(
            "syncden-own-writes-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        assert_eq!(DiskState::of(&file), DiskState::Absent);
        std::fs::write(&file, b"hello").unwrap();
        assert!(matches!(
            DiskState::of(&file),
            DiskState::File { len: 5, .. }
        ));
        assert_eq!(DiskState::of(&dir), DiskState::Directory);
        let moved = dir.join("b.txt");
        let before = DiskState::of(&file);
        std::fs::rename(&file, &moved).unwrap();
        assert_eq!(DiskState::of(&moved), before, "a rename carries the state");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
