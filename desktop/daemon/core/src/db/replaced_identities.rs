//! The files this device replaced by moving another file over them, kept until
//! the relay has retired them. Each entry rides on the moved file's next relay
//! write (its carrier), so the replace and the move land together; an entry
//! with no queued carrier is retired on its own as a delete ([`orphans`]).

use std::collections::HashSet;

use rusqlite::Connection;

use super::DbError;
use super::tracked_files::{RemoteVersion, folder_scope};

/// The most replaced files one relay write names (the relay's
/// `types.MaxReplacedIdentities`). The rest are retired on their own later.
pub const MAX_PER_WRITE: i64 = 64;

/// One replaced file as a carrier's relay write names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub file_identity_id: String,
    /// The content version this device held for it (the displaced row's
    /// `remote_content_seq`); the relay retires the file only while it still
    /// holds that content.
    pub held_content_seq: i64,
}

/// A replaced file whose carrier has no queued row left to name it. It is
/// retired as a delete, which names the ordering this device held for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanReplaced {
    pub sync_folder: String,
    pub file_identity_id: String,
    /// The ordering this device held for it (the displaced row's `remote_seq`).
    pub held_seq: i64,
    /// The content version this device held for it (the displaced row's
    /// `remote_content_seq`).
    pub held_content_seq: i64,
    /// The path the file had when it was replaced; the delete announce names it.
    pub relative_path: String,
}

/// What a carrier displaced from its destination path, as [`record`] needs it.
#[derive(Debug, Clone, Copy)]
pub struct Displaced<'a> {
    pub file_identity_id: &'a str,
    pub held_seq: i64,
    pub held_content_seq: i64,
    pub relative_path: &'a str,
    /// False for a row the relay never saw: nothing out there names it, so
    /// there is nothing to retire.
    pub reached_relay: bool,
}

/// Record, on the caller's transaction, that `carrier` displaced `displaced`
/// from its path: the displaced file is replaced unless the relay never saw it,
/// and every entry the displaced row carried moves to `carrier`.
pub fn record(
    conn: &Connection,
    folder_id: &str,
    carrier: &str,
    displaced: Displaced<'_>,
    now: i64,
) -> Result<(), DbError> {
    if displaced.file_identity_id == carrier {
        return Ok(());
    }
    conn.execute(
        "UPDATE replaced_identities SET carrier_identity = ?1 \
         WHERE sync_folder = ?2 AND carrier_identity = ?3",
        (carrier, folder_id, displaced.file_identity_id),
    )?;
    if displaced.reached_relay {
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, held_seq, held_content_seq, relative_path, \
              carrier_identity, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (sync_folder, file_identity_id) DO UPDATE SET \
             held_seq = excluded.held_seq, held_content_seq = excluded.held_content_seq, \
             relative_path = excluded.relative_path, carrier_identity = excluded.carrier_identity",
            rusqlite::params![
                folder_id,
                displaced.file_identity_id,
                displaced.held_seq,
                displaced.held_content_seq,
                displaced.relative_path,
                carrier,
                now,
            ],
        )?;
    }
    Ok(())
}

/// Record that the relay committed this device's own in-flight write of a
/// replaced file at `remote`, so the retire names that version. The held
/// ordering only moves upward; a move (no `content_seq`) keeps the content version.
pub fn hold_committed(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    remote: RemoteVersion,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE replaced_identities SET held_seq = ?1, \
         held_content_seq = COALESCE(?4, held_content_seq) \
         WHERE sync_folder = ?2 AND file_identity_id = ?3 AND held_seq < ?1",
        rusqlite::params![remote.seq, folder_id, identity, remote.content_seq],
    )?;
    Ok(())
}

/// The replaced files `carrier`'s next relay write names, at most
/// [`MAX_PER_WRITE`], oldest first.
pub fn carried_by(
    conn: &Connection,
    folder_id: &str,
    carrier: &str,
) -> Result<Vec<Replaced>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT file_identity_id, held_content_seq FROM replaced_identities \
         WHERE sync_folder = ?1 AND carrier_identity = ?2 \
         ORDER BY created_at, file_identity_id LIMIT ?3",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![folder_id, carrier, MAX_PER_WRITE], |r| {
            Ok(Replaced {
                file_identity_id: r.get(0)?,
                held_content_seq: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Forget the entries a relay write named, once the relay has processed that
/// write.
pub fn forget(conn: &Connection, folder_id: &str, identities: &[String]) -> Result<(), DbError> {
    let mut stmt = conn.prepare_cached(
        "DELETE FROM replaced_identities WHERE sync_folder = ?1 AND file_identity_id = ?2",
    )?;
    for identity in identities {
        stmt.execute((folder_id, identity))?;
    }
    Ok(())
}

/// The entries no queued carrier row will name, oldest first, each to be
/// retired on its own as a delete. Only `serve_folders` are served.
pub fn orphans(
    conn: &Connection,
    limit: i64,
    serve_folders: &[String],
) -> Result<Vec<OrphanReplaced>, DbError> {
    let scope = folder_scope(serve_folders, 2);
    let mut stmt = conn.prepare(&format!(
        "SELECT sync_folder, file_identity_id, held_seq, relative_path, held_content_seq FROM replaced_identities r \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM tracked_files t \
             WHERE t.sync_folder = r.sync_folder AND t.file_identity_id = r.carrier_identity \
               AND t.status IN ('pending','uploading','error_upload','pending_delete')){scope} \
         ORDER BY created_at, file_identity_id LIMIT ?1"
    ))?;
    let mut params: Vec<&dyn rusqlite::ToSql> = vec![&limit];
    params.extend(serve_folders.iter().map(|f| f as &dyn rusqlite::ToSql));
    let rows = stmt
        .query_map(params.as_slice(), |r| {
            Ok(OrphanReplaced {
                sync_folder: r.get(0)?,
                file_identity_id: r.get(1)?,
                held_seq: r.get(2)?,
                held_content_seq: r.get(4)?,
                relative_path: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Every identity of `folder_id` replaced here and not yet retired.
pub fn in_folder(conn: &Connection, folder_id: &str) -> Result<HashSet<String>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT file_identity_id FROM replaced_identities WHERE sync_folder = ?1",
    )?;
    let rows = stmt
        .query_map([folder_id], |r| r.get::<_, String>(0))?
        .collect::<Result<HashSet<_>, _>>()?;
    Ok(rows)
}

/// Drop a removed folder's entries.
pub fn delete_by_folder(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM replaced_identities WHERE sync_folder = ?1",
        [folder_id],
    )?;
    Ok(())
}
