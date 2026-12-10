//! The relay generation of each folder this device last saw. The relay gives a
//! folder a new generation each time it empties it; a folder whose records
//! describe another generation is reset (`folder_ops::reset_folders`).
//! The record outlives removing the folder.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension};

use super::{DbError, reconciled_folders};

/// What a relay generation means for a folder's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationCheck {
    /// The records were made against this generation (or, for a folder that
    /// never recorded one, are about to be: it is recorded now).
    Current,
    /// The records describe another generation: the folder must be reset.
    Changed {
        /// The generation recorded, if any.
        held: Option<i64>,
    },
}

/// The generation recorded for `folder_id`, if any.
pub fn get(conn: &Connection, folder_id: &str) -> Result<Option<i64>, DbError> {
    let generation = conn
        .query_row(
            "SELECT generation FROM folder_generations WHERE sync_folder = ?1",
            [folder_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(generation)
}

/// Every recorded generation, by folder.
pub fn all(conn: &Connection) -> Result<HashMap<String, i64>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT sync_folder, generation FROM folder_generations")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<HashMap<_, _>, _>>()?;
    Ok(rows)
}

/// Record `generation` as the one `folder_id`'s records describe.
pub fn set(conn: &Connection, folder_id: &str, generation: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO folder_generations (sync_folder, generation) VALUES (?1, ?2) \
         ON CONFLICT(sync_folder) DO UPDATE SET generation = excluded.generation",
        rusqlite::params![folder_id, generation],
    )?;
    Ok(())
}

/// Forget every recorded generation: the database starts clean for another
/// account.
pub fn clear(conn: &Connection) -> Result<(), DbError> {
    conn.execute("DELETE FROM folder_generations", [])?;
    Ok(())
}

/// Settle the relay's `generation` of `folder_id` against the recorded one, in
/// one transaction. A folder with none recorded takes the relay's when it was
/// never emptied (`0`) or has no first reconcile yet; otherwise it must reset.
pub fn settle(
    conn: &Connection,
    folder_id: &str,
    generation: i64,
) -> Result<GenerationCheck, DbError> {
    let tx = conn.unchecked_transaction()?;
    let check = match get(&tx, folder_id)? {
        Some(held) if held == generation => GenerationCheck::Current,
        Some(held) => GenerationCheck::Changed { held: Some(held) },
        None if generation == 0 || !reconciled_folders::is_marked(&tx, folder_id)? => {
            set(&tx, folder_id, generation)?;
            GenerationCheck::Current
        }
        None => GenerationCheck::Changed { held: None },
    };
    tx.commit()?;
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn the_recorded_generation_is_current() {
        let conn = db();
        set(&conn, "f", 4).unwrap();
        assert_eq!(settle(&conn, "f", 4).unwrap(), GenerationCheck::Current);
    }

    #[test]
    fn another_generation_changes_the_folder() {
        let conn = db();
        set(&conn, "f", 4).unwrap();
        assert_eq!(
            settle(&conn, "f", 9).unwrap(),
            GenerationCheck::Changed { held: Some(4) }
        );
        assert_eq!(get(&conn, "f").unwrap(), Some(4), "the reset records it");
    }

    #[test]
    fn a_folder_with_no_generation_takes_one_never_emptied() {
        let conn = db();
        reconciled_folders::mark(&conn, "f", 1).unwrap();
        assert_eq!(settle(&conn, "f", 0).unwrap(), GenerationCheck::Current);
        assert_eq!(get(&conn, "f").unwrap(), Some(0));
    }

    #[test]
    fn a_folder_with_no_generation_and_no_first_reconcile_takes_the_relays() {
        let conn = db();
        assert_eq!(settle(&conn, "f", 7).unwrap(), GenerationCheck::Current);
        assert_eq!(get(&conn, "f").unwrap(), Some(7));
    }

    #[test]
    fn a_reconciled_folder_with_no_generation_changes_once_emptied() {
        let conn = db();
        reconciled_folders::mark(&conn, "f", 1).unwrap();
        assert_eq!(
            settle(&conn, "f", 7).unwrap(),
            GenerationCheck::Changed { held: None }
        );
        assert_eq!(get(&conn, "f").unwrap(), None);
    }

    #[test]
    fn all_and_clear_cover_every_folder() {
        let conn = db();
        set(&conn, "a", 1).unwrap();
        set(&conn, "b", 2).unwrap();
        assert_eq!(
            all(&conn).unwrap(),
            HashMap::from([("a".to_owned(), 1), ("b".to_owned(), 2)])
        );
        clear(&conn).unwrap();
        assert!(all(&conn).unwrap().is_empty());
    }
}
