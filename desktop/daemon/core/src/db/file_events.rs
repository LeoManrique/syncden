//! The `file_events` audit ring behind `GET /api/events/recent` and
//! `POST /api/events/clear`: the durable newest-first history a client reads on
//! connect, unlike the live [`crate::events::EventBus`]. Its functions run inside
//! the writer task (the [`DbHandle`](super::DbHandle) wrappers enqueue them).

use rusqlite::Connection;
use syncden_ipc_contract::activity::FileEventType;

use super::DbError;

/// One persisted file event as projected for `GET /api/events/recent`.
/// Timestamps are `i64` unix-nanos (`created_at`), rendered to the wire by the
/// handler.
#[derive(Debug, Clone)]
pub struct FileEventRow {
    pub id: i64,
    pub event_id: String,
    pub relative_path: String,
    pub old_path: String,
    pub sync_folder: String,
    pub event_type: FileEventType,
    pub file_size: i64,
    pub is_directory: bool,
    pub from_device: String,
    pub created_at: i64,
}

/// The fields the engine supplies when recording a new event (`created_at` is
/// stamped by [`create`]). `from_device`/`old_path` are empty for a local event.
#[derive(Debug, Clone)]
pub struct NewFileEvent {
    pub event_id: String,
    pub relative_path: String,
    pub old_path: String,
    pub sync_folder: String,
    pub event_type: FileEventType,
    pub file_size: i64,
    pub is_directory: bool,
    pub from_device: String,
}

/// Append one audit event (`created_at = now`), returning its row id.
pub fn create(conn: &Connection, ev: &NewFileEvent, now: i64) -> Result<i64, DbError> {
    conn.execute(
        "INSERT INTO file_events \
         (event_id, relative_path, old_path, sync_folder, event_type, file_size, \
          is_directory, from_device, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        rusqlite::params![
            ev.event_id,
            ev.relative_path,
            ev.old_path,
            ev.sync_folder,
            ev.event_type.as_str(),
            ev.file_size,
            i64::from(ev.is_directory),
            ev.from_device,
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Drop every row of `folder` beyond its newest `retention`, in [`get_recent`]'s
/// order, and return the number dropped. Other folders' rows are untouched.
pub fn prune_folder_to(conn: &Connection, folder: &str, retention: i64) -> Result<usize, DbError> {
    // `idx_file_events_folder` walks the folder's rows newest first, so the
    // offset skips the survivors in at most `retention` index steps.
    let dropped = conn.execute(
        "DELETE FROM file_events WHERE id IN \
         (SELECT id FROM file_events WHERE sync_folder = ?1 \
          ORDER BY created_at DESC, id DESC LIMIT -1 OFFSET ?2)",
        rusqlite::params![folder, retention],
    )?;
    Ok(dropped)
}

/// The rows in the ring (`GET /api/diagnostics` `activity_rows`).
pub fn count(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row("SELECT COUNT(*) FROM file_events", [], |r| r.get(0))?)
}

/// [`get_recent`]'s read of every folder, through `idx_file_events_created`.
const RECENT_ALL: &str = "SELECT id, event_id, relative_path, old_path, sync_folder, event_type, \
     file_size, is_directory, from_device, created_at \
     FROM file_events ORDER BY created_at DESC, id DESC LIMIT ?1";

/// [`get_recent`]'s read of one folder (`?2`), through
/// `idx_file_events_folder`. A separate statement: an `OR` on a parameter
/// would keep `SQLite` off the index.
pub(crate) const RECENT_IN_FOLDER: &str = "SELECT id, event_id, relative_path, old_path, sync_folder, event_type, \
     file_size, is_directory, from_device, created_at \
     FROM file_events WHERE sync_folder = ?2 ORDER BY created_at DESC, id DESC LIMIT ?1";

/// The most recent `limit` events, newest first (by `created_at` then `id`):
/// every folder's, or only `folder`'s.
pub fn get_recent(
    conn: &Connection,
    limit: i64,
    folder: Option<&str>,
) -> Result<Vec<FileEventRow>, DbError> {
    let mut stmt;
    let rows = if let Some(folder) = folder {
        stmt = conn.prepare(RECENT_IN_FOLDER)?;
        stmt.query_map(rusqlite::params![limit, folder], recent_row)?
    } else {
        stmt = conn.prepare(RECENT_ALL)?;
        stmt.query_map(rusqlite::params![limit], recent_row)?
    }
    .filter_map(Result::transpose)
    .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One row of a recent read, or `None` for a row to skip.
fn recent_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<FileEventRow>> {
    let id: i64 = r.get(0)?;
    let literal: String = r.get(5)?;
    // An unknown literal is a corrupt row: skip that row, not the whole feed.
    let Some(event_type) = FileEventType::parse(&literal) else {
        tracing::warn!(
            id,
            literal,
            "file_events: skipping row with unknown event_type"
        );
        return Ok(None);
    };
    Ok(Some(FileEventRow {
        id,
        event_id: r.get(1)?,
        relative_path: r.get(2)?,
        old_path: r.get(3)?,
        sync_folder: r.get(4)?,
        event_type,
        file_size: r.get(6)?,
        is_directory: r.get::<_, i64>(7)? != 0,
        from_device: r.get(8)?,
        created_at: r.get(9)?,
    }))
}

/// Clear the entire audit ring (`POST /api/events/clear`).
pub fn delete_all(conn: &Connection) -> Result<(), DbError> {
    conn.execute("DELETE FROM file_events", [])?;
    Ok(())
}

/// Drop a folder's events: the `DELETE /api/folders/{id}` cascade, and
/// `POST /api/events/clear?folder=<id>`.
pub fn delete_by_folder(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM file_events WHERE sync_folder = ?1",
        [folder_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema;

    fn fresh_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::migrate(&conn).unwrap();
        conn
    }

    fn ev(path: &str, kind: FileEventType) -> NewFileEvent {
        NewFileEvent {
            event_id: format!("id-{path}"),
            relative_path: path.to_owned(),
            old_path: String::new(),
            sync_folder: "main".to_owned(),
            event_type: kind,
            file_size: 10,
            is_directory: false,
            from_device: String::new(),
        }
    }

    #[test]
    fn create_then_get_recent_is_newest_first() {
        let conn = fresh_db();
        create(&conn, &ev("a.txt", FileEventType::Created), 100).unwrap();
        create(&conn, &ev("b.txt", FileEventType::Modified), 200).unwrap();
        let rows = get_recent(&conn, 50, None).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].relative_path, "b.txt", "newest first");
        assert_eq!(rows[1].relative_path, "a.txt");
        assert_eq!(rows[0].event_type, FileEventType::Modified);
    }

    /// The prune keeps exactly a folder's newest `retention` rows in
    /// `get_recent`'s order (a same-stamp tie breaks on id), and is a no-op
    /// under the bound.
    #[test]
    fn prune_folder_to_keeps_the_newest_rows() {
        let conn = fresh_db();
        for (i, path) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            // Two rows share the last stamp so the id tie-break is exercised.
            let now = 100 * i64::try_from(i.min(3)).unwrap();
            create(&conn, &ev(path, FileEventType::Created), now).unwrap();
        }
        assert_eq!(
            prune_folder_to(&conn, "main", 10).unwrap(),
            0,
            "under the bound: no-op"
        );
        assert_eq!(prune_folder_to(&conn, "main", 3).unwrap(), 2);
        let kept: Vec<String> = get_recent(&conn, 50, None)
            .unwrap()
            .into_iter()
            .map(|r| r.relative_path)
            .collect();
        assert_eq!(
            kept,
            vec!["e", "d", "c"],
            "the newest three survive, newest first"
        );
    }

    /// One folder's prune leaves every other folder's rows, older ones
    /// included.
    #[test]
    fn prune_folder_to_leaves_other_folders() {
        let conn = fresh_db();
        let mut quiet = ev("quiet.txt", FileEventType::Created);
        quiet.sync_folder = "quiet".to_owned();
        create(&conn, &quiet, 100).unwrap();
        for i in 0..5 {
            let mut busy = ev(&format!("busy{i}.txt"), FileEventType::Created);
            busy.sync_folder = "busy".to_owned();
            create(&conn, &busy, 200 + i).unwrap();
        }
        assert_eq!(prune_folder_to(&conn, "busy", 2).unwrap(), 3);
        assert_eq!(get_recent(&conn, 50, Some("busy")).unwrap().len(), 2);
        let quiet_rows = get_recent(&conn, 50, Some("quiet")).unwrap();
        assert_eq!(quiet_rows.len(), 1);
        assert_eq!(quiet_rows[0].relative_path, "quiet.txt");
    }

    #[test]
    fn get_recent_respects_limit() {
        let conn = fresh_db();
        for i in 0..5 {
            create(
                &conn,
                &ev(&format!("f{i}.txt"), FileEventType::Created),
                100 + i,
            )
            .unwrap();
        }
        assert_eq!(get_recent(&conn, 3, None).unwrap().len(), 3);
    }

    #[test]
    fn get_recent_reads_one_folder_past_newer_rows_of_another() {
        let conn = fresh_db();
        let mut quiet = ev("quiet.txt", FileEventType::Created);
        quiet.sync_folder = "quiet".to_owned();
        create(&conn, &quiet, 100).unwrap();
        for i in 0..5 {
            let mut busy = ev(&format!("busy{i}.txt"), FileEventType::Created);
            busy.sync_folder = "busy".to_owned();
            create(&conn, &busy, 200 + i).unwrap();
        }
        let rows = get_recent(&conn, 1, Some("quiet")).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path, "quiet.txt");
        let busy = get_recent(&conn, 50, Some("busy")).unwrap();
        assert_eq!(busy.len(), 5);
        assert!(busy.iter().all(|r| r.sync_folder == "busy"));
        assert_eq!(get_recent(&conn, 50, None).unwrap().len(), 6);
    }

    #[test]
    fn delete_all_empties_the_ring() {
        let conn = fresh_db();
        create(&conn, &ev("a.txt", FileEventType::Created), 100).unwrap();
        delete_all(&conn).unwrap();
        assert!(get_recent(&conn, 50, None).unwrap().is_empty());
    }

    #[test]
    fn delete_by_folder_scopes() {
        let conn = fresh_db();
        let mut a = ev("a.txt", FileEventType::Created);
        a.sync_folder = "keep".to_owned();
        let mut b = ev("b.txt", FileEventType::Created);
        b.sync_folder = "drop".to_owned();
        create(&conn, &a, 100).unwrap();
        create(&conn, &b, 200).unwrap();
        delete_by_folder(&conn, "drop").unwrap();
        let rows = get_recent(&conn, 50, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].sync_folder, "keep");
    }

    #[test]
    fn a_corrupt_event_type_drops_its_row_not_the_feed() {
        let conn = fresh_db();
        create(&conn, &ev("good.txt", FileEventType::Created), 100).unwrap();
        conn.execute(
            "INSERT INTO file_events (event_id, relative_path, old_path, sync_folder, \
             event_type, file_size, is_directory, from_device, created_at) \
             VALUES ('bad', 'bad.txt', '', 'main', 'uploaded', 1, 0, '', 200)",
            [],
        )
        .unwrap();
        let rows = get_recent(&conn, 50, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path, "good.txt");
    }

    #[test]
    fn is_directory_round_trips() {
        let conn = fresh_db();
        let mut d = ev("subdir", FileEventType::Created);
        d.is_directory = true;
        create(&conn, &d, 100).unwrap();
        assert!(get_recent(&conn, 1, None).unwrap()[0].is_directory);
    }
}
