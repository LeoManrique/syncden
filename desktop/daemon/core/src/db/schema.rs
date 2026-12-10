//! The `SQLite` schema and its idempotent migration runner, gated by
//! `PRAGMA user_version`. The on-disk schema is internal: no external contract
//! depends on it.

use rusqlite::Connection;

use super::DbError;

/// The schema version this build understands. Bumping it means appending a new
/// migration step below and incrementing the gate.
const TARGET_USER_VERSION: i64 = 17;

/// Schema v1: the `tracked_files` table, the upload queue and the source of
/// `/api/files`. Timestamps are unix-nanos with `0` for unset. `remote_hash`
/// is the wire hash of the version this device holds (ciphertext when the
/// folder is encrypted), which the reconcile compares with the manifest.
const SCHEMA_V1: &str = "\
CREATE TABLE IF NOT EXISTS tracked_files (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    file_identity_id TEXT    NOT NULL,
    relative_path    TEXT    NOT NULL,
    sync_folder      TEXT    NOT NULL,
    old_path         TEXT    NOT NULL DEFAULT '',
    status           TEXT    NOT NULL DEFAULT 'synced',
    file_size        INTEGER NOT NULL DEFAULT 0,
    file_hash        TEXT    NOT NULL DEFAULT '',
    remote_hash      TEXT    NOT NULL DEFAULT '',
    last_modified    INTEGER NOT NULL DEFAULT 0,
    version          INTEGER NOT NULL DEFAULT 1,
    retry_count      INTEGER NOT NULL DEFAULT 0,
    next_retry_at    INTEGER NOT NULL DEFAULT 0,
    created_at       INTEGER NOT NULL DEFAULT 0,
    updated_at       INTEGER NOT NULL DEFAULT 0,
    UNIQUE (relative_path, sync_folder)
);
CREATE INDEX IF NOT EXISTS idx_tracked_files_identity
    ON tracked_files (file_identity_id);
CREATE INDEX IF NOT EXISTS idx_tracked_files_next_retry
    ON tracked_files (next_retry_at);
CREATE INDEX IF NOT EXISTS idx_tracked_files_status_updated
    ON tracked_files (status, updated_at);
";

/// Schema v2: the `file_events` audit ring behind `GET /api/events/recent`.
/// `created_at` is unix-nanos; `is_directory` is a 0/1 `INTEGER`.
const SCHEMA_V2: &str = "\
CREATE TABLE IF NOT EXISTS file_events (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id      TEXT    NOT NULL DEFAULT '',
    relative_path TEXT    NOT NULL DEFAULT '',
    old_path      TEXT    NOT NULL DEFAULT '',
    sync_folder   TEXT    NOT NULL DEFAULT '',
    event_type    TEXT    NOT NULL DEFAULT '',
    file_size     INTEGER NOT NULL DEFAULT 0,
    is_directory  INTEGER NOT NULL DEFAULT 0,
    from_device   TEXT    NOT NULL DEFAULT '',
    created_at    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_file_events_created
    ON file_events (created_at DESC, id DESC);
";

/// Schema v3: `tracked_files.is_directory`, a 0/1 `INTEGER` marking a row as a
/// directory, which carries no content. A bare `ADD COLUMN`, so the runner
/// guards it with [`column_exists`].
const SCHEMA_V3: &str = "\
ALTER TABLE tracked_files ADD COLUMN is_directory INTEGER NOT NULL DEFAULT 0;
";

/// Schema v4: the local settings mirror ([`super::settings`]). `settings` holds
/// the last pulled relay document per scope (`version` `0` for never fetched),
/// and `settings_pending_ops` the `id`-ordered log of unconfirmed local edits.
const SCHEMA_V4: &str = "\
CREATE TABLE IF NOT EXISTS settings (
    scope      TEXT    PRIMARY KEY,
    version    INTEGER NOT NULL DEFAULT 0,
    payload    TEXT    NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings_pending_ops (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    scope      TEXT    NOT NULL,
    op         TEXT    NOT NULL,
    pattern    TEXT    NOT NULL,
    created_at INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_settings_pending_ops_scope
    ON settings_pending_ops (scope, id);
";

/// Schema v5: `tracked_files.remote_seq`, the relay's `change_seq` of the
/// version this row holds; the reconcile skips a manifest entry not newer than
/// it. `0` means no ordering known. Guarded with [`column_exists`].
const SCHEMA_V5: &str = "\
ALTER TABLE tracked_files ADD COLUMN remote_seq INTEGER NOT NULL DEFAULT 0;
";

/// Schema v6: `replaced_identities` ([`super::replaced_identities`]), the files
/// this device replaced by moving another file over them, each with the
/// ordering it held (`held_seq`), its path, and its carrier's identity.
const SCHEMA_V6: &str = "\
CREATE TABLE IF NOT EXISTS replaced_identities (
    sync_folder      TEXT    NOT NULL,
    file_identity_id TEXT    NOT NULL,
    held_seq         INTEGER NOT NULL DEFAULT 0,
    relative_path    TEXT    NOT NULL,
    carrier_identity TEXT    NOT NULL,
    created_at       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (sync_folder, file_identity_id)
);
CREATE INDEX IF NOT EXISTS idx_replaced_identities_carrier
    ON replaced_identities (sync_folder, carrier_identity);
";

/// Schema v7: `tracked_files.remote_content_seq` and
/// `replaced_identities.held_content_seq`, the relay's `content_seq` of the
/// content held (`0` for none), which a rename does not move. Both start at
/// the row's existing ordering. Each is guarded with [`column_exists`].
const SCHEMA_V7_CONTENT_SEQ: &str = "\
ALTER TABLE tracked_files ADD COLUMN remote_content_seq INTEGER NOT NULL DEFAULT 0;
UPDATE tracked_files SET remote_content_seq = remote_seq;
";
const SCHEMA_V7_HELD_CONTENT_SEQ: &str = "\
ALTER TABLE replaced_identities ADD COLUMN held_content_seq INTEGER NOT NULL DEFAULT 0;
UPDATE replaced_identities SET held_content_seq = held_seq;
";

/// Schema v8: `tracked_files.fs_id` and `fs_birth`, the filesystem identity of
/// the node a row tracks ([`crate::scan::file_id`]), `NULL` until recorded.
/// The index is not unique: a reused inode can briefly name two rows.
const SCHEMA_V8_FS_ID: &str = "\
ALTER TABLE tracked_files ADD COLUMN fs_id BLOB;
ALTER TABLE tracked_files ADD COLUMN fs_birth INTEGER;
";
const SCHEMA_V8_FS_ID_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS idx_tracked_files_fs_id
    ON tracked_files (sync_folder, fs_id) WHERE fs_id IS NOT NULL;
";

/// Schema v9: `tracked_files.sent_to_relay`, whether the relay may hold this
/// row's identity. Existing rows are marked sent unless still `pending` at their
/// first version with no rename. Guarded with [`column_exists`].
const SCHEMA_V9_SENT_TO_RELAY: &str = "\
ALTER TABLE tracked_files ADD COLUMN sent_to_relay INTEGER NOT NULL DEFAULT 0;
UPDATE tracked_files SET sent_to_relay = 1
 WHERE NOT (status = 'pending' AND version <= 1 AND old_path = '');
";

/// Schema v10: `reconciled_folders` ([`super::reconciled_folders`]).
/// `reconciled_at` is unix-nanos, `0` for a folder the upgrade marked; the
/// upgrade marks every folder holding a row the relay has seen.
const SCHEMA_V10_RECONCILED_FOLDERS: &str = "\
CREATE TABLE IF NOT EXISTS reconciled_folders (
    sync_folder   TEXT    PRIMARY KEY,
    reconciled_at INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO reconciled_folders (sync_folder)
    SELECT DISTINCT sync_folder FROM tracked_files
     WHERE sent_to_relay = 1 OR remote_seq > 0;
";

/// Schema v11: `tracked_files.stat_ctime` and `hashed_at` (unix-nanos, `0` for
/// unset), the stat a walk compares to skip rereading an unchanged file
/// ([`crate::scan::scanner`]). Guarded with [`column_exists`].
const SCHEMA_V11_HASHED_STAT: &str = "\
ALTER TABLE tracked_files ADD COLUMN stat_ctime INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tracked_files ADD COLUMN hashed_at INTEGER NOT NULL DEFAULT 0;
";

/// Schema v12: `folder_changes` ([`super::folder_changes`]), `last_changed_at`
/// in unix-nanos. The upgrade dates each folder by its newest Activity event,
/// else by its newest synced file.
const SCHEMA_V12_FOLDER_CHANGES: &str = "\
CREATE TABLE IF NOT EXISTS folder_changes (
    sync_folder     TEXT    PRIMARY KEY,
    last_changed_at INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO folder_changes (sync_folder, last_changed_at)
    SELECT sync_folder, MAX(created_at) FROM file_events GROUP BY sync_folder;
INSERT OR IGNORE INTO folder_changes (sync_folder, last_changed_at)
    SELECT sync_folder, MAX(updated_at) FROM tracked_files
     WHERE status = 'synced' AND is_directory = 0
     GROUP BY sync_folder;
";

/// Schema v13: `idx_file_events_folder`, one folder's `file_events` rows
/// newest first. It backs the per-folder retention prune and the
/// `?folder=` recent read.
const SCHEMA_V13_FILE_EVENTS_FOLDER_INDEX: &str = "\
CREATE INDEX IF NOT EXISTS idx_file_events_folder
    ON file_events (sync_folder, created_at DESC, id DESC);
";

/// Schema v14: `tracked_files.ignored_from`, the status an `ignored` row had
/// when ignored ([`super::tracked_files::mark_ignored`]), `''` otherwise.
/// Guarded with [`column_exists`].
const SCHEMA_V14_IGNORED_FROM: &str = "\
ALTER TABLE tracked_files ADD COLUMN ignored_from TEXT NOT NULL DEFAULT '';
";

/// Schema v15: `tracked_files.fail_reason` and `fail_detail`, a `FailReason`
/// wire literal and the truncated raw error, read only while the row is in
/// error. Guarded with [`column_exists`].
const SCHEMA_V15_FAIL_REASON: &str = "\
ALTER TABLE tracked_files ADD COLUMN fail_reason TEXT NOT NULL DEFAULT '';
ALTER TABLE tracked_files ADD COLUMN fail_detail TEXT NOT NULL DEFAULT '';
";

/// Schema v16: `account_owner` ([`super::account_owner`]), one row at most
/// (`id` is always `1`); `recorded_at` is unix-nanos.
const SCHEMA_V16_ACCOUNT_OWNER: &str = "\
CREATE TABLE IF NOT EXISTS account_owner (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    account_id  TEXT    NOT NULL,
    recorded_at INTEGER NOT NULL DEFAULT 0
);
";

/// Schema v17: `folder_leaves` ([`super::folder_leaves`], `left_at` in
/// unix-nanos) and `folder_generations` ([`super::folder_generations`]).
const SCHEMA_V17_FOLDER_LIFECYCLE: &str = "\
CREATE TABLE IF NOT EXISTS folder_leaves (
    sync_folder TEXT    PRIMARY KEY,
    account_id  TEXT    NOT NULL,
    left_at     INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS folder_generations (
    sync_folder TEXT    PRIMARY KEY,
    generation  INTEGER NOT NULL
);
";

/// Apply pending migrations idempotently, gated by `PRAGMA user_version`.
///
/// Below [`TARGET_USER_VERSION`], every step runs in one transaction and the
/// version is bumped. Each step is idempotent, so a re-run after a pragma reset
/// is a no-op.
pub fn migrate(conn: &Connection) -> Result<(), DbError> {
    let current: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|source| DbError::Migrate {
            source: Box::new(source),
        })?;

    if current >= TARGET_USER_VERSION {
        return Ok(());
    }

    let tx = conn.unchecked_transaction().map_err(wrap_migrate)?;
    // `IF NOT EXISTS` steps run every time; bare `ADD COLUMN` steps only when
    // their column is absent.
    tx.execute_batch(SCHEMA_V1).map_err(wrap_migrate)?;
    tx.execute_batch(SCHEMA_V2).map_err(wrap_migrate)?;
    if !column_exists(&tx, "tracked_files", "is_directory")? {
        tx.execute_batch(SCHEMA_V3).map_err(wrap_migrate)?;
    }
    tx.execute_batch(SCHEMA_V4).map_err(wrap_migrate)?;
    if !column_exists(&tx, "tracked_files", "remote_seq")? {
        tx.execute_batch(SCHEMA_V5).map_err(wrap_migrate)?;
    }
    tx.execute_batch(SCHEMA_V6).map_err(wrap_migrate)?;
    // v7's two halves are each guarded by their own column.
    if !column_exists(&tx, "tracked_files", "remote_content_seq")? {
        tx.execute_batch(SCHEMA_V7_CONTENT_SEQ)
            .map_err(wrap_migrate)?;
    }
    if !column_exists(&tx, "replaced_identities", "held_content_seq")? {
        tx.execute_batch(SCHEMA_V7_HELD_CONTENT_SEQ)
            .map_err(wrap_migrate)?;
    }
    // v8's columns are bare ADD COLUMNs, guarded by the first; its index is
    // `IF NOT EXISTS`.
    if !column_exists(&tx, "tracked_files", "fs_id")? {
        tx.execute_batch(SCHEMA_V8_FS_ID).map_err(wrap_migrate)?;
    }
    tx.execute_batch(SCHEMA_V8_FS_ID_INDEX)
        .map_err(wrap_migrate)?;
    if !column_exists(&tx, "tracked_files", "sent_to_relay")? {
        tx.execute_batch(SCHEMA_V9_SENT_TO_RELAY)
            .map_err(wrap_migrate)?;
    }
    // v10 is `CREATE TABLE IF NOT EXISTS` and an `INSERT OR IGNORE`, so a
    // re-run only marks folders the relay has already seen rows of.
    tx.execute_batch(SCHEMA_V10_RECONCILED_FOLDERS)
        .map_err(wrap_migrate)?;
    // v11's columns are bare ADD COLUMNs, guarded by the second.
    if !column_exists(&tx, "tracked_files", "hashed_at")? {
        tx.execute_batch(SCHEMA_V11_HASHED_STAT)
            .map_err(wrap_migrate)?;
    }
    // v12 is `CREATE TABLE IF NOT EXISTS` and an `INSERT OR IGNORE`, so a
    // re-run only dates folders that have no row yet.
    tx.execute_batch(SCHEMA_V12_FOLDER_CHANGES)
        .map_err(wrap_migrate)?;
    // v13 is `CREATE INDEX IF NOT EXISTS`, self-idempotent.
    tx.execute_batch(SCHEMA_V13_FILE_EVENTS_FOLDER_INDEX)
        .map_err(wrap_migrate)?;
    if !column_exists(&tx, "tracked_files", "ignored_from")? {
        tx.execute_batch(SCHEMA_V14_IGNORED_FROM)
            .map_err(wrap_migrate)?;
    }
    // v15's columns are bare ADD COLUMNs, guarded by the first.
    if !column_exists(&tx, "tracked_files", "fail_reason")? {
        tx.execute_batch(SCHEMA_V15_FAIL_REASON)
            .map_err(wrap_migrate)?;
    }
    // v16 is `CREATE TABLE IF NOT EXISTS`, self-idempotent.
    tx.execute_batch(SCHEMA_V16_ACCOUNT_OWNER)
        .map_err(wrap_migrate)?;
    // v17 is `CREATE TABLE IF NOT EXISTS`, self-idempotent.
    tx.execute_batch(SCHEMA_V17_FOLDER_LIFECYCLE)
        .map_err(wrap_migrate)?;
    // `PRAGMA user_version = ?` does not accept a bound parameter, so format the
    // trusted integer constant directly.
    tx.execute_batch(&format!("PRAGMA user_version = {TARGET_USER_VERSION}"))
        .map_err(wrap_migrate)?;
    tx.commit().map_err(wrap_migrate)?;

    Ok(())
}

/// Whether `table` already has a column named `column`, which keeps the bare
/// `ADD COLUMN` steps idempotent.
fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, DbError> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(wrap_migrate)?;
    let found = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(wrap_migrate)?
        .filter_map(Result::ok)
        .any(|name| name == column);
    Ok(found)
}

/// Wrap a `rusqlite` error raised during migration into the typed boundary
/// error.
fn wrap_migrate(source: rusqlite::Error) -> DbError {
    DbError::Migrate {
        source: Box::new(source),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_is_idempotent_and_sets_user_version() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        // Re-running is a clean no-op.
        migrate(&conn).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, TARGET_USER_VERSION);
    }

    #[test]
    fn fresh_db_has_is_directory_column() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        // A dir row (is_directory=1, empty hash, zero size) inserts cleanly.
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, is_directory) \
             VALUES ('dir-1', 'notes', 'main', 1)",
            [],
        )
        .unwrap();
        let is_dir: i64 = conn
            .query_row(
                "SELECT is_directory FROM tracked_files WHERE relative_path = 'notes'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(is_dir, 1);
    }

    #[test]
    fn v2_db_upgrades_to_v3_adding_is_directory() {
        let conn = Connection::open_in_memory().unwrap();
        // Simulate a v2 DB: v1 and v2 schema, stamped 2, no `is_directory`.
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute_batch(SCHEMA_V2).unwrap();
        conn.execute_batch("PRAGMA user_version = 2").unwrap();
        // The migrate runner must add the column and bump to the current target.
        migrate(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, TARGET_USER_VERSION);
        assert!(column_exists(&conn, "tracked_files", "is_directory").unwrap());
        // Idempotent: a second run (even after a pragma reset) does not double-ALTER.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn v4_db_upgrades_to_v5_adding_remote_seq() {
        let conn = Connection::open_in_memory().unwrap();
        // Simulate a v4 DB: v1 to v4 schema, stamped 4, no `remote_seq`.
        conn.execute_batch(SCHEMA_V1).unwrap();
        conn.execute_batch(SCHEMA_V2).unwrap();
        conn.execute_batch(SCHEMA_V3).unwrap();
        conn.execute_batch(SCHEMA_V4).unwrap();
        conn.execute_batch("PRAGMA user_version = 4").unwrap();
        assert!(!column_exists(&conn, "tracked_files", "remote_seq").unwrap());
        migrate(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, TARGET_USER_VERSION);
        assert!(column_exists(&conn, "tracked_files", "remote_seq").unwrap());
        // Every pre-existing row reads as "no ordering known".
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
             VALUES ('id-1', 'a.txt', 'main')",
            [],
        )
        .unwrap();
        let seq: i64 = conn
            .query_row(
                "SELECT remote_seq FROM tracked_files WHERE relative_path = 'a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seq, 0);
        // Idempotent: a re-run after a pragma reset does not double-ALTER.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn v5_db_upgrades_to_v6_adding_replaced_identities() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 5").unwrap();
        migrate(&conn).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, TARGET_USER_VERSION);
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, held_seq, relative_path, carrier_identity) \
             VALUES ('main', 'replaced', 4, 'draft.txt', 'moved')",
            [],
        )
        .unwrap();
        // Idempotent: a re-run after a pragma reset keeps the table and its rows.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM replaced_identities", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn v6_db_upgrades_to_v7_starting_content_seq_at_remote_seq() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [
            SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5, SCHEMA_V6,
        ] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 6").unwrap();
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, remote_seq) \
             VALUES ('id-1', 'a.txt', 'main', 9)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, held_seq, relative_path, carrier_identity) \
             VALUES ('main', 'replaced', 4, 'draft.txt', 'moved')",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();

        let content_seq: i64 = conn
            .query_row(
                "SELECT remote_content_seq FROM tracked_files WHERE relative_path = 'a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(content_seq, 9);
        let held: i64 = conn
            .query_row(
                "SELECT held_content_seq FROM replaced_identities WHERE file_identity_id = 'replaced'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(held, 4);
        // Idempotent: a re-run after a pragma reset does not double-ALTER.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn v7_db_upgrades_to_v8_with_no_file_ids_recorded() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [
            SCHEMA_V1,
            SCHEMA_V2,
            SCHEMA_V3,
            SCHEMA_V4,
            SCHEMA_V5,
            SCHEMA_V6,
            SCHEMA_V7_CONTENT_SEQ,
            SCHEMA_V7_HELD_CONTENT_SEQ,
        ] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 7").unwrap();
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
             VALUES ('id-1', 'a.txt', 'main')",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();

        let (fs_id, fs_birth): (Option<Vec<u8>>, Option<i64>) = conn
            .query_row(
                "SELECT fs_id, fs_birth FROM tracked_files WHERE relative_path = 'a.txt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((fs_id, fs_birth), (None, None));
        // Idempotent: a re-run after a pragma reset does not double-ALTER.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn v8_db_upgrades_to_v9_marking_every_row_but_an_unsent_create_sent() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [
            SCHEMA_V1,
            SCHEMA_V2,
            SCHEMA_V3,
            SCHEMA_V4,
            SCHEMA_V5,
            SCHEMA_V6,
            SCHEMA_V7_CONTENT_SEQ,
            SCHEMA_V7_HELD_CONTENT_SEQ,
            SCHEMA_V8_FS_ID,
            SCHEMA_V8_FS_ID_INDEX,
        ] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 8").unwrap();
        for (path, status, version, old_path) in [
            ("create.txt", "pending", 1, ""),
            ("edited.txt", "pending", 2, ""),
            ("moved.txt", "pending", 1, "was.txt"),
            ("synced.txt", "synced", 1, ""),
        ] {
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, status, version, old_path) \
                 VALUES (?1, ?1, 'main', ?2, ?3, ?4)",
                rusqlite::params![path, status, version, old_path],
            )
            .unwrap();
        }

        migrate(&conn).unwrap();

        let sent = |path: &str| -> i64 {
            conn.query_row(
                "SELECT sent_to_relay FROM tracked_files WHERE relative_path = ?1",
                [path],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(sent("create.txt"), 0);
        assert_eq!(sent("edited.txt"), 1);
        assert_eq!(sent("moved.txt"), 1);
        assert_eq!(sent("synced.txt"), 1);
        // Idempotent: a re-run after a pragma reset does not double-ALTER.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
    }

    #[test]
    fn v9_db_upgrades_to_v10_marking_every_folder_the_relay_has_seen_rows_of() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [
            SCHEMA_V1,
            SCHEMA_V2,
            SCHEMA_V3,
            SCHEMA_V4,
            SCHEMA_V5,
            SCHEMA_V6,
            SCHEMA_V7_CONTENT_SEQ,
            SCHEMA_V7_HELD_CONTENT_SEQ,
            SCHEMA_V8_FS_ID,
            SCHEMA_V8_FS_ID_INDEX,
            SCHEMA_V9_SENT_TO_RELAY,
        ] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 9").unwrap();
        for (path, folder, sent, remote_seq) in [
            ("sent.txt", "sent", 1, 0),
            ("held.txt", "held", 0, 7),
            ("create.txt", "fresh", 0, 0),
        ] {
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, status, sent_to_relay, remote_seq) \
                 VALUES (?1, ?1, ?2, 'pending', ?3, ?4)",
                rusqlite::params![path, folder, sent, remote_seq],
            )
            .unwrap();
        }

        migrate(&conn).unwrap();

        let marked = || -> Vec<(String, i64)> {
            let mut stmt = conn
                .prepare(
                    "SELECT sync_folder, reconciled_at FROM reconciled_folders ORDER BY sync_folder",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let expected = vec![("held".to_owned(), 0), ("sent".to_owned(), 0)];
        assert_eq!(
            marked(),
            expected,
            "a folder holding only an unsent create still waits for its first reconcile"
        );
        // Idempotent: a re-run after a pragma reset marks nothing twice.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(marked(), expected, "a re-run leaves the marks as they were");
    }

    /// Every row a v10 ledger holds comes out of the upgrade unread by any
    /// walk (`hashed_at` 0), so the first walk after it reads every file and
    /// records what the next walk compares with.
    #[test]
    fn v10_db_upgrades_to_v11_with_every_row_unread() {
        let conn = Connection::open_in_memory().unwrap();
        for step in [
            SCHEMA_V1,
            SCHEMA_V2,
            SCHEMA_V3,
            SCHEMA_V4,
            SCHEMA_V5,
            SCHEMA_V6,
            SCHEMA_V7_CONTENT_SEQ,
            SCHEMA_V7_HELD_CONTENT_SEQ,
            SCHEMA_V8_FS_ID,
            SCHEMA_V8_FS_ID_INDEX,
            SCHEMA_V9_SENT_TO_RELAY,
            SCHEMA_V10_RECONCILED_FOLDERS,
        ] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch("PRAGMA user_version = 10").unwrap();
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, file_hash, last_modified) \
             VALUES ('i', 'a.txt', 'f', 'h', 5)",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();
        let read = || -> (i64, i64) {
            conn.query_row(
                "SELECT stat_ctime, hashed_at FROM tracked_files WHERE relative_path = 'a.txt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(read(), (0, 0));
        // Idempotent: a re-run after a pragma reset adds no column twice.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(read(), (0, 0));
    }

    /// A v12 DB gains the per-folder `file_events` index, and the folder
    /// read uses it.
    #[test]
    fn v12_db_upgrades_to_v13_with_the_folder_index() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("DROP INDEX idx_file_events_folder; PRAGMA user_version = 12")
            .unwrap();

        migrate(&conn).unwrap();
        let plan: String = conn
            .query_row(
                &format!(
                    "EXPLAIN QUERY PLAN {}",
                    crate::db::file_events::RECENT_IN_FOLDER
                ),
                rusqlite::params![50, "f"],
                |r| r.get(3),
            )
            .unwrap();
        assert!(
            plan.contains("idx_file_events_folder"),
            "the folder read walks the index: {plan}"
        );
    }

    /// A row a v13 ledger holds as `ignored` comes out of the upgrade with no
    /// pre-ignore status, which un-ignore reads as a row ignored before it.
    #[test]
    fn v13_db_upgrades_to_v14_with_no_row_holding_a_pre_ignore_status() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch(
            "ALTER TABLE tracked_files DROP COLUMN ignored_from; PRAGMA user_version = 13",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, file_hash, last_modified, status) \
             VALUES ('i', 'a.log', 'f', 'h', 5, 'ignored')",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();
        let read = || -> String {
            conn.query_row(
                "SELECT ignored_from FROM tracked_files WHERE relative_path = 'a.log'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(read(), "");
        // Idempotent: a re-run after a pragma reset adds no column twice.
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(read(), "");
    }

    /// A v14 ledger gains the failure columns empty, on every row, and a re-run
    /// adds nothing twice.
    #[test]
    fn migration_v15_adds_the_reason_idempotently() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch(
            "ALTER TABLE tracked_files DROP COLUMN fail_reason; \
             ALTER TABLE tracked_files DROP COLUMN fail_detail; PRAGMA user_version = 14",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder, file_hash, last_modified, status) \
             VALUES ('i', 'big.iso', 'f', 'h', 5, 'error_upload')",
            [],
        )
        .unwrap();

        migrate(&conn).unwrap();
        let read = || -> (String, String) {
            conn.query_row(
                "SELECT fail_reason, fail_detail FROM tracked_files WHERE relative_path = 'big.iso'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(read(), (String::new(), String::new()));
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(read(), (String::new(), String::new()));
    }

    /// A v15 database gains the account owner table empty, and a re-run keeps
    /// the account it then records.
    #[test]
    fn migration_v16_adds_the_account_owner_idempotently() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("DROP TABLE account_owner; PRAGMA user_version = 15")
            .unwrap();

        migrate(&conn).unwrap();
        let count = || -> i64 {
            conn.query_row("SELECT COUNT(*) FROM account_owner", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(), 0);
        conn.execute(
            "INSERT INTO account_owner (id, account_id) VALUES (1, 'acct')",
            [],
        )
        .unwrap();
        conn.execute_batch("PRAGMA user_version = 0").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(count(), 1);
    }

    /// A v16 database gains the folder lifecycle tables empty, and a re-run
    /// keeps what they then hold.
    #[test]
    fn migration_v17_adds_the_folder_lifecycle_tables_idempotently() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch(
            "DROP TABLE folder_leaves; DROP TABLE folder_generations; PRAGMA user_version = 16",
        )
        .unwrap();

        migrate(&conn).unwrap();
        let count = |table: &str| -> i64 {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count("folder_leaves"), 0);
        assert_eq!(count("folder_generations"), 0);
        conn.execute_batch(
            "INSERT INTO folder_leaves (sync_folder, account_id, left_at) VALUES ('f', 'acct', 1);
             INSERT INTO folder_generations (sync_folder, generation) VALUES ('f', 7);
             PRAGMA user_version = 0",
        )
        .unwrap();
        migrate(&conn).unwrap();
        assert_eq!(count("folder_leaves"), 1);
        assert_eq!(count("folder_generations"), 1);
    }

    #[test]
    fn fresh_db_has_settings_tables() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        // A base scope row and an ordered pending op both insert cleanly.
        conn.execute(
            "INSERT INTO settings (scope, version, payload) VALUES ('user', 2, '{\"patterns\":[]}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO settings_pending_ops (scope, op, pattern) VALUES ('user', 'add', '*.log')",
            [],
        )
        .unwrap();
        let (version, op): (i64, String) = conn
            .query_row(
                "SELECT s.version, p.op FROM settings s, settings_pending_ops p \
                 WHERE s.scope = 'user' AND p.scope = 'user'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(version, 2);
        assert_eq!(op, "add");
    }

    #[test]
    fn tracked_files_table_exists_with_unique_constraint() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();

        conn.execute(
            "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
             VALUES ('id-1', 'a.txt', 'main')",
            [],
        )
        .unwrap();

        // The UNIQUE(relative_path, sync_folder) constraint rejects a duplicate.
        let err = conn
            .execute(
                "INSERT INTO tracked_files (file_identity_id, relative_path, sync_folder) \
                 VALUES ('id-2', 'a.txt', 'main')",
                [],
            )
            .unwrap_err();
        // Extended code 2067 == SQLITE_CONSTRAINT_UNIQUE.
        let is_unique_violation = matches!(
            &err,
            rusqlite::Error::SqliteFailure(e, _)
                if e.code == rusqlite::ErrorCode::ConstraintViolation && e.extended_code == 2067
        );
        assert!(
            is_unique_violation,
            "expected SQLITE_CONSTRAINT_UNIQUE, got {err:?}"
        );
    }
}
