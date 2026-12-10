//! Which account this device's sync state belongs to. Every sign-in settles it
//! with [`claim`]; a different account gets the state started clean with
//! [`start_clean`], keeping the files on disk.

use std::sync::Arc;

use tokio::sync::RwLock;

use crate::config::folders::Folders;
use crate::db::DbError;
use crate::db::account_owner::Ownership;
use crate::sync::SyncEngine;
use crate::watch::WatcherManager;

/// The running sync state a sign-in settles: the engine (its database, its
/// folders' gates and its settings store), the watcher manager that walks the
/// folders, and the folder config.
#[derive(Clone, Copy)]
pub(crate) struct SyncState<'a> {
    pub(crate) engine: &'a SyncEngine,
    pub(crate) manager: &'a Arc<WatcherManager>,
    pub(crate) folders: &'a Arc<RwLock<Folders>>,
}

/// Settle what a sign-in into `account_id` finds ([`Ownership`]): the same
/// account, a first one recorded now, or a state that belongs to another and
/// must start clean before the sign-in completes.
pub(crate) async fn claim(state: SyncState<'_>, account_id: &str) -> Result<Ownership, DbError> {
    state.engine.db().claim_account(account_id.to_owned()).await
}

/// Start the sync state clean for `account_id`, keeping the files and the
/// folder config: every folder restarts as one added again, then one
/// transaction forgets the rows and records the account. A failure changes nothing.
pub(crate) async fn start_clean(state: SyncState<'_>, account_id: &str) -> Result<(), DbError> {
    let engine = state.engine;
    let rewrite = engine
        .db()
        .start_account(account_id.to_owned(), crate::settings::whole_edit);
    crate::folder_ops::restart_folders(
        engine,
        state.manager,
        state.folders,
        engine.settings().hand_over(rewrite),
    )
    .await?;
    tracing::info!(
        account_id,
        "sync state started clean for the account signing in; every folder is walked again"
    );
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    use syncden_ipc_contract::files::FileStatus;

    use super::*;
    use crate::scan::ignore::FolderRules;
    use crate::settings::{USER_SCOPE, folder_scope};

    /// A scratch directory holding the folder root `docs/` and the daemon's
    /// state `state/`.
    pub(crate) fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-account-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::create_dir_all(dir.join("state")).unwrap();
        dir
    }

    /// An engine syncing `docs` at `dir/docs`, armed by a watcher manager,
    /// with its config listing the folder.
    pub(crate) async fn running_folder(
        dir: &Path,
    ) -> (SyncEngine, Arc<WatcherManager>, Arc<RwLock<Folders>>) {
        let db = crate::db::open(&dir.join("state").join("syncden.db"))
            .await
            .unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let root = dir.join("docs");
        let (engine, _wake_rx) = SyncEngine::new(
            db,
            None,
            HashMap::from([("docs".to_owned(), root.clone())]),
            HashMap::new(),
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );
        let manager = crate::watch::start_watchers(&engine, None, crate::WatchMode::Live);
        manager.add_folder(&engine, "docs", root.clone()).await;
        let mut folders = Folders::default();
        folders.add_folder("docs", &root.to_string_lossy(), "");
        (engine, manager, Arc::new(RwLock::new(folders)))
    }

    /// Run `sql` on the database under `dir`, beside the daemon's own
    /// connection.
    pub(crate) fn run_sql(dir: &Path, sql: &str) {
        let conn = rusqlite::Connection::open(dir.join("state").join("syncden.db")).unwrap();
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        conn.execute_batch(sql).unwrap();
    }

    /// Record `a.txt` as synced with the relay, its folder past its first
    /// reconcile.
    pub(crate) async fn seed_synced_file(engine: &SyncEngine, dir: &Path) {
        engine
            .db()
            .upsert_watched(
                "docs".to_owned(),
                "a.txt".to_owned(),
                "h-a".to_owned(),
                5,
                7,
                false,
                None,
            )
            .await
            .unwrap();
        run_sql(
            dir,
            "UPDATE tracked_files SET status = 'synced', remote_hash = file_hash, \
             sent_to_relay = 1, remote_seq = 1 WHERE relative_path = 'a.txt'",
        );
        engine
            .db()
            .mark_first_reconciled("docs".to_owned())
            .await
            .unwrap();
    }

    /// The ledger row of `path`, once a walk has recorded it (`None` when
    /// none has after five seconds).
    async fn wait_for_row(
        engine: &SyncEngine,
        path: &str,
    ) -> Option<crate::db::tracked_files::LocalRow> {
        for _ in 0..200 {
            let rows = engine.db().list_in_folder("docs".to_owned()).await.unwrap();
            if let Some(row) = rows.into_iter().find(|r| r.relative_path == path) {
                return Some(row);
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        None
    }

    /// The folder starts again as one added again: its synced row and its
    /// first reconcile are forgotten, the walk records the file on disk as a
    /// local create the relay has never seen, and its uploads wait for the
    /// first reconcile to adopt what the new account may hold.
    #[tokio::test]
    async fn a_clean_start_records_the_folders_files_again_as_unsent_creates() {
        let dir = scratch("restart");
        std::fs::write(dir.join("docs").join("b.txt"), b"bee").unwrap();
        let (engine, manager, folders) = running_folder(&dir).await;
        seed_synced_file(&engine, &dir).await;
        let state = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        start_clean(state, "acct-new").await.unwrap();

        assert!(engine.awaits_first_reconcile("docs"));
        assert!(!engine.is_halted("docs"));
        assert!(engine.db().reconciled_folders().await.unwrap().is_empty());
        let walked = wait_for_row(&engine, "b.txt")
            .await
            .expect("the walk records the file on disk");
        assert_eq!(walked.status, FileStatus::Pending);
        let rows = engine.db().list_in_folder("docs".to_owned()).await.unwrap();
        assert!(
            rows.iter().all(|r| r.relative_path != "a.txt"),
            "the synced row of a file no longer on disk is forgotten, not tombstoned"
        );
        assert_eq!(
            engine.db().account_owner().await.unwrap().as_deref(),
            Some("acct-new")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The rules this device holds stay in effect and wait as edits for the
    /// new account, which has never seen them.
    #[tokio::test]
    async fn a_clean_start_keeps_the_ignore_rules_as_edits_for_the_account() {
        let dir = scratch("rules");
        let (engine, manager, folders) = running_folder(&dir).await;
        let settings = engine.settings();
        engine
            .db()
            .persist_settings_base(
                USER_SCOPE.to_owned(),
                3,
                r#"{"patterns":["*.log"]}"#.to_owned(),
            )
            .await
            .unwrap();
        let rules = FolderRules::skipping(vec!["*.iso".to_owned()]);
        settings
            .replace_rules(&folder_scope("docs"), &rules)
            .await
            .unwrap();
        let reloaded = crate::settings::SettingsStore::load(engine.db().clone()).await;
        assert_eq!(reloaded.snapshot().user(), &["*.log".to_owned()]);
        let state = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        start_clean(state, "acct-new").await.unwrap();

        let after = crate::settings::SettingsStore::load(engine.db().clone()).await;
        assert_eq!(after.snapshot().user(), &["*.log".to_owned()]);
        assert_eq!(after.snapshot().folder("docs"), &rules);
        assert_eq!(after.known_rules(USER_SCOPE), None, "no base is left");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A clean start the database refuses changes nothing: the rows, the
    /// first reconcile and the recorded account stay, and the folder runs on
    /// unheld, so the next sign-in tries again.
    #[tokio::test]
    async fn a_failed_clean_start_leaves_the_state_and_the_account_as_they_were() {
        let dir = scratch("refused");
        let (engine, manager, folders) = running_folder(&dir).await;
        engine
            .db()
            .claim_account("acct-old".to_owned())
            .await
            .unwrap();
        seed_synced_file(&engine, &dir).await;
        refuse_ledger_deletes(&dir);
        let state = SyncState {
            engine: &engine,
            manager: &manager,
            folders: &folders,
        };

        assert!(start_clean(state, "acct-new").await.is_err());

        assert!(!engine.awaits_first_reconcile("docs"));
        assert!(!engine.is_halted("docs"));
        assert_eq!(engine.db().reconciled_folders().await.unwrap().len(), 1);
        assert_eq!(
            engine.db().account_owner().await.unwrap().as_deref(),
            Some("acct-old")
        );
        let rows = engine.db().list_in_folder("docs".to_owned()).await.unwrap();
        assert!(rows.iter().any(|r| r.relative_path == "a.txt"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Make the database under `dir` refuse every ledger delete.
    pub(crate) fn refuse_ledger_deletes(dir: &Path) {
        run_sql(
            dir,
            "CREATE TRIGGER refuse_deletes BEFORE DELETE ON tracked_files \
             BEGIN SELECT RAISE(ABORT, 'refused'); END;",
        );
    }
}
