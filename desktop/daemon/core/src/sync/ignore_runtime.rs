//! The engine's per-folder ignorers at runtime: which paths each folder skips
//! right now, the epoch that says when that last changed, and the untrack that
//! brings a folder's ledger in line with them.
//!
//! A writer that read the ignorer before writing its rows compares the epoch it
//! read with the current one once they commit, and runs the untrack itself when
//! the epoch moved.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use syncden_ipc_contract::files::FileStatus;

use super::SyncEngine;
use crate::db::tracked_files::IgnoredRestore;
use crate::db::{DbError, DbHandle};
use crate::scan::ignore::{Ignorer, Verdict};

/// One folder's effective ignorer and the epoch it was installed at.
#[derive(Debug, Clone)]
pub(crate) struct FolderIgnorer {
    epoch: u64,
    ignorer: Ignorer,
}

/// Hands out the epochs. They increase across every folder, so a folder's
/// epoch never comes back after a swap, even across a remove and a re-add of
/// the same id.
#[derive(Debug, Default)]
pub(crate) struct IgnorerEpochs(AtomicU64);

impl IgnorerEpochs {
    /// `ignorer` stamped with a fresh epoch, ready to be installed.
    pub(crate) fn install(&self, ignorer: Ignorer) -> FolderIgnorer {
        FolderIgnorer {
            epoch: self.0.fetch_add(1, Ordering::Relaxed) + 1,
            ignorer,
        }
    }
}

/// How the watcher treats one event ([`SyncEngine::watch_gate`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WatchGate {
    /// The path syncs: the event applies as usual.
    Track,
    /// A directory the patterns skip but a later `!` line walks into: the
    /// event may still move or delete the tracked rows under it, and never
    /// writes a row for the directory itself.
    ExpandOnly,
    /// The path and everything under it are skipped.
    Skip,
}

/// Why ignored rows were tracked again, for the log line that reports it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum RetrackCause {
    /// A pattern was removed.
    PatternRemoved,
    /// The folder's boot, which brings rows an interrupted run left in line.
    Boot,
    /// A folder's rename carried ignored rows to paths no pattern matches.
    FolderRenamed,
}

/// What [`retrack_unmatched_ignored`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetrackTally {
    /// Rows back to `synced`.
    pub(crate) restored: u64,
    /// Rows back in the upload queue (an unsent create, edit, rename or delete).
    pub(crate) requeued: u64,
    /// Rows whose file is gone, dropped for the relay to send it again.
    pub(crate) dropped: u64,
}

impl RetrackTally {
    /// Log the tally at INFO when any row moved.
    pub(crate) fn log(self, folder_id: &str, cause: RetrackCause) {
        if self != Self::default() {
            tracing::info!(
                folder = %folder_id,
                ?cause,
                restored = self.restored,
                requeued = self.requeued,
                dropped = self.dropped,
                "ignored rows no pattern matches were tracked again; unsent changes queued again, rows whose file was gone dropped for the relay to send again"
            );
        }
    }
}

/// The un-ignore counterpart of [`SyncEngine::cleanup_ignored`]: track again
/// every `ignored` row of `folder_id` that `ignorer` no longer matches, or only
/// those under the directory `under`. Each row is restored, requeued, or
/// dropped when its file is gone ([`DbHandle::restore_ignored_or_drop`]). The
/// caller wakes the upload worker when `requeued` is not zero.
pub(crate) async fn retrack_unmatched_ignored(
    db: &DbHandle,
    folder_id: &str,
    root: &Path,
    ignorer: &Ignorer,
    under: Option<&str>,
) -> Result<RetrackTally, DbError> {
    let prefix = under.map(|dir| format!("{dir}/"));
    let rows = db.list_in_folder(folder_id.to_owned()).await?;
    let mut tally = RetrackTally::default();
    for row in rows {
        if row.status != FileStatus::Ignored
            || prefix
                .as_deref()
                .is_some_and(|p| !row.relative_path.starts_with(p))
            || ignorer.is_ignored_path(&row.relative_path, row.is_directory)
        {
            continue;
        }
        let probe_root = root.to_path_buf();
        let probe = row.relative_path.clone();
        let restored = db
            .restore_ignored_or_drop(folder_id.to_owned(), row.relative_path, move || {
                crate::scan::present_for_walk(&probe_root, &probe)
            })
            .await?;
        match restored {
            IgnoredRestore::RestoredSynced => tally.restored += 1,
            IgnoredRestore::RestoredPending | IgnoredRestore::RestoredDelete => {
                tally.requeued += 1;
            }
            IgnoredRestore::Dropped => tally.dropped += 1,
            IgnoredRestore::NoOp => {}
        }
    }
    Ok(tally)
}

impl SyncEngine {
    /// True if `rel` is ignored in `folder_id` by its effective pattern set,
    /// judged as a walk would ([`Ignorer::is_ignored_path`]). A folder with no
    /// configured ignorer never ignores.
    #[must_use]
    pub fn is_ignored(&self, folder_id: &str, rel: &str, is_dir: bool) -> bool {
        let Ok(map) = self.ignorers.read() else {
            return false;
        };
        map.get(folder_id)
            .is_some_and(|f| f.ignorer.is_ignored_path(rel, is_dir))
    }

    /// The verdict of `folder_id`'s ignorer for `rel` ([`Ignorer::verdict`]),
    /// read under the lock. A folder with no configured ignorer includes
    /// everything, as [`Self::is_ignored`] does.
    #[must_use]
    pub(crate) fn verdict(&self, folder_id: &str, rel: &str, is_dir: bool) -> Verdict {
        let Ok(map) = self.ignorers.read() else {
            return Verdict::Included;
        };
        map.get(folder_id)
            .map_or(Verdict::Included, |f| f.ignorer.verdict(rel, is_dir))
    }

    /// How the watcher treats an event at `rel` ([`WatchGate`]), `disk` being
    /// what `lstat` finds there now. A path that is gone is judged by its row's
    /// kind, and with no row it is skipped only when both kinds would be.
    pub(crate) async fn watch_gate(
        &self,
        folder_id: &str,
        rel: &str,
        disk: Option<&std::fs::Metadata>,
    ) -> WatchGate {
        let kind = match disk {
            Some(meta) => Some(meta.is_dir()),
            None => self
                .db()
                .node_at(folder_id.to_owned(), rel.to_owned())
                .await
                .ok()
                .flatten()
                .map(|node| node.is_directory),
        };
        let verdict = if let Some(is_dir) = kind {
            self.verdict(folder_id, rel, is_dir)
        } else if self.verdict(folder_id, rel, false).is_ignored() {
            self.verdict(folder_id, rel, true)
        } else {
            Verdict::Included
        };
        match verdict {
            Verdict::Included => WatchGate::Track,
            Verdict::Descended => WatchGate::ExpandOnly,
            Verdict::Pruned => WatchGate::Skip,
        }
    }

    /// The effective [`Ignorer`] for `folder_id` (global, system and per-folder
    /// patterns), as an owned clone. A folder with no configured entry answers
    /// a system-patterns-only ignorer.
    #[must_use]
    pub fn effective_ignorer(&self, folder_id: &str) -> Ignorer {
        self.effective_ignorer_with_epoch(folder_id).0
    }

    /// [`Self::effective_ignorer`] and the epoch it was installed at, read
    /// together: what a writer that reads the ignorer early keeps, to ask
    /// [`Self::ignorer_moved_since`] once its rows have committed. A folder with
    /// no ignorer answers epoch `0`.
    #[must_use]
    pub(crate) fn effective_ignorer_with_epoch(&self, folder_id: &str) -> (Ignorer, u64) {
        match self.ignorers.read() {
            Ok(map) => map.get(folder_id).map_or_else(
                || (Ignorer::system_only(), 0),
                |f| (f.ignorer.clone(), f.epoch),
            ),
            Err(_) => (Ignorer::system_only(), 0),
        }
    }

    /// The epoch of `folder_id`'s ignorer, `0` when it has none. Read it before
    /// the ignorer it stands for, so a swap between the two reads is not missed.
    #[must_use]
    pub(crate) fn ignorer_epoch(&self, folder_id: &str) -> u64 {
        self.ignorers
            .read()
            .ok()
            .and_then(|map| map.get(folder_id).map(|f| f.epoch))
            .unwrap_or(0)
    }

    /// Whether `folder_id`'s ignorer was swapped since `epoch` was read.
    #[must_use]
    pub(crate) fn ignorer_moved_since(&self, folder_id: &str, epoch: u64) -> bool {
        self.ignorer_epoch(folder_id) != epoch
    }

    /// The folder's effective ignorer without its system patterns, for the
    /// remote-delete guard.
    #[must_use]
    pub fn user_ignorer(&self, folder_id: &str) -> Ignorer {
        self.effective_ignorer(folder_id).user_only()
    }

    /// Swap a running folder's effective ignorer, effective at once. The swap
    /// moves the folder's epoch.
    pub(crate) fn set_ignorer(&self, folder_id: String, ignorer: Ignorer) {
        if let Ok(mut m) = self.ignorers.write() {
            m.insert(folder_id, self.ignorer_epochs.install(ignorer));
        }
    }

    /// Untrack (never delete) every tracked row the folder's effective ignorer
    /// now matches ([`mark_ignored`](crate::db::DbHandle::mark_ignored)); the
    /// relay's and peers' copies and the local file are untouched. The caller
    /// holds the folder's [`WorkClaim`](crate::sync::WorkClaim). Answers how many
    /// rows it untracked.
    pub(crate) async fn cleanup_ignored(&self, folder_id: &str) -> u64 {
        let ignorer = self.effective_ignorer(folder_id);
        let rows = match self.db().list_in_folder(folder_id.to_owned()).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(folder = %folder_id, error = %e, "cleanup-ignored: list_in_folder failed");
                return 0;
            }
        };
        let mut untracked = 0;
        for row in rows {
            if row.status == FileStatus::Ignored
                || !ignorer.is_ignored_path(&row.relative_path, row.is_directory)
            {
                continue;
            }
            match self
                .db()
                .mark_ignored(folder_id.to_owned(), row.relative_path.clone())
                .await
            {
                Ok(()) => untracked += 1,
                Err(e) => {
                    tracing::warn!(folder = %folder_id, path = %row.relative_path, error = %e, "cleanup-ignored: mark_ignored failed");
                }
            }
        }
        untracked
    }

    /// [`retrack_unmatched_ignored`] with the folder's effective ignorer, so a
    /// row a system pattern hides stays `ignored`; wakes the upload worker for
    /// what it queued and logs the tally. A failure is logged: the next pattern
    /// edit, rename or boot tries again.
    pub(crate) async fn retrack_unignored(
        &self,
        folder_id: &str,
        under: Option<&str>,
        cause: RetrackCause,
    ) {
        let Some(root) = self.root_of(folder_id) else {
            return; // no longer configured: nothing of this folder to track again
        };
        let ignorer = self.effective_ignorer(folder_id);
        match retrack_unmatched_ignored(self.db(), folder_id, &root, &ignorer, under).await {
            Ok(tally) => {
                if tally.requeued > 0 {
                    self.wake();
                }
                tally.log(folder_id, cause);
            }
            Err(e) => {
                tracing::warn!(folder = %folder_id, ?cause, error = %e, "tracking again the ignored rows no pattern matches failed");
            }
        }
    }

    /// The tail of a walk whose reading predates an ignorer swap: when the
    /// folder's ignorer moved since `walked_epoch`, untrack what the current one
    /// matches ([`Self::cleanup_ignored`]) and drop those paths from the walk's
    /// `changes`, so the Changes feed never lists a path the folder skips. A
    /// no-op when nothing moved. Called once the walk's rows have committed,
    /// under the walk's claim.
    pub(crate) async fn settle_stale_walk(
        &self,
        folder_id: &str,
        walked_epoch: u64,
        changes: &mut Vec<crate::db::ScanChange>,
    ) {
        if !self.ignorer_moved_since(folder_id, walked_epoch) {
            return;
        }
        let untracked = self.cleanup_ignored(folder_id).await;
        self.drop_ignored_changes(folder_id, changes);
        tracing::info!(
            folder = %folder_id,
            untracked,
            "walk: the folder's ignore patterns changed while it walked; untracked what they match"
        );
    }

    /// Drop from a walk's `changes` every path the folder's current ignorer
    /// matches, so the Changes feed never lists a path the folder skips.
    pub(crate) fn drop_ignored_changes(
        &self,
        folder_id: &str,
        changes: &mut Vec<crate::db::ScanChange>,
    ) {
        let ignorer = self.effective_ignorer(folder_id);
        changes.retain(|c| !ignorer.is_ignored_path(&c.relative_path, c.is_directory));
    }

    /// The single-row form of [`Self::settle_stale_walk`], for a watcher event
    /// gated at `gated_epoch`: when the folder's ignorer moved since and now
    /// matches the row the event wrote at `rel`, untrack it. Answers whether it
    /// did, so the caller reports the event as ignored rather than as a change.
    pub(crate) async fn settle_stale_event(
        &self,
        folder_id: &str,
        rel: &str,
        is_dir: bool,
        gated_epoch: u64,
    ) -> bool {
        if !self.ignorer_moved_since(folder_id, gated_epoch)
            || !self.is_ignored(folder_id, rel, is_dir)
        {
            return false;
        }
        if let Err(e) = self
            .db()
            .mark_ignored(folder_id.to_owned(), rel.to_owned())
            .await
        {
            tracing::warn!(folder = %folder_id, path = %rel, error = %e, "watcher event: untracking a path the folder's new patterns match failed");
            return false;
        }
        tracing::debug!(folder = %folder_id, path = %rel, "watcher event: the folder's ignore patterns changed while it applied; path untracked");
        true
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::*;

    async fn engine_with_root(folder_id: &str, root: &Path) -> SyncEngine {
        let dir = root.join(".state");
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let mut roots = HashMap::new();
        roots.insert(folder_id.to_owned(), root.to_path_buf());
        let (engine, _wake_rx) = SyncEngine::new(
            db,
            None,
            roots,
            HashMap::new(),
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );
        engine
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "syncden-ignore-runtime-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn ignoring(patterns: &[&str]) -> Ignorer {
        Ignorer::new(patterns)
    }

    #[tokio::test]
    async fn every_ignorer_change_moves_the_epoch() {
        let root = temp_root("epoch");
        let engine = engine_with_root("f", &root).await;
        let at_start = engine.ignorer_epoch("f");

        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));
        let after_set = engine.ignorer_epoch("f");
        assert_ne!(after_set, at_start, "a retune moves the epoch");

        engine.insert_runtime("f".to_owned(), root.clone(), ignoring(&["*.nds"]));
        let after_insert = engine.ignorer_epoch("f");
        assert_ne!(
            after_insert, after_set,
            "an add moves it too, even with the same patterns"
        );

        engine.set_ignorer("g".to_owned(), ignoring(&["*.log"]));
        assert_eq!(
            engine.ignorer_epoch("f"),
            after_insert,
            "another folder's retune leaves this folder's epoch alone"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn a_stale_event_on_a_path_the_new_patterns_match_is_untracked() {
        let root = temp_root("stale-event");
        let engine = engine_with_root("f", &root).await;
        let gated_at = engine.ignorer_epoch("f");
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                "rom.nds".to_owned(),
                "h".to_owned(),
                3,
                5,
                false,
                None,
            )
            .await
            .unwrap();
        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));

        assert!(
            engine
                .settle_stale_event("f", "rom.nds", false, gated_at)
                .await
        );
        let rows = engine.db().list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows[0].status, FileStatus::Ignored);

        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn an_event_gated_after_the_last_swap_is_left_alone() {
        let root = temp_root("fresh-event");
        let engine = engine_with_root("f", &root).await;
        engine.set_ignorer("f".to_owned(), ignoring(&["*.nds"]));
        let gated_at = engine.ignorer_epoch("f");
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                "rom.nds".to_owned(),
                "h".to_owned(),
                3,
                5,
                false,
                None,
            )
            .await
            .unwrap();

        assert!(
            !engine
                .settle_stale_event("f", "rom.nds", false, gated_at)
                .await
        );
        let rows = engine.db().list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(rows[0].status, FileStatus::Pending);

        std::fs::remove_dir_all(&root).ok();
    }

    /// A folder's rename tracks again the ignored rows it carried, and only
    /// those: an ignored row elsewhere that no pattern matches waits for its
    /// own pattern edit or the next boot.
    #[tokio::test]
    async fn a_retrack_under_a_folder_leaves_the_ignored_rows_outside_it() {
        let root = temp_root("retrack-under");
        let engine = engine_with_root("f", &root).await;
        for rel in ["notes/drafts/f.md", "other/f.md"] {
            std::fs::create_dir_all(root.join(rel).parent().unwrap()).unwrap();
            std::fs::write(root.join(rel), b"x").unwrap();
            engine
                .db()
                .upsert_watched(
                    "f".to_owned(),
                    rel.to_owned(),
                    "h".to_owned(),
                    1,
                    5,
                    false,
                    None,
                )
                .await
                .unwrap();
            engine
                .db()
                .mark_ignored("f".to_owned(), rel.to_owned())
                .await
                .unwrap();
        }

        let tally =
            retrack_unmatched_ignored(engine.db(), "f", &root, &ignoring(&[]), Some("notes"))
                .await
                .unwrap();

        assert_eq!(tally.requeued, 1);
        let status = |rows: &[crate::db::tracked_files::LocalRow], rel: &str| {
            rows.iter()
                .find(|r| r.relative_path == rel)
                .map(|r| r.status)
        };
        let rows = engine.db().list_in_folder("f".to_owned()).await.unwrap();
        assert_eq!(
            status(&rows, "notes/drafts/f.md"),
            Some(FileStatus::Pending)
        );
        assert_eq!(status(&rows, "other/f.md"), Some(FileStatus::Ignored));

        std::fs::remove_dir_all(&root).ok();
    }
}
