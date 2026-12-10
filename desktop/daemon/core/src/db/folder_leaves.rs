//! The folders removed here whose leave the relay has not taken yet
//! (`DELETE /api/v1/folders/{id}/subscription`). A remove records its leave
//! with the purge of the folder's rows, and
//! [`crate::sync::SyncEngine::deliver_leaves`] delivers it later. Each leave
//! names the account recorded at its remove and is never sent as another.

use rusqlite::Connection;

use super::{DbError, account_owner};

/// A leave waiting for the relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLeave {
    /// The folder removed.
    pub folder_id: String,
    /// When it was removed (unix-nanos); [`forget`] matches on it.
    pub left_at: i64,
}

/// Record that `folder_id` was removed at `now` (unix-nanos) under
/// `account_id` (empty when no account is recorded), replacing any leave it
/// still holds.
pub fn record(
    conn: &Connection,
    folder_id: &str,
    account_id: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO folder_leaves (sync_folder, account_id, left_at) VALUES (?1, ?2, ?3) \
         ON CONFLICT(sync_folder) DO UPDATE SET account_id = excluded.account_id, \
         left_at = excluded.left_at",
        rusqlite::params![folder_id, account_id, now],
    )?;
    Ok(())
}

/// Forget `leave`: the relay took it, or refused it for good. A newer leave
/// of the same folder stays.
pub fn forget(conn: &Connection, leave: &PendingLeave) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM folder_leaves WHERE sync_folder = ?1 AND left_at = ?2",
        rusqlite::params![leave.folder_id, leave.left_at],
    )?;
    Ok(())
}

/// Cancel the leave `folder_id` holds, if any: the folder is configured
/// again. Answers whether it held one.
pub fn cancel(conn: &Connection, folder_id: &str) -> Result<bool, DbError> {
    let cancelled = conn.execute(
        "DELETE FROM folder_leaves WHERE sync_folder = ?1",
        [folder_id],
    )?;
    Ok(cancelled > 0)
}

/// Forget every leave: the database starts clean for another account.
pub fn clear(conn: &Connection) -> Result<(), DbError> {
    conn.execute("DELETE FROM folder_leaves", [])?;
    Ok(())
}

/// The leaves to deliver, oldest first, in one transaction: those that name
/// the recorded owner account, or no account. A leave that names another
/// account is dropped.
pub fn due(conn: &Connection) -> Result<Vec<PendingLeave>, DbError> {
    let tx = conn.unchecked_transaction()?;
    let owner = account_owner::get(&tx)?.unwrap_or_default();
    tx.execute(
        "DELETE FROM folder_leaves WHERE account_id <> '' AND account_id <> ?1",
        [&owner],
    )?;
    let leaves = {
        let mut stmt = tx.prepare_cached(
            "SELECT sync_folder, left_at FROM folder_leaves ORDER BY left_at, sync_folder",
        )?;
        stmt.query_map([], |r| {
            Ok(PendingLeave {
                folder_id: r.get(0)?,
                left_at: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?
    };
    tx.commit()?;
    Ok(leaves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn
    }

    fn leave(folder_id: &str, left_at: i64) -> PendingLeave {
        PendingLeave {
            folder_id: folder_id.to_owned(),
            left_at,
        }
    }

    #[test]
    fn due_lists_the_owners_leaves_oldest_first() {
        let conn = db();
        account_owner::set(&conn, "acct", 1).unwrap();
        record(&conn, "b", "acct", 5).unwrap();
        record(&conn, "a", "acct", 9).unwrap();
        assert_eq!(due(&conn).unwrap(), vec![leave("b", 5), leave("a", 9)]);
    }

    #[test]
    fn due_drops_the_leaves_of_another_account() {
        let conn = db();
        account_owner::set(&conn, "new", 1).unwrap();
        record(&conn, "old-folder", "old", 5).unwrap();
        record(&conn, "new-folder", "new", 6).unwrap();
        assert_eq!(due(&conn).unwrap(), vec![leave("new-folder", 6)]);
        account_owner::set(&conn, "old", 2).unwrap();
        assert!(due(&conn).unwrap().is_empty(), "the dropped leave is gone");
    }

    #[test]
    fn due_keeps_a_leave_that_names_no_account() {
        let conn = db();
        record(&conn, "f", "", 5).unwrap();
        assert_eq!(due(&conn).unwrap(), vec![leave("f", 5)]);
        account_owner::set(&conn, "acct", 1).unwrap();
        assert_eq!(
            due(&conn).unwrap(),
            vec![leave("f", 5)],
            "an account adopted from a renewed session held it all along"
        );
    }

    #[test]
    fn due_drops_a_leave_of_an_account_when_none_is_recorded() {
        let conn = db();
        record(&conn, "f", "acct", 5).unwrap();
        assert!(due(&conn).unwrap().is_empty());
    }

    #[test]
    fn forgetting_an_older_leave_keeps_the_newer_one() {
        let conn = db();
        account_owner::set(&conn, "acct", 1).unwrap();
        record(&conn, "f", "acct", 5).unwrap();
        record(&conn, "f", "acct", 9).unwrap();
        forget(&conn, &leave("f", 5)).unwrap();
        assert_eq!(due(&conn).unwrap(), vec![leave("f", 9)]);
        forget(&conn, &leave("f", 9)).unwrap();
        assert!(due(&conn).unwrap().is_empty());
    }

    #[test]
    fn cancel_answers_whether_a_leave_was_pending() {
        let conn = db();
        record(&conn, "f", "acct", 5).unwrap();
        assert!(cancel(&conn, "f").unwrap());
        assert!(!cancel(&conn, "f").unwrap());
    }

    #[test]
    fn clear_forgets_every_leave() {
        let conn = db();
        account_owner::set(&conn, "acct", 1).unwrap();
        record(&conn, "a", "acct", 5).unwrap();
        record(&conn, "b", "acct", 6).unwrap();
        clear(&conn).unwrap();
        assert!(due(&conn).unwrap().is_empty());
    }
}
