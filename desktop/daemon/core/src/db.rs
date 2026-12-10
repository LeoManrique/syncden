//! The database and its single writer task. One [`rusqlite::Connection`] lives
//! in a `spawn_blocking` task that runs every read and write, sent as jobs
//! through a clonable [`DbHandle`]. Each job's Sync-Queue changes are published
//! before its caller gets the reply ([`queue_changes`]). The task ends when the
//! last handle drops.

pub mod account_owner;
pub mod file_events;
pub mod folder_changes;
pub mod folder_deletes;
pub mod folder_generations;
pub mod folder_leaves;
pub mod folder_rows;
pub mod queue_changes;
pub mod reconciled_folders;
pub mod replaced_identities;
pub mod schema;
pub mod settings;
pub mod time;
pub mod tracked_files;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use rusqlite::Connection;
use syncden_ipc_contract::activity::FileEventType;
use syncden_ipc_contract::client_policy::ACTIVITY_RETENTION;
use syncden_ipc_contract::files::FileStatus;
use tokio::sync::{mpsc, oneshot};

use self::queue_changes::QueueEvent;
use self::time::now_utc_nanos;
use self::tracked_files::{
    HeldVersion, LocalRow, PendingRow, RemoteVersion, TrackedRow, UpsertOutcome,
};
use crate::events::EventBus;
use crate::scan::file_id::FileId;
use crate::scan::scanner::ScanRow;

/// A unit of work for the writer task: a closure run against the owned
/// `Connection`. Boxed so heterogeneous typed methods share one channel.
type Job = Box<dyn FnOnce(&Connection) + Send>;

/// Typed errors at the DB boundary. A DB-open failure is not a
/// `BootstrapError`: boot logs it and continues with no database.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// Opening the on-disk database or applying a pragma failed.
    #[error("open database: {0}")]
    Open(#[source] rusqlite::Error),

    /// A schema migration step failed.
    #[error("migrate schema: {source}")]
    Migrate {
        /// The underlying `rusqlite` failure (boxed to keep the enum small).
        source: Box<rusqlite::Error>,
    },

    /// A query or statement against the open database failed.
    #[error("database query: {0}")]
    Query(#[from] rusqlite::Error),

    /// The writer task is gone (the channel closed or a reply was dropped), so
    /// no further DB work can be serviced.
    #[error("database writer task is no longer running")]
    WriterGone,
}

/// A clonable handle to the single writer task. Cloning clones the channel
/// sender; the task lives until every handle drops.
#[derive(Clone)]
pub struct DbHandle {
    tx: mpsc::Sender<Job>,
    /// Where the queue changes of every job are published; unset until the
    /// daemon hands the bus over, and never set in most unit tests.
    queue_events: Arc<OnceLock<Arc<EventBus>>>,
    /// Turns true once the writer task has dropped the connection, so its
    /// files are closed ([`Self::close`]).
    #[cfg(test)]
    closed: tokio::sync::watch::Receiver<bool>,
}

/// A queue list read together with the bus head it was read at: every queue
/// event at or below `head_id` is already in `rows`.
#[derive(Debug)]
pub struct QueueSnapshot<T> {
    /// The listed rows, oldest first.
    pub rows: Vec<T>,
    /// The bus head when the rows were read (0 with no bus).
    pub head_id: u64,
}

/// On-disk and ring sizes for the daemon's `/metrics` capacity gauges; a field
/// reads 0 when its path is unavailable or a stat fails.
#[derive(Debug, Default, Clone, Copy)]
pub struct StorageStats {
    /// Size of the main `SQLite` database file in bytes.
    pub db_bytes: u64,
    /// Size of the `-wal` write-ahead-log sidecar in bytes (0 if absent).
    pub wal_bytes: u64,
    /// Row count of the `file_events` audit ring.
    pub file_events_rows: i64,
}

impl DbHandle {
    /// Drop this handle and wait until the writer task has closed the
    /// connection, once every other handle is gone too. Windows refuses to
    /// delete an open file, so a test closes before removing its directory.
    #[cfg(test)]
    pub async fn close(self) {
        let mut closed = self.closed.clone();
        drop(self);
        // An error is a writer that ended without saying so (it panicked):
        // its connection is dropped either way.
        let _ = closed.wait_for(|done| *done).await;
    }

    /// Enqueue a closure on the writer task and await its typed reply. A closed
    /// channel or dropped reply surfaces as [`DbError::WriterGone`].
    async fn call<T, F>(&self, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> T + Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        let queue_events = Arc::clone(&self.queue_events);
        let job: Job = Box::new(move |conn| {
            let out = f(conn);
            publish_queue_changes(conn, queue_events.get());
            // If the receiver is gone the result is simply dropped.
            let _ = reply_tx.send(out);
        });
        self.tx.send(job).await.map_err(|_| DbError::WriterGone)?;
        reply_rx.await.map_err(|_| DbError::WriterGone)
    }

    /// Upsert a batch of freshly scanned rows for one folder and return the
    /// tally. A row written by a live event after `observed_at` (when the walk
    /// started), or one `walked` does not report as walked, is left alone.
    pub async fn scan_upsert_batch(
        &self,
        folder_id: String,
        rows: Vec<ScanRow>,
        observed_at: i64,
        walked: impl Fn(&ScanRow, bool) -> tracked_files::WalkedPath + Send + 'static,
    ) -> Result<BatchOutcome, DbError> {
        self.call(move |conn| {
            let now = now_utc_nanos();
            let mut outcome = BatchOutcome::default();
            for row in &rows {
                let tracked = match tracked_files::is_tracked(conn, &folder_id, &row.relative_path) {
                    Ok(tracked) => tracked,
                    Err(e) => {
                        tracing::warn!(folder = %folder_id, path = %row.relative_path, error = %e, "failed to upsert scanned file");
                        outcome.errors += 1;
                        continue;
                    }
                };
                if walked(row, tracked) != tracked_files::WalkedPath::AsWalked {
                    tracing::debug!(
                        folder = %folder_id,
                        path = %row.relative_path,
                        "scan batch: the path changed since the walk read it, or one of the engine's writes is in flight there; keeping the live state"
                    );
                    outcome.superseded += 1;
                    continue;
                }
                match tracked_files::upsert_scanned(conn, &folder_id, row, now, observed_at) {
                    Ok(UpsertOutcome::Inserted) => {
                        outcome.inserted += 1;
                        outcome.changed.push(ScanChange {
                            relative_path: row.relative_path.clone(),
                            old_path: String::new(),
                            event_type: FileEventType::Created,
                            file_size: row.file_size,
                            is_directory: row.is_directory,
                        });
                    }
                    Ok(UpsertOutcome::Modified) => {
                        outcome.modified += 1;
                        outcome.changed.push(ScanChange {
                            relative_path: row.relative_path.clone(),
                            old_path: String::new(),
                            event_type: FileEventType::Modified,
                            file_size: row.file_size,
                            is_directory: row.is_directory,
                        });
                    }
                    Ok(UpsertOutcome::Unchanged) => outcome.unchanged += 1,
                    Ok(UpsertOutcome::Superseded) => {
                        tracing::debug!(
                            folder = %folder_id,
                            path = %row.relative_path,
                            "scan batch: a live event moved this row since the walk read it; keeping the live state"
                        );
                        outcome.superseded += 1;
                    }
                    Err(e) => {
                        tracing::warn!(
                            folder = %folder_id,
                            path = %row.relative_path,
                            error = %e,
                            "failed to upsert scanned file"
                        );
                        outcome.errors += 1;
                    }
                }
            }
            outcome
        })
        .await
    }

    /// [`Self::scan_upsert_batch`] for a test batch that cannot race a live event.
    #[cfg(test)]
    pub async fn scan_upsert_batch_at_rest(
        &self,
        folder_id: String,
        rows: Vec<ScanRow>,
    ) -> Result<BatchOutcome, DbError> {
        // An observation later than any write: nothing is ever superseded.
        self.scan_upsert_batch(folder_id, rows, i64::MAX, |_, _| {
            tracked_files::WalkedPath::AsWalked
        })
        .await
    }

    /// List the tracked rows of one folder, or of every folder when `None`
    /// (the `/api/files[?folder=]` projection source).
    pub async fn list_tracked(&self, folder: Option<String>) -> Result<Vec<TrackedRow>, DbError> {
        self.call(move |conn| tracked_files::list(conn, folder.as_deref()))
            .await?
    }

    /// Count tracked rows by status, for the `/metrics` queue-depth gauge and
    /// the `queue:stats-changed` payload.
    pub async fn status_counts(&self) -> Result<tracked_files::StatusCounts, DbError> {
        self.call(tracked_files::status_counts).await?
    }

    /// On-disk `SQLite` and WAL sizes and the audit-ring row count, for the
    /// `/metrics` capacity gauges. A failed stat reads 0.
    pub async fn storage_stats(&self) -> Result<StorageStats, DbError> {
        self.call(|conn| {
            let file_events_rows: i64 = conn
                .query_row("SELECT COUNT(*) FROM file_events", [], |r| r.get(0))
                .unwrap_or(0);
            let (db_bytes, wal_bytes) = match conn.path() {
                Some(path) => {
                    let db_bytes = std::fs::metadata(path).map_or(0, |m| m.len());
                    let wal_bytes = std::fs::metadata(format!("{path}-wal")).map_or(0, |m| m.len());
                    (db_bytes, wal_bytes)
                }
                None => (0, 0),
            };
            StorageStats {
                db_bytes,
                wal_bytes,
                file_events_rows,
            }
        })
        .await
    }

    /// Folder-scoped (or global) aggregate counts for `GET /api/stats`.
    pub async fn sync_stats(
        &self,
        folder: Option<String>,
    ) -> Result<tracked_files::SyncStatsRow, DbError> {
        self.call(move |conn| tracked_files::sync_stats(conn, folder.as_deref()))
            .await?
    }

    /// When a folder (or any folder) last changed, unix-nanos, `0` when none
    /// has ([`folder_changes::last_changed_at`]).
    pub async fn folder_last_changed_at(&self, folder: Option<String>) -> Result<i64, DbError> {
        self.call(move |conn| folder_changes::last_changed_at(conn, folder.as_deref()))
            .await?
    }

    /// Publish every later job's queue changes on `bus`. Set once, right after
    /// the bus exists; a second call is ignored.
    pub fn publish_queue_changes_to(&self, bus: Arc<EventBus>) {
        let _ = self.queue_events.set(bus);
    }

    /// Every queued/backing-off row for `GET /api/uploads/pending`, with the
    /// bus head it was read at.
    pub async fn list_pending_uploads(
        &self,
    ) -> Result<QueueSnapshot<tracked_files::PendingUploadRow>, DbError> {
        let bus = self.queue_events.get().cloned();
        self.call(move |conn| {
            let head_id = bus.map_or(0, |bus| bus.head_id());
            tracked_files::list_pending_uploads(conn).map(|rows| QueueSnapshot { rows, head_id })
        })
        .await?
    }

    /// Every in-flight or failed download for `GET /api/downloads/pending`,
    /// with the bus head it was read at.
    pub async fn list_pending_downloads(
        &self,
    ) -> Result<QueueSnapshot<tracked_files::PendingDownloadRow>, DbError> {
        let bus = self.queue_events.get().cloned();
        self.call(move |conn| {
            let head_id = bus.map_or(0, |bus| bus.head_id());
            tracked_files::list_pending_downloads(conn).map(|rows| QueueSnapshot { rows, head_id })
        })
        .await?
    }

    /// The synced-to-relay rows for `GET /api/files/remote`, optionally
    /// folder-scoped.
    pub async fn list_remote_states(
        &self,
        folder: Option<String>,
    ) -> Result<Vec<tracked_files::RemoteStateRow>, DbError> {
        self.call(move |conn| tracked_files::list_remote_states(conn, folder.as_deref()))
            .await?
    }

    /// Delete a removed folder's rows ([`folder_rows::delete_rows`]) and record
    /// its leave under the recorded owner account ([`folder_leaves::record`]),
    /// in one transaction.
    pub async fn delete_by_folder_and_leave(&self, folder_id: String) -> Result<(), DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            folder_rows::delete_rows(&tx, &folder_id)?;
            let owner = account_owner::get(&tx)?.unwrap_or_default();
            folder_leaves::record(&tx, &folder_id, &owner, now_utc_nanos())?;
            tx.commit()?;
            Ok(())
        })
        .await?
    }

    /// The leaves to deliver, oldest first ([`folder_leaves::due`]).
    pub async fn due_folder_leaves(&self) -> Result<Vec<folder_leaves::PendingLeave>, DbError> {
        self.call(folder_leaves::due).await?
    }

    /// Forget a leave the relay took or refused for good
    /// ([`folder_leaves::forget`]).
    pub async fn forget_folder_leave(
        &self,
        leave: folder_leaves::PendingLeave,
    ) -> Result<(), DbError> {
        self.call(move |conn| folder_leaves::forget(conn, &leave))
            .await?
    }

    /// Settle the relay's generation of a folder against what its records
    /// describe ([`folder_generations::settle`]).
    pub async fn settle_folder_generation(
        &self,
        folder_id: String,
        generation: i64,
    ) -> Result<folder_generations::GenerationCheck, DbError> {
        self.call(move |conn| folder_generations::settle(conn, &folder_id, generation))
            .await?
    }

    /// Record the generation a folder's rows now belong to
    /// ([`folder_generations::set`]).
    pub async fn record_folder_generation(
        &self,
        folder_id: String,
        generation: i64,
    ) -> Result<(), DbError> {
        self.call(move |conn| folder_generations::set(conn, &folder_id, generation))
            .await?
    }

    /// Every recorded folder generation ([`folder_generations::all`]).
    pub async fn folder_generations(
        &self,
    ) -> Result<std::collections::HashMap<String, i64>, DbError> {
        self.call(folder_generations::all).await?
    }

    /// Reset folders the relay emptied, in one transaction: delete their rows,
    /// hand their settings scope over with `restore`
    /// ([`settings::hand_over_scope`]), and record each new generation.
    /// Answers the settings mirror as it now stands.
    pub async fn reset_folders(
        &self,
        resets: Vec<(String, i64)>,
        restore: settings::RestoreEdit,
    ) -> Result<settings::Mirror, DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let now = now_utc_nanos();
            for (folder_id, generation) in &resets {
                folder_rows::delete_rows(&tx, folder_id)?;
                settings::hand_over_scope(
                    &tx,
                    &crate::settings::folder_scope(folder_id),
                    restore,
                    now,
                )?;
                folder_generations::set(&tx, folder_id, *generation)?;
            }
            let mirror = settings::load_mirror(&tx)?;
            tx.commit()?;
            Ok::<_, DbError>(mirror)
        })
        .await?
    }

    /// Hand one folder's settings scope over with `restore`, in one
    /// transaction ([`settings::hand_over_scope`]). Answers the settings
    /// mirror as it now stands.
    pub async fn hand_over_settings_scope(
        &self,
        scope: String,
        restore: settings::RestoreEdit,
    ) -> Result<settings::Mirror, DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            settings::hand_over_scope(&tx, &scope, restore, now_utc_nanos())?;
            let mirror = settings::load_mirror(&tx)?;
            tx.commit()?;
            Ok::<_, DbError>(mirror)
        })
        .await?
    }

    /// Cancel the leave of a folder configured again; answers whether it held
    /// one ([`folder_leaves::cancel`]).
    pub async fn cancel_folder_leave(&self, folder_id: String) -> Result<bool, DbError> {
        self.call(move |conn| folder_leaves::cancel(conn, &folder_id))
            .await?
    }

    /// Delete the rows of every folder not in `keep` in one transaction, and
    /// return the ids pruned ([`folder_rows::prune_except`]).
    pub async fn prune_folders_except(&self, keep: Vec<String>) -> Result<Vec<String>, DbError> {
        self.call(move |conn| folder_rows::prune_except(conn, &keep))
            .await?
    }

    /// Every folder past its first reconcile ([`reconciled_folders::all`]).
    pub async fn reconciled_folders(&self) -> Result<std::collections::HashSet<String>, DbError> {
        self.call(reconciled_folders::all).await?
    }

    /// Forget a folder's first reconcile: it is being added, so its uploads
    /// wait for another ([`reconciled_folders::forget`]).
    pub async fn forget_first_reconcile(&self, folder_id: String) -> Result<(), DbError> {
        self.call(move |conn| reconciled_folders::forget(conn, &folder_id))
            .await?
    }

    /// Mark a folder past its first reconcile, and answer the local creates
    /// its uploads now send ([`tracked_files::unsent_creates`]), even when the
    /// folder was already marked.
    pub async fn mark_first_reconciled(
        &self,
        folder_id: String,
    ) -> Result<Vec<tracked_files::UnsentCreate>, DbError> {
        self.call(move |conn| {
            reconciled_folders::mark(conn, &folder_id, now_utc_nanos())?;
            tracked_files::unsent_creates(conn, &folder_id)
        })
        .await?
    }

    /// Mark a folder past its first reconcile when it holds no local create
    /// the relay has never seen, and answer whether it was marked.
    pub async fn mark_first_reconciled_if_nothing_to_adopt(
        &self,
        folder_id: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            if tracked_files::has_unsent_creates(conn, &folder_id)? {
                return Ok(false);
            }
            reconciled_folders::mark(conn, &folder_id, now_utc_nanos())?;
            Ok(true)
        })
        .await?
    }

    /// Append one audit event to the `file_events` ring (`created_at = now`)
    /// and note it as its folder's last change ([`folder_changes::note`]),
    /// then prune its folder's rows to [`ACTIVITY_RETENTION`].
    pub async fn record_event(&self, ev: file_events::NewFileEvent) -> Result<i64, DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let now = now_utc_nanos();
            let id = file_events::create(&tx, &ev, now)?;
            folder_changes::note(&tx, &ev.sync_folder, now)?;
            file_events::prune_folder_to(&tx, &ev.sync_folder, ACTIVITY_RETENTION)?;
            tx.commit()?;
            Ok(id)
        })
        .await?
    }

    /// [`Self::record_event`] for a batch, in one transaction with one shared
    /// `created_at`; the first insert error aborts the batch.
    pub async fn record_events(
        &self,
        events: Vec<file_events::NewFileEvent>,
    ) -> Result<(), DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let now = now_utc_nanos();
            for ev in &events {
                file_events::create(&tx, ev, now)?;
                folder_changes::note(&tx, &ev.sync_folder, now)?;
            }
            let folders: BTreeSet<&str> = events.iter().map(|ev| ev.sync_folder.as_str()).collect();
            for folder in folders {
                file_events::prune_folder_to(&tx, folder, ACTIVITY_RETENTION)?;
            }
            tx.commit()?;
            Ok(())
        })
        .await?
    }

    /// The rows in the `file_events` ring, every folder's (`GET /api/diagnostics`).
    pub async fn count_events(&self) -> Result<i64, DbError> {
        self.call(file_events::count).await?
    }

    /// The most recent `limit` audit events, newest first, of every folder or
    /// only `folder` (`GET /api/events/recent`).
    pub async fn recent_events(
        &self,
        limit: i64,
        folder: Option<String>,
    ) -> Result<Vec<file_events::FileEventRow>, DbError> {
        self.call(move |conn| file_events::get_recent(conn, limit, folder.as_deref()))
            .await?
    }

    /// Clear the audit ring, or only `folder`'s rows
    /// (`POST /api/events/clear`). Each folder's last change stays.
    pub async fn clear_events(&self, folder: Option<String>) -> Result<(), DbError> {
        self.call(move |conn| match folder {
            Some(folder) => file_events::delete_by_folder(conn, &folder),
            None => file_events::delete_all(conn),
        })
        .await?
    }

    // --- Sync-engine ops (each enqueues a closure on the writer boundary) ---

    /// Claim the next upload-queue batch (UTC `now`). See
    /// [`tracked_files::next_pending_batch`].
    pub async fn next_pending_batch(
        &self,
        limit: i64,
        serve_folders: Vec<String>,
    ) -> Result<Vec<PendingRow>, DbError> {
        self.call(move |conn| {
            tracked_files::next_pending_batch(conn, limit, now_utc_nanos(), &serve_folders)
        })
        .await?
    }

    /// Forget the replaced files a relay write named, once the relay has
    /// processed it ([`replaced_identities::forget`]).
    pub async fn forget_replaced(
        &self,
        folder_id: String,
        identities: Vec<String>,
    ) -> Result<(), DbError> {
        if identities.is_empty() {
            return Ok(());
        }
        self.call(move |conn| replaced_identities::forget(conn, &folder_id, &identities))
            .await?
    }

    /// The replaced files no queued carrier will name, for the worker to retire
    /// on their own ([`replaced_identities::orphans`]).
    pub async fn orphaned_replaced(
        &self,
        limit: i64,
        serve_folders: Vec<String>,
    ) -> Result<Vec<replaced_identities::OrphanReplaced>, DbError> {
        self.call(move |conn| replaced_identities::orphans(conn, limit, &serve_folders))
            .await?
    }

    /// Every identity of a folder replaced here and not yet retired
    /// ([`replaced_identities::in_folder`]), which the reconcile leaves alone.
    pub async fn replaced_in_folder(
        &self,
        folder_id: String,
    ) -> Result<std::collections::HashSet<String>, DbError> {
        self.call(move |conn| replaced_identities::in_folder(conn, &folder_id))
            .await?
    }

    /// The earliest `next_retry_at` the worker can serve in `serve_folders`
    /// (`0` if none), for its next wake.
    pub async fn earliest_next_retry(&self, serve_folders: Vec<String>) -> Result<i64, DbError> {
        self.call(move |conn| tracked_files::earliest_next_retry(conn, &serve_folders))
            .await?
    }

    /// CAS `pending|error_upload -> uploading` by id (`false` = lost race).
    pub async fn mark_uploading(&self, id: i64) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::mark_uploading(conn, id))
            .await?
    }

    /// CAS the uploaded row to `synced` if its plaintext hash still matches
    /// (`false` = a fresher hash landed), recording the wire hash shipped as
    /// `remote_hash` and the version the relay answered as `remote`.
    pub async fn mark_synced_if_hash(
        &self,
        id: i64,
        hash: String,
        remote_hash: String,
        remote: RemoteVersion,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::mark_synced_if_hash(conn, id, &hash, &remote_hash, remote)
        })
        .await?
    }

    /// Reset an upload row to `pending` after a fresher-hash CAS miss.
    pub async fn reset_to_pending(&self, id: i64) -> Result<(), DbError> {
        self.call(move |conn| tracked_files::reset_to_pending(conn, id))
            .await?
    }

    /// Record a version the relay committed for `identity` on the identity's
    /// row holding a newer unsent change (`false` = no such row with an older
    /// ordering).
    pub async fn record_committed_version(
        &self,
        folder_id: String,
        identity: String,
        remote_hash: String,
        remote: RemoteVersion,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::record_committed_version(
                conn,
                &folder_id,
                &identity,
                &remote_hash,
                remote,
            )
        })
        .await?
    }

    /// Hand the `synced` row at `rel` from `from` to `to`, a peer's identity
    /// for the same bytes (see [`tracked_files::hand_over_identical_row`]).
    /// `false` = the row is no longer `from`'s settled copy of them.
    pub async fn hand_over_identical_row(
        &self,
        folder_id: String,
        rel: String,
        from: String,
        to: String,
        remote_hash: String,
        remote: RemoteVersion,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::hand_over_identical_row(
                conn,
                &folder_id,
                &rel,
                &from,
                &to,
                &remote_hash,
                remote,
            )
        })
        .await?
    }

    /// Record newer relay versions of content rows already hold, in one
    /// transaction. Returns how many rows took theirs.
    pub async fn hold_versions(
        &self,
        folder_id: String,
        holds: Vec<HeldVersion>,
    ) -> Result<usize, DbError> {
        self.call(move |conn| tracked_files::hold_versions(conn, &folder_id, &holds))
            .await?
    }

    /// Schedule the durable jittered upload retry (UTC `now`), recording
    /// `failure`. `false` = the row left `uploading` (or the ledger) meanwhile,
    /// so nothing was scheduled.
    pub async fn schedule_upload_retry(
        &self,
        id: i64,
        failure: tracked_files::Failure,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::schedule_upload_retry(conn, id, now_utc_nanos(), &failure)
        })
        .await?
    }

    /// Park the row `id` as over the per-file limit while it holds `file_hash`
    /// (see [`tracked_files::park_too_large`]); `false` = the row moved.
    pub async fn park_too_large(
        &self,
        id: i64,
        file_hash: String,
        detail: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::park_too_large(conn, id, &file_hash, now_utc_nanos(), &detail)
        })
        .await?
    }

    /// Queue again the parked rows that fit under `max_file_size` (`0`: no
    /// limit); how many (see [`tracked_files::requeue_parked_that_fit`]).
    pub async fn requeue_parked_that_fit(&self, max_file_size: i64) -> Result<usize, DbError> {
        self.call(move |conn| {
            tracked_files::requeue_parked_that_fit(conn, max_file_size, now_utc_nanos())
        })
        .await?
    }

    /// Rebase the unsent renames under the directory row `id`, whose rename
    /// the relay committed at `to` (see
    /// [`tracked_files::rebase_under_committed_rename`]).
    pub async fn rebase_under_committed_rename(
        &self,
        folder_id: String,
        id: i64,
        to: String,
    ) -> Result<usize, DbError> {
        self.call(move |conn| {
            tracked_files::rebase_under_committed_rename(conn, &folder_id, id, &to)
        })
        .await?
    }

    /// Queue a directory the relay does not hold as a create again (see
    /// [`tracked_files::requeue_directory_create`]).
    pub async fn requeue_directory_create(
        &self,
        folder_id: String,
        identity: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::requeue_directory_create(conn, &folder_id, &identity, now_utc_nanos())
        })
        .await?
    }

    /// CAS-delete a `pending_delete` row after its announce (`false` =
    /// resurrected).
    pub async fn delete_if_pending_delete(&self, id: i64) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::delete_if_pending_delete(conn, id))
            .await?
    }

    /// Drop the rows a directory delete listed once the relay answered it,
    /// each only while still `pending_delete`; answers the ids it kept (see
    /// [`folder_deletes::drop_listed_deletes`]).
    pub async fn drop_listed_deletes(&self, ids: Vec<i64>) -> Result<Vec<i64>, DbError> {
        self.call(move |conn| folder_deletes::drop_listed_deletes(conn, &ids))
            .await?
    }

    /// Give a row whose file came back during its delete's announce a new
    /// identity (see [`tracked_files::reissue_identity_after_delete`]).
    pub async fn reissue_identity_after_delete(
        &self,
        id: i64,
        identity: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::reissue_identity_after_delete(conn, id, &identity, now_utc_nanos())
        })
        .await?
    }

    /// Let an `ignored` row go of a relay identity a peer moved or changed
    /// elsewhere (see [`tracked_files::detach_ignored`]).
    pub async fn detach_ignored(
        &self,
        folder_id: String,
        identity: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::detach_ignored(conn, &folder_id, &identity, now_utc_nanos())
        })
        .await?
    }

    /// Watcher write path for a create or modify (fresh content resets the
    /// retry). Returns the [`tracked_files::WatchedUpsert`] transition, and
    /// always records `file_id` on the row.
    #[expect(
        clippy::too_many_arguments,
        reason = "the full watched-row content (folder/rel + hash/size/mtime/is_dir + file id) threaded to the writer task"
    )]
    pub async fn upsert_watched(
        &self,
        folder_id: String,
        rel: String,
        hash: String,
        size: i64,
        mtime: i64,
        is_dir: bool,
        file_id: Option<FileId>,
    ) -> Result<tracked_files::WatchedUpsert, DbError> {
        self.call(move |conn| {
            let transition = tracked_files::upsert_watched(
                conn,
                &folder_id,
                &rel,
                &hash,
                size,
                mtime,
                is_dir,
                now_utc_nanos(),
            )?;
            tracked_files::record_file_id(conn, &folder_id, &rel, file_id.as_ref())?;
            Ok(transition)
        })
        .await?
    }

    /// The overflow rescan's write for one walked path, decided inside the
    /// writer: `walked` is the caller's check of what the path holds now
    /// ([`tracked_files::upsert_rescanned`]), and `observed_at` is when the
    /// walk began.
    pub async fn upsert_rescanned(
        &self,
        folder_id: String,
        row: ScanRow,
        observed_at: i64,
        walked: impl FnOnce(bool) -> tracked_files::WalkedPath + Send + 'static,
    ) -> Result<tracked_files::RescanUpsert, DbError> {
        self.call(move |conn| {
            tracked_files::upsert_rescanned(
                conn,
                &folder_id,
                &row,
                observed_at,
                now_utc_nanos(),
                walked,
            )
        })
        .await?
    }

    /// Adopt a manifest directory identity at `rel` as `synced` once the
    /// directory exists on disk. `false` when the path holds a change the
    /// directory waits for, and nothing was written.
    pub async fn adopt_dir_synced(
        &self,
        folder_id: String,
        rel: String,
        identity: String,
        remote: RemoteVersion,
        mtime: i64,
        file_id: Option<FileId>,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            let adopted = tracked_files::adopt_dir_synced(
                conn,
                &folder_id,
                &rel,
                &identity,
                remote,
                mtime,
                now_utc_nanos(),
            )?;
            if adopted {
                tracked_files::record_file_id(conn, &folder_id, &rel, file_id.as_ref())?;
            }
            Ok(adopted)
        })
        .await?
    }

    /// True iff a peer's directory at `rel` waits for the unsent local change
    /// of another identity there, so it is neither created nor adopted yet
    /// ([`tracked_files::holds_a_change_a_directory_waits_for`]).
    pub async fn holds_a_change_a_directory_waits_for(
        &self,
        folder_id: String,
        rel: String,
        identity: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::holds_a_change_a_directory_waits_for(conn, &folder_id, &rel, &identity)
        })
        .await?
    }

    /// Watcher write path for a delete; `Some(is_directory)` when a row made
    /// the transition, `None` when nothing changed.
    pub async fn delete_watched(
        &self,
        folder_id: String,
        rel: String,
    ) -> Result<Option<bool>, DbError> {
        self.call(move |conn| {
            tracked_files::delete_watched(conn, &folder_id, &rel, now_utc_nanos())
        })
        .await?
    }

    /// [`Self::delete_watched`] only if the row still counts as a local
    /// deletion and `spared` (run inside the writer) is false. Returns the
    /// row's kind when it was tombstoned or dropped
    /// ([`tracked_files::delete_watched_if_vanished`]).
    pub async fn delete_watched_if_vanished(
        &self,
        folder_id: String,
        rel: String,
        spared: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<Option<bool>, DbError> {
        self.call(move |conn| {
            tracked_files::delete_watched_if_vanished(
                conn,
                &folder_id,
                &rel,
                now_utc_nanos(),
                spared,
            )
        })
        .await?
    }

    /// The last check before the tombstone row `id` at `rel` is announced
    /// ([`tracked_files::confirm_tombstone`]): `at_path` is the caller's disk
    /// check, run inside the writer, and `content` what the file at the path
    /// holds now, when one was read there.
    pub async fn confirm_tombstone(
        &self,
        id: i64,
        rel: String,
        content: Option<tracked_files::NodeContent>,
        at_path: impl FnOnce(&tracked_files::TombstonedNode) -> tracked_files::NodeAtPath
        + Send
        + 'static,
    ) -> Result<tracked_files::TombstoneCheck, DbError> {
        self.call(move |conn| {
            tracked_files::confirm_tombstone(
                conn,
                id,
                &rel,
                content.as_ref(),
                now_utc_nanos(),
                at_path,
            )
        })
        .await?
    }

    /// Untrack a now-ignored path: flip the row to `ignored` without a
    /// tombstone, keeping its identity, `remote_hash` and the status it left.
    pub async fn mark_ignored(&self, folder_id: String, rel: String) -> Result<(), DbError> {
        self.call(move |conn| tracked_files::mark_ignored(conn, &folder_id, &rel, now_utc_nanos()))
            .await?
    }

    /// Re-track a no-longer-ignored path: restore the `ignored` row when its
    /// file is present (`present`, run inside the writer), else drop it
    /// without a tombstone ([`tracked_files::restore_ignored_or_drop`]).
    pub async fn restore_ignored_or_drop(
        &self,
        folder_id: String,
        rel: String,
        present: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<tracked_files::IgnoredRestore, DbError> {
        self.call(move |conn| {
            tracked_files::restore_ignored_or_drop(conn, &folder_id, &rel, now_utc_nanos(), present)
        })
        .await?
    }

    /// Find a rename source by content hash (a settled row at another path
    /// with the same hash). Returns `(source_rel, identity)`.
    pub async fn find_rename_source(
        &self,
        folder_id: String,
        new_rel: String,
        hash: String,
    ) -> Result<Option<(String, String)>, DbError> {
        self.call(move |conn| tracked_files::find_rename_source(conn, &folder_id, &new_rel, &hash))
            .await?
    }

    /// Watcher write path for a rename (queues `renamed`), recording the moved
    /// node's filesystem identity at its new path.
    #[expect(
        clippy::too_many_arguments,
        reason = "the full moved-row content (folder/paths + hash/size/mtime + file id) threaded to the writer task"
    )]
    pub async fn rename_watched(
        &self,
        folder_id: String,
        old_rel: String,
        new_rel: String,
        hash: String,
        size: i64,
        mtime: i64,
        file_id: Option<FileId>,
    ) -> Result<(), DbError> {
        self.call(move |conn| {
            tracked_files::rename_watched(
                conn,
                &folder_id,
                &old_rel,
                &new_rel,
                &hash,
                size,
                mtime,
                now_utc_nanos(),
            )?;
            tracked_files::record_file_id(conn, &folder_id, &new_rel, file_id.as_ref())
        })
        .await?
    }

    /// Watcher write path for a directory rename (path-only repoint, queues
    /// `renamed`). Reports what happened to a row already at the destination.
    pub async fn rename_watched_dir(
        &self,
        folder_id: String,
        old_rel: String,
        new_rel: String,
        mtime: i64,
        file_id: Option<FileId>,
    ) -> Result<tracked_files::DirRepoint, DbError> {
        self.call(move |conn| {
            let outcome = tracked_files::rename_watched_dir(
                conn,
                &folder_id,
                &old_rel,
                &new_rel,
                mtime,
                now_utc_nanos(),
            )?;
            if outcome != tracked_files::DirRepoint::NoSource {
                tracked_files::record_file_id(conn, &folder_id, &new_rel, file_id.as_ref())?;
            }
            Ok(outcome)
        })
        .await?
    }

    /// Watcher write path for a node its folder's move carried (path-only
    /// repoint, nothing queued but an edit made on the way), recording its
    /// filesystem identity at the new path. Returns whether the row moved
    /// ([`tracked_files::repoint_carried_child`]).
    pub async fn repoint_carried_child(
        &self,
        folder_id: String,
        old_rel: String,
        new_rel: String,
        edit: Option<(String, i64, i64)>,
        file_id: Option<FileId>,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            let edit = edit
                .as_ref()
                .map(|(hash, size, mtime)| tracked_files::CarriedEdit {
                    hash,
                    size: *size,
                    mtime: *mtime,
                });
            let moved = tracked_files::repoint_carried_child(
                conn,
                &folder_id,
                &old_rel,
                &new_rel,
                edit,
                now_utc_nanos(),
            )?;
            if moved {
                tracked_files::record_file_id(conn, &folder_id, &new_rel, file_id.as_ref())?;
            }
            Ok(moved)
        })
        .await?
    }

    /// Move the row at `from` to where a walk found its node (`row`), keeping
    /// its identity. Nothing moves when `refused` (run inside the writer) says
    /// so, or when the row at `from` no longer describes the node `proof`
    /// names. Returns whether the row moved.
    pub async fn apply_scanned_move(
        &self,
        folder_id: String,
        from: String,
        row: ScanRow,
        proof: tracked_files::NodeProof,
        refused: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            if !tracked_files::still_holds_node(conn, &folder_id, &from, row.is_directory, &proof)?
                || refused()
            {
                return Ok(false);
            }
            let now = now_utc_nanos();
            if row.is_directory {
                let outcome = tracked_files::rename_watched_dir(
                    conn,
                    &folder_id,
                    &from,
                    &row.relative_path,
                    row.mtime_nanos,
                    now,
                )?;
                if outcome == tracked_files::DirRepoint::NoSource {
                    return Ok(false);
                }
            } else {
                tracked_files::rename_watched(
                    conn,
                    &folder_id,
                    &from,
                    &row.relative_path,
                    &row.file_hash,
                    row.file_size,
                    row.mtime_nanos,
                    now,
                )?;
            }
            tracked_files::record_file_id(
                conn,
                &folder_id,
                &row.relative_path,
                row.file_id.as_ref(),
            )?;
            Ok(true)
        })
        .await?
    }

    /// Move the directory row at `from` to where a walk found its node
    /// (`row`) with the nodes under it that its move carried (`carried`),
    /// as one write ([`tracked_files::apply_scanned_carry`]), refused as in
    /// [`Self::apply_scanned_move`]. Returns how many rows moved, the
    /// directory's included.
    pub async fn apply_scanned_carry(
        &self,
        folder_id: String,
        from: String,
        row: ScanRow,
        proof: tracked_files::NodeProof,
        carried: Vec<tracked_files::CarriedNode>,
        refused: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<usize, DbError> {
        self.call(move |conn| {
            if !tracked_files::still_holds_node(conn, &folder_id, &from, true, &proof)? || refused()
            {
                return Ok(0);
            }
            tracked_files::apply_scanned_carry(
                conn,
                &folder_id,
                &from,
                &row,
                &carried,
                now_utc_nanos(),
            )
        })
        .await?
    }

    /// The rows of `folder_id` other than the one at `except_rel` that recorded
    /// the node number `number` ([`tracked_files::rows_holding_file_id`]).
    pub async fn rows_holding_file_id(
        &self,
        folder_id: String,
        number: Vec<u8>,
        except_rel: String,
    ) -> Result<Vec<tracked_files::IdentifiedRow>, DbError> {
        self.call(move |conn| {
            tracked_files::rows_holding_file_id(conn, &folder_id, &number, &except_rel)
        })
        .await?
    }

    /// Every row in one folder, keyed by identity, for the reconcile diff.
    pub async fn list_in_folder(&self, folder_id: String) -> Result<Vec<LocalRow>, DbError> {
        self.call(move |conn| tracked_files::list_in_folder(conn, &folder_id))
            .await?
    }

    /// Every node of one folder with its plaintext content hash, for the
    /// directory-rename expansion ([`tracked_files::list_folder_nodes`]).
    pub async fn list_folder_nodes(
        &self,
        folder_id: String,
    ) -> Result<Vec<tracked_files::LedgerNode>, DbError> {
        self.call(move |conn| tracked_files::list_folder_nodes(conn, &folder_id))
            .await?
    }

    /// The files of `folder_id` a walk may take as unchanged unread
    /// ([`tracked_files::recorded_files`]).
    pub async fn recorded_files(
        &self,
        folder_id: String,
    ) -> Result<crate::scan::scanner::RecordedFiles, DbError> {
        self.call(move |conn| tracked_files::recorded_files(conn, &folder_id))
            .await?
    }

    /// The row at `rel`, as the directory-rename expansion reads a node
    /// ([`tracked_files::node_at`]).
    pub async fn node_at(
        &self,
        folder_id: String,
        rel: String,
    ) -> Result<Option<tracked_files::LedgerNode>, DbError> {
        self.call(move |conn| tracked_files::node_at(conn, &folder_id, &rel))
            .await?
    }

    /// What the ledger says the file at `rel` holds (status and recorded
    /// content) ([`tracked_files::content_at_path`]).
    pub async fn content_at_path(
        &self,
        folder_id: String,
        rel: String,
    ) -> Result<Option<tracked_files::LocalContent>, DbError> {
        self.call(move |conn| tracked_files::content_at_path(conn, &folder_id, &rel))
            .await?
    }

    /// One folder's row for an identity (`DELETE /api/files/remote`).
    pub async fn find_in_folder_by_identity(
        &self,
        folder_id: String,
        identity: String,
    ) -> Result<Option<LocalRow>, DbError> {
        self.call(move |conn| {
            tracked_files::find_in_folder_by_identity(conn, &folder_id, &identity)
        })
        .await?
    }

    /// Whether `folder_id` holds a row whose absence the deletion diff would
    /// announce as a new tombstone ([`tracked_files::has_announced_rows`]).
    pub async fn has_announced_rows(&self, folder_id: String) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::has_announced_rows(conn, &folder_id))
            .await?
    }

    /// True iff a tracked row lies strictly under `prefix`, on a segment
    /// boundary.
    pub async fn has_rows_under_prefix(
        &self,
        folder_id: String,
        prefix: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::has_rows_under_prefix(conn, &folder_id, &prefix))
            .await?
    }

    /// True iff a row under `prefix` still describes a live node
    /// ([`tracked_files::has_live_rows_under_prefix`]).
    pub async fn has_live_rows_under_prefix(
        &self,
        folder_id: String,
        prefix: String,
    ) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::has_live_rows_under_prefix(conn, &folder_id, &prefix))
            .await?
    }

    /// True iff the live row at `rel` already holds these bytes: the watcher's
    /// no-op check (see [`tracked_files::holds_content`]).
    pub async fn holds_content(
        &self,
        folder_id: String,
        rel: String,
        hash: String,
        size: i64,
    ) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::holds_content(conn, &folder_id, &rel, &hash, size))
            .await?
    }

    /// True iff the live file row at `rel` records this length and
    /// modification time (see [`tracked_files::holds_file_stat`]).
    pub async fn holds_file_stat(
        &self,
        folder_id: String,
        rel: String,
        size: i64,
        mtime: i64,
    ) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::holds_file_stat(conn, &folder_id, &rel, size, mtime))
            .await?
    }

    /// True iff the ledger holds a row for `rel` in `folder_id`, in any
    /// status.
    pub async fn has_tracked_row(&self, folder_id: String, rel: String) -> Result<bool, DbError> {
        self.call(move |conn| tracked_files::has_row(conn, &folder_id, &rel))
            .await?
    }

    /// Begin a download: adopt the identity at its path and mark it
    /// `downloading`, preserving a newer local edit. `Refused` means skip the
    /// fetch this pass.
    pub async fn begin_download(
        &self,
        folder_id: String,
        rel: String,
        identity: String,
    ) -> Result<tracked_files::DownloadClaim, DbError> {
        self.call(move |conn| {
            tracked_files::begin_download(conn, &folder_id, &rel, &identity, now_utc_nanos())
        })
        .await?
    }

    /// Release a `downloading` claim a pause halted: the row goes back to
    /// `prior` (or away, when the claim inserted it). `false` = the row already
    /// left `downloading` under another path.
    pub async fn release_download(
        &self,
        folder_id: String,
        rel: String,
        prior: Option<FileStatus>,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            tracked_files::release_download(conn, &folder_id, &rel, prior, now_utc_nanos())
        })
        .await?
    }

    /// Adopt a manifest identity at `rel` as already `synced`, since the file
    /// on disk already holds the manifest's content.
    #[expect(
        clippy::too_many_arguments,
        reason = "the full adopted-row content (folder/rel/identity + plaintext+wire hashes + version/size/mtime + file id) threaded to the writer task"
    )]
    pub async fn adopt_synced_same_hash(
        &self,
        folder_id: String,
        rel: String,
        identity: String,
        hash: String,
        remote_hash: String,
        remote: RemoteVersion,
        size: i64,
        mtime: i64,
        file_id: Option<FileId>,
    ) -> Result<Option<FileStatus>, DbError> {
        self.call(move |conn| {
            let prior = tracked_files::adopt_synced_same_hash(
                conn,
                &folder_id,
                &rel,
                &identity,
                &hash,
                &remote_hash,
                remote,
                size,
                mtime,
                now_utc_nanos(),
            )?;
            if prior != Some(FileStatus::Downloading) {
                tracked_files::record_file_id(conn, &folder_id, &rel, file_id.as_ref())?;
            }
            Ok(prior)
        })
        .await?
    }

    /// Finish a download: mark `synced` with what was placed, preserving a
    /// newer local edit. `false` when the row already left `downloading`.
    #[expect(
        clippy::too_many_arguments,
        reason = "the full synced-row content (folder/rel/identity + plaintext+wire hashes + version/size/mtime + file id) threaded to the writer task"
    )]
    pub async fn mark_synced_preserving_newer(
        &self,
        folder_id: String,
        rel: String,
        identity: String,
        hash: String,
        remote_hash: String,
        remote: RemoteVersion,
        size: i64,
        mtime: i64,
        file_id: Option<FileId>,
    ) -> Result<bool, DbError> {
        self.call(move |conn| {
            let settled = tracked_files::mark_synced_preserving_newer(
                conn,
                &folder_id,
                &rel,
                &identity,
                &hash,
                &remote_hash,
                remote,
                size,
                mtime,
                now_utc_nanos(),
            )?;
            if settled {
                tracked_files::record_file_id(conn, &folder_id, &rel, file_id.as_ref())?;
            }
            Ok(settled)
        })
        .await?
    }

    /// Route a failed download to `error_download`, recording `failure`, and
    /// schedule its durable retry; `None` when the row is no longer
    /// `downloading`, so nothing was scheduled.
    pub async fn fail_download(
        &self,
        folder_id: String,
        rel: String,
        failure: tracked_files::Failure,
    ) -> Result<Option<tracked_files::DownloadRetry>, DbError> {
        self.call(move |conn| {
            tracked_files::fail_download(conn, &folder_id, &rel, now_utc_nanos(), &failure)
        })
        .await?
    }

    /// The folders holding an `error_download` row whose retry has come due
    /// ([`tracked_files::folders_with_due_download_retry`]).
    pub async fn folders_with_due_download_retry(&self) -> Result<Vec<String>, DbError> {
        self.call(move |conn| tracked_files::folders_with_due_download_retry(conn, now_utc_nanos()))
            .await?
    }

    /// Apply a peer's pure rename locally: repoint the identity's row (it stays
    /// `synced`), recording the rename's version and the file ID now at
    /// `new_rel`. A directory row carries its descendants; the answer counts them.
    pub async fn apply_local_rename(
        &self,
        folder_id: String,
        identity: String,
        new_rel: String,
        remote: RemoteVersion,
        file_id: Option<FileId>,
    ) -> Result<tracked_files::CarriedChildren, DbError> {
        self.call(move |conn| {
            let carried = tracked_files::apply_local_rename(
                conn,
                &folder_id,
                &identity,
                &new_rel,
                remote,
                now_utc_nanos(),
            )?;
            tracked_files::record_file_id(conn, &folder_id, &new_rel, file_id.as_ref())?;
            Ok(carried)
        })
        .await?
    }

    /// Drop the local row for a tombstoned identity (after disk removal).
    pub async fn delete_local_by_identity(
        &self,
        folder_id: String,
        identity: String,
    ) -> Result<(), DbError> {
        self.call(move |conn| tracked_files::delete_local_by_identity(conn, &folder_id, &identity))
            .await?
    }

    /// Drop the stale old-path row after applying a peer's rename+modify locally
    /// (preserves a queued local edit at that path).
    pub async fn delete_local_by_path(
        &self,
        folder_id: String,
        rel: String,
    ) -> Result<(), DbError> {
        self.call(move |conn| tracked_files::delete_local_by_path(conn, &folder_id, &rel))
            .await?
    }

    /// What a rename+modify download settled at `placed` left of its identity
    /// behind ([`tracked_files::stale_rows_of_identity`]).
    pub async fn stale_rows_of_identity(
        &self,
        folder_id: String,
        identity: String,
        placed: String,
    ) -> Result<Vec<tracked_files::StaleRow>, DbError> {
        self.call(move |conn| {
            tracked_files::stale_rows_of_identity(conn, &folder_id, &identity, &placed)
        })
        .await?
    }

    /// Record a download at the spelling its volume kept
    /// ([`tracked_files::keep_at_held_spelling`]).
    pub async fn keep_at_held_spelling(
        &self,
        folder_id: String,
        stale: String,
        placed: String,
        held: String,
    ) -> Result<(), DbError> {
        self.call(move |conn| {
            tracked_files::keep_at_held_spelling(
                conn,
                &folder_id,
                &stale,
                &placed,
                &held,
                now_utc_nanos(),
            )
        })
        .await?
    }

    // --- Account owner (whose sync state this database holds) ---

    /// Settle what a sign-in into `account_id` finds this database holding,
    /// in one transaction ([`account_owner::claim`]).
    pub async fn claim_account(
        &self,
        account_id: String,
    ) -> Result<account_owner::Ownership, DbError> {
        self.call(move |conn| account_owner::claim(conn, &account_id, now_utc_nanos()))
            .await?
    }

    /// Record `account_id`, a renewed session's, as the owner when none is
    /// recorded ([`account_owner::adopt`]); reports whether it was.
    pub async fn adopt_account(&self, account_id: String) -> Result<bool, DbError> {
        self.call(move |conn| account_owner::adopt(conn, &account_id, now_utc_nanos()))
            .await?
    }

    /// Start this database's sync state clean for `account_id`, in one
    /// transaction: forget every folder's rows, leaves and generations, hand the
    /// settings mirror over with `whole` ([`settings::hand_over`]), and record
    /// the account as the owner. Answers the mirror as it now stands.
    pub async fn start_account(
        &self,
        account_id: String,
        whole: settings::WholeEdit,
    ) -> Result<settings::Mirror, DbError> {
        self.call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let now = now_utc_nanos();
            folder_rows::prune_rows(&tx, &[])?;
            folder_leaves::clear(&tx)?;
            folder_generations::clear(&tx)?;
            settings::hand_over(&tx, whole, now)?;
            account_owner::set(&tx, &account_id, now)?;
            let mirror = settings::load_mirror(&tx)?;
            tx.commit()?;
            Ok::<_, DbError>(mirror)
        })
        .await?
    }

    /// The account recorded as this database's owner, if any.
    #[cfg(test)]
    pub async fn account_owner(&self) -> Result<Option<String>, DbError> {
        self.call(account_owner::get).await?
    }

    // --- Settings store (ignore-pattern cross-device sync) ---

    /// Load the full local settings mirror: every base scope row and every
    /// pending op, in id order.
    pub async fn load_settings(&self) -> Result<settings::Mirror, DbError> {
        self.call(settings::load_mirror).await?
    }

    /// Append pending ops, each its kind and its column, in one transaction,
    /// and return their new ids in order.
    pub async fn insert_settings_pending_ops(
        &self,
        scope: String,
        ops: Vec<(String, String)>,
    ) -> Result<Vec<i64>, DbError> {
        self.call(move |conn| settings::insert_pending_ops(conn, &scope, &ops, now_utc_nanos()))
            .await?
    }

    /// Delete the pending ops with these ids in one transaction.
    pub async fn delete_settings_pending_ops(&self, ids: Vec<i64>) -> Result<(), DbError> {
        self.call(move |conn| settings::delete_pending_ops(conn, &ids))
            .await?
    }

    /// Commit a push atomically: advance a scope's base to `(version, payload)`
    /// and delete the pending ops folded into it (`id <= up_to_id`).
    pub async fn commit_settings_push(
        &self,
        scope: String,
        version: i64,
        payload: String,
        up_to_id: i64,
    ) -> Result<(), DbError> {
        self.call(move |conn| {
            settings::commit_push(conn, &scope, version, &payload, up_to_id, now_utc_nanos())
        })
        .await?
    }

    /// Advance only a scope's base document (a pull), leaving its pending ops
    /// to be rebased onto it.
    pub async fn persist_settings_base(
        &self,
        scope: String,
        version: i64,
        payload: String,
    ) -> Result<(), DbError> {
        self.call(move |conn| {
            settings::upsert_scope(conn, &scope, version, &payload, now_utc_nanos())
        })
        .await?
    }
}

/// The result of one [`DbHandle::scan_upsert_batch`] call.
#[derive(Debug, Default, Clone)]
pub struct BatchOutcome {
    /// Brand-new rows inserted as `pending`.
    pub inserted: u64,
    /// Existing rows whose content changed and were re-queued as `pending`.
    pub modified: u64,
    /// Rows that matched disk and were left untouched.
    pub unchanged: u64,
    /// Rows a live watcher event wrote after the walk read their path, so the
    /// walk's older reading was dropped ([`UpsertOutcome::Superseded`]).
    pub superseded: u64,
    /// Rows that failed to upsert (logged, non-fatal).
    pub errors: u64,
    /// The new and modified paths from this batch, for the Activity feed;
    /// empty when every row was unchanged.
    pub changed: Vec<ScanChange>,
}

/// One change a walk recorded, for the Activity feed: a new or modified path,
/// a moved node ([`crate::scan::pair_moved_nodes`]), or a tombstoned path
/// ([`crate::scan::detect_deletions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanChange {
    /// The node's folder-relative path (forward-slashed); for a move, where it
    /// is now.
    pub relative_path: String,
    /// Where a moved node was; empty for every other change.
    pub old_path: String,
    /// The activity verb.
    pub event_type: FileEventType,
    /// The file's size in bytes (for the feed row); `0` for a directory or a
    /// deleted path.
    pub file_size: i64,
    /// Whether the path is a directory.
    pub is_directory: bool,
}

impl ScanChange {
    /// A node the walk found at `relative_path`, moved there from `old_path`.
    #[must_use]
    pub fn moved(
        old_path: String,
        relative_path: String,
        file_size: i64,
        is_directory: bool,
    ) -> Self {
        Self {
            relative_path,
            old_path,
            event_type: FileEventType::Renamed,
            file_size,
            is_directory,
        }
    }

    /// A node gone from `relative_path`.
    #[must_use]
    pub fn deleted(relative_path: String, is_directory: bool) -> Self {
        Self {
            relative_path,
            old_path: String::new(),
            event_type: FileEventType::Deleted,
            file_size: 0,
            is_directory,
        }
    }
}

/// Open the database at `db_path`, returning a [`DbHandle`] to its writer task.
/// The task migrates the schema and runs boot recovery
/// ([`tracked_files::reset_stale_statuses`]) before serving jobs.
pub async fn open(db_path: &Path) -> Result<DbHandle, DbError> {
    let db_path = db_path.to_path_buf();
    let (tx, mut rx) = mpsc::channel::<Job>(64);
    let (ready_tx, ready_rx) = oneshot::channel::<Result<(), DbError>>();
    #[cfg(test)]
    let (closed_tx, closed) = tokio::sync::watch::channel(false);

    tokio::task::spawn_blocking(move || {
        let conn = match prepare_connection(&db_path) {
            Ok(conn) => conn,
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        // Signal a successful open before entering the drain loop.
        let _ = ready_tx.send(Ok(()));

        while let Some(job) = rx.blocking_recv() {
            job(&conn);
        }
        // Channel closed: every handle dropped.
        drop(conn);
        #[cfg(test)]
        closed_tx.send_replace(true);
    });

    match ready_rx.await {
        Ok(Ok(())) => Ok(DbHandle {
            tx,
            queue_events: Arc::default(),
            #[cfg(test)]
            closed,
        }),
        Ok(Err(e)) => Err(e),
        // The task panicked or vanished before signalling: treat as gone.
        Err(_) => Err(DbError::WriterGone),
    }
}

/// Open the connection, apply the production pragmas, migrate, and run boot
/// recovery, synchronously on the blocking task.
fn prepare_connection(db_path: &Path) -> Result<Connection, DbError> {
    let conn = Connection::open(db_path).map_err(DbError::Open)?;
    apply_pragmas(&conn)?;
    schema::migrate(&conn)?;
    tracked_files::reset_stale_statuses(&conn)?;
    // Installed after the boot recovery: nothing listens before the daemon
    // serves IPC, and the first snapshot a client pulls holds the result.
    queue_changes::install(&conn)?;
    Ok(conn)
}

/// Publish the queue changes the job just made, in order, or discard them with
/// no bus. A failed drain is logged, not returned.
fn publish_queue_changes(conn: &Connection, bus: Option<&Arc<EventBus>>) {
    let events = match queue_changes::drain(conn) {
        Ok(events) => events,
        Err(e) => {
            tracing::warn!(error = %e, "queue changes not published: the capture drain failed");
            return;
        }
    };
    let Some(bus) = bus else { return };
    for event in events {
        match event {
            QueueEvent::Upload(kind, payload) => {
                bus.publish(kind, payload);
            }
            QueueEvent::Download(kind, payload) => {
                bus.publish(kind, payload);
            }
        }
    }
}

/// Apply the production pragmas on the one owned connection.
fn apply_pragmas(conn: &Connection) -> Result<(), DbError> {
    // `temp_store = MEMORY`: an Android app has no writable system temp directory.
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = -64000;
         PRAGMA temp_store = MEMORY;
         PRAGMA foreign_keys = ON;",
    )
    .map_err(DbError::Open)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt;
    use syncden_ipc_contract::events::{Event, EventKind};

    use super::*;

    /// The event a job published, taken without waiting: `None` when the bus
    /// holds nothing for the subscriber yet.
    fn published(sub: &mut crate::events::Subscription) -> Option<Arc<Event>> {
        sub.recv().now_or_never().flatten()
    }

    /// The writer's queue contract: every change a job makes to a listed row
    /// is on the bus before the job's caller sees its reply, one event per
    /// change, and a snapshot read after it carries a head that covers it.
    #[tokio::test]
    async fn queue_events_publish_before_the_reply_and_the_snapshot_head_covers_them() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        let bus = Arc::new(EventBus::new());
        db.publish_queue_changes_to(Arc::clone(&bus));
        let mut sub = bus.subscribe();

        db.upsert_watched(
            "main".to_owned(),
            "a.txt".to_owned(),
            "h1".to_owned(),
            3,
            10,
            false,
            None,
        )
        .await
        .unwrap();
        let queued = published(&mut sub).expect("the enqueue is published before the reply");
        assert_eq!(queued.kind, EventKind::UploadQueued);
        assert!(published(&mut sub).is_none(), "one event per change");

        let snapshot = db.list_pending_uploads().await.unwrap();
        assert_eq!(snapshot.rows.len(), 1);
        assert_eq!(
            Some(snapshot.head_id),
            queued.id,
            "the head covers the enqueue"
        );

        let id = db.list_tracked(None).await.unwrap()[0].id;
        assert!(db.mark_uploading(id).await.unwrap());
        let started = published(&mut sub).expect("the claim is published before the reply");
        assert_eq!(started.kind, EventKind::UploadStarted);
        assert!(started.id > queued.id);
        assert_eq!(
            Some(db.list_pending_uploads().await.unwrap().head_id),
            started.id,
            "a later snapshot's head covers the claim"
        );
        assert!(published(&mut sub).is_none(), "a read publishes nothing");
    }

    #[tokio::test]
    async fn open_creates_db_and_serves_empty_list() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        let rows = db.list_tracked(None).await.unwrap();
        assert!(rows.is_empty());
    }

    #[tokio::test]
    async fn scan_upsert_batch_then_list_round_trips() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        let rows = vec![
            ScanRow {
                relative_path: "a.txt".to_owned(),
                file_hash: "h1".to_owned(),
                file_size: 3,
                mtime_nanos: 10,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            },
            ScanRow {
                relative_path: "b.txt".to_owned(),
                file_hash: "h2".to_owned(),
                file_size: 4,
                mtime_nanos: 20,
                is_directory: false,
                file_id: None,
                ctime_nanos: 0,
                reused: false,
            },
        ];
        let outcome = db
            .scan_upsert_batch_at_rest("main".to_owned(), rows)
            .await
            .unwrap();
        assert_eq!(outcome.inserted, 2);
        assert_eq!(outcome.errors, 0);

        let listed = db.list_tracked(None).await.unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().all(|r| r.id > 0));
        // The `?folder=` scope: the folder's own rows, or nothing for a stranger.
        assert_eq!(
            db.list_tracked(Some("main".to_owned()))
                .await
                .unwrap()
                .len(),
            2
        );
        assert!(
            db.list_tracked(Some("other".to_owned()))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn scan_upsert_batch_changed_reports_created_and_modified_not_unchanged() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();

        // First scan: two brand-new files, both reported as `created`.
        let first = db
            .scan_upsert_batch_at_rest(
                "main".to_owned(),
                vec![
                    ScanRow {
                        relative_path: "a.txt".to_owned(),
                        file_hash: "h1".to_owned(),
                        file_size: 3,
                        mtime_nanos: 10,
                        is_directory: false,
                        file_id: None,
                        ctime_nanos: 0,
                        reused: false,
                    },
                    ScanRow {
                        relative_path: "b.txt".to_owned(),
                        file_hash: "h2".to_owned(),
                        file_size: 4,
                        mtime_nanos: 20,
                        is_directory: false,
                        file_id: None,
                        ctime_nanos: 0,
                        reused: false,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(first.inserted, 2);
        let created: Vec<_> = first
            .changed
            .iter()
            .map(|c| (c.relative_path.as_str(), c.event_type))
            .collect();
        assert!(created.contains(&("a.txt", FileEventType::Created)));
        assert!(created.contains(&("b.txt", FileEventType::Created)));

        // Second scan: a unchanged, b modified, c new. `changed` carries only
        // b and c.
        let second = db
            .scan_upsert_batch_at_rest(
                "main".to_owned(),
                vec![
                    ScanRow {
                        relative_path: "a.txt".to_owned(),
                        file_hash: "h1".to_owned(),
                        file_size: 3,
                        mtime_nanos: 10,
                        is_directory: false,
                        file_id: None,
                        ctime_nanos: 0,
                        reused: false,
                    },
                    ScanRow {
                        relative_path: "b.txt".to_owned(),
                        file_hash: "h2-new".to_owned(),
                        file_size: 9,
                        mtime_nanos: 30,
                        is_directory: false,
                        file_id: None,
                        ctime_nanos: 0,
                        reused: false,
                    },
                    ScanRow {
                        relative_path: "c.txt".to_owned(),
                        file_hash: "h3".to_owned(),
                        file_size: 5,
                        mtime_nanos: 40,
                        is_directory: false,
                        file_id: None,
                        ctime_nanos: 0,
                        reused: false,
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(second.inserted, 1);
        assert_eq!(second.modified, 1);
        assert_eq!(second.unchanged, 1);
        let changed: Vec<_> = second
            .changed
            .iter()
            .map(|c| (c.relative_path.as_str(), c.event_type))
            .collect();
        assert_eq!(
            changed.len(),
            2,
            "unchanged a.txt must not appear in changed"
        );
        assert!(changed.contains(&("b.txt", FileEventType::Modified)));
        assert!(changed.contains(&("c.txt", FileEventType::Created)));
    }

    fn deleted_event(folder_id: &str, rel: &str) -> file_events::NewFileEvent {
        file_events::NewFileEvent {
            event_id: format!("ev-{rel}"),
            relative_path: rel.to_owned(),
            old_path: String::new(),
            sync_folder: folder_id.to_owned(),
            event_type: FileEventType::Deleted,
            file_size: 0,
            is_directory: false,
            from_device: String::new(),
        }
    }

    #[tokio::test]
    async fn a_recorded_event_is_its_folders_last_change() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        db.record_event(deleted_event("main", "a.txt"))
            .await
            .unwrap();
        let event_at = db.recent_events(1, None).await.unwrap()[0].created_at;
        assert_eq!(
            db.folder_last_changed_at(Some("main".to_owned()))
                .await
                .unwrap(),
            event_at
        );
        assert_eq!(
            db.folder_last_changed_at(Some("other".to_owned()))
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_recorded_batch_is_each_folders_last_change() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        db.record_events(vec![
            deleted_event("main", "a.txt"),
            deleted_event("other", "b.txt"),
        ])
        .await
        .unwrap();
        let event_at = db.recent_events(1, None).await.unwrap()[0].created_at;
        for folder in ["main", "other"] {
            assert_eq!(
                db.folder_last_changed_at(Some(folder.to_owned()))
                    .await
                    .unwrap(),
                event_at,
                "{folder}"
            );
        }
    }

    #[tokio::test]
    async fn clearing_activity_keeps_the_folders_last_change() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        db.record_event(deleted_event("main", "a.txt"))
            .await
            .unwrap();
        let event_at = db.recent_events(1, None).await.unwrap()[0].created_at;
        db.clear_events(None).await.unwrap();
        assert_eq!(
            db.folder_last_changed_at(Some("main".to_owned()))
                .await
                .unwrap(),
            event_at
        );
    }

    #[tokio::test]
    async fn clearing_one_folders_activity_keeps_the_others_and_its_last_change() {
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        db.record_event(deleted_event("main", "a.txt"))
            .await
            .unwrap();
        db.record_event(deleted_event("other", "b.txt"))
            .await
            .unwrap();
        let event_at = db.recent_events(1, Some("main".to_owned())).await.unwrap()[0].created_at;
        db.clear_events(Some("main".to_owned())).await.unwrap();
        assert!(
            db.recent_events(50, Some("main".to_owned()))
                .await
                .unwrap()
                .is_empty()
        );
        let left = db.recent_events(50, None).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].sync_folder, "other");
        assert_eq!(
            db.folder_last_changed_at(Some("main".to_owned()))
                .await
                .unwrap(),
            event_at
        );
    }

    #[tokio::test]
    async fn writer_gone_after_handle_drop_round_trip_is_clean() {
        // A normal round-trip works; this also exercises the ready handshake.
        let dir = tempdir();
        let db = open(&dir.join("syncden.db")).await.unwrap();
        assert!(db.list_tracked(None).await.is_ok());
    }

    /// A unique temp dir; the atomic counter keeps two tests in the same
    /// nanosecond apart.
    fn tempdir() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let mut p = std::env::temp_dir();
        let unique = format!(
            "syncden-db-test-{}-{}-{seq}",
            std::process::id(),
            now_utc_nanos()
        );
        p.push(unique);
        std::fs::create_dir_all(&p).unwrap();
        p
    }
}
