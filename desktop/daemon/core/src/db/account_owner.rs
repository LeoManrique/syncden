//! The relay account (`account_id`) whose sync state this database holds.
//! A sign-in into another account starts that state clean ([`crate::account`]);
//! signing out leaves the record for the next sign-in to compare with.

use rusqlite::{Connection, OptionalExtension};

use super::{DbError, folder_rows};

/// What a sign-in into an account finds this database holding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    /// The sync state is already this account's.
    Same,
    /// The database held no sync state and no account; it is now this account's.
    Recorded,
    /// The sync state is another account's, or no recorded account's: it must
    /// start clean before the account uses it. The record is left as it was.
    Other,
}

/// The account recorded as this database's owner, if any.
pub fn get(conn: &Connection) -> Result<Option<String>, DbError> {
    let owner = conn
        .query_row(
            "SELECT account_id FROM account_owner WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(owner)
}

/// Record `account_id` as this database's owner at `now` (unix-nanos).
pub fn set(conn: &Connection, account_id: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO account_owner (id, account_id, recorded_at) VALUES (1, ?1, ?2) \
         ON CONFLICT(id) DO UPDATE SET account_id = excluded.account_id, \
         recorded_at = excluded.recorded_at",
        rusqlite::params![account_id, now],
    )?;
    Ok(())
}

/// Record `account_id` as the owner when none is recorded, at `now`
/// (unix-nanos), and report whether it was recorded.
pub fn adopt(conn: &Connection, account_id: &str, now: i64) -> Result<bool, DbError> {
    let added = conn.execute(
        "INSERT INTO account_owner (id, account_id, recorded_at) VALUES (1, ?1, ?2) \
         ON CONFLICT(id) DO NOTHING",
        rusqlite::params![account_id, now],
    )?;
    Ok(added > 0)
}

/// Whether the database holds anything an account gave it: a folder's rows,
/// a settings document pulled from the relay, or a folder leave, which
/// belongs to the account whose copy of the folder it empties. A pending
/// settings edit is not one: no relay has seen it yet.
fn holds_account_state(conn: &Connection) -> Result<bool, DbError> {
    if folder_rows::any(conn)? {
        return Ok(true);
    }
    let held = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM settings) OR EXISTS (SELECT 1 FROM folder_leaves)",
        [],
        |r| r.get(0),
    )?;
    Ok(held)
}

/// Settle what a sign-in into `account_id` finds, in one transaction: the
/// same owner, or a first owner recorded now (no owner and no state), or a
/// state that must start clean ([`Ownership::Other`]).
pub fn claim(conn: &Connection, account_id: &str, now: i64) -> Result<Ownership, DbError> {
    let tx = conn.unchecked_transaction()?;
    let ownership = match get(&tx)? {
        Some(owner) if owner == account_id => Ownership::Same,
        Some(_) => Ownership::Other,
        None if holds_account_state(&tx)? => Ownership::Other,
        None => {
            set(&tx, account_id, now)?;
            Ownership::Recorded
        }
    };
    tx.commit()?;
    Ok(ownership)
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

    fn seed_ledger_row(conn: &Connection) {
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
             VALUES ('id', 'a.txt', 'docs')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn a_first_claim_with_no_state_records_the_account() {
        let conn = fresh_db();
        assert_eq!(claim(&conn, "acct", 1).unwrap(), Ownership::Recorded);
        assert_eq!(get(&conn).unwrap().as_deref(), Some("acct"));
    }

    #[test]
    fn a_renewed_account_is_adopted_by_a_database_with_no_owner() {
        let conn = fresh_db();
        seed_ledger_row(&conn);
        assert!(adopt(&conn, "acct", 1).unwrap());
        assert_eq!(claim(&conn, "acct", 2).unwrap(), Ownership::Same);
    }

    #[test]
    fn a_renewed_account_leaves_a_recorded_owner_as_it_is() {
        let conn = fresh_db();
        set(&conn, "old", 1).unwrap();
        assert!(!adopt(&conn, "new", 2).unwrap());
        assert_eq!(get(&conn).unwrap().as_deref(), Some("old"));
    }

    #[test]
    fn a_claim_by_the_recorded_account_is_the_same() {
        let conn = fresh_db();
        set(&conn, "acct", 1).unwrap();
        seed_ledger_row(&conn);
        assert_eq!(claim(&conn, "acct", 2).unwrap(), Ownership::Same);
    }

    #[test]
    fn a_claim_by_another_account_keeps_the_recorded_one() {
        let conn = fresh_db();
        set(&conn, "old", 1).unwrap();
        assert_eq!(claim(&conn, "new", 2).unwrap(), Ownership::Other);
        assert_eq!(get(&conn).unwrap().as_deref(), Some("old"));
    }

    #[test]
    fn a_claim_over_a_ledger_no_account_recorded_is_another_accounts() {
        let conn = fresh_db();
        seed_ledger_row(&conn);
        assert_eq!(claim(&conn, "acct", 1).unwrap(), Ownership::Other);
        assert_eq!(get(&conn).unwrap(), None, "nothing recorded yet");
    }

    #[test]
    fn a_claim_over_a_pulled_settings_document_is_another_accounts() {
        let conn = fresh_db();
        crate::db::settings::upsert_scope(&conn, "user", 3, "{}", 1).unwrap();
        assert_eq!(claim(&conn, "acct", 1).unwrap(), Ownership::Other);
    }

    #[test]
    fn a_claim_over_a_pending_folder_leave_is_another_accounts() {
        let conn = fresh_db();
        crate::db::folder_leaves::record(&conn, "docs", "", 1).unwrap();
        assert_eq!(claim(&conn, "acct", 2).unwrap(), Ownership::Other);
    }

    #[test]
    fn a_claim_over_a_pending_settings_edit_alone_records_the_account() {
        let conn = fresh_db();
        crate::db::settings::insert_pending_op(&conn, "user", "add", "*.log", 1).unwrap();
        assert_eq!(claim(&conn, "acct", 1).unwrap(), Ownership::Recorded);
    }

    #[test]
    fn recording_another_account_replaces_the_owner() {
        let conn = fresh_db();
        set(&conn, "old", 1).unwrap();
        set(&conn, "new", 2).unwrap();
        assert_eq!(get(&conn).unwrap().as_deref(), Some("new"));
    }
}
