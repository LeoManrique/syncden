//! A folder's rows across every table keyed by it: its ledger, its replaced
//! files, its first reconcile, its Activity feed and its last change. Removing
//! a folder deletes them, and boot prunes those of folders the config no longer
//! lists. A folder's pending leave and relay generation outlive its rows.

use std::collections::BTreeSet;

use rusqlite::Connection;

use super::{
    DbError, file_events, folder_changes, reconciled_folders, replaced_identities, tracked_files,
};

/// Every folder id any folder-keyed table holds a row of.
pub fn folder_ids(conn: &Connection) -> Result<BTreeSet<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT sync_folder FROM tracked_files \
         UNION SELECT sync_folder FROM replaced_identities \
         UNION SELECT sync_folder FROM reconciled_folders \
         UNION SELECT sync_folder FROM file_events \
         UNION SELECT sync_folder FROM folder_changes",
    )?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(ids)
}

/// Whether any folder-keyed table holds a row.
pub fn any(conn: &Connection) -> Result<bool, DbError> {
    let found = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM tracked_files) \
             OR EXISTS (SELECT 1 FROM replaced_identities) \
             OR EXISTS (SELECT 1 FROM reconciled_folders) \
             OR EXISTS (SELECT 1 FROM file_events) \
             OR EXISTS (SELECT 1 FROM folder_changes)",
        [],
        |r| r.get(0),
    )?;
    Ok(found)
}

/// Delete the rows of every folder not in `keep`, in one transaction, and
/// return the ids pruned.
pub fn prune_except(conn: &Connection, keep: &[String]) -> Result<Vec<String>, DbError> {
    let tx = conn.unchecked_transaction()?;
    let dropped = prune_rows(&tx, keep)?;
    tx.commit()?;
    Ok(dropped)
}

/// The deletes of [`prune_except`], on the caller's transaction: the rows of
/// every folder not in `keep` (every folder when `keep` is empty), and the
/// ids pruned.
pub fn prune_rows(conn: &Connection, keep: &[String]) -> Result<Vec<String>, DbError> {
    let dropped: Vec<String> = folder_ids(conn)?
        .into_iter()
        .filter(|id| !keep.contains(id))
        .collect();
    for folder_id in &dropped {
        delete_rows(conn, folder_id)?;
    }
    Ok(dropped)
}

/// Delete every row of `folder_id`, on the caller's transaction, so a failure
/// leaves the folder whole rather than half purged.
pub fn delete_rows(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    tracked_files::delete_by_folder(conn, folder_id)?;
    replaced_identities::delete_by_folder(conn, folder_id)?;
    reconciled_folders::forget(conn, folder_id)?;
    folder_changes::forget(conn, folder_id)?;
    file_events::delete_by_folder(conn, folder_id)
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

    /// One row of `folder_id` in each folder-keyed table.
    fn seed(conn: &Connection, folder_id: &str) {
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
             VALUES ('id-' || ?1, 'a.txt', ?1)",
            [folder_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, relative_path, carrier_identity) \
             VALUES (?1, 'old-' || ?1, 'a.txt', 'id-' || ?1)",
            [folder_id],
        )
        .unwrap();
        reconciled_folders::mark(conn, folder_id, 1).unwrap();
        conn.execute(
            "INSERT INTO file_events (event_id, relative_path, sync_folder) \
             VALUES ('ev-' || ?1, 'a.txt', ?1)",
            [folder_id],
        )
        .unwrap();
        folder_changes::note(conn, folder_id, 1).unwrap();
    }

    /// How many rows `folder_id` has in `table`.
    fn rows_in(conn: &Connection, table: &str, folder_id: &str) -> i64 {
        conn.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE sync_folder = ?1"),
            [folder_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Whether `folder_id` has a row in any folder-keyed table.
    fn has_rows(conn: &Connection, folder_id: &str) -> bool {
        [
            "tracked_files",
            "replaced_identities",
            "reconciled_folders",
            "file_events",
            "folder_changes",
        ]
        .iter()
        .any(|table| rows_in(conn, table, folder_id) > 0)
    }

    #[test]
    fn folder_ids_lists_a_folder_found_in_any_table() {
        let conn = fresh_db();
        seed(&conn, "a");
        reconciled_folders::mark(&conn, "only-reconciled", 1).unwrap();
        let ids = folder_ids(&conn).unwrap();
        assert_eq!(
            ids,
            BTreeSet::from(["a".to_owned(), "only-reconciled".to_owned()])
        );
    }

    #[test]
    fn delete_removes_every_row_of_the_folder() {
        let conn = fresh_db();
        seed(&conn, "gone");
        delete_rows(&conn, "gone").unwrap();
        assert!(!has_rows(&conn, "gone"));
    }

    #[test]
    fn delete_leaves_the_other_folders_untouched() {
        let conn = fresh_db();
        seed(&conn, "gone");
        seed(&conn, "kept");
        delete_rows(&conn, "gone").unwrap();
        assert_eq!(rows_in(&conn, "tracked_files", "kept"), 1);
        assert_eq!(rows_in(&conn, "replaced_identities", "kept"), 1);
        assert_eq!(rows_in(&conn, "reconciled_folders", "kept"), 1);
        assert_eq!(rows_in(&conn, "file_events", "kept"), 1);
        assert_eq!(rows_in(&conn, "folder_changes", "kept"), 1);
    }

    #[test]
    fn prune_except_deletes_a_folder_not_kept() {
        let conn = fresh_db();
        seed(&conn, "dropped");
        seed(&conn, "kept");
        prune_except(&conn, &["kept".to_owned()]).unwrap();
        assert!(!has_rows(&conn, "dropped"));
    }

    #[test]
    fn prune_except_keeps_a_listed_folder() {
        let conn = fresh_db();
        seed(&conn, "dropped");
        seed(&conn, "kept");
        prune_except(&conn, &["kept".to_owned()]).unwrap();
        assert_eq!(rows_in(&conn, "tracked_files", "kept"), 1);
        assert_eq!(rows_in(&conn, "replaced_identities", "kept"), 1);
        assert_eq!(rows_in(&conn, "reconciled_folders", "kept"), 1);
        assert_eq!(rows_in(&conn, "file_events", "kept"), 1);
        assert_eq!(rows_in(&conn, "folder_changes", "kept"), 1);
    }

    #[test]
    fn prune_except_returns_the_folders_it_pruned() {
        let conn = fresh_db();
        seed(&conn, "b-dropped");
        seed(&conn, "a-dropped");
        seed(&conn, "kept");
        let pruned = prune_except(&conn, &["kept".to_owned()]).unwrap();
        assert_eq!(pruned, vec!["a-dropped".to_owned(), "b-dropped".to_owned()]);
    }

    #[test]
    fn prune_except_with_every_folder_kept_prunes_nothing() {
        let conn = fresh_db();
        seed(&conn, "a");
        seed(&conn, "b");
        let pruned = prune_except(&conn, &["a".to_owned(), "b".to_owned()]).unwrap();
        assert!(pruned.is_empty());
        assert!(has_rows(&conn, "a") && has_rows(&conn, "b"));
    }

    #[test]
    fn any_finds_a_folder_in_any_table() {
        let conn = fresh_db();
        assert!(!any(&conn).unwrap());
        folder_changes::note(&conn, "only-changed", 1).unwrap();
        assert!(any(&conn).unwrap());
    }

    #[test]
    fn prune_except_with_nothing_kept_prunes_every_folder() {
        let conn = fresh_db();
        seed(&conn, "a");
        seed(&conn, "b");
        prune_except(&conn, &[]).unwrap();
        assert!(folder_ids(&conn).unwrap().is_empty());
    }
}
