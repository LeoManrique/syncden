//! When each folder last changed: the newest Activity event recorded for it
//! ([`crate::db::DbHandle::record_event`]). It lives apart from the
//! `file_events` ring, so clearing or pruning the feed keeps it.

use rusqlite::Connection;

use super::DbError;

/// Note a change to `folder_id` at `at` (unix-nanos). A folder keeps its
/// newest change, so a batch stamped earlier never moves it back.
pub fn note(conn: &Connection, folder_id: &str, at: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO folder_changes (sync_folder, last_changed_at) VALUES (?1, ?2) \
         ON CONFLICT(sync_folder) DO UPDATE \
         SET last_changed_at = MAX(last_changed_at, excluded.last_changed_at)",
        rusqlite::params![folder_id, at],
    )?;
    Ok(())
}

/// When `folder` last changed, or any folder when `None`; `0` when none has.
pub fn last_changed_at(conn: &Connection, folder: Option<&str>) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(last_changed_at), 0) FROM folder_changes \
         WHERE (?1 IS NULL OR sync_folder = ?1)",
        [folder],
        |r| r.get(0),
    )?)
}

/// Forget when `folder_id` last changed: it is being removed.
pub fn forget(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM folder_changes WHERE sync_folder = ?1",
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

    #[test]
    fn a_folder_with_no_change_reads_zero() {
        let conn = fresh_db();
        assert_eq!(last_changed_at(&conn, Some("f")).unwrap(), 0);
        assert_eq!(last_changed_at(&conn, None).unwrap(), 0);
    }

    #[test]
    fn a_later_change_moves_the_folder_forward() {
        let conn = fresh_db();
        note(&conn, "f", 100).unwrap();
        note(&conn, "f", 300).unwrap();
        assert_eq!(last_changed_at(&conn, Some("f")).unwrap(), 300);
    }

    #[test]
    fn an_earlier_stamp_never_moves_the_folder_back() {
        let conn = fresh_db();
        note(&conn, "f", 300).unwrap();
        note(&conn, "f", 100).unwrap();
        assert_eq!(last_changed_at(&conn, Some("f")).unwrap(), 300);
    }

    #[test]
    fn each_folder_keeps_its_own_change() {
        let conn = fresh_db();
        note(&conn, "f", 100).unwrap();
        note(&conn, "g", 300).unwrap();
        assert_eq!(last_changed_at(&conn, Some("f")).unwrap(), 100);
        assert_eq!(last_changed_at(&conn, None).unwrap(), 300, "any folder");
    }

    #[test]
    fn a_forgotten_folder_reads_zero() {
        let conn = fresh_db();
        note(&conn, "f", 100).unwrap();
        note(&conn, "g", 300).unwrap();
        forget(&conn, "f").unwrap();
        assert_eq!(last_changed_at(&conn, Some("f")).unwrap(), 0);
        assert_eq!(last_changed_at(&conn, Some("g")).unwrap(), 300);
    }

    /// A database from before v12 dates each folder by its newest Activity
    /// event, or by its newest synced file when the feed holds none of it.
    #[test]
    fn an_upgraded_folder_starts_at_its_newest_change_on_record() {
        let conn = fresh_db();
        conn.execute_batch(
            "INSERT INTO file_events (sync_folder, created_at) VALUES ('f', 100), ('f', 300); \
             INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, status, updated_at) \
               VALUES ('a', 'a.txt', 'f', 'synced', 500), ('b', 'b.txt', 'g', 'synced', 250), \
                      ('c', 'c.txt', 'g', 'pending', 900); \
             INSERT INTO tracked_files \
               (file_identity_id, relative_path, sync_folder, status, updated_at, is_directory) \
               VALUES ('d', 'docs', 'g', 'synced', 800, 1); \
             DELETE FROM folder_changes; \
             PRAGMA user_version = 11;",
        )
        .unwrap();
        schema::migrate(&conn).unwrap();
        assert_eq!(
            last_changed_at(&conn, Some("f")).unwrap(),
            300,
            "the feed dates the folder, not a later write such as a retry's"
        );
        assert_eq!(
            last_changed_at(&conn, Some("g")).unwrap(),
            250,
            "a pending file or a directory is not a change on record"
        );
    }
}
