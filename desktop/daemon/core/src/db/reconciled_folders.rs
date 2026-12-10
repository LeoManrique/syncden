//! The folders past their first reconcile. A folder's uploads wait until it has
//! a row here, so the first reconcile can adopt files the relay already holds.
//! Adding or removing a folder clears its row.

use std::collections::HashSet;

use rusqlite::Connection;

use super::DbError;

/// Every folder past its first reconcile.
pub fn all(conn: &Connection) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT sync_folder FROM reconciled_folders")?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<HashSet<_>, _>>()?;
    Ok(rows)
}

/// Whether `folder_id` is past its first reconcile.
pub fn is_marked(conn: &Connection, folder_id: &str) -> Result<bool, DbError> {
    let marked = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM reconciled_folders WHERE sync_folder = ?1)",
        [folder_id],
        |r| r.get(0),
    )?;
    Ok(marked)
}

/// Mark `folder_id` past its first reconcile at `now` (unix-nanos). A folder
/// already marked keeps its first mark.
pub fn mark(conn: &Connection, folder_id: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO reconciled_folders (sync_folder, reconciled_at) VALUES (?1, ?2)",
        rusqlite::params![folder_id, now],
    )?;
    Ok(())
}

/// Forget that `folder_id` was reconciled: it is being added, or removed.
pub fn forget(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM reconciled_folders WHERE sync_folder = ?1",
        [folder_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn
    }

    fn reconciled_at(conn: &Connection, folder_id: &str) -> i64 {
        conn.query_row(
            "SELECT reconciled_at FROM reconciled_folders WHERE sync_folder = ?1",
            [folder_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_folder_keeps_its_first_mark() {
        let conn = db();
        mark(&conn, "f", 5).unwrap();
        mark(&conn, "f", 9).unwrap();
        assert_eq!(all(&conn).unwrap(), HashSet::from(["f".to_owned()]));
        assert_eq!(reconciled_at(&conn, "f"), 5, "a later pass leaves the mark");
    }

    #[test]
    fn a_forgotten_folder_waits_again() {
        let conn = db();
        mark(&conn, "f", 5).unwrap();
        mark(&conn, "g", 5).unwrap();
        forget(&conn, "f").unwrap();
        assert_eq!(all(&conn).unwrap(), HashSet::from(["g".to_owned()]));
        assert!(!is_marked(&conn, "f").unwrap());
        assert!(is_marked(&conn, "g").unwrap());
        mark(&conn, "f", 9).unwrap();
        assert_eq!(
            reconciled_at(&conn, "f"),
            9,
            "a folder added again is marked again"
        );
    }
}
