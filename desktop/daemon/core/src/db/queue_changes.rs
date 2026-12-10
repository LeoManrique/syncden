//! Every change to a row of either Sync-Queue list, captured by `TEMP` triggers
//! on `tracked_files` so no listed row changes without its `upload:*` or
//! `download:*` event. The writer task drains the record after every job
//! ([`drain`]); the triggers live on the writer connection from [`install`]
//! until it closes and need no migration.

use rusqlite::{Connection, Row};
use syncden_ipc_contract::events::EventKind;
use syncden_ipc_contract::files::FileStatus;
use syncden_ipc_contract::queue::{PendingDownload, PendingUpload};

use super::DbError;
use super::time::nanos_to_wire;
use super::tracked_files::{
    DOWNLOAD_QUEUE_STATUSES, FileStatusExt, UPLOAD_QUEUE_STATUSES, derive_event_type, shown_reason,
    sql_status_list,
};

/// The row columns an event is built from, in the order each side of a record
/// stores them. A change to any of them except `updated_at` records a change.
const IMAGE_COLUMNS: [&str; 11] = [
    "sync_folder",
    "relative_path",
    "old_path",
    "status",
    "file_identity_id",
    "file_hash",
    "file_size",
    "version",
    "updated_at",
    "remote_seq",
    "fail_reason",
];

/// One queue event, typed by direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueEvent {
    /// An `upload:*` event.
    Upload(EventKind, PendingUpload),
    /// A `download:*` event.
    Download(EventKind, PendingDownload),
}

/// A `tracked_files` row as one side of a change saw it.
#[derive(Debug, Clone)]
struct RowImage {
    folder_id: String,
    file_path: String,
    old_path: String,
    status: FileStatus,
    file_identity_id: String,
    file_hash: String,
    file_size: i64,
    version: i64,
    updated_at: i64,
    remote_seq: i64,
    fail_reason: String,
}

impl RowImage {
    fn same_row(&self, other: &Self) -> bool {
        self.folder_id == other.folder_id && self.file_identity_id == other.file_identity_id
    }

    fn in_uploads(&self) -> bool {
        UPLOAD_QUEUE_STATUSES.contains(&self.status)
    }

    fn in_downloads(&self) -> bool {
        DOWNLOAD_QUEUE_STATUSES.contains(&self.status)
    }

    fn upload_payload(&self) -> PendingUpload {
        PendingUpload {
            folder_id: self.folder_id.clone(),
            file_path: self.file_path.clone(),
            old_path: crate::ipc::non_empty(self.old_path.clone()),
            event_type: derive_event_type(self.status, &self.old_path, self.version),
            file_identity_id: self.file_identity_id.clone(),
            file_hash: crate::ipc::non_empty(self.file_hash.clone()),
            file_size: self.file_size,
            status: self.status,
            fail_reason: shown_reason(self.status, &self.fail_reason),
            updated_at: nanos_to_wire(self.updated_at),
        }
    }

    /// The download payload. The size rides only on `download:completed`,
    /// where the ledger holds the placed file's; before that the row's size is
    /// the prior local version's, not the incoming one.
    fn download_payload(&self, with_size: bool) -> PendingDownload {
        PendingDownload {
            folder_id: self.folder_id.clone(),
            file_path: self.file_path.clone(),
            file_identity_id: self.file_identity_id.clone(),
            file_size: with_size.then_some(self.file_size),
            status: self.status,
            fail_reason: shown_reason(self.status, &self.fail_reason),
            updated_at: nanos_to_wire(self.updated_at),
        }
    }
}

/// Create the capture table and its three triggers on the writer connection.
/// Idempotent, so a re-install on the same connection is a no-op.
pub fn install(conn: &Connection) -> Result<(), DbError> {
    let listed = sql_status_list(
        &UPLOAD_QUEUE_STATUSES
            .iter()
            .chain(&DOWNLOAD_QUEUE_STATUSES)
            .copied()
            .collect::<Vec<_>>(),
    );
    let side_columns = |prefix: &str| {
        IMAGE_COLUMNS
            .iter()
            .map(|c| format!("{prefix}{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let side_values = |row: &str| {
        IMAGE_COLUMNS
            .iter()
            .map(|c| format!("{row}.{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let nulls = vec!["NULL"; IMAGE_COLUMNS.len()].join(", ");
    let before = side_columns("b_");
    let after = side_columns("a_");
    // `updated_at` alone moves on writes a GUI cannot see, so it is recorded
    // with a change but never starts one.
    let changed = IMAGE_COLUMNS
        .iter()
        .filter(|&&c| c != "updated_at")
        .map(|c| format!("OLD.{c} IS NOT NEW.{c}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let (old_row, new_row) = (side_values("OLD"), side_values("NEW"));
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE IF NOT EXISTS queue_changes (
             seq INTEGER PRIMARY KEY,
             b_present INTEGER NOT NULL, {before},
             a_present INTEGER NOT NULL, {after}
         );
         CREATE TEMP TRIGGER IF NOT EXISTS queue_changes_insert
         AFTER INSERT ON main.tracked_files WHEN NEW.status IN ({listed})
         BEGIN
             INSERT INTO queue_changes (b_present, {before}, a_present, {after})
             VALUES (0, {nulls}, 1, {new_row});
         END;
         CREATE TEMP TRIGGER IF NOT EXISTS queue_changes_update
         AFTER UPDATE ON main.tracked_files
         WHEN (OLD.status IN ({listed}) OR NEW.status IN ({listed})) AND ({changed})
         BEGIN
             INSERT INTO queue_changes (b_present, {before}, a_present, {after})
             VALUES (1, {old_row}, 1, {new_row});
         END;
         CREATE TEMP TRIGGER IF NOT EXISTS queue_changes_delete
         AFTER DELETE ON main.tracked_files WHEN OLD.status IN ({listed})
         BEGIN
             INSERT INTO queue_changes (b_present, {before}, a_present, {after})
             VALUES (1, {old_row}, 0, {nulls});
         END;"
    ))?;
    Ok(())
}

/// Take every change recorded since the last drain, oldest first, and turn
/// each into the events it means for the two lists.
pub fn drain(conn: &Connection) -> Result<Vec<QueueEvent>, DbError> {
    let columns = format!(
        "b_present, {}, a_present, {}",
        IMAGE_COLUMNS.map(|c| format!("b_{c}")).join(", "),
        IMAGE_COLUMNS.map(|c| format!("a_{c}")).join(", "),
    );
    let mut stmt =
        conn.prepare_cached(&format!("SELECT {columns} FROM queue_changes ORDER BY seq"))?;
    let changes = stmt
        .query_map([], |r| {
            let before = read_side(r, 0)?;
            let after = read_side(r, IMAGE_COLUMNS.len() + 1)?;
            Ok((before, after))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    conn.execute("DELETE FROM queue_changes", [])?;
    Ok(changes
        .into_iter()
        .flat_map(|(before, after)| events_for(before.as_ref(), after.as_ref()))
        .collect())
}

/// One side of a record: `None` when the row was absent on that side.
fn read_side(r: &Row<'_>, at: usize) -> rusqlite::Result<Option<RowImage>> {
    let present: i64 = r.get(at)?;
    if present == 0 {
        return Ok(None);
    }
    let status: String = r.get(at + 4)?;
    Ok(Some(RowImage {
        folder_id: r.get(at + 1)?,
        file_path: r.get(at + 2)?,
        old_path: r.get(at + 3)?,
        status: FileStatus::from_db_str(&status),
        file_identity_id: r.get(at + 5)?,
        file_hash: r.get(at + 6)?,
        file_size: r.get(at + 7)?,
        version: r.get(at + 8)?,
        updated_at: r.get(at + 9)?,
        remote_seq: r.get(at + 10)?,
        fail_reason: r.get(at + 11)?,
    }))
}

/// The events one change means, uploads first. On each list, a row listed after
/// the change is put in with its new status; a row that leaves the list leaves
/// as `completed` when it settled in place (for a download, with a new
/// `remote_seq`) and as `removed` otherwise.
fn events_for(before: Option<&RowImage>, after: Option<&RowImage>) -> Vec<QueueEvent> {
    let mut events = Vec::new();
    let settled_in_place =
        |b: &RowImage| after.is_some_and(|a| a.status == FileStatus::Synced && a.same_row(b));
    let placed_in_place =
        |b: &RowImage| settled_in_place(b) && after.is_some_and(|a| a.remote_seq != b.remote_seq);

    let (b_up, a_up) = (
        before.filter(|b| b.in_uploads()),
        after.filter(|a| a.in_uploads()),
    );
    if let Some(b) = b_up.filter(|b| a_up.is_none_or(|a| !a.same_row(b))) {
        if let Some(a) = after.filter(|_| settled_in_place(b)) {
            events.push(QueueEvent::Upload(
                EventKind::UploadCompleted,
                a.upload_payload(),
            ));
        } else {
            events.push(QueueEvent::Upload(
                EventKind::UploadRemoved,
                b.upload_payload(),
            ));
        }
    }
    if let Some(a) = a_up {
        let kind = match a.status {
            FileStatus::Uploading => EventKind::UploadStarted,
            FileStatus::ErrorUpload => EventKind::UploadFailed,
            _ => EventKind::UploadQueued,
        };
        events.push(QueueEvent::Upload(kind, a.upload_payload()));
    }

    let (b_down, a_down) = (
        before.filter(|b| b.in_downloads()),
        after.filter(|a| a.in_downloads()),
    );
    if let Some(b) = b_down.filter(|b| a_down.is_none_or(|a| !a.same_row(b))) {
        if let Some(a) = after.filter(|_| placed_in_place(b)) {
            events.push(QueueEvent::Download(
                EventKind::DownloadCompleted,
                a.download_payload(true),
            ));
        } else {
            events.push(QueueEvent::Download(
                EventKind::DownloadRemoved,
                b.download_payload(false),
            ));
        }
    }
    if let Some(a) = a_down {
        let kind = if a.status == FileStatus::Downloading {
            EventKind::DownloadStarted
        } else {
            EventKind::DownloadFailed
        };
        events.push(QueueEvent::Download(kind, a.download_payload(false)));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncden_ipc_contract::files::FailReason;

    /// A migrated in-memory ledger with the capture installed.
    fn ledger() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        super::super::schema::migrate(&conn).unwrap();
        install(&conn).unwrap();
        conn
    }

    fn insert(conn: &Connection, identity: &str, path: &str, status: &str) {
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, status, version) \
             VALUES (?1, ?2, 'f', ?3, 1)",
            [identity, path, status],
        )
        .unwrap();
    }

    fn set_status(conn: &Connection, identity: &str, status: &str) {
        conn.execute(
            "UPDATE tracked_files SET status = ?2 WHERE file_identity_id = ?1",
            [identity, status],
        )
        .unwrap();
    }

    /// The drained events as `kind/status/path`.
    fn drained(conn: &Connection) -> Vec<String> {
        drain(conn)
            .unwrap()
            .into_iter()
            .map(|e| match e {
                QueueEvent::Upload(k, p) => {
                    format!("{}/{}/{}", k.as_str(), p.status.as_str(), p.file_path)
                }
                QueueEvent::Download(k, p) => {
                    format!("{}/{}/{}", k.as_str(), p.status.as_str(), p.file_path)
                }
            })
            .collect()
    }

    #[test]
    fn a_new_pending_row_is_queued() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "pending");
        assert_eq!(drained(&conn), ["upload:queued/pending/a.txt"]);
    }

    #[test]
    fn an_upload_that_settles_is_started_then_completed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "pending");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "uploading");
        set_status(&conn, "i1", "synced");
        assert_eq!(
            drained(&conn),
            [
                "upload:started/uploading/a.txt",
                "upload:completed/synced/a.txt"
            ]
        );
    }

    #[test]
    fn a_halted_upload_back_to_pending_is_queued_again() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "uploading");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "pending");
        assert_eq!(drained(&conn), ["upload:queued/pending/a.txt"]);
    }

    #[test]
    fn a_failed_upload_is_failed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "uploading");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "error_upload");
        assert_eq!(drained(&conn), ["upload:failed/error_upload/a.txt"]);
    }

    fn set_reason(conn: &Connection, identity: &str, reason: &str) {
        conn.execute(
            "UPDATE tracked_files SET fail_reason = ?2 WHERE file_identity_id = ?1",
            [identity, reason],
        )
        .unwrap();
    }

    /// The reasons the drained upload events carry.
    fn drained_upload_reasons(conn: &Connection) -> Vec<Option<FailReason>> {
        drain(conn)
            .unwrap()
            .into_iter()
            .filter_map(|e| match e {
                QueueEvent::Upload(_, p) => Some(p.fail_reason),
                QueueEvent::Download(..) => None,
            })
            .collect()
    }

    #[test]
    fn a_failed_upload_carries_its_reason() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "uploading");
        drain(&conn).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'error_upload', fail_reason = 'storage_full'",
            [],
        )
        .unwrap();
        assert_eq!(
            drained_upload_reasons(&conn),
            [Some(FailReason::StorageFull)]
        );
    }

    /// A row the relay refuses again for another reason changes only its
    /// reason, and the apps still learn it.
    #[test]
    fn a_reason_change_emits_upload_failed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "error_upload");
        set_reason(&conn, "i1", "relay_unavailable");
        drain(&conn).unwrap();
        set_reason(&conn, "i1", "file_too_large");
        assert_eq!(drained(&conn), ["upload:failed/error_upload/a.txt"]);
        set_reason(&conn, "i1", "storage_full");
        assert_eq!(
            drained_upload_reasons(&conn),
            [Some(FailReason::StorageFull)]
        );
    }

    #[test]
    fn a_queued_row_carries_no_reason() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "error_upload");
        set_reason(&conn, "i1", "file_too_large");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "pending");
        assert_eq!(drained_upload_reasons(&conn), [None]);
    }

    #[test]
    fn a_failed_download_carries_its_reason() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "downloading");
        drain(&conn).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'error_download', fail_reason = 'download_failed'",
            [],
        )
        .unwrap();
        let reasons: Vec<Option<FailReason>> = drain(&conn)
            .unwrap()
            .into_iter()
            .filter_map(|e| match e {
                QueueEvent::Download(_, p) => Some(p.fail_reason),
                QueueEvent::Upload(..) => None,
            })
            .collect();
        assert_eq!(reasons, [Some(FailReason::DownloadFailed)]);
    }

    #[test]
    fn a_deleted_queued_row_is_removed_as_last_listed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "pending_delete");
        drain(&conn).unwrap();
        conn.execute("DELETE FROM tracked_files", []).unwrap();
        assert_eq!(drained(&conn), ["upload:removed/pending_delete/a.txt"]);
    }

    #[test]
    fn a_queued_row_ignored_is_removed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "error_upload");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "ignored");
        assert_eq!(drained(&conn), ["upload:removed/error_upload/a.txt"]);
    }

    #[test]
    fn a_rename_of_a_queued_row_is_queued_at_the_new_path() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "pending");
        drain(&conn).unwrap();
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'b.txt', old_path = 'a.txt'",
            [],
        )
        .unwrap();
        assert_eq!(drained(&conn), ["upload:queued/pending/b.txt"]);
    }

    #[test]
    fn a_row_moved_to_another_identity_leaves_under_the_old_one() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "error_download");
        drain(&conn).unwrap();
        conn.execute(
            "UPDATE tracked_files SET file_identity_id = 'i2', status = 'downloading'",
            [],
        )
        .unwrap();
        let events = drain(&conn).unwrap();
        let keys: Vec<(&str, String)> = events
            .iter()
            .map(|e| match e {
                QueueEvent::Download(k, p) => (k.as_str(), p.file_identity_id.clone()),
                QueueEvent::Upload(k, p) => (k.as_str(), p.file_identity_id.clone()),
            })
            .collect();
        assert_eq!(
            keys,
            [
                ("download:removed", "i1".to_owned()),
                ("download:started", "i2".to_owned())
            ]
        );
    }

    #[test]
    fn a_download_that_settles_is_completed_with_its_size() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "downloading");
        drain(&conn).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, file_size = 42, remote_seq = 7",
            [],
        )
        .unwrap();
        let events = drain(&conn).unwrap();
        assert!(
            matches!(
                events.as_slice(),
                [QueueEvent::Download(EventKind::DownloadCompleted, p)] if p.file_size == Some(42)
            ),
            "expected one sized download:completed, got {events:?}"
        );
    }

    #[test]
    fn a_halted_first_download_is_removed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "downloading");
        drain(&conn).unwrap();
        conn.execute("DELETE FROM tracked_files", []).unwrap();
        assert_eq!(drained(&conn), ["download:removed/downloading/a.txt"]);
    }

    /// A pause releasing a re-download of a synced file puts the row back to
    /// `synced` with nothing placed: it leaves the list, but did not complete.
    #[test]
    fn a_halted_re_download_back_to_synced_is_removed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "downloading");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "synced");
        assert_eq!(drained(&conn), ["download:removed/downloading/a.txt"]);
    }

    #[test]
    fn a_halted_retry_goes_back_to_failed() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "downloading");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "error_download");
        assert_eq!(drained(&conn), ["download:failed/error_download/a.txt"]);
    }

    #[test]
    fn a_move_between_queues_leaves_one_and_enters_the_other() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "error_download");
        drain(&conn).unwrap();
        set_status(&conn, "i1", "pending");
        assert_eq!(
            drained(&conn),
            [
                "upload:queued/pending/a.txt",
                "download:removed/error_download/a.txt"
            ]
        );
    }

    #[test]
    fn writes_outside_the_queues_record_nothing() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "synced");
        conn.execute("UPDATE tracked_files SET file_size = 7", [])
            .unwrap();
        assert!(drained(&conn).is_empty());
    }

    #[test]
    fn a_touch_of_only_updated_at_records_nothing() {
        let conn = ledger();
        insert(&conn, "i1", "a.txt", "pending");
        drain(&conn).unwrap();
        conn.execute("UPDATE tracked_files SET updated_at = updated_at + 1", [])
            .unwrap();
        assert!(drained(&conn).is_empty());
    }

    #[test]
    fn a_rolled_back_write_records_nothing() {
        let conn = ledger();
        let tx = conn.unchecked_transaction().unwrap();
        insert(&tx, "i1", "a.txt", "pending");
        tx.rollback().unwrap();
        assert!(drained(&conn).is_empty());
    }
}
