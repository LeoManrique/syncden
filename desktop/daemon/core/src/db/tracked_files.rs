//! The `tracked_files` row model and its SQL: synchronous functions on a
//! `&Connection`, called only from the writer task, for the upload queue, the
//! watcher write path and the reconcile/download path. The status round-trips
//! through the shared [`FileStatus`] enum.

use rusqlite::Connection;
use syncden_ipc_contract::activity::FileEventType;
use syncden_ipc_contract::files::{FailReason, FileStatus};

use super::DbError;
use super::folder_deletes::{DeletedUnder, FolderDeletes};
use super::replaced_identities::{self, Replaced};
use crate::scan::file_id::FileId;
use crate::scan::scanner::{RecordedFile, RecordedFiles, ScanRow};

/// One `tracked_files` row as projected for the `/api/files` wire shape, with
/// timestamps in unix nanoseconds. The engine reads `file_identity_id` and
/// `version` through [`PendingRow`] / [`LocalRow`] instead.
#[derive(Debug, Clone)]
pub struct TrackedRow {
    pub id: i64,
    pub relative_path: String,
    pub sync_folder: String,
    pub old_path: String,
    pub status: FileStatus,
    pub file_size: i64,
    pub file_hash: String,
    pub last_modified: i64,
    pub retry_count: i64,
    pub next_retry_at: i64,
    /// True iff this row tracks a directory.
    pub is_directory: bool,
    /// Why the row failed, while it is in error ([`Failure::shown`]).
    pub failure: Option<Failure>,
}

/// Insert or update one scanned file: a new path is inserted as `pending` at
/// version 1 with a fresh identity, and changed content (hash or size) flips the
/// row to `pending` and bumps `version`. A row written after `observed_at` (the
/// start of the walk that read `row`) is left as the live watcher wrote it.
/// Returns the classification for the scan report.
pub fn upsert_scanned(
    conn: &Connection,
    folder_id: &str,
    row: &ScanRow,
    now_nanos: i64,
    observed_at: i64,
) -> Result<UpsertOutcome, DbError> {
    // No row means a new file; any other query error propagates.
    let stored: Option<(String, i64, i64)> = match conn.query_row(
        "SELECT file_hash, file_size, updated_at FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2",
        (&row.relative_path, folder_id),
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        },
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };

    match stored {
        None => {
            let identity = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, old_path, status, \
                  file_size, file_hash, is_directory, last_modified, version, retry_count, \
                  next_retry_at, created_at, updated_at, fs_id, fs_birth) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, 1, 0, 0, ?9, ?9, ?10, ?11)",
                rusqlite::params![
                    identity,
                    row.relative_path,
                    folder_id,
                    FileStatus::Pending.as_db_str(),
                    row.file_size,
                    row.file_hash,
                    row.is_directory,
                    row.mtime_nanos,
                    now_nanos,
                    row.file_id.as_ref().map(FileId::number),
                    row.file_id.as_ref().and_then(FileId::birth_ns),
                ],
            )?;
            record_hashed_stat(conn, folder_id, row, observed_at)?;
            Ok(UpsertOutcome::Inserted)
        }
        Some((stored_hash, stored_size, updated_at)) => {
            // Checked before the content: a tombstone keeps the deleted file's content.
            if updated_at > observed_at {
                return Ok(UpsertOutcome::Superseded);
            }
            // Recorded even for unchanged bytes: an atomic save gives the path a new node.
            record_file_id(conn, folder_id, &row.relative_path, row.file_id.as_ref())?;
            if stored_hash == row.file_hash && stored_size == row.file_size {
                record_hashed_stat(conn, folder_id, row, observed_at)?;
                return Ok(UpsertOutcome::Unchanged);
            }
            conn.execute(
                "UPDATE tracked_files SET \
                 file_hash = ?1, file_size = ?2, last_modified = ?3, \
                 status = ?4, version = version + 1, updated_at = ?5 \
                 WHERE relative_path = ?6 AND sync_folder = ?7",
                rusqlite::params![
                    row.file_hash,
                    row.file_size,
                    row.mtime_nanos,
                    FileStatus::Pending.as_db_str(),
                    now_nanos,
                    row.relative_path,
                    folder_id,
                ],
            )?;
            record_hashed_stat(conn, folder_id, row, observed_at)?;
            Ok(UpsertOutcome::Modified)
        }
    }
}

/// The classification of one [`upsert_scanned`] call, for the scan report tally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    /// A brand-new row was inserted as `pending`.
    Inserted,
    /// An existing row's content changed; it was flipped back to `pending`.
    Modified,
    /// The on-disk file matched the stored row; nothing was written.
    Unchanged,
    /// A live watcher event wrote this row after the walk read its path, so the
    /// walk's older reading was dropped.
    Superseded,
}

/// List the tracked rows ordered by `id` for `/api/files`, for one folder or
/// every folder when `folder` is `None`.
pub fn list(conn: &Connection, folder: Option<&str>) -> Result<Vec<TrackedRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, relative_path, sync_folder, old_path, status, \
         file_size, file_hash, last_modified, retry_count, next_retry_at, is_directory, \
         fail_reason, fail_detail \
         FROM tracked_files WHERE (?1 IS NULL OR sync_folder = ?1) ORDER BY id",
    )?;
    let rows = stmt
        .query_map([folder], |r| {
            let status_text: String = r.get(4)?;
            let status = FileStatus::from_db_str(&status_text);
            let reason: String = r.get(11)?;
            Ok(TrackedRow {
                id: r.get(0)?,
                relative_path: r.get(1)?,
                sync_folder: r.get(2)?,
                old_path: r.get(3)?,
                status,
                file_size: r.get(5)?,
                file_hash: r.get(6)?,
                last_modified: r.get(7)?,
                retry_count: r.get(8)?,
                next_retry_at: r.get(9)?,
                is_directory: r.get::<_, i64>(10)? != 0,
                failure: Failure::shown(status, &reason, r.get(12)?),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Boot-time recovery of statuses a crash left in flight: `uploading` becomes
/// `pending`, `downloading` becomes `error_download` (the file may be
/// incomplete), and scheduled error rows retry now with their `retry_count`
/// kept. Parked ([`park_too_large`]) and `synced` rows are untouched.
pub fn reset_stale_statuses(conn: &Connection) -> Result<(), DbError> {
    conn.execute(
        "UPDATE tracked_files SET status = ?1 WHERE status = ?2",
        rusqlite::params![
            FileStatus::Pending.as_db_str(),
            FileStatus::Uploading.as_db_str()
        ],
    )?;
    // An interrupted fetch failed nothing, so it records no reason.
    conn.execute(
        "UPDATE tracked_files SET status = ?1, fail_reason = '', fail_detail = '' WHERE status = ?2",
        rusqlite::params![
            FileStatus::ErrorDownload.as_db_str(),
            FileStatus::Downloading.as_db_str()
        ],
    )?;
    // After the `downloading -> error_download` flip above, so a crashed
    // download's row is covered by the same clear.
    conn.execute(
        "UPDATE tracked_files SET next_retry_at = 0 \
         WHERE status IN (?1, ?2) AND next_retry_at > 0",
        rusqlite::params![
            FileStatus::ErrorUpload.as_db_str(),
            FileStatus::ErrorDownload.as_db_str()
        ],
    )?;
    Ok(())
}

// ============================================================================
// The sync-engine ops (upload queue + watcher write path + reconcile)
// ============================================================================

/// One claimed upload-queue row, carrying everything the engine + uploader need:
/// the identity, path, content, and the derived event type. Distinct from
/// [`TrackedRow`] (the `/api/files` projection) because the engine reads
/// `file_identity_id` / `version` / `old_path` that the wire DTO does not.
#[derive(Debug, Clone)]
pub struct PendingRow {
    pub id: i64,
    pub file_identity_id: String,
    pub relative_path: String,
    pub sync_folder: String,
    pub old_path: String,
    pub status: FileStatus,
    pub file_hash: String,
    /// The plaintext size the watcher or scan recorded, which routes the upload:
    /// one block or less is staged in a batch, larger takes the chunked path.
    pub file_size: i64,
    pub last_modified: i64,
    pub version: i64,
    /// True iff this queued row is a directory: the upload worker announces it as
    /// metadata only (no content upload), since a directory carries no bytes.
    pub is_directory: bool,
    /// The relay `change_seq` this row last settled against (`0` = none), sent
    /// as `held_change_seq` so the relay keeps a version this device never held
    /// as a conflict copy instead of deleting it.
    pub remote_seq: i64,
    /// The relay `content_seq` of the content this row last settled against
    /// (`0` = none). An upload names it as the version it was made from, and
    /// the relay applies the upload only while the file still holds it.
    pub remote_content_seq: i64,
    /// The wire hash of the version this row last settled against (empty when
    /// none). A rename whose wire hash still equals it is announced without
    /// re-uploading the bytes.
    pub remote_hash: String,
    /// The files this row replaced by moving over them, which its relay write
    /// names so the relay retires them in the same transaction (see
    /// [`super::replaced_identities`]). Empty for almost every row.
    pub replaces: Vec<Replaced>,
    /// The folder this row's relay write places it in.
    pub parent: ParentRef,
    /// On a directory's delete, the rows it deletes with it; `None` for every
    /// other row.
    pub deleted_under: Option<DeletedUnder>,
}

impl PendingRow {
    /// The derived relay event type (never stored). See [`derive_event_type`].
    #[must_use]
    pub fn event_type(&self) -> FileEventType {
        derive_event_type(self.status, &self.old_path, self.version)
    }
}

/// How many failed attempts of a directory's create its children wait for
/// before they go out placed by their path: about two and a half minutes of
/// the retry ladder ([`crate::retry::delay_nanos`]).
pub const PARENT_WAIT_RETRIES: i64 = 5;

/// The folder a queued row's relay write names: the directory row at the
/// parent of its path, as the ledger knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParentRef {
    /// At the folder root.
    Root,
    /// Under the directory row with this identity. `sent` is false while that
    /// directory's create has not reached the relay: the row waits for it
    /// unless the same pass announces it first.
    Dir { identity: String, sent: bool },
    /// No directory row the relay can be told about (none tracked, one being
    /// deleted or ignored, or one whose create kept failing past
    /// [`PARENT_WAIT_RETRIES`]): the relay places the row by its path.
    ByPath,
}

impl ParentRef {
    /// The `parent_identity_id` the wire carries: `""` at the root, the
    /// directory's identity, or `None` to be placed by path.
    #[must_use]
    pub fn wire(&self) -> Option<String> {
        match self {
            Self::Root => Some(String::new()),
            Self::Dir { identity, .. } => Some(identity.clone()),
            Self::ByPath => None,
        }
    }
}

/// The derived event type for a queued row (never stored), in priority order:
/// `pending_delete` => `Deleted`; else `old_path != ""` => `Renamed`; else
/// `version <= 1` => `Created`; else `Modified`. The single source of the
/// event-type ordering, shared by the relay upload path ([`PendingRow`]) and the
/// `GET /api/uploads/pending` projection ([`PendingUploadRow`]).
#[must_use]
pub fn derive_event_type(status: FileStatus, old_path: &str, version: i64) -> FileEventType {
    if status == FileStatus::PendingDelete {
        FileEventType::Deleted
    } else if !old_path.is_empty() {
        FileEventType::Renamed
    } else if version <= 1 {
        FileEventType::Created
    } else {
        FileEventType::Modified
    }
}

/// The daemon-side policies over the contract's [`FileStatus`] vocabulary: the
/// `tracked_files.status` round trip and the deletion-detection gate.
pub trait FileStatusExt: Sized {
    /// The literal stored in `tracked_files.status`, identical to the wire literal.
    fn as_db_str(&self) -> &'static str;

    /// Parse a stored status literal, failing closed to [`FileStatus::ErrorSave`]
    /// on any unknown value so a corrupt row surfaces as an error.
    fn from_db_str(s: &str) -> Self;

    /// True iff a row in this status is expected to have its file on disk, so its
    /// absence in a scan is a local deletion to propagate. Downloads, `ErrorSave`
    /// and `Ignored` are excluded; an allowlist, so a new status never deletes.
    fn counts_as_local_deletion_when_absent(self) -> bool;

    /// True iff a row in this status carries a local change the relay has not
    /// committed for this device yet: a create, edit, rename or delete that is
    /// queued, in flight, or waiting out its retry. A peer's live entry never
    /// overwrites such a row, by identity or by path: the local change is
    /// announced first and the relay's commit order decides between the two.
    fn holds_unsent_local_change(self) -> bool;
}

impl FileStatusExt for FileStatus {
    fn as_db_str(&self) -> &'static str {
        (*self).as_str()
    }

    fn from_db_str(s: &str) -> Self {
        // "error_save" and any unknown literal both land here (fail-closed).
        Self::parse(s).unwrap_or(Self::ErrorSave)
    }

    fn counts_as_local_deletion_when_absent(self) -> bool {
        matches!(
            self,
            Self::Synced
                | Self::Pending
                | Self::Uploading
                | Self::ErrorUpload
                | Self::PendingDelete
        )
    }

    fn holds_unsent_local_change(self) -> bool {
        matches!(
            self,
            Self::Pending | Self::Uploading | Self::ErrorUpload | Self::PendingDelete
        )
    }
}

/// The relay version a settle records on a row: the `change_seq` of the write
/// it settled against (`remote_seq`) and the `content_seq` of the content that
/// write left (`remote_content_seq`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteVersion {
    pub seq: i64,
    /// `None` for a write that moved the path and left the content as it was
    /// (a rename or a directory announce): the row keeps the content version it
    /// held.
    pub content_seq: Option<i64>,
}

impl RemoteVersion {
    /// A write that settled the row's content at `content_seq`. A `content_seq`
    /// of 0 is one the relay did not name, and reads as `seq`.
    #[must_use]
    pub const fn content(seq: i64, content_seq: i64) -> Self {
        Self {
            seq,
            content_seq: Some(if content_seq == 0 { seq } else { content_seq }),
        }
    }

    /// A write that moved the row and left its content as it was.
    #[must_use]
    pub const fn path_only(seq: i64) -> Self {
        Self {
            seq,
            content_seq: None,
        }
    }
}

/// One reconcile diff input: a local row keyed by identity. `remote_hash` is the
/// wire hash of the version this peer holds (ciphertext when encrypted), which
/// the reconcile compares instead of the plaintext hash.
#[derive(Debug, Clone)]
pub struct LocalRow {
    pub file_identity_id: String,
    pub relative_path: String,
    pub remote_hash: String,
    /// The relay `change_seq` of the version this row holds (`0` = none known).
    /// The reconcile diff skips a manifest entry whose `change_seq` is not
    /// greater than this before it compares hashes.
    pub remote_seq: i64,
    pub status: FileStatus,
    /// UTC nanos before which an `error_download` row is not fetched again, as
    /// [`fail_download`] scheduled it (`0` when nothing is scheduled).
    pub next_retry_at: i64,
    /// True iff this row tracks a directory; a moved subdirectory is repointed
    /// by path with [`rename_watched_dir`].
    pub is_directory: bool,
    /// The path a rename this device has not announced yet moved the row
    /// from (empty when there is none).
    pub old_path: String,
}

impl LocalRow {
    /// Whether the one change this row holds that the relay has not answered
    /// is its own creation: queued or waiting out a retry, with no rename or
    /// delete of its own. Such a row names nothing a peer's later write could
    /// undo, so the row can follow that write.
    #[must_use]
    pub fn holds_only_an_unsent_create(&self) -> bool {
        matches!(self.status, FileStatus::Pending | FileStatus::ErrorUpload)
            && self.old_path.is_empty()
    }
}

/// True iff a tracked row in `folder_id` lies strictly under `prefix/`, on a
/// segment boundary (`old_dir` does not match `old_dir2/x`). The gate that tells
/// whether an event path is a tracked directory.
pub fn has_rows_under_prefix(
    conn: &Connection,
    folder_id: &str,
    prefix: &str,
) -> Result<bool, DbError> {
    any_row_under_prefix(conn, folder_id, prefix, "")
}

/// [`has_rows_under_prefix`] counting only live rows: not a tombstone awaiting
/// its announce, not an ignored path.
pub fn has_live_rows_under_prefix(
    conn: &Connection,
    folder_id: &str,
    prefix: &str,
) -> Result<bool, DbError> {
    any_row_under_prefix(
        conn,
        folder_id,
        prefix,
        "AND status NOT IN ('pending_delete', 'ignored')",
    )
}

/// Whether a row of `folder_id` lies strictly under `prefix/`, narrowed by the
/// SQL `extra` condition.
fn any_row_under_prefix(
    conn: &Connection,
    folder_id: &str,
    prefix: &str,
    extra: &str,
) -> Result<bool, DbError> {
    // The `prefix/%` LIKE. `\` is the escape so a literal `%`/`_` in a path is not
    // treated as a wildcard.
    let like = format!("{}/%", escape_like(prefix));
    let found: Option<i64> = match conn.query_row(
        &format!(
            "SELECT 1 FROM tracked_files \
             WHERE sync_folder = ?1 AND relative_path LIKE ?2 ESCAPE '\\' {extra} LIMIT 1"
        ),
        rusqlite::params![folder_id, like],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    Ok(found.is_some())
}

/// True iff the ledger holds a row for `rel` in `folder_id` in any status, a
/// tombstone included: the watcher's "is this path new?" probe.
pub fn has_row(conn: &Connection, folder_id: &str, rel: &str) -> Result<bool, DbError> {
    let found: Option<i64> = match conn.query_row(
        "SELECT 1 FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2 LIMIT 1",
        (rel, folder_id),
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    Ok(found.is_some())
}

/// True iff the row at `rel` holds exactly these bytes (`hash` and `size`) and
/// is not a tombstone: a watcher event there changes nothing. The same answer
/// [`upsert_watched`] gives as `Unchanged`, asked before the watcher looks for
/// a rename source, so the echo of the engine's own download or move is never
/// read as another row's rename onto this path.
pub fn holds_content(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    hash: &str,
    size: i64,
) -> Result<bool, DbError> {
    let found: Option<i64> = match conn.query_row(
        "SELECT 1 FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2 AND file_hash = ?3 AND file_size = ?4 \
           AND status != ?5 LIMIT 1",
        rusqlite::params![
            rel,
            folder_id,
            hash,
            size,
            FileStatus::PendingDelete.as_db_str()
        ],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    Ok(found.is_some())
}

/// True iff the live file row at `rel` records content of exactly this length
/// and modification time: the row settled to what the engine placed there, so
/// a path that still holds what the engine left is known unchanged without
/// reading it (the size-and-mtime fast path, asked only for the engine's echo).
pub fn holds_file_stat(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    size: i64,
    mtime: i64,
) -> Result<bool, DbError> {
    let found: Option<i64> = match conn.query_row(
        "SELECT 1 FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2 AND file_size = ?3 AND last_modified = ?4 \
           AND is_directory = 0 AND file_hash != '' AND status != ?5 LIMIT 1",
        rusqlite::params![
            rel,
            folder_id,
            size,
            mtime,
            FileStatus::PendingDelete.as_db_str()
        ],
        |r| r.get(0),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    Ok(found.is_some())
}

/// Escape the SQL `LIKE` metacharacters (`\`, `%`, `_`) in a literal path segment
/// so a path containing them is matched literally (with `ESCAPE '\'`).
fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Claim the next batch of upload-queue rows of `serve_folders`: `pending`,
/// `pending_delete`, and `error_upload` rows due at `now_utc` (UTC). Directory
/// creates come first (shallowest first), then files, then directory deletes
/// (deepest first). Rows waiting on an unsent folder, directory deletes with
/// unsent changes under them and parked rows ([`park_too_large`]) are held back.
pub fn next_pending_batch(
    conn: &Connection,
    limit: i64,
    now_utc: i64,
    serve_folders: &[String],
) -> Result<Vec<PendingRow>, DbError> {
    let scope = folder_scope(serve_folders, 5);
    // `dir_slash` is the path up to its last `/` (`""` at the root). `parent_state`:
    // 0 by path, 1 the root, 2 a folder the relay holds, 3 an unsent folder.
    // `waiting` recurses over held directories only; `?4` is the `FolderDeletes` rows.
    let mut folder_deletes = FolderDeletes::read(conn)?;
    let mut stmt = conn.prepare(&format!(
        "WITH RECURSIVE queued AS ( \
           SELECT *, rtrim(relative_path, replace(relative_path, '/', '')) AS dir_slash \
           FROM tracked_files t \
           WHERE (status IN ('pending','pending_delete') \
              OR (status = 'error_upload' AND next_retry_at <= ?1 \
                  AND fail_reason <> '{too_large}')){scope} \
             AND id NOT IN (SELECT value FROM json_each(?4)) \
         ), placed AS ( \
           SELECT q.*, p.file_identity_id AS parent_identity, p.status AS parent_status, \
             p.next_retry_at AS parent_next_retry, \
             CASE WHEN q.dir_slash = '' THEN 1 \
                  WHEN p.id IS NULL OR p.status IN ('pending_delete','ignored') THEN 0 \
                  WHEN p.remote_seq > 0 \
                    OR p.status IN ('synced','downloading','error_download') THEN 2 \
                  WHEN p.status IN ('pending','uploading','error_upload') \
                    AND p.retry_count < ?3 THEN 3 \
                  ELSE 0 END AS parent_state \
           FROM queued q \
           LEFT JOIN tracked_files p \
             ON q.dir_slash <> '' AND p.sync_folder = q.sync_folder AND p.is_directory = 1 \
            AND p.relative_path = substr(q.dir_slash, 1, length(q.dir_slash) - 1) \
         ), waiting(relative_path, sync_folder) AS ( \
           SELECT relative_path, sync_folder FROM placed \
           WHERE is_directory = 1 AND status <> 'pending_delete' AND parent_state = 3 \
             AND NOT (parent_status = 'pending' \
                      OR (parent_status = 'error_upload' AND parent_next_retry <= ?1)) \
           UNION \
           SELECT c.relative_path, c.sync_folder FROM placed c JOIN waiting w \
             ON c.sync_folder = w.sync_folder AND c.dir_slash = w.relative_path || '/' \
           WHERE c.is_directory = 1 AND c.status <> 'pending_delete' AND c.parent_state = 3 \
         ) \
         SELECT id, file_identity_id, relative_path, sync_folder, old_path, status, \
           file_hash, last_modified, version, is_directory, remote_seq, file_size, remote_hash, \
           remote_content_seq, parent_state, parent_identity \
         FROM placed \
         WHERE NOT (status <> 'pending_delete' AND parent_state = 3 AND ( \
                    NOT (parent_status = 'pending' \
                         OR (parent_status = 'error_upload' AND parent_next_retry <= ?1)) \
                    OR EXISTS (SELECT 1 FROM waiting w \
                               WHERE w.sync_folder = placed.sync_folder \
                                 AND w.relative_path = substr(placed.dir_slash, 1, \
                                                              length(placed.dir_slash) - 1)))) \
           AND NOT (is_directory = 1 AND status = 'pending_delete' AND EXISTS ( \
                    SELECT 1 FROM tracked_files c \
                    WHERE c.sync_folder = placed.sync_folder \
                      AND c.relative_path >= placed.relative_path || '/' \
                      AND c.relative_path < placed.relative_path || '0' \
                      AND (c.status IN ('pending','uploading') \
                           OR (c.status = 'error_upload' AND c.retry_count < ?3 \
                               AND c.fail_reason <> '{too_large}')))) \
         ORDER BY \
           CASE WHEN is_directory = 1 AND status <> 'pending_delete' THEN 0 \
                WHEN is_directory = 1 THEN 2 ELSE 1 END, \
           CASE WHEN is_directory = 1 AND status <> 'pending_delete' \
                  THEN length(relative_path) - length(replace(relative_path, '/', '')) \
                WHEN is_directory = 1 \
                  THEN length(replace(relative_path, '/', '')) - length(relative_path) \
                ELSE 0 END, \
           updated_at ASC \
         LIMIT ?2",
        too_large = FailReason::FileTooLarge.as_str(),
    ))?;
    let give_up = PARENT_WAIT_RETRIES;
    let held = folder_deletes.held_json();
    let mut params: Vec<&dyn rusqlite::ToSql> = vec![&now_utc, &limit, &give_up, &held];
    params.extend(serve_folders.iter().map(|f| f as &dyn rusqlite::ToSql));
    let mut rows = stmt
        .query_map(params.as_slice(), pending_row)?
        .collect::<Result<Vec<_>, _>>()?;
    for row in &mut rows {
        if !row.is_directory {
            row.replaces =
                replaced_identities::carried_by(conn, &row.sync_folder, &row.file_identity_id)?;
        } else if row.status == FileStatus::PendingDelete {
            row.deleted_under = Some(folder_deletes.take(row.id));
        }
    }
    Ok(rows)
}

/// One row of [`next_pending_batch`]'s claim, before what it carries (the
/// files it replaced, a directory delete's list) is loaded.
fn pending_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PendingRow> {
    let status_text: String = r.get(5)?;
    let parent = match r.get::<_, i64>(14)? {
        1 => ParentRef::Root,
        state @ (2 | 3) => ParentRef::Dir {
            identity: r.get(15)?,
            sent: state == 2,
        },
        _ => ParentRef::ByPath,
    };
    Ok(PendingRow {
        id: r.get(0)?,
        file_identity_id: r.get(1)?,
        relative_path: r.get(2)?,
        sync_folder: r.get(3)?,
        old_path: r.get(4)?,
        status: FileStatus::from_db_str(&status_text),
        file_hash: r.get(6)?,
        file_size: r.get(11)?,
        last_modified: r.get(7)?,
        version: r.get(8)?,
        is_directory: r.get::<_, i64>(9)? != 0,
        remote_seq: r.get(10)?,
        remote_content_seq: r.get(13)?,
        remote_hash: r.get(12)?,
        replaces: Vec::new(),
        parent,
        deleted_under: None,
    })
}

/// Point-in-time row counts per status, for the `/metrics` queue-depth gauges.
/// A status with no rows stays `0`. Read on each scrape (no second copy of
/// state) through the writer boundary.
#[derive(Debug, Default, Clone, Copy)]
pub struct StatusCounts {
    pub pending: i64,
    pub pending_delete: i64,
    pub uploading: i64,
    pub downloading: i64,
    pub synced: i64,
    /// `error_upload` rows on the retry backoff; the parked ones are in
    /// `too_large`.
    pub error_upload: i64,
    /// `error_upload` rows parked as over the per-file limit ([`park_too_large`]).
    pub too_large: i64,
    pub error_download: i64,
    pub error_save: i64,
    /// Tracked-but-not-syncing rows (path matches the effective ignorer), outside
    /// every queue bucket.
    pub ignored: i64,
}

/// Count tracked rows grouped by status (one `GROUP BY` pass). Unknown literals
/// fold into `error_save` via [`FileStatus::from_db_str`] (fail-closed), so a
/// corrupt row is counted as an error, never silently dropped.
pub fn status_counts(conn: &Connection) -> Result<StatusCounts, DbError> {
    let mut stmt = conn.prepare(
        "SELECT status, status = 'error_upload' AND fail_reason = ?1, COUNT(*) \
         FROM tracked_files GROUP BY 1, 2",
    )?;
    let mut counts = StatusCounts::default();
    let rows = stmt.query_map([FailReason::FileTooLarge.as_str()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (status, parked, n) = row?;
        match FileStatus::from_db_str(&status) {
            FileStatus::Pending => counts.pending += n,
            FileStatus::PendingDelete => counts.pending_delete += n,
            FileStatus::Uploading => counts.uploading += n,
            FileStatus::Downloading => counts.downloading += n,
            FileStatus::Synced => counts.synced += n,
            FileStatus::ErrorUpload if parked => counts.too_large += n,
            FileStatus::ErrorUpload => counts.error_upload += n,
            FileStatus::ErrorDownload => counts.error_download += n,
            FileStatus::ErrorSave => counts.error_save += n,
            FileStatus::Ignored => counts.ignored += n,
        }
    }
    Ok(counts)
}

// ============================================================================
// Read-only IPC introspection projections (`/api/stats`,
// `/api/uploads/pending`, `/api/files/remote`). Each is a pure synchronous query
// on the writer boundary; the wire DTOs live in the `ipc` handlers.
// ============================================================================

/// Folder-scoped (or global) aggregate counts for `GET /api/stats`, over the
/// rows a user would call the folder's files: not a directory, an ignored file
/// or a file being deleted. `pending` counts the in-flight queue
/// (`pending`+`uploading`+`downloading`); `error` is the three error states.
#[derive(Debug, Default, Clone, Copy)]
pub struct SyncStatsRow {
    pub total_files: i64,
    pub total_size: i64,
    pub synced: i64,
    pub pending: i64,
    pub error: i64,
}

/// Aggregate `tracked_files` for the stats panel in one pass, over every folder
/// when `folder` is `None`. An empty table yields zeros.
pub fn sync_stats(conn: &Connection, folder: Option<&str>) -> Result<SyncStatsRow, DbError> {
    conn.query_row(
        "SELECT \
           COUNT(*), \
           COALESCE(SUM(file_size), 0), \
           COALESCE(SUM(status = 'synced'), 0), \
           COALESCE(SUM(status IN ('pending','uploading','downloading')), 0), \
           COALESCE(SUM(status IN ('error_upload','error_download','error_save')), 0) \
         FROM tracked_files \
         WHERE (?1 IS NULL OR sync_folder = ?1) \
           AND is_directory = 0 AND status NOT IN (?2, ?3)",
        rusqlite::params![
            folder,
            FileStatus::Ignored.as_db_str(),
            FileStatus::PendingDelete.as_db_str(),
        ],
        |r| {
            Ok(SyncStatsRow {
                total_files: r.get(0)?,
                total_size: r.get(1)?,
                synced: r.get(2)?,
                pending: r.get(3)?,
                error: r.get(4)?,
            })
        },
    )
    .map_err(DbError::Query)
}

/// One queued row as projected for `GET /api/uploads/pending`. Carries the
/// `file_size` + `updated_at` the relay upload path's [`PendingRow`] does not, so
/// it is a distinct struct (the wire DTO reads them).
#[derive(Debug, Clone)]
pub struct PendingUploadRow {
    pub folder_id: String,
    pub file_path: String,
    pub old_path: String,
    pub status: FileStatus,
    pub file_identity_id: String,
    pub file_hash: String,
    pub file_size: i64,
    pub version: i64,
    /// Why the row failed, while it is `error_upload` ([`shown_reason`]).
    pub fail_reason: Option<FailReason>,
    pub updated_at: i64,
}

impl PendingUploadRow {
    /// The derived relay event type for this row (shared ordering).
    #[must_use]
    pub fn event_type(&self) -> FileEventType {
        derive_event_type(self.status, &self.old_path, self.version)
    }
}

/// The statuses of a row in the upload queue (`GET /api/uploads/pending`).
pub const UPLOAD_QUEUE_STATUSES: [FileStatus; 4] = [
    FileStatus::Pending,
    FileStatus::Uploading,
    FileStatus::PendingDelete,
    FileStatus::ErrorUpload,
];

/// The statuses of a row in the download queue (`GET /api/downloads/pending`).
pub const DOWNLOAD_QUEUE_STATUSES: [FileStatus; 2] =
    [FileStatus::Downloading, FileStatus::ErrorDownload];

/// A SQL `IN` list of status literals, `'a','b'`.
#[must_use]
pub fn sql_status_list(statuses: &[FileStatus]) -> String {
    statuses
        .iter()
        .map(|s| format!("'{}'", s.as_db_str()))
        .collect::<Vec<_>>()
        .join(",")
}

/// List every row in the upload queue ([`UPLOAD_QUEUE_STATUSES`]), oldest
/// first, including rows still backing off.
pub fn list_pending_uploads(conn: &Connection) -> Result<Vec<PendingUploadRow>, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT sync_folder, relative_path, old_path, status, file_identity_id, \
         file_hash, file_size, version, updated_at, fail_reason \
         FROM tracked_files \
         WHERE status IN ({}) \
         ORDER BY updated_at ASC",
        sql_status_list(&UPLOAD_QUEUE_STATUSES)
    ))?;
    let rows = stmt
        .query_map([], |r| {
            let status_text: String = r.get(3)?;
            let status = FileStatus::from_db_str(&status_text);
            let reason: String = r.get(9)?;
            Ok(PendingUploadRow {
                folder_id: r.get(0)?,
                file_path: r.get(1)?,
                old_path: r.get(2)?,
                status,
                file_identity_id: r.get(4)?,
                file_hash: r.get(5)?,
                file_size: r.get(6)?,
                version: r.get(7)?,
                fail_reason: shown_reason(status, &reason),
                updated_at: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One row as projected for `GET /api/downloads/pending`.
#[derive(Debug, Clone)]
pub struct PendingDownloadRow {
    pub folder_id: String,
    pub file_path: String,
    pub status: FileStatus,
    pub file_identity_id: String,
    /// Why the row failed, while it is `error_download` ([`shown_reason`]).
    pub fail_reason: Option<FailReason>,
    pub updated_at: i64,
}

/// List every row in the download queue (`downloading` or `error_download`),
/// oldest first. `file_size` is not projected: it is never the incoming size.
pub fn list_pending_downloads(conn: &Connection) -> Result<Vec<PendingDownloadRow>, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT sync_folder, relative_path, status, file_identity_id, updated_at, fail_reason \
         FROM tracked_files \
         WHERE status IN ({}) \
         ORDER BY updated_at ASC",
        sql_status_list(&DOWNLOAD_QUEUE_STATUSES)
    ))?;
    let rows = stmt
        .query_map([], |r| {
            let status_text: String = r.get(2)?;
            let status = FileStatus::from_db_str(&status_text);
            let reason: String = r.get(5)?;
            Ok(PendingDownloadRow {
                folder_id: r.get(0)?,
                file_path: r.get(1)?,
                status,
                file_identity_id: r.get(3)?,
                fail_reason: shown_reason(status, &reason),
                updated_at: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// One confirmed-on-relay row as projected for `GET /api/files/remote`. The
/// remote-state mirror is denormalized into `tracked_files`: a file records the
/// relay's acknowledgement in `remote_hash`, a directory in its `synced` status
/// (it has no content hash). See [`list_remote_states`] for the exact predicate.
#[derive(Debug, Clone)]
pub struct RemoteStateRow {
    pub file_identity_id: String,
    pub sync_folder: String,
    pub remote_path: String,
    pub remote_hash: String,
    pub remote_size: i64,
    pub synced_at: i64,
    /// The ledger's status: `pending_delete` while a delete awaits its
    /// announce, so a screen can keep that row's control off.
    pub status: FileStatus,
    /// True iff this row is a directory (content-less, so `remote_hash` is empty).
    pub is_directory: bool,
}

/// List the rows this peer has confirmed on the relay, from the local ledger and
/// optionally scoped to one folder: files with a `remote_hash` and `synced`
/// directories, without `ignored` rows, ordered by folder then path.
pub fn list_remote_states(
    conn: &Connection,
    folder: Option<&str>,
) -> Result<Vec<RemoteStateRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT file_identity_id, sync_folder, relative_path, remote_hash, file_size, updated_at, is_directory, status \
         FROM tracked_files \
         WHERE (remote_hash != '' OR (is_directory = 1 AND status = 'synced')) \
           AND status != 'ignored' \
           AND (?1 IS NULL OR sync_folder = ?1) \
         ORDER BY sync_folder ASC, relative_path ASC",
    )?;
    let rows = stmt
        .query_map([folder], |r| {
            let status_text: String = r.get(7)?;
            Ok(RemoteStateRow {
                file_identity_id: r.get(0)?,
                sync_folder: r.get(1)?,
                remote_path: r.get(2)?,
                remote_hash: r.get(3)?,
                remote_size: r.get(4)?,
                synced_at: r.get(5)?,
                status: FileStatus::from_db_str(&status_text),
                is_directory: r.get::<_, i64>(6)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// A local create no relay write has claimed: what the Activity feed records
/// for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentCreate {
    pub relative_path: String,
    pub file_size: i64,
    pub is_directory: bool,
}

/// The rows of folder `?1` that are local creates the relay has never seen:
/// queued, never claimed for a write, and not a rename.
const UNSENT_CREATES_OF_FOLDER: &str = "FROM tracked_files \
     WHERE sync_folder = ?1 AND status = 'pending' AND sent_to_relay = 0 AND old_path = ''";

/// Every local create of `folder_id` the relay has never seen, in path order.
pub fn unsent_creates(conn: &Connection, folder_id: &str) -> Result<Vec<UnsentCreate>, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT relative_path, file_size, is_directory {UNSENT_CREATES_OF_FOLDER} \
         ORDER BY relative_path ASC"
    ))?;
    let rows = stmt
        .query_map([folder_id], |r| {
            Ok(UnsentCreate {
                relative_path: r.get(0)?,
                file_size: r.get(1)?,
                is_directory: r.get::<_, i64>(2)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Whether `folder_id` holds any local create the relay has never seen.
pub fn has_unsent_creates(conn: &Connection, folder_id: &str) -> Result<bool, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT EXISTS(SELECT 1 {UNSENT_CREATES_OF_FOLDER})"
    ))?;
    Ok(stmt.query_row([folder_id], |r| r.get(0))?)
}

/// Whether `folder_id` holds a row whose absence the deletion diff would announce
/// as a new tombstone: a file the relay has a copy of (`remote_hash` set) or a
/// directory, in a status that still claims a local file. The root health check
/// asks it on every tick.
pub fn has_announced_rows(conn: &Connection, folder_id: &str) -> Result<bool, DbError> {
    let found: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracked_files \
         WHERE sync_folder = ?1 \
           AND status IN (?2, ?3, ?4, ?5) \
           AND (is_directory = 1 OR remote_hash != ''))",
        rusqlite::params![
            folder_id,
            FileStatus::Synced.as_db_str(),
            FileStatus::Pending.as_db_str(),
            FileStatus::Uploading.as_db_str(),
            FileStatus::ErrorUpload.as_db_str(),
        ],
        |r| r.get(0),
    )?;
    Ok(found != 0)
}

/// The ` AND sync_folder IN (…)` clause keeping only `folders`, its placeholders
/// numbered from `first`; no row passes when `folders` is empty. Shared by every
/// worker query that must agree on which folders are served.
pub(super) fn folder_scope(folders: &[String], first: usize) -> String {
    if folders.is_empty() {
        return " AND 0".to_owned();
    }
    let placeholders = (0..folders.len())
        .map(|i| format!("?{}", i + first))
        .collect::<Vec<_>>()
        .join(",");
    format!(" AND sync_folder IN ({placeholders})")
}

/// The earliest scheduled `next_retry_at` across the `error_upload` rows of
/// `serve_folders` (`0` if none), overdue ones included, so the worker wakes for
/// them. The folder filter matches [`next_pending_batch`]'s.
pub fn earliest_next_retry(conn: &Connection, serve_folders: &[String]) -> Result<i64, DbError> {
    let scope = folder_scope(serve_folders, 1);
    let params: Vec<&dyn rusqlite::ToSql> = serve_folders
        .iter()
        .map(|f| f as &dyn rusqlite::ToSql)
        .collect();
    let v: Option<i64> = conn.query_row(
        &format!(
            "SELECT MIN(next_retry_at) FROM tracked_files \
             WHERE status = 'error_upload' AND next_retry_at > 0{scope}"
        ),
        params.as_slice(),
        |r| r.get(0),
    )?;
    Ok(v.unwrap_or(0))
}

/// CAS `pending|error_upload -> uploading` by row id. Returns `true` if a row was
/// claimed; `false` (0 rows) means the row already moved (a lost race) -> skip.
/// A claimed row is marked `sent_to_relay`: from here on the relay may hold
/// it, so a later rename announces a move and a delete tombstones it.
pub fn mark_uploading(conn: &Connection, id: i64) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET status = ?1, sent_to_relay = 1, updated_at = ?2 \
         WHERE id = ?3 AND status IN ('pending','error_upload')",
        rusqlite::params![FileStatus::Uploading.as_db_str(), id_now(), id],
    )?;
    Ok(rows > 0)
}

/// CAS an `uploading` row to `synced` iff its `file_hash` still equals the
/// uploaded `plaintext_hash`, recording the shipped wire hash and the relay's
/// `remote` version. Returns `false` when a fresher hash landed meanwhile; the
/// caller then resets the row to `pending`.
pub fn mark_synced_if_hash(
    conn: &Connection,
    id: i64,
    plaintext_hash: &str,
    remote_hash: &str,
    remote: RemoteVersion,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET \
         status = ?1, remote_hash = ?2, remote_seq = ?3, \
         remote_content_seq = COALESCE(?7, remote_content_seq), old_path = '', retry_count = 0, \
         next_retry_at = 0, updated_at = ?4 \
         WHERE id = ?5 AND status = 'uploading' AND file_hash = ?6",
        rusqlite::params![
            FileStatus::Synced.as_db_str(),
            remote_hash,
            remote.seq,
            id_now(),
            id,
            plaintext_hash,
            remote.content_seq,
        ],
    )?;
    Ok(rows > 0)
}

/// Reset an upload row back to `pending` after a fresher-hash CAS miss: clear
/// the retry schedule so the new content re-uploads immediately rather than
/// stalling on the prior backoff.
pub fn reset_to_pending(conn: &Connection, id: i64) -> Result<(), DbError> {
    conn.execute(
        "UPDATE tracked_files SET status = ?1, retry_count = 0, next_retry_at = 0, updated_at = ?2 \
         WHERE id = ?3 AND status = 'uploading'",
        rusqlite::params![FileStatus::Pending.as_db_str(), id_now(), id],
    )?;
    Ok(())
}

/// The statuses [`FileStatusExt::holds_unsent_local_change`] names, as an SQL
/// list for the writes that must spare such a row.
const UNSENT_LOCAL_CHANGE_SQL: &str = "('pending','uploading','error_upload','pending_delete')";

/// Record the version the relay committed for `identity` on a row that took a
/// newer local change while that write was in flight, so its next write names
/// this version as the one held. Only a row still holding an unsent change takes
/// it, and only upward; a replaced identity takes it too
/// ([`replaced_identities::hold_committed`]). Returns whether a row took it.
pub fn record_committed_version(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    remote_hash: &str,
    remote: RemoteVersion,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        &format!(
            "UPDATE tracked_files SET remote_hash = ?1, remote_seq = ?2, \
             remote_content_seq = COALESCE(?6, remote_content_seq), updated_at = ?3 \
             WHERE sync_folder = ?4 AND file_identity_id = ?5 \
               AND status IN {UNSENT_LOCAL_CHANGE_SQL} AND remote_seq < ?2"
        ),
        rusqlite::params![
            remote_hash,
            remote.seq,
            id_now(),
            folder_id,
            identity,
            remote.content_seq
        ],
    )?;
    replaced_identities::hold_committed(conn, folder_id, identity, remote)?;
    Ok(rows > 0)
}

/// Record, in one transaction, newer relay versions of content rows already hold
/// at their paths (a peer's write that left the bytes as they were). A `synced`
/// row takes one only upward; an `error_download` row takes it and settles
/// `synced`. Either only while it still holds `remote_hash`. Returns how many
/// rows took theirs.
pub fn hold_versions(
    conn: &Connection,
    folder_id: &str,
    holds: &[HeldVersion],
) -> Result<usize, DbError> {
    let tx = conn.unchecked_transaction()?;
    let mut held = 0;
    {
        let mut stmt = tx.prepare_cached(
            "UPDATE tracked_files SET status = 'synced', remote_seq = ?1, \
             remote_content_seq = COALESCE(?2, remote_content_seq), \
             retry_count = 0, next_retry_at = 0, updated_at = ?3 \
             WHERE sync_folder = ?4 AND file_identity_id = ?5 AND remote_hash = ?6 \
               AND ((status = 'synced' AND remote_seq < ?1) OR status = 'error_download')",
        )?;
        for hold in holds {
            held += stmt.execute(rusqlite::params![
                hold.remote.seq,
                hold.remote.content_seq,
                id_now(),
                folder_id,
                hold.identity,
                hold.remote_hash
            ])?;
        }
    }
    tx.commit()?;
    Ok(held)
}

/// A newer relay version of content a row already holds ([`hold_versions`]).
#[derive(Debug, Clone)]
pub struct HeldVersion {
    pub identity: String,
    pub remote_hash: String,
    pub remote: RemoteVersion,
}

/// Hand the `synced` file row at `rel` from identity `from` to `to`, the relay's
/// live file at that path with the same bytes, recording `to`'s version. Only
/// while the row is `from`'s (or `to`'s at no newer version), `synced` and
/// holding `remote_hash`. Returns whether the row is `to`'s.
pub fn hand_over_identical_row(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    from: &str,
    to: &str,
    remote_hash: &str,
    remote: RemoteVersion,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET file_identity_id = ?1, remote_seq = ?2, \
         remote_content_seq = COALESCE(?3, remote_content_seq), updated_at = ?4, \
         sent_to_relay = 1 \
         WHERE sync_folder = ?5 AND relative_path = ?6 \
           AND (file_identity_id = ?7 OR (file_identity_id = ?1 AND remote_seq <= ?2)) \
           AND status = 'synced' AND is_directory = 0 AND remote_hash = ?8",
        rusqlite::params![
            to,
            remote.seq,
            remote.content_seq,
            id_now(),
            folder_id,
            rel,
            from,
            remote_hash
        ],
    )?;
    Ok(rows == 1)
}

/// The longest raw error a [`Failure`] keeps, in characters: enough for a
/// relay's message or an OS error with its path, short enough for every
/// projection that carries it.
pub const FAIL_DETAIL_MAX_CHARS: usize = 500;

/// Why a transfer failed, as the ledger records it beside an error status: the
/// reason clients branch on, and the raw error for a details view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: FailReason,
    pub detail: String,
}

impl Failure {
    /// A failure whose detail is `error` cut to [`FAIL_DETAIL_MAX_CHARS`].
    #[must_use]
    pub fn new(reason: FailReason, error: &impl std::fmt::Display) -> Self {
        Self {
            reason,
            detail: error
                .to_string()
                .chars()
                .take(FAIL_DETAIL_MAX_CHARS)
                .collect(),
        }
    }

    /// The failure a row in `status` shows for its stored `reason` and
    /// `detail`: `None` unless [`shown_reason`] shows one.
    #[must_use]
    pub fn shown(status: FileStatus, reason: &str, detail: String) -> Option<Self> {
        shown_reason(status, reason).map(|reason| Self { reason, detail })
    }
}

/// The reason a row in `status` shows for its stored `reason`: `None` unless
/// the row is in `error_upload` or `error_download`, so the reason an earlier
/// failure left on a row that has moved on is never read.
#[must_use]
pub fn shown_reason(status: FileStatus, reason: &str) -> Option<FailReason> {
    if matches!(status, FileStatus::ErrorUpload | FileStatus::ErrorDownload) {
        FailReason::parse(reason)
    } else {
        None
    }
}

/// Schedule a jittered upload retry on an `uploading` row: `error_upload`,
/// `retry_count` incremented, `next_retry_at` from [`crate::retry::delay_nanos`],
/// recording `failure`. Returns `false` when the row left `uploading` or the
/// ledger meanwhile, so there is nothing to retry.
pub fn schedule_upload_retry(
    conn: &Connection,
    id: i64,
    now_utc: i64,
    failure: &Failure,
) -> Result<bool, DbError> {
    let retry_count: i64 = conn
        .query_row(
            "SELECT retry_count FROM tracked_files WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let next = retry_count + 1;
    let delay = crate::retry::delay_nanos(next);
    let rows = conn.execute(
        "UPDATE tracked_files SET status = ?1, retry_count = ?2, next_retry_at = ?3, updated_at = ?4, \
         fail_reason = ?6, fail_detail = ?7 \
         WHERE id = ?5 AND status = 'uploading'",
        rusqlite::params![
            FileStatus::ErrorUpload.as_db_str(),
            next,
            now_utc + delay,
            now_utc,
            id,
            failure.reason.as_str(),
            failure.detail,
        ],
    )?;
    Ok(rows > 0)
}

/// Park an upload row as over the account's per-file limit: `error_upload` with
/// reason `file_too_large`, no retry scheduled. It leaves through
/// [`requeue_parked_that_fit`] or a content change. Applies only while the row
/// holds `file_hash` and is `pending`, `error_upload` or `uploading`; returns
/// `false` when the row moved.
pub fn park_too_large(
    conn: &Connection,
    id: i64,
    file_hash: &str,
    now_utc: i64,
    detail: &str,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET status = ?1, next_retry_at = 0, updated_at = ?2, \
         fail_reason = ?3, fail_detail = ?4 \
         WHERE id = ?5 AND file_hash = ?6 AND status IN ('pending','error_upload','uploading')",
        rusqlite::params![
            FileStatus::ErrorUpload.as_db_str(),
            now_utc,
            FailReason::FileTooLarge.as_str(),
            detail,
            id,
            file_hash,
        ],
    )?;
    Ok(rows > 0)
}

/// Queue again every parked row ([`park_too_large`]) whose file fits under
/// `max_file_size` (`0`: no limit): `pending`, with its retry count and
/// schedule reset, as a fresh change. Called when the relay publishes a limit
/// that may admit more than before. Returns how many rows it queued.
pub fn requeue_parked_that_fit(
    conn: &Connection,
    max_file_size: i64,
    now_utc: i64,
) -> Result<usize, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET status = ?1, retry_count = 0, next_retry_at = 0, updated_at = ?2 \
         WHERE status = 'error_upload' AND fail_reason = ?3 AND (?4 = 0 OR file_size <= ?4)",
        rusqlite::params![
            FileStatus::Pending.as_db_str(),
            now_utc,
            FailReason::FileTooLarge.as_str(),
            max_file_size,
        ],
    )?;
    Ok(rows)
}

/// Queue the directory `identity` as a create again after the relay answered
/// `parent_unknown` for a row placed in it, forgetting its ordering and any
/// queued rename. A directory the relay was thought to hold restarts with a
/// fresh retry count; one already queued keeps its count and backoff. Returns
/// `false` when no `synced`, `pending` or `error_upload` directory matched.
pub fn requeue_directory_create(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    now_utc: i64,
) -> Result<bool, DbError> {
    // Every `SET` expression reads the row as it was before the update.
    let rows = conn.execute(
        "UPDATE tracked_files SET \
           status = CASE WHEN status = 'synced' OR remote_seq > 0 THEN 'pending' ELSE status END, \
           retry_count = CASE WHEN status = 'synced' OR remote_seq > 0 THEN 0 ELSE retry_count END, \
           next_retry_at = CASE WHEN status = 'synced' OR remote_seq > 0 THEN 0 ELSE next_retry_at END, \
           old_path = '', remote_seq = 0, sent_to_relay = 0, updated_at = ?3 \
         WHERE sync_folder = ?1 AND file_identity_id = ?2 AND is_directory = 1 \
           AND status IN ('synced','pending','error_upload')",
        rusqlite::params![folder_id, identity, now_utc],
    )?;
    Ok(rows > 0)
}

/// CAS-delete a `pending_delete` row after its announce. 0 rows = the path was
/// resurrected (a new create flipped it back to `pending`) -> leave it.
pub fn delete_if_pending_delete(conn: &Connection, id: i64) -> Result<bool, DbError> {
    let rows = conn.execute(
        "DELETE FROM tracked_files WHERE id = ?1 AND status = 'pending_delete'",
        [id],
    )?;
    Ok(rows > 0)
}

/// Give a file row whose file came back while its delete was being announced a
/// new identity, so its upload is a file the relay has never seen. Applies only
/// to a file row still named `identity` and queued (`pending` or
/// `error_upload`); returns whether the row was reissued.
pub fn reissue_identity_after_delete(
    conn: &Connection,
    id: i64,
    identity: &str,
    now_utc: i64,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET file_identity_id = ?1, old_path = '', remote_hash = '', \
         remote_seq = 0, remote_content_seq = 0, version = 1, sent_to_relay = 0, updated_at = ?2 \
         WHERE id = ?3 AND file_identity_id = ?4 AND is_directory = 0 \
         AND status IN ('pending', 'error_upload')",
        rusqlite::params![uuid::Uuid::new_v4().to_string(), now_utc, id, identity],
    )?;
    Ok(rows > 0)
}

/// Detach every `ignored` row from the relay identity `identity`, which a peer
/// moved or changed: each takes a new identity and drops the relay's state, so
/// un-ignoring it later uploads it as a separate file. The file on disk is not
/// touched. Returns whether a row was detached.
pub fn detach_ignored(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    now_utc: i64,
) -> Result<bool, DbError> {
    let ids: Vec<i64> = conn
        .prepare(
            "SELECT id FROM tracked_files \
             WHERE sync_folder = ?1 AND file_identity_id = ?2 AND status = ?3",
        )?
        .query_map(
            (folder_id, identity, FileStatus::Ignored.as_db_str()),
            |r| r.get(0),
        )?
        .collect::<Result<_, _>>()?;
    for id in &ids {
        conn.execute(
            "UPDATE tracked_files SET file_identity_id = ?1, old_path = '', remote_hash = '', \
             remote_seq = 0, remote_content_seq = 0, version = 1, sent_to_relay = 0, \
             ignored_from = ?2, updated_at = ?3 WHERE id = ?4",
            rusqlite::params![
                uuid::Uuid::new_v4().to_string(),
                FileStatus::Pending.as_db_str(),
                now_utc,
                id
            ],
        )?;
    }
    Ok(!ids.is_empty())
}

/// The transition [`upsert_watched`] applied to a row, which the overflow rescan
/// turns into the activity feed event the live watcher would have emitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchedUpsert {
    /// A brand-new row was inserted as `pending` (feed: `created`).
    Inserted,
    /// A `pending_delete` tombstone whose file reappeared on disk was flipped
    /// back to `pending` (feed: `created`).
    Revived,
    /// An existing live row's content changed; flipped back to `pending`
    /// (feed: `modified`).
    Modified,
    /// No write: the file matched a live row, or an in-flight download owns the
    /// row (no feed event).
    Unchanged,
}

/// The watcher write path for a created or modified file, hashed by the caller.
/// A new path is inserted as `pending` at version 1; changed content, or a
/// tombstone whose file reappeared, becomes `pending` with `version` bumped and
/// the retry schedule reset. An unchanged row, or one an in-flight download
/// owns, is left as it is.
#[expect(
    clippy::too_many_arguments,
    reason = "the full watched-row content (folder/rel + hash/size/mtime/is_dir + now) on one SQL helper"
)]
pub fn upsert_watched(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    hash: &str,
    size: i64,
    mtime: i64,
    is_dir: bool,
    now: i64,
) -> Result<WatchedUpsert, DbError> {
    let stored: Option<(String, i64, String)> = match conn.query_row(
        "SELECT file_hash, file_size, status FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };

    match stored {
        None => {
            let identity = uuid::Uuid::new_v4().to_string();
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, old_path, status, \
                  file_size, file_hash, is_directory, last_modified, version, retry_count, \
                  next_retry_at, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, 1, 0, 0, ?9, ?9)",
                rusqlite::params![
                    identity,
                    rel,
                    folder_id,
                    FileStatus::Pending.as_db_str(),
                    size,
                    hash,
                    is_dir,
                    mtime,
                    now,
                ],
            )?;
            Ok(WatchedUpsert::Inserted)
        }
        Some((stored_hash, stored_size, stored_status)) => {
            let stored_status = FileStatus::from_db_str(&stored_status);
            // A tombstone whose file reappeared with the same bytes still revives.
            if stored_hash == hash
                && stored_size == size
                && stored_status != FileStatus::PendingDelete
            {
                return Ok(WatchedUpsert::Unchanged);
            }
            // A download in flight owns this row; it keeps diverged local bytes as a conflict copy.
            if stored_status == FileStatus::Downloading {
                return Ok(WatchedUpsert::Unchanged);
            }
            conn.execute(
                "UPDATE tracked_files SET \
                 file_hash = ?1, file_size = ?2, last_modified = ?3, status = ?4, \
                 version = version + 1, retry_count = 0, next_retry_at = 0, updated_at = ?5 \
                 WHERE relative_path = ?6 AND sync_folder = ?7",
                rusqlite::params![
                    hash,
                    size,
                    mtime,
                    FileStatus::Pending.as_db_str(),
                    now,
                    rel,
                    folder_id,
                ],
            )?;
            // A revived tombstone is a re-create; any other update is a content change.
            if stored_status == FileStatus::PendingDelete {
                Ok(WatchedUpsert::Revived)
            } else {
                Ok(WatchedUpsert::Modified)
            }
        }
    }
}

/// What a walked path holds when a rescan comes to write it, as the caller's
/// check inside the writer answers ([`upsert_rescanned`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkedPath {
    /// The path holds what the walk read there.
    AsWalked,
    /// The path no longer holds what the walk read: something changed it
    /// after the walk, and the walk's reading of it is stale.
    Changed,
    /// One of the engine's writes is in flight at the path, so what the walk
    /// read there can be that write half done.
    Busy,
}

/// What [`upsert_rescanned`] did with one walked path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RescanUpsert {
    /// Written as the watcher writes a change it saw ([`upsert_watched`]).
    Applied(WatchedUpsert),
    /// The path changed after the walk ([`WalkedPath::Changed`]): nothing
    /// written. Whatever changed it is recorded by its own writer (the
    /// watcher, a download, a rename).
    Changed,
    /// An engine write was in flight at the path ([`WalkedPath::Busy`]):
    /// nothing written, and the path is worth another look once it is done.
    Busy,
    /// The path is as walked but its row was written after the walk with other
    /// content: nothing written, and the path is worth another look.
    Superseded,
}

/// Whether the ledger holds a row at `rel` in `folder_id`.
pub fn is_tracked(conn: &Connection, folder_id: &str, rel: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2)",
        (rel, folder_id),
        |r| r.get(0),
    )?)
}

/// The overflow rescan's write for one walked path, decided inside the writer.
/// `walked(tracked)` is the caller's disk check of the path ([`WalkedPath`]);
/// then a row written after `observed_at` supersedes the walk's reading; then
/// the row is written with [`upsert_watched`], along with its file ID.
pub fn upsert_rescanned(
    conn: &Connection,
    folder_id: &str,
    row: &ScanRow,
    observed_at: i64,
    now: i64,
    walked: impl FnOnce(bool) -> WalkedPath,
) -> Result<RescanUpsert, DbError> {
    let stored: Option<(i64, String, i64, String)> = match conn.query_row(
        "SELECT updated_at, file_hash, file_size, status FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2",
        (&row.relative_path, folder_id),
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    match walked(stored.is_some()) {
        WalkedPath::Changed => return Ok(RescanUpsert::Changed),
        WalkedPath::Busy => return Ok(RescanUpsert::Busy),
        WalkedPath::AsWalked => {}
    }
    if let Some((updated_at, hash, size, status)) = stored
        && updated_at > observed_at
    {
        let agrees = hash == row.file_hash
            && size == row.file_size
            && FileStatus::from_db_str(&status) != FileStatus::PendingDelete;
        return Ok(if agrees {
            RescanUpsert::Applied(WatchedUpsert::Unchanged)
        } else {
            RescanUpsert::Superseded
        });
    }
    let transition = upsert_watched(
        conn,
        folder_id,
        &row.relative_path,
        &row.file_hash,
        row.file_size,
        row.mtime_nanos,
        row.is_directory,
        now,
    )?;
    record_file_id(conn, folder_id, &row.relative_path, row.file_id.as_ref())?;
    record_hashed_stat(conn, folder_id, row, observed_at)?;
    Ok(RescanUpsert::Applied(transition))
}

/// True iff a file row is waiting on its first fetch: `downloading` or
/// `error_download` with no content recorded, so none of its bytes has ever
/// been on this disk. A fetch of a newer version is not one: the row keeps the
/// hash of the version its path still holds until the fetch settles.
fn awaits_first_fetch(status: FileStatus, is_directory: bool, file_hash: &str) -> bool {
    matches!(status, FileStatus::Downloading | FileStatus::ErrorDownload)
        && !is_directory
        && file_hash.is_empty()
}

/// True iff the row's node was placed on this disk, so the node leaving its path
/// is the user's doing and the node at another path is the row moved there:
/// every status that [counts as a local deletion when absent](FileStatusExt::counts_as_local_deletion_when_absent),
/// and a file whose fetch of a newer version is in flight or failed. A first
/// fetch ([`awaits_first_fetch`]) and a directory being fetched are not.
#[must_use]
pub fn node_was_placed(status: FileStatus, is_directory: bool, file_hash: &str) -> bool {
    status.counts_as_local_deletion_when_absent()
        || (matches!(status, FileStatus::Downloading | FileStatus::ErrorDownload)
            && !is_directory
            && !awaits_first_fetch(status, is_directory, file_hash))
}

/// The watcher write path for a deleted file: a row never sent to the relay is
/// deleted outright, any other row becomes `pending_delete`. An absent row, a
/// tombstone, or a file whose bytes never reached this disk
/// ([`awaits_first_fetch`]) is left alone. Returns `Some(is_directory)` when a
/// row changed, `None` otherwise.
pub fn delete_watched(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    now: i64,
) -> Result<Option<bool>, DbError> {
    let row: Option<(i64, String, bool, bool, String)> = match conn.query_row(
        "SELECT id, status, sent_to_relay, is_directory, file_hash FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)? != 0,
                r.get::<_, String>(4)?,
            ))
        },
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };

    let Some((id, status, sent_to_relay, is_directory, file_hash)) = row else {
        return Ok(None);
    };
    let status = FileStatus::from_db_str(&status);
    if status == FileStatus::PendingDelete {
        return Ok(None);
    }
    if awaits_first_fetch(status, is_directory, &file_hash) {
        return Ok(None);
    }
    if sent_to_relay {
        conn.execute(
            "UPDATE tracked_files SET status = ?1, retry_count = 0, next_retry_at = 0, updated_at = ?2 \
             WHERE id = ?3",
            rusqlite::params![FileStatus::PendingDelete.as_db_str(), now, id],
        )?;
    } else {
        conn.execute("DELETE FROM tracked_files WHERE id = ?1", [id])?;
    }
    Ok(Some(is_directory))
}

/// [`delete_watched`] guarded for the deletion diff, decided inside the writer:
/// the row must still count as a local deletion when absent, and `spared` (the
/// caller's check of the path) must be false. Returns the row's kind (`true`
/// for a directory) when this call tombstoned or dropped it, `None` otherwise.
pub fn delete_watched_if_vanished(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    now: i64,
    spared: impl FnOnce() -> bool,
) -> Result<Option<bool>, DbError> {
    let status: Option<String> = match conn.query_row(
        "SELECT status FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| r.get(0),
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    let Some(status) = status else {
        return Ok(None);
    };
    if !FileStatus::from_db_str(&status).counts_as_local_deletion_when_absent() || spared() {
        return Ok(None);
    }
    delete_watched(conn, folder_id, rel, now)
}

/// What a tombstone's row recorded of its node, for the caller's check of the
/// path it is about to announce deleted ([`confirm_tombstone`]).
#[derive(Debug, Clone)]
pub struct TombstonedNode {
    pub is_directory: bool,
    pub file_id: Option<FileId>,
    pub file_size: i64,
    pub last_modified: i64,
}

/// What the file at a tombstone's path holds, read outside the writer for
/// [`confirm_tombstone`]: the plaintext and wire hashes of its bytes, and the
/// length and modification time it had when they were read.
#[derive(Debug, Clone)]
pub struct NodeContent {
    pub file_hash: String,
    pub wire_hash: String,
    pub file_size: i64,
    pub last_modified: i64,
}

/// What a tombstone's path holds right before its delete is announced, as
/// the caller's check answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeAtPath {
    /// Nothing the walk would see: the node is gone.
    Absent,
    /// Nothing the walk would see, while one of the engine's writes is in
    /// flight there: a move of the engine's has emptied the path, and its
    /// ledger commit is still to come.
    Busy,
    /// The node the row recorded: the file IDs name one node.
    SameNode,
    /// A node that looks like the one the row recorded, where either side has
    /// no file ID to tell: the same kind, and for a file the same length and
    /// modification time.
    Alike,
    /// Another node took the path after the delete.
    Other,
}

/// What [`confirm_tombstone`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TombstoneCheck {
    /// Announce the delete.
    Announce,
    /// The row is no longer this tombstone (revived, moved or dropped since
    /// the pass read it): leave it to a later pass.
    Changed,
    /// One of the engine's writes is in flight at the empty path
    /// ([`NodeAtPath::Busy`]): leave it to a later pass, which reads the row
    /// the write commits.
    Busy,
    /// The file the row recorded is still at its path, but its bytes could
    /// not be read: leave it to a later pass.
    Unread,
    /// The node the row recorded is still at its path, so the tombstone was
    /// not the user's delete: the row went back to this status.
    Restored(FileStatus),
}

/// The last check before a tombstone is announced, decided inside the writer:
/// the row `id` must still be a tombstone at `rel`, and `at_path` checks the disk
/// against [`TombstonedNode`]. An empty or retaken path is announced; a recorded
/// node still there is restored to `synced` when proven the same node holding
/// what the relay holds, else to `pending`, recording `content` for a file.
pub fn confirm_tombstone(
    conn: &Connection,
    id: i64,
    rel: &str,
    content: Option<&NodeContent>,
    now: i64,
    at_path: impl FnOnce(&TombstonedNode) -> NodeAtPath,
) -> Result<TombstoneCheck, DbError> {
    type Row = (String, String, TombstonedNode, String, String, i64, bool);
    let row: Option<Row> = match conn.query_row(
        "SELECT status, relative_path, is_directory, fs_id, fs_birth, file_size, last_modified, \
         old_path, remote_hash, remote_seq, sent_to_relay FROM tracked_files WHERE id = ?1",
        [id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                TombstonedNode {
                    is_directory: r.get::<_, i64>(2)? != 0,
                    file_id: stored_file_id(r.get(3)?, r.get(4)?),
                    file_size: r.get(5)?,
                    last_modified: r.get(6)?,
                },
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)? != 0,
            ))
        },
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    let Some((status, path, node, old_path, remote_hash, remote_seq, sent)) = row else {
        return Ok(TombstoneCheck::Changed);
    };
    if FileStatus::from_db_str(&status) != FileStatus::PendingDelete || path != rel {
        return Ok(TombstoneCheck::Changed);
    }
    let proven = match at_path(&node) {
        NodeAtPath::Absent | NodeAtPath::Other => return Ok(TombstoneCheck::Announce),
        NodeAtPath::Busy => return Ok(TombstoneCheck::Busy),
        NodeAtPath::SameNode => true,
        NodeAtPath::Alike => false,
    };
    let restored = |relay_holds: bool| {
        if proven && relay_holds && remote_seq > 0 && old_path.is_empty() {
            FileStatus::Synced
        } else {
            FileStatus::Pending
        }
    };
    if node.is_directory {
        let status = restored(sent);
        conn.execute(
            "UPDATE tracked_files SET status = ?1, retry_count = 0, next_retry_at = 0, updated_at = ?2 \
             WHERE id = ?3",
            rusqlite::params![status.as_db_str(), now, id],
        )?;
        return Ok(TombstoneCheck::Restored(status));
    }
    let Some(content) = content else {
        return Ok(TombstoneCheck::Unread);
    };
    let status = restored(!remote_hash.is_empty() && content.wire_hash == remote_hash);
    conn.execute(
        "UPDATE tracked_files SET status = ?1, file_hash = ?2, file_size = ?3, last_modified = ?4, \
         retry_count = 0, next_retry_at = 0, updated_at = ?5 WHERE id = ?6",
        rusqlite::params![
            status.as_db_str(),
            content.file_hash,
            content.file_size,
            content.last_modified,
            now,
            id
        ],
    )?;
    Ok(TombstoneCheck::Restored(status))
}

/// Untrack the row at `rel` because its path now matches the effective ignorer:
/// it becomes `ignored` without a tombstone, keeping its identity, hashes and
/// version for [`restore_ignored_or_drop`] and its previous status in
/// `ignored_from`. The file on disk is untouched; an absent or already `ignored`
/// row is left as it is.
pub fn mark_ignored(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE tracked_files SET ignored_from = status, status = ?1, retry_count = 0, \
         next_retry_at = 0, updated_at = ?2 \
         WHERE relative_path = ?3 AND sync_folder = ?4 AND status != ?1",
        rusqlite::params![FileStatus::Ignored.as_db_str(), now, rel, folder_id],
    )?;
    Ok(())
}

/// What one [`restore_ignored_or_drop`] did to the row at its path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoredRestore {
    /// The file is on disk and the relay holds what the row does → back to
    /// `synced`.
    RestoredSynced,
    /// The file is on disk and holds a change the relay never got (a new file,
    /// or an edit or a rename still unsent when the path was ignored) → back to
    /// `pending`, so it uploads.
    RestoredPending,
    /// The file is gone, and its delete was made, unsent, while the path still
    /// synced → back to `pending_delete`, so the delete is sent.
    RestoredDelete,
    /// The file is gone and was not deleted before the ignore → the row is
    /// deleted outright, never tombstoned.
    Dropped,
    /// Nothing to lift: no row at the path, or one that is not `ignored`.
    NoOp,
}

/// Un-ignore the row at `rel`, decided inside the writer, where `present` is the
/// caller's disk check ([`crate::scan::present_for_walk`]). The row returns to
/// the status [`restored_status`] picks: a gone file deleted before the ignore
/// returns to `pending_delete`, and any other gone file is dropped (never
/// tombstoned), so the relay's copy, if any, downloads again. A row that is not
/// `ignored` is [`IgnoredRestore::NoOp`].
pub fn restore_ignored_or_drop(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    now: i64,
    present: impl FnOnce() -> bool,
) -> Result<IgnoredRestore, DbError> {
    let row: Option<(i64, String, String, String)> = match conn.query_row(
        "SELECT id, status, ignored_from, remote_hash FROM tracked_files \
         WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        },
    ) {
        Ok(found) => Some(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    let Some((id, status, ignored_from, remote_hash)) = row else {
        return Ok(IgnoredRestore::NoOp);
    };
    if FileStatus::from_db_str(&status) != FileStatus::Ignored {
        return Ok(IgnoredRestore::NoOp);
    }
    let Some(restored) = restored_status(FileStatus::parse(&ignored_from), present(), &remote_hash)
    else {
        conn.execute("DELETE FROM tracked_files WHERE id = ?1", [id])?;
        return Ok(IgnoredRestore::Dropped);
    };
    conn.execute(
        "UPDATE tracked_files SET status = ?1, ignored_from = '', retry_count = 0, \
         next_retry_at = 0, updated_at = ?2 WHERE id = ?3",
        rusqlite::params![restored.as_db_str(), now, id],
    )?;
    Ok(match restored {
        FileStatus::Synced => IgnoredRestore::RestoredSynced,
        FileStatus::PendingDelete => IgnoredRestore::RestoredDelete,
        _ => IgnoredRestore::RestoredPending,
    })
}

/// The status an `ignored` row returns to on un-ignore, from its `ignored_from`
/// status, whether its file is `present`, and its `remote_hash`. A present file
/// with an unsent change returns to `pending`, a gone file deleted before the
/// ignore to `pending_delete`, and `None` (any other gone file) drops the row.
fn restored_status(
    ignored_from: Option<FileStatus>,
    present: bool,
    remote_hash: &str,
) -> Option<FileStatus> {
    match (ignored_from, present) {
        (Some(FileStatus::PendingDelete), false) => Some(FileStatus::PendingDelete),
        (_, false) => None,
        (
            Some(
                FileStatus::Pending
                | FileStatus::Uploading
                | FileStatus::ErrorUpload
                | FileStatus::PendingDelete,
            ),
            true,
        ) => Some(FileStatus::Pending),
        (Some(FileStatus::Synced), true) => Some(FileStatus::Synced),
        (_, true) if remote_hash.is_empty() => Some(FileStatus::Pending),
        (_, true) => Some(FileStatus::Synced),
    }
}

/// Record the filesystem identity of the node at `rel` on its row, or clear it
/// when `None` (a nested mount or a filesystem without stable IDs). Leaves the
/// row's write time alone; a no-op on an absent row.
pub fn record_file_id(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    file_id: Option<&FileId>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE tracked_files SET fs_id = ?1, fs_birth = ?2 \
         WHERE relative_path = ?3 AND sync_folder = ?4",
        rusqlite::params![
            file_id.map(FileId::number),
            file_id.and_then(FileId::birth_ns),
            rel,
            folder_id,
        ],
    )?;
    Ok(())
}

/// Every file of `folder_id` a walk may take as unchanged without reading it,
/// by path: live file rows whose stat a walk recorded ([`record_hashed_stat`]).
/// The walk checks the stat on disk with [`RecordedFile::vouches_for`].
pub fn recorded_files(conn: &Connection, folder_id: &str) -> Result<RecordedFiles, DbError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, file_hash, file_size, last_modified, stat_ctime, hashed_at, fs_id, fs_birth \
         FROM tracked_files \
         WHERE sync_folder = ?1 AND is_directory = 0 AND file_hash != '' AND hashed_at > 0 \
           AND status NOT IN (?2, ?3, ?4)",
    )?;
    let rows = stmt
        .query_map(
            rusqlite::params![
                folder_id,
                FileStatus::PendingDelete.as_db_str(),
                FileStatus::Downloading.as_db_str(),
                FileStatus::Ignored.as_db_str(),
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    RecordedFile {
                        file_hash: r.get(1)?,
                        file_size: r.get(2)?,
                        mtime_nanos: r.get(3)?,
                        ctime_nanos: r.get(4)?,
                        hashed_at: r.get(5)?,
                        file_id: stored_file_id(r.get(6)?, r.get(7)?),
                    },
                ))
            },
        )?
        .collect::<Result<RecordedFiles, _>>()?;
    Ok(rows)
}

/// Record the stat a walk took of `row`'s file at `hashed_at`, so a later walk
/// can take it as unchanged unread ([`recorded_files`]). Written only while the
/// row records the content the walk read, as a live file no download owns; a
/// directory or a [`ScanRow::reused`] row records nothing. Leaves the row's
/// write time alone.
pub fn record_hashed_stat(
    conn: &Connection,
    folder_id: &str,
    row: &ScanRow,
    hashed_at: i64,
) -> Result<(), DbError> {
    if row.is_directory || row.reused {
        return Ok(());
    }
    conn.execute(
        "UPDATE tracked_files SET last_modified = ?1, stat_ctime = ?2, hashed_at = ?3 \
         WHERE relative_path = ?4 AND sync_folder = ?5 AND is_directory = 0 \
           AND file_hash = ?6 AND file_size = ?7 AND status NOT IN (?8, ?9)",
        rusqlite::params![
            row.mtime_nanos,
            row.ctime_nanos,
            hashed_at,
            row.relative_path,
            folder_id,
            row.file_hash,
            row.file_size,
            FileStatus::PendingDelete.as_db_str(),
            FileStatus::Downloading.as_db_str(),
        ],
    )?;
    Ok(())
}

/// A row that recorded a given node number: a candidate for the node that
/// just appeared at another path ([`rows_holding_file_id`]).
#[derive(Debug, Clone)]
pub struct IdentifiedRow {
    pub relative_path: String,
    pub is_directory: bool,
    pub status: FileStatus,
    /// The plaintext SHA-256 the row recorded (empty for a directory and for a
    /// row that never held content), which [`node_was_placed`] reads.
    pub file_hash: String,
    pub file_id: FileId,
}

/// Every row of `folder_id` whose recorded node number is `number`, other than
/// the one at `except_rel`. Usually none or one; the caller confirms the birth
/// time and that the row's path is gone before pairing.
pub fn rows_holding_file_id(
    conn: &Connection,
    folder_id: &str,
    number: &[u8],
    except_rel: &str,
) -> Result<Vec<IdentifiedRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT relative_path, is_directory, status, file_hash, fs_id, fs_birth FROM tracked_files \
         WHERE sync_folder = ?1 AND fs_id = ?2 AND relative_path != ?3",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![folder_id, number, except_rel], |r| {
            let status_text: String = r.get(2)?;
            Ok(IdentifiedRow {
                relative_path: r.get(0)?,
                is_directory: r.get::<_, i64>(1)? != 0,
                status: FileStatus::from_db_str(&status_text),
                file_hash: r.get(3)?,
                file_id: FileId::from_stored(r.get(4)?, r.get(5)?),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The identity read back from a row's `fs_id` / `fs_birth` columns.
fn stored_file_id(number: Option<Vec<u8>>, birth_ns: Option<i64>) -> Option<FileId> {
    number.map(|n| FileId::from_stored(n, birth_ns))
}

/// Find a rename source for a file that just appeared at `new_rel` with content
/// `hash`: the most recently updated row at another path with that hash that is
/// `synced`, `pending_delete`, or fetching a newer version. Returns its path and
/// identity; the caller confirms the source is gone from disk. A row with an
/// unsent local edit is never matched.
pub fn find_rename_source(
    conn: &Connection,
    folder_id: &str,
    new_rel: &str,
    hash: &str,
) -> Result<Option<(String, String)>, DbError> {
    let found = conn
        .query_row(
            "SELECT relative_path, file_identity_id FROM tracked_files \
             WHERE sync_folder = ?1 AND file_hash = ?2 AND relative_path != ?3 \
               AND status IN ('synced','pending_delete','downloading','error_download') \
             ORDER BY updated_at DESC LIMIT 1",
            rusqlite::params![folder_id, hash, new_rel],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .map(Some);
    match found {
        Ok(v) => Ok(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

/// `path` rewritten through the longest of `moves` (`(from, to)` folder
/// paths) whose `from` is a folder above it, `None` when none is. One pass,
/// never chained: every `from` is in one coordinate system (the relay's, or
/// this disk's), so two folders swapping names each translate once.
#[must_use]
pub fn rebase_under_longest_prefix(path: &str, moves: &[(&str, &str)]) -> Option<String> {
    let (from, to) = moves
        .iter()
        .filter(|(from, _)| {
            path.len() > from.len()
                && path.starts_with(from)
                && path.as_bytes().get(from.len()) == Some(&b'/')
        })
        .max_by_key(|(from, _)| from.len())?;
    Some(format!("{to}{}", &path[from.len()..]))
}

/// The path the relay holds for the node this disk has at `path`: `path`
/// rewritten through the folders above it whose own rename is still queued (a
/// directory row's `old_path`). A rename in flight counts as sent.
fn relay_path_of(conn: &Connection, folder_id: &str, path: &str) -> Result<String, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT relative_path, old_path FROM tracked_files \
         WHERE sync_folder = ?1 AND is_directory = 1 AND old_path <> '' \
           AND status IN ('pending','error_upload')",
    )?;
    let renamed: Vec<(String, String)> = stmt
        .query_map([folder_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let moves: Vec<(&str, &str)> = renamed
        .iter()
        .map(|(here, there)| (here.as_str(), there.as_str()))
        .collect();
    Ok(rebase_under_longest_prefix(path, &moves).unwrap_or_else(|| path.to_owned()))
}

/// The `SET` terms a rename writes besides the path, as SQL over the moved row;
/// `old` is the parameter bound to where the relay holds the node. `old_path`
/// keeps the first unsent rename's source (`proj -> mid -> final` announces
/// `proj -> final`), and a row never sent stays a create.
fn renamed_terms(old: &str) -> String {
    format!(
        "old_path = CASE WHEN sent_to_relay = 0 THEN '' \
           WHEN old_path <> '' AND status IN ('pending','error_upload','pending_delete') \
             THEN old_path \
           ELSE {old} END, \
         version = CASE WHEN sent_to_relay = 0 THEN version ELSE version + 1 END"
    )
}

/// The watcher write path for a rename with a known source path: moves the row
/// from `old_rel` to `new_rel` as `pending` with the passed content, recording
/// `old_path` ([`renamed_terms`]); without a source row, it is [`upsert_watched`].
/// A row already at `new_rel` leaves the ledger, recorded as replaced
/// ([`replaced_identities::record`]) if the relay saw it, all in one transaction.
#[expect(
    clippy::too_many_arguments,
    reason = "the full moved-row content (paths + hash/size/mtime + now) on one SQL helper"
)]
pub fn rename_watched(
    conn: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    hash: &str,
    size: i64,
    mtime: i64,
    now: i64,
) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    rename_watched_in(&tx, folder_id, old_rel, new_rel, hash, size, mtime, now)?;
    tx.commit()?;
    Ok(())
}

/// [`rename_watched`] inside the caller's transaction.
#[expect(
    clippy::too_many_arguments,
    reason = "the full moved-row content (paths + hash/size/mtime + now) on one SQL helper"
)]
fn rename_watched_in(
    tx: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    hash: &str,
    size: i64,
    mtime: i64,
    now: i64,
) -> Result<(), DbError> {
    if old_rel == new_rel {
        return Ok(());
    }
    let source: Option<(i64, String)> = match tx.query_row(
        "SELECT id, file_identity_id FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2",
        (old_rel, folder_id),
        |r| Ok((r.get(0)?, r.get(1)?)),
    ) {
        Ok(v) => Some(v),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    let Some((source_id, source_identity)) = source else {
        // The file rename path, so never a directory.
        upsert_watched(tx, folder_id, new_rel, hash, size, mtime, false, now)?;
        return Ok(());
    };
    let occupant = read_occupant(tx, folder_id, new_rel)?;
    let relay_old = relay_path_of(tx, folder_id, old_rel)?;

    if let Some(displaced) = &occupant {
        tx.execute("DELETE FROM tracked_files WHERE id = ?1", [displaced.id])?;
        replaced_identities::record(
            tx,
            folder_id,
            &source_identity,
            replaced_identities::Displaced {
                file_identity_id: &displaced.file_identity_id,
                held_seq: displaced.remote_seq,
                held_content_seq: displaced.remote_content_seq,
                relative_path: new_rel,
                reached_relay: displaced.sent_to_relay,
            },
            now,
        )?;
    }
    tx.execute(
        &format!(
            "UPDATE tracked_files SET \
             relative_path = ?1, {}, file_hash = ?3, file_size = ?4, last_modified = ?5, \
             status = ?6, retry_count = 0, next_retry_at = 0, updated_at = ?7 \
             WHERE id = ?8",
            renamed_terms("?2")
        ),
        rusqlite::params![
            new_rel,
            relay_old,
            hash,
            size,
            mtime,
            FileStatus::Pending.as_db_str(),
            now,
            source_id,
        ],
    )?;
    Ok(())
}

/// What [`rename_watched_dir`] did with the source row and any row already at
/// the destination path, for the caller's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirRepoint {
    /// The destination path was free: the source row simply moved.
    Moved,
    /// A row never sent to the relay occupied the destination and was dropped.
    MovedDroppingYoungRow,
    /// A row that had reached the relay occupied the destination; it was
    /// tombstoned at the path the move vacated, so its delete is announced.
    MovedTombstoningYoungRow,
    /// No row at `old_rel`: there was nothing to repoint.
    NoSource,
}

impl DirRepoint {
    /// A short spelling for the expansion's log line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::MovedDroppingYoungRow => "moved_dropping_young_row",
            Self::MovedTombstoningYoungRow => "moved_tombstoning_young_row",
            Self::NoSource => "no_source",
        }
    }
}

/// The watcher write path for a directory rename: repoint the row at `old_rel`
/// to `new_rel` by path only, keeping its identity, refreshing `mtime` and
/// recording `old_path`. The moved row wins the destination; a young row already
/// there is dropped, or tombstoned at the vacated path if the relay saw it, all
/// in one transaction.
pub fn rename_watched_dir(
    conn: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    mtime: i64,
    now: i64,
) -> Result<DirRepoint, DbError> {
    let tx = conn.unchecked_transaction()?;
    let outcome = rename_watched_dir_in(&tx, folder_id, old_rel, new_rel, mtime, now)?;
    tx.commit()?;
    Ok(outcome)
}

/// [`rename_watched_dir`] inside the caller's transaction.
fn rename_watched_dir_in(
    tx: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    mtime: i64,
    now: i64,
) -> Result<DirRepoint, DbError> {
    if old_rel == new_rel {
        return Ok(DirRepoint::Moved);
    }
    let source_id: Option<i64> = match tx.query_row(
        "SELECT id FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2",
        (old_rel, folder_id),
        |r| r.get(0),
    ) {
        Ok(id) => Some(id),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    let Some(source_id) = source_id else {
        return Ok(DirRepoint::NoSource);
    };
    let occupant = read_occupant(tx, folder_id, new_rel)?;
    let relay_old = relay_path_of(tx, folder_id, old_rel)?;

    let mut outcome = DirRepoint::Moved;
    if let Some(ref young) = occupant {
        tx.execute("DELETE FROM tracked_files WHERE id = ?1", [young.id])?;
        outcome = if young.sent_to_relay {
            DirRepoint::MovedTombstoningYoungRow
        } else {
            DirRepoint::MovedDroppingYoungRow
        };
    }
    tx.execute(
        &format!(
            "UPDATE tracked_files SET \
             relative_path = ?1, {}, last_modified = ?3, status = ?4, \
             retry_count = 0, next_retry_at = 0, updated_at = ?5 \
             WHERE id = ?6",
            renamed_terms("?2")
        ),
        rusqlite::params![
            new_rel,
            relay_old,
            mtime,
            FileStatus::Pending.as_db_str(),
            now,
            source_id,
        ],
    )?;
    if outcome == DirRepoint::MovedTombstoningYoungRow {
        // Unwrap-free: the branch is only reachable through `occupant`.
        if let Some(young) = occupant {
            tx.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, old_path, status, \
                  file_size, file_hash, remote_hash, remote_seq, remote_content_seq, is_directory, \
                  last_modified, version, retry_count, next_retry_at, created_at, updated_at, \
                  sent_to_relay) \
                 VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0, 0, ?13, ?13, 1)",
                rusqlite::params![
                    young.file_identity_id,
                    old_rel,
                    folder_id,
                    FileStatus::PendingDelete.as_db_str(),
                    young.file_size,
                    young.file_hash,
                    young.remote_hash,
                    young.remote_seq,
                    young.remote_content_seq,
                    young.is_directory,
                    young.last_modified,
                    young.version + 1,
                    now,
                ],
            )?;
        }
    }
    Ok(outcome)
}

/// The row a repoint is about to displace from its destination path, read whole
/// so its tombstone can be re-parked with its identity, ordering and content.
struct Occupant {
    id: i64,
    file_identity_id: String,
    version: i64,
    sent_to_relay: bool,
    file_hash: String,
    remote_hash: String,
    remote_seq: i64,
    remote_content_seq: i64,
    file_size: i64,
    last_modified: i64,
    is_directory: bool,
}

fn read_occupant(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
) -> Result<Option<Occupant>, DbError> {
    match conn.query_row(
        "SELECT id, file_identity_id, sent_to_relay, version, file_hash, remote_hash, \
         remote_seq, file_size, last_modified, is_directory, remote_content_seq \
         FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| {
            Ok(Occupant {
                id: r.get(0)?,
                file_identity_id: r.get(1)?,
                sent_to_relay: r.get::<_, i64>(2)? != 0,
                version: r.get(3)?,
                file_hash: r.get(4)?,
                remote_hash: r.get(5)?,
                remote_seq: r.get(6)?,
                remote_content_seq: r.get(10)?,
                file_size: r.get(7)?,
                last_modified: r.get(8)?,
                is_directory: r.get::<_, i64>(9)? != 0,
            })
        },
    ) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

// --- reconcile / download path ---

/// One folder's row for `identity`, or `None`: the point lookup behind
/// `DELETE /api/files/remote`.
pub fn find_in_folder_by_identity(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
) -> Result<Option<LocalRow>, DbError> {
    match conn.query_row(
        "SELECT file_identity_id, relative_path, remote_hash, status, is_directory, remote_seq, \
         next_retry_at, old_path \
         FROM tracked_files WHERE sync_folder = ?1 AND file_identity_id = ?2",
        (folder_id, identity),
        |r| {
            let status_text: String = r.get(3)?;
            Ok(LocalRow {
                file_identity_id: r.get(0)?,
                relative_path: r.get(1)?,
                remote_hash: r.get(2)?,
                remote_seq: r.get(5)?,
                status: FileStatus::from_db_str(&status_text),
                next_retry_at: r.get(6)?,
                is_directory: r.get::<_, i64>(4)? != 0,
                old_path: r.get(7)?,
            })
        },
    ) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

/// What the ledger says the file at one path holds: its queue status and the
/// plaintext content it was last recorded with, so a caller can tell whether
/// the bytes on disk are something the relay never received.
#[derive(Debug, Clone)]
pub struct LocalContent {
    pub status: FileStatus,
    /// The plaintext SHA-256 recorded for the file (empty for a row that never
    /// held content: a first-ever fetch that failed, a directory).
    pub file_hash: String,
    pub file_size: i64,
    /// The file mtime in UTC nanos as of that recording.
    pub last_modified: i64,
}

/// The [`LocalContent`] of the row at `rel`, or `None` when the path holds no
/// row. Keyed on the path, which is unique per folder, unlike the identity.
pub fn content_at_path(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
) -> Result<Option<LocalContent>, DbError> {
    match conn.query_row(
        "SELECT status, file_hash, file_size, last_modified FROM tracked_files \
         WHERE sync_folder = ?1 AND relative_path = ?2",
        (folder_id, rel),
        |r| {
            let status_text: String = r.get(0)?;
            Ok(LocalContent {
                status: FileStatus::from_db_str(&status_text),
                file_hash: r.get(1)?,
                file_size: r.get(2)?,
                last_modified: r.get(3)?,
            })
        },
    ) {
        Ok(row) => Ok(Some(row)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

/// One node of a folder's ledger as the directory-rename expansion reads it:
/// the path, the node kind, the queue status and the plaintext `file_hash`,
/// which tells a moved file from a same-named stranger.
#[derive(Debug, Clone)]
pub struct LedgerNode {
    pub relative_path: String,
    /// The plaintext SHA-256 recorded for the node (empty for a directory and
    /// for a row that never held content).
    pub file_hash: String,
    pub is_directory: bool,
    pub status: FileStatus,
    /// The filesystem identity the row recorded for its node, if any.
    pub file_id: Option<FileId>,
    /// The relay ordering the row holds (`0` = none).
    pub remote_seq: i64,
}

impl LedgerNode {
    /// Whether this directory's rename carries the rows under it: the relay holds
    /// it and it is neither being deleted nor ignored. Otherwise each row under
    /// it is renamed on its own.
    #[must_use]
    pub fn carries_what_is_under_it(&self) -> bool {
        self.is_directory
            && self.remote_seq > 0
            && !matches!(self.status, FileStatus::PendingDelete | FileStatus::Ignored)
    }
}

/// Every node of one folder as [`LedgerNode`], read as one snapshot for the
/// directory-rename expansion.
pub fn list_folder_nodes(conn: &Connection, folder_id: &str) -> Result<Vec<LedgerNode>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {LEDGER_NODE_COLUMNS} FROM tracked_files WHERE sync_folder = ?1"
    ))?;
    let rows = stmt
        .query_map([folder_id], ledger_node_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The [`LedgerNode`] at `rel`, if the folder holds a row there.
pub fn node_at(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
) -> Result<Option<LedgerNode>, DbError> {
    match conn.query_row(
        &format!(
            "SELECT {LEDGER_NODE_COLUMNS} FROM tracked_files \
             WHERE sync_folder = ?1 AND relative_path = ?2"
        ),
        [folder_id, rel],
        ledger_node_from_row,
    ) {
        Ok(node) => Ok(Some(node)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

/// What showed a node a walk found at a new path to be the one a vanished row
/// recorded: the evidence a scanned move is decided on, and re-checked inside
/// the writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeProof {
    /// The file ID the row recorded names the walked node.
    FileId(FileId),
    /// The walked file holds exactly the bytes the row recorded: this
    /// plaintext hash.
    Content(String),
    /// A directory, which has no content of its own: the files that moved
    /// with it proved where it went.
    MovedFiles,
}

/// Whether the row at `rel` still records the node `proof` names, of the same
/// kind, and was placed on this disk ([`node_was_placed`]): the source check a
/// move decided from an earlier read repeats inside the writer.
pub fn still_holds_node(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    is_directory: bool,
    proof: &NodeProof,
) -> Result<bool, DbError> {
    Ok(node_at(conn, folder_id, rel)?.is_some_and(|n| {
        n.is_directory == is_directory
            && node_was_placed(n.status, n.is_directory, &n.file_hash)
            && match proof {
                NodeProof::FileId(live) => n
                    .file_id
                    .as_ref()
                    .is_some_and(|stored| live.names_same_node(stored)),
                NodeProof::Content(hash) => !hash.is_empty() && n.file_hash == *hash,
                NodeProof::MovedFiles => n.is_directory,
            }
    }))
}

/// The columns [`ledger_node_from_row`] reads, in its order.
const LEDGER_NODE_COLUMNS: &str =
    "relative_path, file_hash, is_directory, status, fs_id, fs_birth, remote_seq";

fn ledger_node_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LedgerNode> {
    let status_text: String = r.get(3)?;
    Ok(LedgerNode {
        relative_path: r.get(0)?,
        file_hash: r.get(1)?,
        is_directory: r.get::<_, i64>(2)? != 0,
        status: FileStatus::from_db_str(&status_text),
        file_id: stored_file_id(r.get(4)?, r.get(5)?),
        remote_seq: r.get(6)?,
    })
}

/// List every row in one folder, keyed for the reconcile-by-identity diff.
pub fn list_in_folder(conn: &Connection, folder_id: &str) -> Result<Vec<LocalRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT file_identity_id, relative_path, remote_hash, status, is_directory, remote_seq, \
         next_retry_at, old_path \
         FROM tracked_files WHERE sync_folder = ?1",
    )?;
    let rows = stmt
        .query_map([folder_id], |r| {
            let status_text: String = r.get(3)?;
            Ok(LocalRow {
                file_identity_id: r.get(0)?,
                relative_path: r.get(1)?,
                remote_hash: r.get(2)?,
                remote_seq: r.get(5)?,
                status: FileStatus::from_db_str(&status_text),
                next_retry_at: r.get(6)?,
                is_directory: r.get::<_, i64>(4)? != 0,
                old_path: r.get(7)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The status of the row at `rel` (the path is the `UNIQUE` key), `None` when
/// absent. The read half of the path-keyed download CAS helpers below; they run
/// serialized in the writer task, so a read-then-write here is atomic.
fn status_at_path(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
) -> Result<Option<FileStatus>, DbError> {
    match conn.query_row(
        "SELECT status FROM tracked_files WHERE relative_path = ?1 AND sync_folder = ?2",
        (rel, folder_id),
        |r| r.get::<_, String>(0),
    ) {
        Ok(s) => Ok(Some(FileStatus::from_db_str(&s))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(DbError::Query(e)),
    }
}

/// Mark a remote identity `downloading` before fetching its bytes, adopting it
/// at its target path (upsert by path, so a row there under another identity is
/// repointed). The single-flight gate for a fetch: a path holding a queued local
/// change, an ignored row or a fetch in flight is [`DownloadClaim::Refused`].
pub fn begin_download(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    identity: &str,
    now: i64,
) -> Result<DownloadClaim, DbError> {
    if let Some(status) = status_at_path(conn, folder_id, rel)? {
        if matches!(
            status,
            FileStatus::Pending
                | FileStatus::Uploading
                | FileStatus::ErrorUpload
                | FileStatus::PendingDelete
        ) {
            // A local change is queued: do not clobber it with a download.
            return Ok(DownloadClaim::Refused);
        }
        if status == FileStatus::Ignored {
            // An ignored file is outside sync: nothing downloads over it.
            return Ok(DownloadClaim::Refused);
        }
        if status == FileStatus::Downloading {
            // A fetch is already in flight for this path and owns the row.
            return Ok(DownloadClaim::Refused);
        }
        // The disk holds the old bytes until the fetch lands, so the row keeps
        // its versions; a claim that repoints the identity resets them.
        conn.execute(
            "UPDATE tracked_files SET status = ?2, \
             remote_seq = CASE WHEN file_identity_id = ?1 THEN remote_seq ELSE 0 END, \
             remote_content_seq = CASE WHEN file_identity_id = ?1 THEN remote_content_seq ELSE 0 END, \
             file_identity_id = ?1, sent_to_relay = 1, updated_at = ?3 \
             WHERE relative_path = ?4 AND sync_folder = ?5",
            rusqlite::params![
                identity,
                FileStatus::Downloading.as_db_str(),
                now,
                rel,
                folder_id,
            ],
        )?;
        Ok(DownloadClaim::Claimed {
            prior: Some(status),
        })
    } else {
        conn.execute(
            "INSERT INTO tracked_files \
             (file_identity_id, relative_path, sync_folder, old_path, status, \
              file_size, file_hash, last_modified, version, retry_count, next_retry_at, \
              created_at, updated_at, sent_to_relay) \
             VALUES (?1, ?2, ?3, '', ?4, 0, '', 0, 1, 0, 0, ?5, ?5, 1)",
            rusqlite::params![
                identity,
                rel,
                folder_id,
                FileStatus::Downloading.as_db_str(),
                now,
            ],
        )?;
        Ok(DownloadClaim::Claimed { prior: None })
    }
}

/// What [`begin_download`] did with the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadClaim {
    /// The row is `downloading`. `prior` is the status the path held before,
    /// which [`release_download`] restores, or `None` when the claim inserted
    /// the row.
    Claimed { prior: Option<FileStatus> },
    /// A queued local edit or an in-flight fetch owns the path this pass.
    Refused,
}

/// Release a `downloading` claim a pause halted, putting the row back to what
/// [`begin_download`] found: `prior = None` deletes it, `Some(status)` restores
/// that status, keeping the adopted identity. Returns `false` when the row
/// already left `downloading`.
pub fn release_download(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    prior: Option<FileStatus>,
    now: i64,
) -> Result<bool, DbError> {
    let rows = match prior {
        None => conn.execute(
            "DELETE FROM tracked_files \
             WHERE relative_path = ?1 AND sync_folder = ?2 AND status = 'downloading'",
            rusqlite::params![rel, folder_id],
        )?,
        Some(status) => conn.execute(
            "UPDATE tracked_files SET status = ?1, updated_at = ?2 \
             WHERE relative_path = ?3 AND sync_folder = ?4 AND status = 'downloading'",
            rusqlite::params![status.as_db_str(), now, rel, folder_id],
        )?,
    };
    Ok(rows == 1)
}

/// Adopt a manifest identity at `rel` as `synced` without downloading, since the
/// file on disk already hashes to the manifest's content. Upserts by path and
/// returns the status the path had before (`None` when inserted); a
/// `downloading` or `ignored` row is left untouched and its status returned.
#[expect(
    clippy::too_many_arguments,
    reason = "the full adopted-row content (folder/rel/identity + hash/version/size/mtime + now) on one SQL helper"
)]
pub fn adopt_synced_same_hash(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    identity: &str,
    plaintext_hash: &str,
    remote_hash: &str,
    remote: RemoteVersion,
    size: i64,
    mtime: i64,
    now: i64,
) -> Result<Option<FileStatus>, DbError> {
    let prior = status_at_path(conn, folder_id, rel)?;
    if matches!(prior, Some(FileStatus::Downloading | FileStatus::Ignored)) {
        return Ok(prior);
    }
    if prior.is_some() {
        conn.execute(
            "UPDATE tracked_files SET \
             file_identity_id = ?1, file_hash = ?2, remote_hash = ?3, remote_seq = ?4, \
             remote_content_seq = COALESCE(?11, remote_content_seq), file_size = ?5, last_modified = ?6, status = ?7, \
             old_path = '', retry_count = 0, next_retry_at = 0, updated_at = ?8, sent_to_relay = 1 \
             WHERE relative_path = ?9 AND sync_folder = ?10",
            rusqlite::params![
                identity,
                plaintext_hash,
                remote_hash,
                remote.seq,
                size,
                mtime,
                FileStatus::Synced.as_db_str(),
                now,
                rel,
                folder_id,
                remote.content_seq,
            ],
        )?;
    } else {
        conn.execute(
            "INSERT INTO tracked_files \
             (file_identity_id, relative_path, sync_folder, old_path, status, \
              file_size, file_hash, remote_hash, remote_seq, remote_content_seq, last_modified, \
              version, retry_count, next_retry_at, created_at, updated_at, sent_to_relay) \
             VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, COALESCE(?9, 0), ?10, 1, 0, 0, ?11, ?11, 1)",
            rusqlite::params![
                identity,
                rel,
                folder_id,
                FileStatus::Synced.as_db_str(),
                size,
                plaintext_hash,
                remote_hash,
                remote.seq,
                remote.content_seq,
                mtime,
                now,
            ],
        )?;
    }
    Ok(prior)
}

/// Adopt a manifest directory identity at `rel` as `synced` at version `remote`
/// after the directory was created on disk, upserting by path with no content.
/// Returns `false`, adopting nothing, when the path holds an `ignored` row or a
/// change a directory waits for ([`holds_a_change_a_directory_waits_for`]).
pub fn adopt_dir_synced(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    identity: &str,
    remote: RemoteVersion,
    mtime: i64,
    now: i64,
) -> Result<bool, DbError> {
    if holds_a_change_a_directory_waits_for(conn, folder_id, rel, identity)?
        || status_at_path(conn, folder_id, rel)? == Some(FileStatus::Ignored)
    {
        return Ok(false);
    }
    let rows = conn.execute(
        "UPDATE tracked_files SET \
         file_identity_id = ?1, file_hash = '', remote_hash = '', remote_seq = ?2, \
         remote_content_seq = COALESCE(?8, remote_content_seq), \
         file_size = 0, is_directory = 1, last_modified = ?3, status = ?4, old_path = '', \
         retry_count = 0, next_retry_at = 0, updated_at = ?5, sent_to_relay = 1 \
         WHERE relative_path = ?6 AND sync_folder = ?7",
        rusqlite::params![
            identity,
            remote.seq,
            mtime,
            FileStatus::Synced.as_db_str(),
            now,
            rel,
            folder_id,
            remote.content_seq,
        ],
    )?;
    if rows == 0 {
        conn.execute(
            "INSERT INTO tracked_files \
             (file_identity_id, relative_path, sync_folder, old_path, status, \
              file_size, file_hash, remote_hash, remote_seq, remote_content_seq, is_directory, \
              last_modified, version, retry_count, next_retry_at, created_at, updated_at, \
              sent_to_relay) \
             VALUES (?1, ?2, ?3, '', ?4, 0, '', '', ?5, COALESCE(?6, 0), 1, ?7, 1, 0, 0, ?8, ?8, 1)",
            rusqlite::params![
                identity,
                rel,
                folder_id,
                FileStatus::Synced.as_db_str(),
                remote.seq,
                remote.content_seq,
                mtime,
                now,
            ],
        )?;
    }
    Ok(true)
}

/// True iff the row at `rel` belongs to another identity than `identity` and
/// holds an unsent local change other than its own creation, which a peer's
/// directory waits for: [`FileStatusExt::holds_unsent_local_change`] without
/// [`LocalRow::holds_only_an_unsent_create`].
pub fn holds_a_change_a_directory_waits_for(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    identity: &str,
) -> Result<bool, DbError> {
    Ok(conn.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM tracked_files \
             WHERE sync_folder = ?1 AND relative_path = ?2 AND file_identity_id <> ?3 \
               AND status IN {UNSENT_LOCAL_CHANGE_SQL} \
               AND NOT (status IN ('pending','error_upload') AND old_path = ''))"
        ),
        rusqlite::params![folder_id, rel, identity],
        |r| r.get(0),
    )?)
}

/// After a successful download, mark the `downloading` row at `rel` `synced`
/// with the plaintext hash of the placed bytes. Returns `false` when the row
/// already left `downloading` (a newer local change, a delete or a folder
/// removal), so the caller announces no settle.
#[expect(
    clippy::too_many_arguments,
    reason = "the full synced-row content (folder/rel/identity + hash/version/size/mtime + now) on one SQL helper"
)]
pub fn mark_synced_preserving_newer(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    identity: &str,
    plaintext_hash: &str,
    remote_hash: &str,
    remote: RemoteVersion,
    size: i64,
    mtime: i64,
    now: i64,
) -> Result<bool, DbError> {
    let rows = conn.execute(
        "UPDATE tracked_files SET \
         file_identity_id = ?1, file_hash = ?2, remote_hash = ?3, remote_seq = ?4, \
         remote_content_seq = COALESCE(?11, remote_content_seq), \
         file_size = ?5, last_modified = ?6, status = ?7, old_path = '', retry_count = 0, \
         next_retry_at = 0, updated_at = ?8 \
         WHERE relative_path = ?9 AND sync_folder = ?10 AND status = 'downloading'",
        rusqlite::params![
            identity,
            plaintext_hash,
            remote_hash,
            remote.seq,
            size,
            mtime,
            FileStatus::Synced.as_db_str(),
            now,
            rel,
            folder_id,
            remote.content_seq,
        ],
    )?;
    Ok(rows == 1)
}

/// The schedule [`fail_download`] wrote on the row it failed: which attempt
/// has just failed and when the next one may run, for the caller's warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadRetry {
    /// The number of consecutive failed fetches of this row, this one included.
    pub retry_count: i64,
    /// UTC nanos before which the entry must not be fetched again.
    pub next_retry_at: i64,
}

/// Fail a `downloading` row: `error_download`, recording `failure`, with its
/// retry scheduled from [`crate::retry::delay_nanos`]. Returns `None` when the
/// row already left `downloading`, so there is nothing to retry.
pub fn fail_download(
    conn: &Connection,
    folder_id: &str,
    rel: &str,
    now: i64,
    failure: &Failure,
) -> Result<Option<DownloadRetry>, DbError> {
    let retry_count: i64 = conn
        .query_row(
            "SELECT retry_count FROM tracked_files \
             WHERE relative_path = ?1 AND sync_folder = ?2",
            rusqlite::params![rel, folder_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let next = retry_count + 1;
    let next_retry_at = now + crate::retry::delay_nanos(next);
    let rows = conn.execute(
        "UPDATE tracked_files SET status = ?1, retry_count = ?2, next_retry_at = ?3, \
         updated_at = ?4, fail_reason = ?7, fail_detail = ?8 \
         WHERE relative_path = ?5 AND sync_folder = ?6 AND status = 'downloading'",
        rusqlite::params![
            FileStatus::ErrorDownload.as_db_str(),
            next,
            next_retry_at,
            now,
            rel,
            folder_id,
            failure.reason.as_str(),
            failure.detail,
        ],
    )?;
    if rows == 1 {
        Ok(Some(DownloadRetry {
            retry_count: next,
            next_retry_at,
        }))
    } else {
        Ok(None)
    }
}

/// The folders holding at least one `error_download` row whose retry is due
/// (`0 < next_retry_at <= now_utc`, in UTC), for the poll loop to reconcile.
pub fn folders_with_due_download_retry(
    conn: &Connection,
    now_utc: i64,
) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT sync_folder FROM tracked_files \
         WHERE status = 'error_download' AND next_retry_at > 0 AND next_retry_at <= ?1",
    )?;
    let rows = stmt
        .query_map([now_utc], |r| r.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(rows)
}

/// Apply a peer's pure rename locally: repoint the row of `identity` to
/// `new_rel`, recording the rename's version, and settle an `error_download`
/// row as `synced`. Any row of another identity at `new_rel` is dropped first,
/// announcing nothing. A directory row carries its descendants' rows with it in
/// the same transaction ([`CarriedChildren`]).
pub fn apply_local_rename(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    new_rel: &str,
    remote: RemoteVersion,
    now: i64,
) -> Result<CarriedChildren, DbError> {
    let source: Option<(String, bool)> = match conn.query_row(
        "SELECT relative_path, is_directory FROM tracked_files \
         WHERE sync_folder = ?1 AND file_identity_id = ?2",
        (folder_id, identity),
        |r| Ok((r.get(0)?, r.get(1)?)),
    ) {
        Ok(row) => Some(row),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(e) => return Err(DbError::Query(e)),
    };
    // Read before the rows move: the unsent renames below the folder rebase onto it.
    let relay_move = match &source {
        Some((old_rel, true)) => Some((
            relay_path_of(conn, folder_id, old_rel)?,
            relay_path_of(conn, folder_id, new_rel)?,
        )),
        _ => None,
    };
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM tracked_files \
         WHERE sync_folder = ?1 AND relative_path = ?2 AND file_identity_id != ?3",
        rusqlite::params![folder_id, new_rel, identity],
    )?;
    tx.execute(
        "UPDATE tracked_files SET relative_path = ?1, remote_seq = ?2, \
         remote_content_seq = COALESCE(?6, remote_content_seq), old_path = '', updated_at = ?3, \
         retry_count = CASE WHEN status = 'error_download' THEN 0 ELSE retry_count END, \
         next_retry_at = CASE WHEN status = 'error_download' THEN 0 ELSE next_retry_at END, \
         status = CASE WHEN status = 'error_download' THEN 'synced' ELSE status END \
         WHERE sync_folder = ?4 AND file_identity_id = ?5",
        rusqlite::params![
            new_rel,
            remote.seq,
            now,
            folder_id,
            identity,
            remote.content_seq
        ],
    )?;
    let carried = match source {
        Some((old_rel, true)) => carry_children(&tx, folder_id, &old_rel, new_rel, now)?,
        _ => CarriedChildren::default(),
    };
    if let Some((from, to)) = relay_move {
        rebase_unsent_old_paths(&tx, folder_id, &from, &to)?;
    }
    tx.commit()?;
    Ok(carried)
}

/// Rebase the unsent renames under the directory row `id`, whose own rename the
/// relay just committed at `to`, from the row's current `old_path`
/// ([`rebase_unsent_old_paths`]). Returns how many rows it rebased.
pub fn rebase_under_committed_rename(
    conn: &Connection,
    folder_id: &str,
    id: i64,
    to: &str,
) -> Result<usize, DbError> {
    match conn.query_row(
        "SELECT old_path FROM tracked_files WHERE id = ?1 AND sync_folder = ?2",
        rusqlite::params![id, folder_id],
        |r| r.get::<_, String>(0),
    ) {
        Ok(from) => rebase_unsent_old_paths(conn, folder_id, &from, to),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
        Err(e) => Err(e.into()),
    }
}

/// Rebase the `old_path` of every unsent rename (an `ignored` row's included)
/// under the folder the relay moved from `from` to `to`, so each starts under
/// `to`. Returns how many rows it rebased.
pub fn rebase_unsent_old_paths(
    conn: &Connection,
    folder_id: &str,
    from: &str,
    to: &str,
) -> Result<usize, DbError> {
    if from.is_empty() || to.is_empty() || from == to {
        return Ok(0);
    }
    // `>= from/` and `< from0` bound exactly the paths under `from/` ('0'
    // follows '/'), with no LIKE escaping.
    let mut stmt = conn.prepare(
        "SELECT id, old_path FROM tracked_files \
         WHERE sync_folder = ?1 AND old_path >= ?2 || '/' AND old_path < ?2 || '0' \
           AND status IN ('pending','uploading','error_upload','pending_delete','ignored')",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![folder_id, from], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<(i64, String)>, _>>()?;
    drop(stmt);
    let mut rebased = 0;
    for (id, old_path) in rows {
        if let Some(moved) = rebase_under_longest_prefix(&old_path, &[(from, to)]) {
            conn.execute(
                "UPDATE tracked_files SET old_path = ?1 WHERE id = ?2",
                rusqlite::params![moved, id],
            )?;
            rebased += 1;
        }
    }
    Ok(rebased)
}

/// What [`apply_local_rename`] did to the rows under a renamed directory, for
/// the caller's log line: `moved` followed their subtree to its new prefix,
/// `blocked` could not because another identity's row already holds the path.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CarriedChildren {
    pub moved: usize,
    pub blocked: usize,
}

/// Repoint every row under `old_prefix` to the same suffix under `new_prefix`,
/// by path only: the ledger half of the `fs::rename` that moved a peer's renamed
/// directory with its subtree. A destination another row already holds is
/// skipped and counted as blocked.
fn carry_children(
    tx: &Connection,
    folder_id: &str,
    old_prefix: &str,
    new_prefix: &str,
    now: i64,
) -> Result<CarriedChildren, DbError> {
    let mut carried = CarriedChildren::default();
    if old_prefix.is_empty() || new_prefix.is_empty() || old_prefix == new_prefix {
        return Ok(carried);
    }
    // Read the whole subtree first: the UPDATE below both reads and writes
    // `tracked_files`, so it cannot run while a statement is still stepping it.
    let mut stmt = tx.prepare(
        "SELECT id, relative_path FROM tracked_files \
         WHERE sync_folder = ?1 AND relative_path LIKE ?2 ESCAPE '\\' \
         ORDER BY relative_path ASC",
    )?;
    let children = stmt
        .query_map(
            rusqlite::params![folder_id, format!("{}/%", escape_like(old_prefix))],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )?
        .collect::<Result<Vec<(i64, String)>, _>>()?;
    drop(stmt);
    for (id, rel) in children {
        // Stripped in Rust: SQL `substr` counts characters, not bytes.
        let Some(suffix) = rel
            .strip_prefix(old_prefix)
            .and_then(|s| s.strip_prefix('/'))
        else {
            continue;
        };
        if repoint_if_free(tx, folder_id, id, &format!("{new_prefix}/{suffix}"), now)? {
            carried.moved += 1;
        } else {
            carried.blocked += 1;
        }
    }
    Ok(carried)
}

/// Move the row `id` to `new_rel` by path only, unless another row already
/// holds `new_rel`. Returns whether it moved.
fn repoint_if_free(
    conn: &Connection,
    folder_id: &str,
    id: i64,
    new_rel: &str,
    now: i64,
) -> Result<bool, DbError> {
    let moved = conn.execute(
        "UPDATE tracked_files SET relative_path = ?1, updated_at = ?2 \
         WHERE id = ?3 AND NOT EXISTS ( \
           SELECT 1 FROM tracked_files o \
            WHERE o.sync_folder = ?4 AND o.relative_path = ?1)",
        rusqlite::params![new_rel, now, id, folder_id],
    )?;
    Ok(moved > 0)
}

/// The bytes a carried file holds at its new path when they are not the ones
/// its row recorded: a file edited on the way.
#[derive(Debug, Clone, Copy)]
pub struct CarriedEdit<'a> {
    pub hash: &'a str,
    pub size: i64,
    pub mtime: i64,
}

/// The watcher write path for a node its folder's move carried: repoint the
/// row at `old_rel` to `new_rel` by path only, queueing nothing, since the
/// folder's rename moves it on the relay. Call it only after the folder's own
/// row holds its rename. `edit` queues the bytes a file was edited to on the
/// way, in the same transaction. Returns `false` when no row is at `old_rel`,
/// another row holds `new_rel`, or a fetch of the row is in flight; the caller
/// then renames the node on its own or leaves the row in place.
pub fn repoint_carried_child(
    conn: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    edit: Option<CarriedEdit<'_>>,
    now: i64,
) -> Result<bool, DbError> {
    let tx = conn.unchecked_transaction()?;
    let moved = repoint_carried_child_in(&tx, folder_id, old_rel, new_rel, edit, now)?;
    tx.commit()?;
    Ok(moved)
}

/// [`repoint_carried_child`] inside the caller's transaction.
fn repoint_carried_child_in(
    tx: &Connection,
    folder_id: &str,
    old_rel: &str,
    new_rel: &str,
    edit: Option<CarriedEdit<'_>>,
    now: i64,
) -> Result<bool, DbError> {
    let id: i64 = match tx.query_row(
        "SELECT id FROM tracked_files \
         WHERE sync_folder = ?1 AND relative_path = ?2 AND status <> 'downloading'",
        (folder_id, old_rel),
        |r| r.get(0),
    ) {
        Ok(id) => id,
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(false),
        Err(e) => return Err(DbError::Query(e)),
    };
    if !repoint_if_free(tx, folder_id, id, new_rel, now)? {
        return Ok(false);
    }
    if let Some(edit) = edit {
        upsert_watched(
            tx, folder_id, new_rel, edit.hash, edit.size, edit.mtime, false, now,
        )?;
    }
    Ok(true)
}

/// A node a directory moved while unwatched carried, as the walk found it:
/// from the path the ledger holds it at to `to`, where it stands now.
#[derive(Debug, Clone)]
pub struct CarriedNode {
    pub from: String,
    pub to: String,
    /// What the walk read at `to`: the bytes and file ID the row takes.
    /// `None` for a node the walk could not read there (an ignored path, one
    /// in a blind spot, or one never fetched to this disk), which moves by
    /// path alone.
    pub walked: Option<ScanRow>,
}

/// The scan's write, in one transaction, for a directory moved while unwatched:
/// the directory's own rename ([`rename_watched_dir`]) and every node in
/// `carried` repointed under it ([`repoint_carried_child`]), or renamed on its
/// own when another row holds its path. Returns how many rows moved, the
/// directory's included: none when no row is at `from`.
pub fn apply_scanned_carry(
    conn: &Connection,
    folder_id: &str,
    from: &str,
    row: &ScanRow,
    carried: &[CarriedNode],
    now: i64,
) -> Result<usize, DbError> {
    let tx = conn.unchecked_transaction()?;
    let outcome = rename_watched_dir_in(
        &tx,
        folder_id,
        from,
        &row.relative_path,
        row.mtime_nanos,
        now,
    )?;
    if outcome == DirRepoint::NoSource {
        return Ok(0);
    }
    record_file_id(&tx, folder_id, &row.relative_path, row.file_id.as_ref())?;
    let mut moved = 1;
    for node in carried {
        if carry_scanned_node(&tx, folder_id, node, now)? {
            moved += 1;
        }
    }
    tx.commit()?;
    Ok(moved)
}

/// One node of [`apply_scanned_carry`], inside its transaction. Returns
/// whether its row moved.
fn carry_scanned_node(
    tx: &Connection,
    folder_id: &str,
    node: &CarriedNode,
    now: i64,
) -> Result<bool, DbError> {
    let edit = node
        .walked
        .as_ref()
        .filter(|w| !w.is_directory)
        .map(|w| CarriedEdit {
            hash: &w.file_hash,
            size: w.file_size,
            mtime: w.mtime_nanos,
        });
    let moved = if repoint_carried_child_in(tx, folder_id, &node.from, &node.to, edit, now)? {
        true
    } else if let Some(walked) = &node.walked {
        if walked.is_directory {
            rename_watched_dir_in(tx, folder_id, &node.from, &node.to, walked.mtime_nanos, now)?
                != DirRepoint::NoSource
        } else {
            rename_watched_in(
                tx,
                folder_id,
                &node.from,
                &node.to,
                &walked.file_hash,
                walked.file_size,
                walked.mtime_nanos,
                now,
            )?;
            true
        }
    } else {
        false
    };
    if moved && let Some(walked) = &node.walked {
        record_file_id(tx, folder_id, &node.to, walked.file_id.as_ref())?;
    }
    Ok(moved)
}

/// Drop the local row for a tombstoned identity after the file has been removed
/// from disk (manifest `is_deleted`). The file removal is the caller's job; this
/// clears the ledger so reconcile converges.
pub fn delete_local_by_identity(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM tracked_files WHERE sync_folder = ?1 AND file_identity_id = ?2",
        rusqlite::params![folder_id, identity],
    )?;
    Ok(())
}

/// Drop the local row at `rel` after applying a peer's rename and modify,
/// announcing nothing. A row holding an unsent local change
/// ([`FileStatusExt::holds_unsent_local_change`]) or an `ignored` row is kept.
pub fn delete_local_by_path(conn: &Connection, folder_id: &str, rel: &str) -> Result<(), DbError> {
    conn.execute(
        &format!(
            "DELETE FROM tracked_files \
             WHERE sync_folder = ?1 AND relative_path = ?2 \
               AND status NOT IN {UNSENT_LOCAL_CHANGE_SQL} AND status != 'ignored'"
        ),
        rusqlite::params![folder_id, rel],
    )?;
    Ok(())
}

/// A row an identity left at its old path when a rename+modify download
/// settled at its new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleRow {
    pub relative_path: String,
    /// The plaintext hash the row recorded: the bytes the old path held.
    pub file_hash: String,
}

/// The file rows of `identity` in `folder_id` other than the one at `placed`:
/// what a rename-and-modify download settled at `placed` left behind. Rows
/// holding an unsent local change and `ignored` rows are not listed.
pub fn stale_rows_of_identity(
    conn: &Connection,
    folder_id: &str,
    identity: &str,
    placed: &str,
) -> Result<Vec<StaleRow>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT relative_path, file_hash FROM tracked_files \
         WHERE sync_folder = ?1 AND file_identity_id = ?2 AND relative_path != ?3 \
           AND is_directory = 0 AND status NOT IN {UNSENT_LOCAL_CHANGE_SQL} \
           AND status != 'ignored' \
         ORDER BY relative_path"
    ))?;
    let rows = stmt
        .query_map(rusqlite::params![folder_id, identity, placed], |r| {
            Ok(StaleRow {
                relative_path: r.get(0)?,
                file_hash: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<StaleRow>, _>>()?;
    Ok(rows)
}

/// Record that the download settled at `placed` stands at `held`, the spelling
/// its volume kept after a failed recase from `stale`: the row at `stale` goes
/// (unless it holds an unsent change) and the row at `placed` moves to `held`
/// unless a row is already there.
pub fn keep_at_held_spelling(
    conn: &Connection,
    folder_id: &str,
    stale: &str,
    placed: &str,
    held: &str,
    now: i64,
) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    delete_local_by_path(&tx, folder_id, stale)?;
    tx.execute(
        "UPDATE tracked_files SET relative_path = ?1, updated_at = ?2 \
         WHERE sync_folder = ?3 AND relative_path = ?4 \
           AND NOT EXISTS (SELECT 1 FROM tracked_files \
                           WHERE sync_folder = ?3 AND relative_path = ?1)",
        rusqlite::params![held, now, folder_id, placed],
    )?;
    tx.commit()?;
    Ok(())
}

// ============================================================================
// Folder-scoped cascade ops (DELETE/PATCH /api/folders/{id}).
// ============================================================================

/// Delete every tracked row for a folder, the `tracked_files` part of a
/// folder's purge ([`super::folder_rows`]), emptying its queues too.
pub fn delete_by_folder(conn: &Connection, folder_id: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM tracked_files WHERE sync_folder = ?1",
        [folder_id],
    )?;
    Ok(())
}

/// The current UTC nanos for the small UPDATEs whose timestamp is incidental
/// (status flips).
fn id_now() -> i64 {
    super::time::now_utc_nanos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_status_round_trips_and_fails_closed() {
        for status in FileStatus::ALL {
            assert_eq!(FileStatus::from_db_str(status.as_db_str()), status);
        }
        // "error_save" and any unknown literal both land on ErrorSave.
        assert_eq!(FileStatus::from_db_str("complete"), FileStatus::ErrorSave);
        assert_eq!(FileStatus::from_db_str(""), FileStatus::ErrorSave);
    }

    #[test]
    fn counts_as_local_deletion_when_absent_classifies_every_variant() {
        // Every variant is pinned, so a new status cannot slip into either bucket.
        let cases = [
            (FileStatus::Synced, true),
            (FileStatus::Pending, true),
            (FileStatus::Uploading, true),
            (FileStatus::ErrorUpload, true),
            (FileStatus::PendingDelete, true),
            (FileStatus::Downloading, false),
            (FileStatus::ErrorDownload, false),
            (FileStatus::ErrorSave, false),
            // Ignored: on disk but pruned from every walk, so its absence is normal.
            (FileStatus::Ignored, false),
        ];
        assert_eq!(cases.len(), FileStatus::ALL.len());
        for (status, expected) in cases {
            assert_eq!(
                status.counts_as_local_deletion_when_absent(),
                expected,
                "{status:?} misclassified"
            );
        }
    }
    use crate::db::folder_deletes::{DELETED_UNDER_MAX, drop_listed_deletes};
    use crate::db::schema;
    use std::collections::HashSet;

    fn fresh_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        schema::migrate(&conn).unwrap();
        conn
    }

    fn scan_row(path: &str, hash: &str, size: i64, mtime: i64) -> ScanRow {
        ScanRow {
            relative_path: path.to_owned(),
            file_hash: hash.to_owned(),
            file_size: size,
            mtime_nanos: mtime,
            is_directory: false,
            file_id: None,
            ctime_nanos: 0,
            reused: false,
        }
    }

    /// [`upsert_scanned`] for a ledger nothing raced: the observation is dated
    /// later than any write, so no row can be superseded.
    fn upsert_at_rest(
        conn: &Connection,
        folder_id: &str,
        row: &ScanRow,
        now_nanos: i64,
    ) -> Result<UpsertOutcome, DbError> {
        upsert_scanned(conn, folder_id, row, now_nanos, i64::MAX)
    }

    /// Read the stored `version` for a path (not on the `/api/files`
    /// [`TrackedRow`], so the test reads the column directly).
    fn stored_version(conn: &Connection, path: &str) -> i64 {
        conn.query_row(
            "SELECT version FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Read the stored `file_identity_id` for a path (likewise off the wire DTO).
    fn stored_identity(conn: &Connection, path: &str) -> String {
        stored_identity_opt(conn, path).unwrap()
    }

    /// The same read where the absence of a row is the assertion.
    fn stored_identity_opt(conn: &Connection, path: &str) -> Option<String> {
        conn.query_row(
            "SELECT file_identity_id FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get(0),
        )
        .ok()
    }

    #[test]
    fn new_file_inserts_pending_v1_with_identity() {
        let conn = fresh_db();
        let outcome = upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 100).unwrap();
        assert_eq!(outcome, UpsertOutcome::Inserted);

        let rows = list(&conn, None).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert!(row.id > 0);
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.retry_count, 0);
        assert_eq!(row.next_retry_at, 0);
        assert_eq!(row.last_modified, 5);
        assert_eq!(stored_version(&conn, "a.txt"), 1);
        assert!(!stored_identity(&conn, "a.txt").is_empty());
    }

    #[test]
    fn modified_by_hash_bumps_version_keeps_retry() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 100).unwrap();
        // Simulate a prior retry state that a scan-modify must not reset.
        conn.execute(
            "UPDATE tracked_files SET retry_count = 3 WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();

        let outcome = upsert_at_rest(&conn, "main", &scan_row("a.txt", "h2", 10, 9), 200).unwrap();
        assert_eq!(outcome, UpsertOutcome::Modified);

        let row = &list(&conn, None).unwrap()[0];
        assert_eq!(stored_version(&conn, "a.txt"), 2);
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.file_hash, "h2");
        assert_eq!(row.last_modified, 9);
        assert_eq!(row.retry_count, 3, "scan-modify must NOT reset retry_count");
    }

    #[test]
    fn modified_by_size_only_is_detected() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 100).unwrap();
        let outcome = upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 20, 5), 200).unwrap();
        assert_eq!(outcome, UpsertOutcome::Modified);
    }

    #[test]
    fn a_live_edit_during_the_walk_is_not_overwritten() {
        // The walk reads the path, the watcher records a save over it, then the
        // walk's batch lands with its stale reading, which must lose.
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 50).unwrap();

        // t0: the walk reads a.txt (hash h1).
        let observed_at = 100;
        // t1: the live watcher records the save (hash h2).
        upsert_watched(&conn, "main", "a.txt", "h2", 20, 9, false, 200).unwrap();
        // t2: the walk's batch lands with the t0 reading.
        let outcome = upsert_scanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            300,
            observed_at,
        )
        .unwrap();

        assert_eq!(outcome, UpsertOutcome::Superseded);
        let row = &list(&conn, None).unwrap()[0];
        assert_eq!(
            row.file_hash, "h2",
            "the live content must survive the walk"
        );
        assert_eq!(row.file_size, 20);
        assert_eq!(row.last_modified, 9);
    }

    #[test]
    fn a_live_delete_during_the_walk_is_not_revived() {
        // The same race with a delete: the tombstone keeps the deleted file's
        // hash, size and mtime, so only the write time tells the readings apart.
        let conn = fresh_db();
        upsert_watched(&conn, "main", "a.txt", "h1", 10, 5, false, 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1 WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();

        // t0: the walk reads a.txt, still on disk.
        let observed_at = 100;
        // t1: the user deletes it; the armed watcher tombstones the row.
        delete_watched(&conn, "main", "a.txt", 200).unwrap();
        // t2: the walk's batch lands with the t0 reading.
        let outcome = upsert_scanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            300,
            observed_at,
        )
        .unwrap();

        assert_eq!(
            outcome,
            UpsertOutcome::Superseded,
            "a stale reading must not be answered `Unchanged` either: the tombstone \
             is what the caller has to be told about"
        );
        assert_eq!(
            list(&conn, None).unwrap()[0].status,
            FileStatus::PendingDelete,
            "the walk must not revive a tombstone the live watcher just wrote"
        );
    }

    #[test]
    fn a_row_untouched_since_the_walk_still_takes_the_walks_reading() {
        // The other side of the rule: nothing raced, so the walk is the freshest
        // reader of the path and its finding must be applied. This is the ordinary
        // boot case (an offline edit made while the daemon was down).
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 50).unwrap();

        let outcome =
            upsert_scanned(&conn, "main", &scan_row("a.txt", "h2", 20, 9), 300, 100).unwrap();

        assert_eq!(outcome, UpsertOutcome::Modified);
        let row = &list(&conn, None).unwrap()[0];
        assert_eq!(row.file_hash, "h2");
        assert_eq!(row.status, FileStatus::Pending);
    }

    // --- Rescan writes ---

    /// A `synced` file row the relay holds at `remote_hash` = `hash`, last
    /// written at `at`. Returns its id.
    fn synced_at(conn: &Connection, rel: &str, hash: &str, at: i64) -> i64 {
        upsert_watched(conn, "main", rel, hash, 10, 5, false, at).unwrap();
        conn.query_row(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, remote_hash = ?1, \
             remote_seq = 3 WHERE relative_path = ?2 RETURNING id",
            (hash, rel),
            |r| r.get(0),
        )
        .unwrap()
    }

    fn file_hash_of(conn: &Connection, rel: &str) -> String {
        conn.query_row(
            "SELECT file_hash FROM tracked_files WHERE relative_path = ?1",
            [rel],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_rescan_reading_a_path_changed_since_its_walk_writes_nothing() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h2", 20, 9),
            100,
            300,
            |_| WalkedPath::Changed,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Changed);
        assert_eq!(file_hash_of(&conn, "a.txt"), "h1");
    }

    #[test]
    fn a_rescan_reading_a_path_under_an_engine_write_writes_nothing() {
        let conn = fresh_db();
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            100,
            300,
            |_| WalkedPath::Busy,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Busy);
        assert!(list(&conn, None).unwrap().is_empty(), "no row minted");
    }

    #[test]
    fn a_rescan_tells_its_disk_check_whether_the_path_is_tracked() {
        let conn = fresh_db();
        synced_at(&conn, "tracked.txt", "h1", 50);
        let mut asked = Vec::new();
        for rel in ["tracked.txt", "new.txt"] {
            upsert_rescanned(
                &conn,
                "main",
                &scan_row(rel, "h1", 10, 5),
                100,
                300,
                |tracked| {
                    asked.push(tracked);
                    WalkedPath::AsWalked
                },
            )
            .unwrap();
        }
        assert_eq!(asked, [true, false]);
    }

    #[test]
    fn a_rescan_reading_a_new_file_inserts_it() {
        let conn = fresh_db();
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            100,
            300,
            |_| WalkedPath::AsWalked,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Applied(WatchedUpsert::Inserted));
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Pending));
    }

    #[test]
    fn a_rescan_newer_than_every_write_takes_its_reading() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h2", 20, 9),
            100,
            300,
            |_| WalkedPath::AsWalked,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Applied(WatchedUpsert::Modified));
        assert_eq!(file_hash_of(&conn, "a.txt"), "h2");
    }

    #[test]
    fn a_rescan_older_than_a_write_of_other_content_is_superseded() {
        // A download landed h2 after the walk read h1: the walk's reading is
        // older than the ledger's and must not come back as an edit.
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h2", 200);
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            100,
            300,
            |_| WalkedPath::AsWalked,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Superseded);
        assert_eq!(file_hash_of(&conn, "a.txt"), "h2");
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
    }

    #[test]
    fn a_rescan_older_than_a_write_it_agrees_with_is_unchanged() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h2", 200);
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h2", 10, 5),
            100,
            300,
            |_| WalkedPath::AsWalked,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Applied(WatchedUpsert::Unchanged));
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
    }

    #[test]
    fn a_rescan_older_than_a_delete_does_not_revive_it() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        delete_watched(&conn, "main", "a.txt", 200).unwrap();
        let outcome = upsert_rescanned(
            &conn,
            "main",
            &scan_row("a.txt", "h1", 10, 5),
            100,
            300,
            |_| WalkedPath::AsWalked,
        )
        .unwrap();
        assert_eq!(outcome, RescanUpsert::Superseded);
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::PendingDelete));
    }

    // --- Tombstone confirmation ---

    fn read_content(hash: &str, wire: &str) -> NodeContent {
        NodeContent {
            file_hash: hash.to_owned(),
            wire_hash: wire.to_owned(),
            file_size: 20,
            last_modified: 9,
        }
    }

    /// A tombstone of a `synced` file the relay holds at `h1`. Returns its id.
    fn tombstoned_file(conn: &Connection, rel: &str) -> i64 {
        let id = synced_at(conn, rel, "h1", 50);
        delete_watched(conn, "main", rel, 100).unwrap();
        id
    }

    fn confirm(
        conn: &Connection,
        id: i64,
        rel: &str,
        content: Option<&NodeContent>,
        at_path: NodeAtPath,
    ) -> TombstoneCheck {
        confirm_tombstone(conn, id, rel, content, 300, |_| at_path).unwrap()
    }

    #[test]
    fn a_tombstone_whose_path_is_empty_is_announced() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        assert_eq!(
            confirm(&conn, id, "a.txt", None, NodeAtPath::Absent),
            TombstoneCheck::Announce
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::PendingDelete));
    }

    #[test]
    fn a_tombstone_whose_path_another_node_took_is_announced() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let other = read_content("h9", "h9");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&other), NodeAtPath::Other),
            TombstoneCheck::Announce
        );
    }

    #[test]
    fn a_tombstone_under_an_engine_write_is_left_queued() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        assert_eq!(
            confirm(&conn, id, "a.txt", None, NodeAtPath::Busy),
            TombstoneCheck::Busy
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::PendingDelete));
    }

    #[test]
    fn a_row_no_longer_that_tombstone_is_changed() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let at_path_asked = std::cell::Cell::new(false);
        let check = confirm_tombstone(&conn, id, "b.txt", None, 300, |_| {
            at_path_asked.set(true);
            NodeAtPath::Absent
        })
        .unwrap();
        assert_eq!(check, TombstoneCheck::Changed, "another path");
        assert!(!at_path_asked.get(), "the disk is not asked");
        upsert_watched(&conn, "main", "a.txt", "h1", 10, 5, false, 200).unwrap();
        assert_eq!(
            confirm(&conn, id, "a.txt", None, NodeAtPath::Absent),
            TombstoneCheck::Changed,
            "revived since"
        );
    }

    #[test]
    fn a_tombstoned_file_still_holding_the_relays_bytes_is_restored_synced() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let same = read_content("h1", "h1");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&same), NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Synced)
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
    }

    #[test]
    fn a_tombstoned_file_edited_in_place_is_restored_pending_with_its_bytes() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let edited = read_content("h2", "h2");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&edited), NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Pending)
        );
        let row = &list(&conn, None).unwrap()[0];
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(
            row.file_hash, "h2",
            "the upload's CAS reads the disk's bytes"
        );
        assert_eq!(row.file_size, 20);
        assert_eq!(row.last_modified, 9);
    }

    #[test]
    fn a_restored_file_compares_its_wire_hash_with_the_relays() {
        // An encrypted folder: the plaintext hash never equals the relay's
        // (sealed) hash, the wire hash does.
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let sealed = read_content("plain", "h1");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&sealed), NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Synced)
        );
        assert_eq!(file_hash_of(&conn, "a.txt"), "plain");
    }

    #[test]
    fn a_restored_file_with_an_unsent_rename_is_pending() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        conn.execute(
            "UPDATE tracked_files SET old_path = 'draft.txt' WHERE id = ?1",
            [id],
        )
        .unwrap();
        let same = read_content("h1", "h1");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&same), NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Pending)
        );
    }

    #[test]
    fn a_file_only_alike_to_the_tombstoned_one_is_restored_pending() {
        // No file ID to tell: the relay may hold the recorded node at another
        // path, so its bytes are sent again rather than trusted as synced.
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        let same = read_content("h1", "h1");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&same), NodeAtPath::Alike),
            TombstoneCheck::Restored(FileStatus::Pending)
        );
    }

    #[test]
    fn a_restored_file_the_relay_holds_no_version_of_is_pending() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        conn.execute(
            "UPDATE tracked_files SET remote_seq = 0 WHERE id = ?1",
            [id],
        )
        .unwrap();
        let same = read_content("h1", "h1");
        assert_eq!(
            confirm(&conn, id, "a.txt", Some(&same), NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Pending)
        );
    }

    #[test]
    fn a_tombstoned_file_still_there_but_unread_is_left_queued() {
        let conn = fresh_db();
        let id = tombstoned_file(&conn, "a.txt");
        assert_eq!(
            confirm(&conn, id, "a.txt", None, NodeAtPath::SameNode),
            TombstoneCheck::Unread
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::PendingDelete));
    }

    #[test]
    fn a_tombstoned_directory_the_relay_holds_is_restored_synced() {
        let conn = fresh_db();
        upsert_watched(&conn, "main", "docs", "", 0, 0, true, 50).unwrap();
        let id: i64 = conn
            .query_row(
                "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, remote_seq = 3 \
                 WHERE relative_path = 'docs' RETURNING id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        delete_watched(&conn, "main", "docs", 100).unwrap();
        assert_eq!(
            confirm(&conn, id, "docs", None, NodeAtPath::SameNode),
            TombstoneCheck::Restored(FileStatus::Synced)
        );
    }

    #[test]
    fn a_directory_only_alike_to_the_tombstoned_one_is_restored_pending() {
        // `rm -rf x; mv d x; mkdir d`: any directory at the path is alike.
        let conn = fresh_db();
        upsert_watched(&conn, "main", "docs", "", 0, 0, true, 50).unwrap();
        let id: i64 = conn
            .query_row(
                "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, remote_seq = 3 \
                 WHERE relative_path = 'docs' RETURNING id",
                [],
                |r| r.get(0),
            )
            .unwrap();
        delete_watched(&conn, "main", "docs", 100).unwrap();
        assert_eq!(
            confirm(&conn, id, "docs", None, NodeAtPath::Alike),
            TombstoneCheck::Restored(FileStatus::Pending)
        );
    }

    #[test]
    fn recreated_identical_file_revives_tombstone() {
        // A tombstoned file that reappears with identical bytes is revived
        // (`pending`, version bumped), not announced as a delete.
        let conn = fresh_db();
        // Track and mark synced so the later delete tombstones (a never-synced
        // row would be deleted outright).
        let first = upsert_watched(&conn, "main", "save.dat", "h1", 10, 5, false, 100).unwrap();
        assert_eq!(
            first,
            WatchedUpsert::Inserted,
            "a brand-new row is Inserted"
        );
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1 WHERE relative_path = 'save.dat'",
            [],
        )
        .unwrap();
        // Delete -> tombstone; delete_watched preserves the file_hash.
        delete_watched(&conn, "main", "save.dat", 200).unwrap();
        assert_eq!(
            list(&conn, None).unwrap()[0].status,
            FileStatus::PendingDelete
        );
        let version_before = stored_version(&conn, "save.dat");

        // Recreate with identical content (same hash and size).
        let revived = upsert_watched(&conn, "main", "save.dat", "h1", 10, 250, false, 300).unwrap();
        assert_eq!(
            revived,
            WatchedUpsert::Revived,
            "a reappeared tombstoned file reports Revived so the rescan feeds a `created` event"
        );

        let row = &list(&conn, None).unwrap()[0];
        assert_eq!(
            row.status,
            FileStatus::Pending,
            "a reappeared byte-identical file must revive from pending_delete, not stay tombstoned"
        );
        assert!(
            stored_version(&conn, "save.dat") > version_before,
            "reviving a tombstone must bump version so peers are told the file is back"
        );
    }

    #[test]
    fn upsert_watched_reports_modified_and_unchanged() {
        // The transitions the overflow rescan maps to activity events: an in-place
        // content change is `Modified` (feed: modified); an identical re-walk is
        // `Unchanged` (feed: nothing, so a benign overflow stays silent).
        let conn = fresh_db();
        assert_eq!(
            upsert_watched(&conn, "f", "a.txt", "h1", 10, 5, false, 100).unwrap(),
            WatchedUpsert::Inserted
        );
        assert_eq!(
            upsert_watched(&conn, "f", "a.txt", "h1", 10, 5, false, 200).unwrap(),
            WatchedUpsert::Unchanged,
            "re-walking an identical live row writes nothing"
        );
        assert_eq!(
            upsert_watched(&conn, "f", "a.txt", "h2", 12, 9, false, 300).unwrap(),
            WatchedUpsert::Modified,
            "changed content on a live row is Modified"
        );
    }

    #[test]
    fn remote_states_include_synced_dirs_but_not_pending_dirs() {
        let conn = fresh_db();
        let now = 1_000;

        // A synced file: confirmed on the relay via a non-empty remote_hash.
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), now).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, remote_hash = 'wireh' \
             WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();

        // A synced directory: relay-acked but content-less, so remote_hash stays
        // empty, and it still surfaces in remote state.
        adopt_dir_synced(
            &conn,
            "main",
            "photos",
            "idp",
            RemoteVersion::content(0, 0),
            7,
            now,
        )
        .unwrap();

        // A pending directory: created locally, not yet announced, so it does not surface.
        conn.execute(
            "INSERT INTO tracked_files \
             (file_identity_id, relative_path, sync_folder, old_path, status, \
              file_size, file_hash, remote_hash, is_directory, last_modified, version, \
              retry_count, next_retry_at, created_at, updated_at) \
             VALUES ('idq', 'drafts', 'main', '', 'pending', 0, '', '', 1, 7, 1, 0, 0, ?1, ?1)",
            [now],
        )
        .unwrap();

        let rows = list_remote_states(&conn, None).unwrap();
        let paths: Vec<&str> = rows.iter().map(|r| r.remote_path.as_str()).collect();
        assert!(paths.contains(&"a.txt"), "synced file must appear");
        assert!(
            paths.contains(&"photos"),
            "synced directory must appear despite an empty remote_hash"
        );
        assert!(
            !paths.contains(&"drafts"),
            "a not-yet-announced directory must not appear"
        );

        // The directory is flagged (empty hash) so the GUI renders it as a folder.
        let dir = rows.iter().find(|r| r.remote_path == "photos").unwrap();
        assert!(dir.is_directory && dir.remote_hash.is_empty());
        let file = rows.iter().find(|r| r.remote_path == "a.txt").unwrap();
        assert!(!file.is_directory);
    }

    #[test]
    fn unchanged_file_is_a_noop() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 100).unwrap();
        let outcome = upsert_at_rest(&conn, "main", &scan_row("a.txt", "h1", 10, 5), 200).unwrap();
        assert_eq!(outcome, UpsertOutcome::Unchanged);
        assert_eq!(stored_version(&conn, "a.txt"), 1);
    }

    #[test]
    fn list_orders_by_id() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "main", &scan_row("b.txt", "h", 1, 1), 1).unwrap();
        upsert_at_rest(&conn, "main", &scan_row("a.txt", "h", 1, 1), 1).unwrap();
        let rows = list(&conn, None).unwrap();
        assert_eq!(rows[0].relative_path, "b.txt");
        assert_eq!(rows[1].relative_path, "a.txt");
    }

    #[test]
    fn reset_stale_statuses_applies_three_transitions() {
        let conn = fresh_db();
        // Seed one row per relevant status.
        let seed = |path: &str, status: FileStatus, next_retry: i64, retry: i64| {
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, status, next_retry_at, retry_count) \
                 VALUES (?1, ?2, 'main', ?3, ?4, ?5)",
                rusqlite::params![path, path, status.as_db_str(), next_retry, retry],
            )
            .unwrap();
        };
        seed("up", FileStatus::Uploading, 0, 0);
        seed("down", FileStatus::Downloading, 0, 0);
        seed("err", FileStatus::ErrorUpload, 5000, 2);
        seed("errdown", FileStatus::ErrorDownload, 9000, 3);
        seed("done", FileStatus::Synced, 0, 0);

        reset_stale_statuses(&conn).unwrap();

        let by_path = |path: &str| {
            list(&conn, None)
                .unwrap()
                .into_iter()
                .find(|r| r.relative_path == path)
                .unwrap()
        };
        assert_eq!(by_path("up").status, FileStatus::Pending);
        assert_eq!(by_path("down").status, FileStatus::ErrorDownload);
        let err = by_path("err");
        assert_eq!(err.status, FileStatus::ErrorUpload);
        assert_eq!(err.next_retry_at, 0, "next_retry_at cleared");
        assert_eq!(err.retry_count, 2, "retry_count preserved");
        // The download side of the same clear: a restart beats the ladder, and
        // the boot reconcile is what re-plans the fetch.
        let err_down = by_path("errdown");
        assert_eq!(err_down.status, FileStatus::ErrorDownload);
        assert_eq!(err_down.next_retry_at, 0, "next_retry_at cleared");
        assert_eq!(err_down.retry_count, 3, "retry_count preserved");
        assert_eq!(by_path("done").status, FileStatus::Synced);
    }

    // --- Engine-op tests ---

    fn status_of(conn: &Connection, rel: &str) -> Option<FileStatus> {
        conn.query_row(
            "SELECT status FROM tracked_files WHERE relative_path = ?1",
            [rel],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|s| FileStatus::from_db_str(&s))
    }

    // --- Failure reasons and parked rows ---

    /// The failure the download tests record.
    fn fetch_failed() -> Failure {
        Failure::new(FailReason::DownloadFailed, &"block 0 hash mismatch")
    }

    /// A watched file of `size` bytes at `rel` in folder `f`, claimed for
    /// upload, and its row id.
    fn claimed_upload(conn: &Connection, rel: &str, size: i64) -> i64 {
        upsert_watched(conn, "f", rel, "h1", size, 5, false, 100).unwrap();
        let id = id_at(conn, rel);
        assert!(mark_uploading(conn, id).unwrap());
        id
    }

    fn id_at(conn: &Connection, rel: &str) -> i64 {
        conn.query_row(
            "SELECT id FROM tracked_files WHERE relative_path = ?1",
            [rel],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn listed(conn: &Connection, rel: &str) -> TrackedRow {
        list(conn, None)
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == rel)
            .unwrap()
    }

    fn claimed_paths(conn: &Connection) -> Vec<String> {
        next_pending_batch(conn, 10, i64::MAX, &["f".to_owned()])
            .unwrap()
            .into_iter()
            .map(|r| r.relative_path)
            .collect()
    }

    fn park(conn: &Connection, id: i64) {
        assert!(park_too_large(conn, id, "h1", 200, "file exceeds plan size limit").unwrap());
    }

    #[test]
    fn a_file_refused_as_too_large_is_parked_not_scheduled() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "big.iso", 2_000);
        park(&conn, id);
        let row = listed(&conn, "big.iso");
        assert_eq!(row.status, FileStatus::ErrorUpload);
        assert_eq!(row.next_retry_at, 0, "no retry is scheduled");
        assert_eq!(row.retry_count, 0, "a refusal by size is not an attempt");
        assert_eq!(
            row.failure,
            Some(Failure {
                reason: FailReason::FileTooLarge,
                detail: "file exceeds plan size limit".to_owned(),
            })
        );
    }

    #[test]
    fn a_parked_row_is_not_claimed() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "big.iso", 2_000);
        park(&conn, id);
        upsert_watched(&conn, "f", "small.txt", "h2", 10, 5, false, 100).unwrap();
        assert_eq!(claimed_paths(&conn), vec!["small.txt".to_owned()]);
        assert_eq!(
            earliest_next_retry(&conn, &["f".to_owned()]).unwrap(),
            0,
            "a parked row schedules no wake"
        );
    }

    #[test]
    fn parking_refuses_content_that_changed_since_it_was_judged() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "big.iso", 2_000);
        assert!(!park_too_large(&conn, id, "an older hash", 200, "too large").unwrap());
        assert_eq!(status_of(&conn, "big.iso"), Some(FileStatus::Uploading));
    }

    #[test]
    fn a_limit_raise_requeues_only_parked_rows_that_now_fit() {
        let conn = fresh_db();
        let fits = claimed_upload(&conn, "fits.iso", 2_000);
        park(&conn, fits);
        let still_too_large = claimed_upload(&conn, "huge.iso", 9_000);
        assert!(park_too_large(&conn, still_too_large, "h1", 200, "too large").unwrap());
        let retrying = claimed_upload(&conn, "retrying.txt", 10);
        let refused = Failure::new(FailReason::RelayUnavailable, &"503");
        assert!(schedule_upload_retry(&conn, retrying, 300, &refused).unwrap());

        assert_eq!(requeue_parked_that_fit(&conn, 5_000, 400).unwrap(), 1);

        assert_eq!(status_of(&conn, "fits.iso"), Some(FileStatus::Pending));
        let huge = listed(&conn, "huge.iso");
        assert_eq!(huge.status, FileStatus::ErrorUpload);
        assert_eq!(
            huge.failure.map(|f| f.reason),
            Some(FailReason::FileTooLarge)
        );
        let other = listed(&conn, "retrying.txt");
        assert_eq!(
            other.status,
            FileStatus::ErrorUpload,
            "a backed-off row keeps its schedule"
        );
        assert!(other.next_retry_at > 0);
    }

    #[test]
    fn no_limit_requeues_every_parked_row() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "huge.iso", 9_000_000);
        park(&conn, id);
        assert_eq!(requeue_parked_that_fit(&conn, 0, 400).unwrap(), 1);
        assert_eq!(claimed_paths(&conn), vec!["huge.iso".to_owned()]);
    }

    #[test]
    fn a_content_change_of_a_parked_file_queues_it_again() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "big.iso", 2_000);
        park(&conn, id);
        upsert_watched(&conn, "f", "big.iso", "h-smaller", 500, 6, false, 300).unwrap();
        assert_eq!(status_of(&conn, "big.iso"), Some(FileStatus::Pending));
        assert_eq!(listed(&conn, "big.iso").failure, None);
        assert_eq!(claimed_paths(&conn), vec!["big.iso".to_owned()]);
    }

    #[test]
    fn boot_keeps_a_parked_row_parked() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "big.iso", 2_000);
        park(&conn, id);
        reset_stale_statuses(&conn).unwrap();
        let row = listed(&conn, "big.iso");
        assert_eq!(row.status, FileStatus::ErrorUpload);
        assert_eq!(
            row.failure.map(|f| f.reason),
            Some(FailReason::FileTooLarge)
        );
        assert!(claimed_paths(&conn).is_empty());
    }

    #[test]
    fn parked_rows_are_counted_apart_from_retries() {
        let conn = fresh_db();
        let parked = claimed_upload(&conn, "big.iso", 2_000);
        park(&conn, parked);
        let retrying = claimed_upload(&conn, "small.txt", 10);
        let refused = Failure::new(FailReason::RelayUnavailable, &"503");
        assert!(schedule_upload_retry(&conn, retrying, 300, &refused).unwrap());
        let counts = status_counts(&conn).unwrap();
        assert_eq!(counts.too_large, 1);
        assert_eq!(counts.error_upload, 1);
    }

    #[test]
    fn a_failed_upload_records_its_reason() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "a.txt", 10);
        let failure = Failure::new(FailReason::StorageFull, &"storage quota exceeded");
        assert!(schedule_upload_retry(&conn, id, 300, &failure).unwrap());
        let row = listed(&conn, "a.txt");
        assert_eq!(row.failure, Some(failure));
        assert_eq!(row.retry_count, 1);
        assert!(row.next_retry_at > 300, "storage full stays on the backoff");
    }

    #[test]
    fn a_failed_download_records_its_reason() {
        let conn = fresh_db();
        begin_download(&conn, "f", "a.txt", "id-1", 200).unwrap();
        assert!(
            fail_download(&conn, "f", "a.txt", 300, &fetch_failed())
                .unwrap()
                .is_some()
        );
        assert_eq!(listed(&conn, "a.txt").failure, Some(fetch_failed()));
    }

    #[test]
    fn the_reason_is_projected_only_while_in_error() {
        let conn = fresh_db();
        let id = claimed_upload(&conn, "a.txt", 10);
        let failure = Failure::new(FailReason::RelayRejected, &"400 bad path");
        assert!(schedule_upload_retry(&conn, id, 300, &failure).unwrap());
        assert!(mark_uploading(&conn, id).unwrap());
        assert_eq!(
            listed(&conn, "a.txt").failure,
            None,
            "an upload in flight shows no reason"
        );
        let pending = list_pending_uploads(&conn).unwrap();
        assert_eq!(pending[0].fail_reason, None);
    }

    #[test]
    fn an_interrupted_download_records_no_reason_at_boot() {
        let conn = fresh_db();
        begin_download(&conn, "f", "a.txt", "id-1", 200).unwrap();
        assert!(
            fail_download(&conn, "f", "a.txt", 300, &fetch_failed())
                .unwrap()
                .is_some()
        );
        begin_download(&conn, "f", "a.txt", "id-1", 400).unwrap();
        reset_stale_statuses(&conn).unwrap();
        let row = listed(&conn, "a.txt");
        assert_eq!(row.status, FileStatus::ErrorDownload);
        assert_eq!(row.failure, None, "the earlier failure is not shown again");
    }

    #[test]
    fn event_type_priority_order() {
        let base = PendingRow {
            id: 1,
            file_identity_id: "x".into(),
            relative_path: "a".into(),
            sync_folder: "f".into(),
            old_path: String::new(),
            status: FileStatus::Pending,
            file_hash: "h".into(),
            file_size: 0,
            last_modified: 0,
            version: 1,
            is_directory: false,
            remote_seq: 0,
            remote_content_seq: 0,
            remote_hash: String::new(),
            replaces: Vec::new(),
            parent: ParentRef::Root,
            deleted_under: None,
        };
        // pending_delete wins everything.
        let mut r = base.clone();
        r.status = FileStatus::PendingDelete;
        r.old_path = "old".into();
        assert_eq!(r.event_type(), FileEventType::Deleted);
        // old_path => renamed (over version).
        let mut r = base.clone();
        r.old_path = "old".into();
        r.version = 5;
        assert_eq!(r.event_type(), FileEventType::Renamed);
        // version <= 1 => created.
        assert_eq!(base.event_type(), FileEventType::Created);
        // else modified.
        let mut r = base.clone();
        r.version = 2;
        assert_eq!(r.event_type(), FileEventType::Modified);
    }

    #[test]
    fn next_pending_batch_picks_pending_and_due_error_upload_only() {
        let conn = fresh_db();
        let seed = |path: &str, status: FileStatus, next_retry: i64| {
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, status, next_retry_at, updated_at) \
                 VALUES (?1, ?2, 'f', ?3, ?4, 1)",
                rusqlite::params![path, path, status.as_db_str(), next_retry],
            )
            .unwrap();
        };
        seed("pend", FileStatus::Pending, 0);
        seed("pdel", FileStatus::PendingDelete, 0);
        seed("err_due", FileStatus::ErrorUpload, 50);
        seed("err_future", FileStatus::ErrorUpload, 5000);
        seed("synced", FileStatus::Synced, 0);

        let now = 100;
        let batch = next_pending_batch(&conn, 10, now, &["f".to_owned()]).unwrap();
        let paths: Vec<&str> = batch.iter().map(|r| r.relative_path.as_str()).collect();
        assert!(paths.contains(&"pend"));
        assert!(paths.contains(&"pdel"));
        assert!(paths.contains(&"err_due"), "due backoff is claimed");
        assert!(
            !paths.contains(&"err_future"),
            "future backoff is NOT claimed"
        );
        assert!(!paths.contains(&"synced"));
    }

    /// The wake computation serves the folders the batch serves: a paused
    /// folder's overdue retry cannot wake the worker for a batch that will not
    /// claim it.
    #[test]
    fn earliest_next_retry_skips_a_folder_not_served() {
        let conn = fresh_db();
        let seed = |folder: &str, path: &str, next_retry: i64| {
            conn.execute(
                "INSERT INTO tracked_files \
                 (file_identity_id, relative_path, sync_folder, status, next_retry_at, updated_at) \
                 VALUES (?1, ?2, ?3, 'error_upload', ?4, 1)",
                rusqlite::params![path, path, folder, next_retry],
            )
            .unwrap();
        };
        seed("paused", "a", 5);
        seed("live", "b", 9);
        assert_eq!(
            earliest_next_retry(&conn, &["paused".to_owned(), "live".to_owned()]).unwrap(),
            5
        );
        assert_eq!(
            earliest_next_retry(&conn, &["live".to_owned()]).unwrap(),
            9,
            "a paused folder's retry does not wake the worker"
        );
        assert_eq!(
            earliest_next_retry(&conn, &[]).unwrap(),
            0,
            "nothing servable: idle"
        );
    }

    /// A released claim leaves the path exactly as the claim found it: a
    /// first-ever fetch's row is gone again, an updated file is `synced` again.
    #[test]
    fn release_download_restores_what_the_claim_found() {
        let conn = fresh_db();
        assert_eq!(
            begin_download(&conn, "f", "new.txt", "id-new", 1).unwrap(),
            DownloadClaim::Claimed { prior: None },
            "an absent path is claimable, and the claim inserted the row"
        );
        assert!(release_download(&conn, "f", "new.txt", None, 2).unwrap());
        assert_eq!(
            status_of(&conn, "new.txt"),
            None,
            "the inserted row is gone"
        );

        upsert_watched(&conn, "f", "a.txt", "h1", 3, 5, false, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1 WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();
        let prior = Some(FileStatus::Synced);
        assert_eq!(
            begin_download(&conn, "f", "a.txt", "id-a2", 4).unwrap(),
            DownloadClaim::Claimed { prior },
            "a synced path is claimable, and the claim remembers what it found"
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Downloading));
        assert!(release_download(&conn, "f", "a.txt", prior, 5).unwrap());
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
        assert!(
            !release_download(&conn, "f", "a.txt", prior, 6).unwrap(),
            "a row that already left `downloading` has nothing to release"
        );
    }

    #[test]
    fn mark_uploading_then_synced_if_hash_cas() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h1", 3, 5, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(mark_uploading(&conn, id).unwrap());
        // A second mark_uploading is a no-op (already uploading).
        assert!(!mark_uploading(&conn, id).unwrap());
        // Synced CAS only matches the plaintext hash.
        assert!(
            !mark_synced_if_hash(&conn, id, "wrong", "wrong", RemoteVersion::content(0, 0))
                .unwrap()
        );
        assert!(mark_synced_if_hash(&conn, id, "h1", "h1", RemoteVersion::content(0, 0)).unwrap());
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
    }

    /// Every upload or download that settles a row against the relay records
    /// the `change_seq` it holds, and a losing upload records "none known" (0).
    #[test]
    fn remote_seq_follows_every_settled_transfer() {
        let conn = fresh_db();
        let seq_of = |rel: &str| versions_at(&conn, rel).0;

        // Finalize: the answer's change_seq lands on the row.
        upsert_watched(&conn, "f", "a.txt", "h1", 1, 1, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(mark_uploading(&conn, id).unwrap());
        assert!(mark_synced_if_hash(&conn, id, "h1", "h1", RemoteVersion::content(7, 7)).unwrap());
        assert_eq!(seq_of("a.txt"), 7);
        // A local edit keeps the held version's seq until it settles again.
        upsert_watched(&conn, "f", "a.txt", "h2", 1, 2, false, 200).unwrap();
        assert_eq!(seq_of("a.txt"), 7);
        // A losing upload records 0: the diff must then compare hashes.
        assert!(mark_uploading(&conn, id).unwrap());
        assert!(mark_synced_if_hash(&conn, id, "h2", "h2", RemoteVersion::content(0, 0)).unwrap());
        assert_eq!(seq_of("a.txt"), 0);

        // A download settle records the fetched entry's seq.
        assert!(matches!(
            begin_download(&conn, "f", "b.txt", "id-b", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            mark_synced_preserving_newer(
                &conn,
                "f",
                "b.txt",
                "id-b",
                "h",
                "h",
                RemoteVersion::content(9, 9),
                3,
                1,
                200
            )
            .unwrap()
        );
        assert_eq!(seq_of("b.txt"), 9);
    }

    /// The settles that move no bytes record the `change_seq` they hold too.
    #[test]
    fn remote_seq_follows_every_settle_without_a_transfer() {
        let conn = fresh_db();
        let seq_of = |rel: &str| versions_at(&conn, rel).0;

        // A hash-equal adopt (insert and update) and an applied peer rename.
        adopt_synced_same_hash(
            &conn,
            "f",
            "c.txt",
            "id-c",
            "h",
            "h",
            RemoteVersion::content(11, 11),
            3,
            1,
            100,
        )
        .unwrap();
        assert_eq!(seq_of("c.txt"), 11);
        adopt_synced_same_hash(
            &conn,
            "f",
            "c.txt",
            "id-c",
            "h",
            "h",
            RemoteVersion::content(12, 12),
            3,
            1,
            100,
        )
        .unwrap();
        assert_eq!(seq_of("c.txt"), 12);
        apply_local_rename(
            &conn,
            "f",
            "id-c",
            "d.txt",
            RemoteVersion::content(13, 13),
            300,
        )
        .unwrap();
        assert_eq!(seq_of("d.txt"), 13);

        // A download claim that re-points the row to another identity drops
        // the displaced identity's seq: a fetch that never settles must leave
        // the gate off for the new identity, not closed by a foreign value.
        assert!(matches!(
            begin_download(&conn, "f", "d.txt", "id-other", 400).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert_eq!(seq_of("d.txt"), 0);

        // A directory adopt (insert and update).
        adopt_dir_synced(
            &conn,
            "f",
            "dir",
            "id-d",
            RemoteVersion::content(14, 14),
            7,
            100,
        )
        .unwrap();
        assert_eq!(seq_of("dir"), 14);
        adopt_dir_synced(
            &conn,
            "f",
            "dir",
            "id-d",
            RemoteVersion::content(15, 15),
            7,
            100,
        )
        .unwrap();
        assert_eq!(seq_of("dir"), 15);
        assert_eq!(
            find_in_folder_by_identity(&conn, "f", "id-d")
                .unwrap()
                .map(|r| r.remote_seq),
            Some(15)
        );
    }

    /// The row's `(remote_seq, remote_content_seq)` at `rel`.
    fn versions_at(conn: &Connection, rel: &str) -> (i64, i64) {
        conn.query_row(
            "SELECT remote_seq, remote_content_seq FROM tracked_files WHERE relative_path = ?1",
            [rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    /// A write that set the content records its content version; a move of the
    /// path advances the ordering and leaves the content version as it was, so
    /// the next edit is still made on the content the relay holds.
    #[test]
    fn remote_content_seq_moves_only_with_the_content() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h1", 1, 1, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(mark_uploading(&conn, id).unwrap());
        assert!(mark_synced_if_hash(&conn, id, "h1", "h1", RemoteVersion::content(7, 7)).unwrap());
        assert_eq!(versions_at(&conn, "a.txt"), (7, 7));

        rename_watched(&conn, "f", "a.txt", "b.txt", "h1", 1, 1, 200).unwrap();
        assert!(mark_uploading(&conn, id).unwrap());
        assert!(mark_synced_if_hash(&conn, id, "h1", "h1", RemoteVersion::path_only(9)).unwrap());
        assert_eq!(versions_at(&conn, "b.txt"), (9, 7));

        let batch_row = {
            upsert_watched(&conn, "f", "b.txt", "h2", 1, 2, false, 300).unwrap();
            next_pending_batch(&conn, 10, 1_000, &["f".to_owned()])
                .unwrap()
                .remove(0)
        };
        assert_eq!(
            batch_row.remote_content_seq, 7,
            "the edit is made on the content version, not the ordering"
        );
    }

    /// A content version the relay did not name reads as the write's own
    /// ordering; no ordering stays none.
    #[test]
    fn an_unnamed_content_version_reads_as_the_writes_ordering() {
        assert_eq!(RemoteVersion::content(9, 0).content_seq, Some(9));
        assert_eq!(RemoteVersion::content(9, 4).content_seq, Some(4));
        assert_eq!(RemoteVersion::content(0, 0).content_seq, Some(0));
    }

    /// The relay's version `seq` of `remote_hash`, for `identity`, its content
    /// written at the same ordering.
    fn held(identity: &str, remote_hash: &str, seq: i64) -> HeldVersion {
        HeldVersion {
            identity: identity.to_owned(),
            remote_hash: remote_hash.to_owned(),
            remote: RemoteVersion::content(seq, seq),
        }
    }

    /// Holds one version in folder `f`, reporting whether its row took it.
    fn hold_one(conn: &Connection, identity: &str, remote_hash: &str, seq: i64) -> bool {
        hold_versions(conn, "f", &[held(identity, remote_hash, seq)]).unwrap() == 1
    }

    /// A newer relay version of bytes a synced row already holds is recorded
    /// only upward, and only while the row is `synced` holding those bytes.
    #[test]
    fn hold_version_records_a_newer_version_of_held_bytes_only() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        conn.execute(
            "UPDATE tracked_files SET remote_hash = 'w' WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();

        assert!(!hold_one(&conn, &identity, "other", 8));
        assert!(!hold_one(&conn, &identity, "w", 4));
        assert!(hold_one(&conn, &identity, "w", 8));
        assert_eq!(versions_at(&conn, "a.txt"), (8, 8));

        upsert_watched(&conn, "f", "a.txt", "h_edit", 10, 6, false, 300).unwrap();
        assert!(
            !hold_one(&conn, &identity, "w", 9),
            "an unsent edit keeps the base it was made on"
        );
        assert_eq!(versions_at(&conn, "a.txt"), (8, 8));
    }

    /// A settled row whose wire hash is `w`, for the hand-over tests; returns
    /// its identity.
    fn settled_copy(conn: &Connection, path: &str) -> String {
        let identity = synced_file(conn, path, 5);
        conn.execute(
            "UPDATE tracked_files SET remote_hash = 'w' WHERE relative_path = ?1",
            [path],
        )
        .unwrap();
        identity
    }

    /// Hands the row at `a.txt` from `from` to `winner` as the relay's
    /// version `seq` of bytes hashing to `remote_hash`.
    fn hand_over(conn: &Connection, from: &str, remote_hash: &str, seq: i64) -> bool {
        hand_over_identical_row(
            conn,
            "f",
            "a.txt",
            from,
            "winner",
            remote_hash,
            RemoteVersion::content(seq, seq),
        )
        .unwrap()
    }

    #[test]
    fn a_settled_row_is_handed_to_the_identity_that_won_its_path() {
        let conn = fresh_db();
        let loser = settled_copy(&conn, "a.txt");

        assert!(hand_over(&conn, &loser, "w", 9));

        assert_eq!(stored_identity(&conn, "a.txt"), "winner");
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
        assert_eq!(versions_at(&conn, "a.txt"), (9, 9));
    }

    /// Two passes of one folder can overlap: the second finds the row
    /// already the winner's, which is the outcome it wanted.
    #[test]
    fn a_row_an_overlapping_pass_handed_over_counts_as_handed_over() {
        let conn = fresh_db();
        let loser = settled_copy(&conn, "a.txt");
        assert!(hand_over(&conn, &loser, "w", 9));

        assert!(hand_over(&conn, &loser, "w", 9));

        assert_eq!(stored_identity(&conn, "a.txt"), "winner");
        assert_eq!(versions_at(&conn, "a.txt"), (9, 9));
    }

    #[test]
    fn a_row_holding_a_newer_version_of_the_winner_keeps_it() {
        let conn = fresh_db();
        let loser = settled_copy(&conn, "a.txt");
        assert!(hand_over(&conn, &loser, "w", 9));

        assert!(!hand_over(&conn, &loser, "w", 8));

        assert_eq!(versions_at(&conn, "a.txt"), (9, 9));
    }

    #[test]
    fn a_row_holding_other_bytes_is_not_handed_over() {
        let conn = fresh_db();
        let loser = settled_copy(&conn, "a.txt");

        assert!(!hand_over(&conn, &loser, "other", 9));

        assert_eq!(stored_identity(&conn, "a.txt"), loser);
        assert_eq!(versions_at(&conn, "a.txt"), (5, 5));
    }

    #[test]
    fn a_row_holding_a_recorded_edit_is_not_handed_over() {
        let conn = fresh_db();
        let loser = settled_copy(&conn, "a.txt");
        upsert_watched(&conn, "f", "a.txt", "h_edit", 10, 6, false, 300).unwrap();

        assert!(!hand_over(&conn, &loser, "w", 9));

        assert_eq!(stored_identity(&conn, "a.txt"), loser);
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Pending));
    }

    /// Fails the fetch claimed on `rel`, leaving the row `error_download`
    /// with a retry scheduled.
    fn fail_fetch(conn: &Connection, rel: &str, identity: &str) {
        assert!(matches!(
            begin_download(conn, "f", rel, identity, 200).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            fail_download(conn, "f", rel, 300, &fetch_failed())
                .unwrap()
                .is_some()
        );
    }

    fn retry_state(conn: &Connection, rel: &str) -> (i64, i64) {
        conn.query_row(
            "SELECT retry_count, next_retry_at FROM tracked_files WHERE relative_path = ?1",
            [rel],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    /// A claim keeps the versions of the bytes still on disk while the
    /// identity stays; a claim that re-points the row to another identity
    /// holds none of the new one's.
    #[test]
    fn a_download_claim_keeps_the_versions_of_its_own_identity_only() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        begin_download(&conn, "f", "a.txt", &identity, 200).unwrap();
        assert_eq!(versions_at(&conn, "a.txt"), (5, 5));

        synced_file(&conn, "b.txt", 6);
        begin_download(&conn, "f", "b.txt", "another-identity", 200).unwrap();
        assert_eq!(versions_at(&conn, "b.txt"), (0, 0));
    }

    /// One batch records each version its row can take, counts them, and
    /// leaves the rows whose check fails as they were.
    #[test]
    fn a_batch_of_held_versions_records_each_row_that_takes_its_own() {
        let conn = fresh_db();
        let taken = synced_file(&conn, "a.txt", 5);
        let other_bytes = synced_file(&conn, "b.txt", 5);
        let older = synced_file(&conn, "c.txt", 5);
        conn.execute("UPDATE tracked_files SET remote_hash = 'w'", [])
            .unwrap();
        let batch = [
            held(&taken, "w", 8),
            held(&other_bytes, "other", 8),
            held(&older, "w", 4),
        ];

        assert_eq!(hold_versions(&conn, "f", &batch).unwrap(), 1);
        assert_eq!(versions_at(&conn, "a.txt"), (8, 8));
        assert_eq!(versions_at(&conn, "b.txt"), (5, 5));
        assert_eq!(versions_at(&conn, "c.txt"), (5, 5));
    }

    /// A failed fetch whose bytes the relay went back to is settled on the
    /// version holding them, and its retry schedule cleared.
    #[test]
    fn hold_version_settles_a_failed_fetch_of_the_held_bytes() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        conn.execute(
            "UPDATE tracked_files SET remote_hash = 'w' WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();
        fail_fetch(&conn, "a.txt", &identity);
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::ErrorDownload));

        assert!(hold_one(&conn, &identity, "w", 8));
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
        assert_eq!(versions_at(&conn, "a.txt"), (8, 8));
        assert_eq!(retry_state(&conn, "a.txt"), (0, 0));
    }

    /// A peer's pure rename of the bytes a failed fetch's row holds settles it
    /// at the new path, where nothing else would clear the failure.
    #[test]
    fn a_local_rename_settles_a_failed_fetch_of_the_held_bytes() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        fail_fetch(&conn, "a.txt", &identity);

        apply_local_rename(
            &conn,
            "f",
            &identity,
            "b.txt",
            RemoteVersion::content(9, 5),
            400,
        )
        .unwrap();
        assert_eq!(status_of(&conn, "b.txt"), Some(FileStatus::Synced));
        assert_eq!(versions_at(&conn, "b.txt"), (9, 5));
        assert_eq!(retry_state(&conn, "b.txt"), (0, 0));
    }

    #[test]
    fn net_zero_delete_drops_unsynced_create_else_pending_delete() {
        let conn = fresh_db();
        // A freshly-created, never-uploaded file: net-zero => row deleted.
        upsert_watched(&conn, "f", "fresh.txt", "h", 1, 1, false, 100).unwrap();
        delete_watched(&conn, "f", "fresh.txt", 200).unwrap();
        assert_eq!(
            status_of(&conn, "fresh.txt"),
            None,
            "net-zero delete drops the row"
        );

        // A synced file: delete flips to pending_delete (tombstone announce).
        upsert_watched(&conn, "f", "synced.txt", "h", 1, 1, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='synced.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        mark_uploading(&conn, id).unwrap();
        mark_synced_if_hash(&conn, id, "h", "h", RemoteVersion::content(0, 0)).unwrap();
        delete_watched(&conn, "f", "synced.txt", 300).unwrap();
        assert_eq!(
            status_of(&conn, "synced.txt"),
            Some(FileStatus::PendingDelete)
        );
    }

    #[test]
    fn a_delete_leaves_a_first_fetch_in_flight_untouched() {
        let conn = fresh_db();
        begin_download(&conn, "f", "a.txt", "remote-id", 100).unwrap();
        assert_eq!(delete_watched(&conn, "f", "a.txt", 200).unwrap(), None);
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Downloading));
    }

    #[test]
    fn a_delete_leaves_a_failed_first_fetch_untouched() {
        let conn = fresh_db();
        fail_fetch(&conn, "a.txt", "remote-id");
        assert_eq!(delete_watched(&conn, "f", "a.txt", 400).unwrap(), None);
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::ErrorDownload));
    }

    #[test]
    fn a_delete_during_a_refetch_of_placed_bytes_is_the_users() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        begin_download(&conn, "f", "a.txt", &identity, 200).unwrap();
        assert_eq!(
            delete_watched(&conn, "f", "a.txt", 300).unwrap(),
            Some(false)
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::PendingDelete));
    }

    #[test]
    fn a_row_holds_only_its_own_length_and_time_and_a_tombstone_holds_none() {
        let conn = fresh_db();
        synced_file(&conn, "a.txt", 5);
        assert!(holds_file_stat(&conn, "f", "a.txt", 10, 5).unwrap());
        assert!(
            !holds_file_stat(&conn, "f", "a.txt", 11, 5).unwrap(),
            "another length"
        );
        assert!(
            !holds_file_stat(&conn, "f", "a.txt", 10, 6).unwrap(),
            "another time"
        );
        assert!(
            !holds_file_stat(&conn, "f", "b.txt", 10, 5).unwrap(),
            "another path"
        );

        delete_watched(&conn, "f", "a.txt", 300).unwrap();
        assert!(
            !holds_file_stat(&conn, "f", "a.txt", 10, 5).unwrap(),
            "tombstoned"
        );
    }

    #[test]
    fn a_first_fetch_row_holds_no_length_and_time() {
        let conn = fresh_db();
        begin_download(&conn, "f", "a.txt", "remote-id", 100).unwrap();
        assert!(!holds_file_stat(&conn, "f", "a.txt", 0, 0).unwrap());
    }

    #[test]
    fn a_row_holds_only_its_own_bytes_and_a_tombstone_holds_none() {
        let conn = fresh_db();
        synced_file(&conn, "a.txt", 5);
        assert!(holds_content(&conn, "f", "a.txt", "h_a.txt", 10).unwrap());
        assert!(
            !holds_content(&conn, "f", "a.txt", "h_a.txt", 11).unwrap(),
            "another size"
        );
        assert!(
            !holds_content(&conn, "f", "a.txt", "other", 10).unwrap(),
            "another hash"
        );
        assert!(
            !holds_content(&conn, "g", "a.txt", "h_a.txt", 10).unwrap(),
            "another folder"
        );
        assert!(
            !holds_content(&conn, "f", "b.txt", "h_a.txt", 10).unwrap(),
            "another path"
        );

        delete_watched(&conn, "f", "a.txt", 300).unwrap();
        assert!(
            !holds_content(&conn, "f", "a.txt", "h_a.txt", 10).unwrap(),
            "tombstoned"
        );
    }

    #[test]
    fn begin_download_preserves_a_pending_local_edit() {
        let conn = fresh_db();
        // A local pending edit at the path: a download does not clobber it.
        upsert_watched(&conn, "f", "a.txt", "local", 3, 5, false, 100).unwrap();
        let proceed = begin_download(&conn, "f", "a.txt", "remote-id", 200).unwrap();
        assert_eq!(
            proceed,
            DownloadClaim::Refused,
            "pending local edit preserved (download skipped)"
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Pending));

        // A synced path: download proceeds and adopts the remote identity.
        upsert_watched(&conn, "f", "b.txt", "h", 1, 1, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='b.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        mark_uploading(&conn, id).unwrap();
        mark_synced_if_hash(&conn, id, "h", "h", RemoteVersion::content(0, 0)).unwrap();
        let proceed = begin_download(&conn, "f", "b.txt", "adopted-id", 300).unwrap();
        assert_eq!(
            proceed,
            DownloadClaim::Claimed {
                prior: Some(FileStatus::Synced)
            },
            "the claim remembers the synced row it took over"
        );
        assert_eq!(status_of(&conn, "b.txt"), Some(FileStatus::Downloading));

        // A second begin_download for the same path is refused: a fetch is in flight.
        let again = begin_download(&conn, "f", "b.txt", "adopted-id", 400).unwrap();
        assert_eq!(
            again,
            DownloadClaim::Refused,
            "already-downloading row is skipped (single-flight gate)"
        );
        let adopted: String = conn
            .query_row(
                "SELECT file_identity_id FROM tracked_files WHERE relative_path='b.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(adopted, "adopted-id", "download adopts the remote identity");
    }

    /// A failed fetch carries its own durable schedule, exactly as a failed
    /// upload does: the count climbs and the next attempt moves further out.
    #[test]
    fn a_failed_download_schedules_a_backed_off_retry_on_the_row() {
        let conn = fresh_db();
        let row_at = |rel: &str| {
            list(&conn, None)
                .unwrap()
                .into_iter()
                .find(|r| r.relative_path == rel)
                .unwrap()
        };

        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        let first = fail_download(&conn, "f", "a.txt", 1_000, &fetch_failed())
            .unwrap()
            .unwrap();
        assert_eq!(first.retry_count, 1);
        let row = row_at("a.txt");
        assert_eq!(row.status, FileStatus::ErrorDownload);
        assert_eq!(row.retry_count, 1);
        assert_eq!(row.next_retry_at, first.next_retry_at);
        assert!(
            row.next_retry_at > 1_000,
            "the retry is scheduled in the future"
        );

        // The second failure climbs the ladder: a further-out attempt, so a
        // permanently unfetchable entry costs one attempt per step.
        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 2_000).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        let second = fail_download(&conn, "f", "a.txt", 2_000, &fetch_failed())
            .unwrap()
            .unwrap();
        assert_eq!(second.retry_count, 2);
        assert!(
            second.next_retry_at - 2_000 > first.next_retry_at - 1_000,
            "attempt 2 waits longer than attempt 1"
        );
    }

    /// A fetch that finally lands clears the schedule, so the next failure
    /// starts the ladder from the bottom again.
    #[test]
    fn a_settled_download_clears_the_retry_schedule() {
        let conn = fresh_db();
        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        fail_download(&conn, "f", "a.txt", 1_000, &fetch_failed())
            .unwrap()
            .unwrap();
        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 2_000).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            mark_synced_preserving_newer(
                &conn,
                "f",
                "a.txt",
                "id-a",
                "h",
                "h",
                RemoteVersion::content(4, 4),
                10,
                1,
                3_000
            )
            .unwrap()
        );
        let row = list(&conn, None).unwrap().into_iter().next().unwrap();
        assert_eq!(row.status, FileStatus::Synced);
        assert_eq!(row.retry_count, 0);
        assert_eq!(row.next_retry_at, 0);
    }

    /// The poll loop's download-retry timer: only folders holding a due
    /// `error_download` row, each named once.
    #[test]
    fn folders_with_due_download_retry_lists_only_the_due_ones() {
        let conn = fresh_db();
        let claim_and_fail = |folder: &str, rel: &str, now: i64| {
            assert!(matches!(
                begin_download(&conn, folder, rel, rel, now).unwrap(),
                DownloadClaim::Claimed { .. }
            ));
            fail_download(&conn, folder, rel, now, &fetch_failed())
                .unwrap()
                .unwrap()
        };
        // Three failing rows over two folders. Each carries its own jittered
        // schedule, so the window is read from the earliest and the latest of
        // them rather than from any one.
        let schedules = [
            claim_and_fail("docs", "a.txt", 1_000),
            // A second failing row in the same folder: the folder is named once.
            claim_and_fail("docs", "b.txt", 1_000),
            claim_and_fail("pics", "c.txt", 1_000),
        ];
        let earliest = schedules.iter().map(|s| s.next_retry_at).min().unwrap();
        let latest = schedules.iter().map(|s| s.next_retry_at).max().unwrap();

        assert!(
            folders_with_due_download_retry(&conn, earliest - 1)
                .unwrap()
                .is_empty(),
            "nothing is due before the schedule"
        );
        let mut folders = folders_with_due_download_retry(&conn, latest).unwrap();
        folders.sort();
        assert_eq!(folders, vec!["docs".to_owned(), "pics".to_owned()]);

        // A row whose schedule was cleared (boot recovery) is not a due retry:
        // the boot reconcile re-plans it, not this timer.
        reset_stale_statuses(&conn).unwrap();
        assert!(
            folders_with_due_download_retry(&conn, i64::MAX)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn list_pending_downloads_lists_only_the_two_download_states() {
        let conn = fresh_db();
        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(matches!(
            begin_download(&conn, "f", "b.txt", "id-b", 200).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            fail_download(&conn, "f", "b.txt", 300, &fetch_failed())
                .unwrap()
                .is_some()
        );
        // A queued local edit is the upload queue's business, not a download.
        upsert_watched(&conn, "f", "local.txt", "h", 1, 1, false, 400).unwrap();

        let rows = list_pending_downloads(&conn).unwrap();
        let listed: Vec<(&str, FileStatus)> = rows
            .iter()
            .map(|r| (r.file_path.as_str(), r.status))
            .collect();
        assert_eq!(
            listed,
            vec![
                ("a.txt", FileStatus::Downloading),
                ("b.txt", FileStatus::ErrorDownload)
            ]
        );
        assert_eq!(rows[0].file_identity_id, "id-a");
    }

    /// A watcher delete reports the transition it made (with the row's kind):
    /// the feed records a `deleted` only for a real transition, never for a
    /// path the ledger never held (a mirrored delete's late echo, an untracked
    /// scratch file) nor for a row already tombstoned (a repeated event).
    #[test]
    fn delete_watched_reports_the_transition_and_the_kind() {
        let conn = fresh_db();
        assert_eq!(
            delete_watched(&conn, "f", "ghost.txt", 100).unwrap(),
            None,
            "no row, nothing changed"
        );
        upsert_watched(&conn, "f", "a.txt", "h", 1, 1, false, 100).unwrap();
        assert_eq!(
            delete_watched(&conn, "f", "a.txt", 200).unwrap(),
            Some(false),
            "a fresh pending file row is dropped (net-zero)"
        );
        assert_eq!(status_of(&conn, "a.txt"), None);
        assert_eq!(delete_watched(&conn, "f", "a.txt", 300).unwrap(), None);

        // A synced directory: tombstoned once, then a repeat is a no-op.
        upsert_watched(&conn, "f", "pics", "", 0, 1, true, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1 WHERE relative_path = 'pics'",
            [],
        )
        .unwrap();
        assert_eq!(
            delete_watched(&conn, "f", "pics", 200).unwrap(),
            Some(true),
            "a synced directory row is tombstoned and reports its kind"
        );
        assert_eq!(status_of(&conn, "pics"), Some(FileStatus::PendingDelete));
        assert_eq!(
            delete_watched(&conn, "f", "pics", 300).unwrap(),
            None,
            "an already-tombstoned row makes no second transition"
        );
    }

    /// The settle CAS reports whether it took the row: a fetch whose row left
    /// `downloading` under it (the watcher's delete, a tombstone, a folder
    /// removal) must learn so and announce no `download:*` settle.
    #[test]
    fn download_settle_reports_a_missed_cas() {
        let conn = fresh_db();
        assert!(matches!(
            begin_download(&conn, "f", "a.txt", "id-a", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            mark_synced_preserving_newer(
                &conn,
                "f",
                "a.txt",
                "id-a",
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                200
            )
            .unwrap(),
            "the first settle takes the downloading row"
        );
        assert_eq!(status_of(&conn, "a.txt"), Some(FileStatus::Synced));
        assert!(
            !mark_synced_preserving_newer(
                &conn,
                "f",
                "a.txt",
                "id-a",
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                300
            )
            .unwrap(),
            "a second settle finds no downloading row"
        );

        let b = synced_file(&conn, "b.txt", 5);
        assert!(matches!(
            begin_download(&conn, "f", "b.txt", &b, 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        // The user deleted the file a refetch was replacing: the row is the
        // tombstone path's now.
        delete_watched(&conn, "f", "b.txt", 150).unwrap();
        assert_ne!(status_of(&conn, "b.txt"), Some(FileStatus::Downloading));
        assert!(
            fail_download(&conn, "f", "b.txt", 200, &fetch_failed())
                .unwrap()
                .is_none(),
            "a failure after the row left downloading is superseded"
        );
        assert!(
            !mark_synced_preserving_newer(
                &conn,
                "f",
                "b.txt",
                &b,
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                200
            )
            .unwrap()
        );
    }

    /// The hash-equal adopt reports the row's prior status so the reconcile can
    /// tell an `error_download` row completing its download, and it never takes
    /// a row a fetch in flight owns.
    #[test]
    fn adopt_synced_same_hash_reports_the_prior_status_and_defers_to_a_fetch() {
        let conn = fresh_db();
        assert_eq!(
            adopt_synced_same_hash(
                &conn,
                "f",
                "new.txt",
                "id-n",
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                100
            )
            .unwrap(),
            None,
            "an absent row is inserted"
        );
        assert_eq!(status_of(&conn, "new.txt"), Some(FileStatus::Synced));

        assert!(matches!(
            begin_download(&conn, "f", "retry.txt", "id-r", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert!(
            fail_download(&conn, "f", "retry.txt", 200, &fetch_failed())
                .unwrap()
                .is_some()
        );
        assert_eq!(
            adopt_synced_same_hash(
                &conn,
                "f",
                "retry.txt",
                "id-r",
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                300
            )
            .unwrap(),
            Some(FileStatus::ErrorDownload),
            "a retry pass adopting the bytes reports the download-queue exit"
        );
        assert_eq!(status_of(&conn, "retry.txt"), Some(FileStatus::Synced));

        assert!(matches!(
            begin_download(&conn, "f", "inflight.txt", "id-i", 100).unwrap(),
            DownloadClaim::Claimed { .. }
        ));
        assert_eq!(
            adopt_synced_same_hash(
                &conn,
                "f",
                "inflight.txt",
                "id-i",
                "h",
                "h",
                RemoteVersion::content(0, 0),
                3,
                1,
                200
            )
            .unwrap(),
            Some(FileStatus::Downloading)
        );
        assert_eq!(
            status_of(&conn, "inflight.txt"),
            Some(FileStatus::Downloading),
            "the in-flight fetch keeps its row"
        );
    }

    /// A folder not served has its `pending` and `pending_delete` rows left
    /// alone, filtered in the SQL, while another folder's row is still claimed.
    #[test]
    fn next_pending_batch_leaves_a_folder_not_served_untouched() {
        let conn = fresh_db();
        let now = 1_000;
        upsert_watched(&conn, "paused", "p.txt", "h", 1, 1, false, 100).unwrap();
        upsert_watched(&conn, "paused", "gone.txt", "h", 1, 1, false, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1 WHERE relative_path = 'gone.txt'",
            [],
        )
        .unwrap();
        delete_watched(&conn, "paused", "gone.txt", 200).unwrap();
        upsert_watched(&conn, "live", "l.txt", "h", 1, 1, false, 300).unwrap();

        let all =
            next_pending_batch(&conn, 10, now, &["paused".to_owned(), "live".to_owned()]).unwrap();
        assert_eq!(all.len(), 3, "every folder served: every queued row");

        let batch = next_pending_batch(&conn, 10, now, &["live".to_owned()]).unwrap();
        let listed: Vec<(&str, &str)> = batch
            .iter()
            .map(|r| (r.sync_folder.as_str(), r.relative_path.as_str()))
            .collect();
        assert_eq!(listed, vec![("live", "l.txt")]);

        let none = next_pending_batch(&conn, 10, now, &[]).unwrap();
        assert!(none.is_empty(), "no folder served: an empty batch");
    }

    #[test]
    fn find_rename_source_matches_settled_row_by_hash() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "old.txt", "samehash", 3, 5, false, 100).unwrap();
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path='old.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        mark_uploading(&conn, id).unwrap();
        mark_synced_if_hash(
            &conn,
            id,
            "samehash",
            "samehash",
            RemoteVersion::content(0, 0),
        )
        .unwrap();

        let found = find_rename_source(&conn, "f", "new.txt", "samehash").unwrap();
        assert_eq!(found.map(|(p, _)| p), Some("old.txt".to_owned()));
        // A different hash finds nothing.
        assert!(
            find_rename_source(&conn, "f", "new.txt", "other")
                .unwrap()
                .is_none()
        );
    }

    /// A file whose fetch of a newer version is in flight still records the
    /// bytes its path held, so the same bytes turning up elsewhere are that
    /// file moved: the watcher pairs a move's destination before the source's
    /// disappearance settles, while the row still reads `downloading`.
    #[test]
    fn find_rename_source_matches_a_file_fetching_a_newer_version() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        begin_download(&conn, "f", "a.txt", &identity, 200).unwrap();
        assert_eq!(
            find_rename_source(&conn, "f", "b.txt", "h_a.txt").unwrap(),
            Some(("a.txt".to_owned(), identity))
        );
    }

    /// The same holds after that fetch failed: the path still held the bytes
    /// the row records.
    #[test]
    fn find_rename_source_matches_a_file_whose_newer_version_failed_to_fetch() {
        let conn = fresh_db();
        let identity = synced_file(&conn, "a.txt", 5);
        begin_download(&conn, "f", "a.txt", &identity, 200).unwrap();
        assert!(
            fail_download(&conn, "f", "a.txt", 300, &fetch_failed())
                .unwrap()
                .is_some()
        );
        assert_eq!(
            find_rename_source(&conn, "f", "b.txt", "h_a.txt").unwrap(),
            Some(("a.txt".to_owned(), identity))
        );
    }

    #[test]
    fn a_first_fetch_in_flight_was_never_placed() {
        assert!(!node_was_placed(FileStatus::Downloading, false, ""));
    }

    #[test]
    fn a_failed_first_fetch_was_never_placed() {
        assert!(!node_was_placed(FileStatus::ErrorDownload, false, ""));
    }

    #[test]
    fn a_file_fetching_a_newer_version_was_placed() {
        assert!(node_was_placed(FileStatus::Downloading, false, "h"));
    }

    #[test]
    fn a_file_whose_newer_version_failed_to_fetch_was_placed() {
        assert!(node_was_placed(FileStatus::ErrorDownload, false, "h"));
    }

    #[test]
    fn a_synced_file_was_placed() {
        assert!(node_was_placed(FileStatus::Synced, false, "h"));
    }

    #[test]
    fn an_ignored_row_was_not_placed_for_the_move_pairings() {
        assert!(!node_was_placed(FileStatus::Ignored, false, "h"));
    }

    #[test]
    fn a_directory_being_fetched_was_not_placed_for_the_move_pairings() {
        assert!(!node_was_placed(FileStatus::Downloading, true, ""));
    }

    /// A directory made again while its delete was on the wire keeps its
    /// identity: its create announce revives the tombstone this device wrote.
    #[test]
    fn a_directory_recreated_during_its_delete_keeps_its_identity() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "out", "", 0, 5, true, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, version = 2",
            [],
        )
        .unwrap();
        delete_watched(&conn, "f", "out", 110).unwrap();
        upsert_watched(&conn, "f", "out", "", 0, 6, true, 120).unwrap();
        let (id, identity): (i64, String) = conn
            .query_row(
                "SELECT id, file_identity_id FROM tracked_files WHERE relative_path = 'out'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!reissue_identity_after_delete(&conn, id, &identity, 130).unwrap());
        let kept: String = conn
            .query_row(
                "SELECT file_identity_id FROM tracked_files WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, identity);
    }

    #[test]
    fn rename_watched_wins_over_conflicting_destination_preserving_source_identity() {
        let conn = fresh_db();
        // The source (moved) row, synced under its identity.
        upsert_watched(&conn, "f", "old_dir/notes.txt", "h_old", 11, 5, false, 100).unwrap();
        settle_content(&conn, "old_dir/notes.txt", "h_old", 3);
        let src_id = stored_identity(&conn, "old_dir/notes.txt");
        // A coincidental fresh-create already at the destination (the edited file
        // tracked before the dir-rename expansion ran), under a different identity.
        upsert_watched(
            &conn,
            "f",
            "new_dir/notes.txt",
            "h_edited",
            33,
            9,
            false,
            110,
        )
        .unwrap();
        let dest_id = stored_identity(&conn, "new_dir/notes.txt");
        assert_ne!(src_id, dest_id);

        rename_watched(
            &conn,
            "f",
            "old_dir/notes.txt",
            "new_dir/notes.txt",
            "h_edited",
            33,
            9,
            200,
        )
        .unwrap();

        // The source is gone; the destination now carries the source identity with
        // the edited content and the old_path set for the renamed announce.
        assert_eq!(status_of(&conn, "old_dir/notes.txt"), None);
        let (id_after, old_path, hash): (String, String, String) = conn
            .query_row(
                "SELECT file_identity_id, old_path, file_hash FROM tracked_files WHERE relative_path='new_dir/notes.txt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            id_after, src_id,
            "source identity preserved across rename-wins"
        );
        assert_eq!(old_path, "old_dir/notes.txt");
        assert_eq!(hash, "h_edited", "edited content adopted on the moved row");
        // Exactly one row at the destination (no duplicate).
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tracked_files WHERE relative_path='new_dir/notes.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        // The displaced row never reached the relay: nothing to retire.
        assert!(
            replaced_identities::in_folder(&conn, "f")
                .unwrap()
                .is_empty()
        );
    }

    /// Settle the row at `path` as the relay's version `seq` of it.
    fn settle_at(conn: &Connection, path: &str, seq: i64) {
        conn.execute(
            "UPDATE tracked_files SET status = 'synced', sent_to_relay = 1, remote_seq = ?1, \
             remote_content_seq = ?1, version = 2 WHERE relative_path = ?2",
            rusqlite::params![seq, path],
        )
        .unwrap();
    }

    /// Track a file at `path` and settle it as the relay's version `seq`,
    /// returning its identity.
    fn synced_file(conn: &Connection, path: &str, seq: i64) -> String {
        upsert_watched(conn, "f", path, &format!("h_{path}"), 10, 5, false, 100).unwrap();
        settle_at(conn, path, seq);
        stored_identity(conn, path)
    }

    /// The replaced files `carrier` names, as its next relay write sends them.
    fn carried(conn: &Connection, carrier: &str) -> Vec<(String, i64)> {
        replaced_identities::carried_by(conn, "f", carrier)
            .unwrap()
            .into_iter()
            .map(|r| (r.file_identity_id, r.held_content_seq))
            .collect()
    }

    #[test]
    fn rename_watched_over_a_synced_file_records_it_as_replaced_at_its_held_version() {
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        let outline = synced_file(&conn, "outline.txt", 3);

        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();

        assert_eq!(stored_identity(&conn, "draft.txt"), outline);
        assert_eq!(carried(&conn, &outline), vec![(draft, 7)]);
    }

    #[test]
    fn rename_watched_over_an_unsent_delete_records_it_as_replaced() {
        // `rm draft.txt` settled into a queued tombstone, then `mv outline.txt
        // draft.txt`: the tombstone row leaves the ledger with the path, and its
        // retire rides on the moved file's write instead.
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        let outline = synced_file(&conn, "outline.txt", 3);
        assert_eq!(
            delete_watched(&conn, "f", "draft.txt", 150).unwrap(),
            Some(false)
        );

        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();

        assert_eq!(status_of(&conn, "draft.txt"), Some(FileStatus::Pending));
        assert_eq!(carried(&conn, &outline), vec![(draft, 7)]);
    }

    #[test]
    fn rename_watched_moves_what_the_displaced_row_replaced_to_the_new_carrier() {
        // a.txt over b.txt, then c.txt over the moved a.txt before either write
        // reached the relay: c.txt now replaces both.
        let conn = fresh_db();
        let a = synced_file(&conn, "a.txt", 2);
        let b = synced_file(&conn, "b.txt", 4);
        let c = synced_file(&conn, "c.txt", 6);
        rename_watched(&conn, "f", "a.txt", "b.txt", "h_a.txt", 10, 5, 200).unwrap();
        settle_at(&conn, "b.txt", 2);

        rename_watched(&conn, "f", "c.txt", "b.txt", "h_c.txt", 10, 5, 300).unwrap();

        assert!(carried(&conn, &a).is_empty());
        let mut got = carried(&conn, &c);
        got.sort();
        let mut want = vec![(a, 2), (b, 4)];
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn a_replaced_files_own_write_landing_late_becomes_the_held_version() {
        // draft.txt's upload was in flight when outline.txt was moved over it:
        // the version it committed is one this device holds, so the retire names
        // it. Only ever upward.
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        let outline = synced_file(&conn, "outline.txt", 3);
        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();

        record_committed_version(&conn, "f", &draft, "wire", RemoteVersion::content(9, 9)).unwrap();
        assert_eq!(carried(&conn, &outline), vec![(draft.clone(), 9)]);

        record_committed_version(&conn, "f", &draft, "wire", RemoteVersion::content(8, 8)).unwrap();
        assert_eq!(carried(&conn, &outline), vec![(draft, 9)]);
    }

    /// A replaced file that was moved after its content was written holds two
    /// versions: the carrier's write retires it by the content it held, and a
    /// retire on its own (an orphan, sent as a delete) by the ordering it held.
    #[test]
    fn a_replace_names_the_held_content_and_its_orphan_retire_the_held_ordering() {
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        conn.execute(
            "UPDATE tracked_files SET remote_seq = 9 WHERE relative_path = 'draft.txt'",
            [],
        )
        .unwrap();
        synced_file(&conn, "outline.txt", 3);
        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();
        let outline = stored_identity(&conn, "draft.txt");

        assert_eq!(carried(&conn, &outline), vec![(draft.clone(), 7)]);

        settle_at(&conn, "draft.txt", 10);
        let orphans = replaced_identities::orphans(&conn, 10, &["f".to_owned()]).unwrap();
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].file_identity_id, draft);
        assert_eq!(orphans[0].held_seq, 9);
    }

    /// Track `path` as the watcher does at time `now`: a queued create.
    fn queue_create(conn: &Connection, path: &str, is_dir: bool, now: i64) {
        upsert_watched(conn, "f", path, "h", 1, 1, is_dir, now).unwrap();
    }

    /// Put `path`'s row in the durable retry after `retries` failed attempts,
    /// due at `next_retry_at`.
    fn failed_attempts(conn: &Connection, path: &str, retries: i64, next_retry_at: i64) {
        conn.execute(
            "UPDATE tracked_files SET status = 'error_upload', retry_count = ?1, \
             next_retry_at = ?2 WHERE relative_path = ?3",
            rusqlite::params![retries, next_retry_at, path],
        )
        .unwrap();
    }

    /// The paths the next batch claims at time 1000, in claim order.
    fn claim_order(conn: &Connection) -> Vec<String> {
        next_pending_batch(conn, 100, 1_000, &["f".to_owned()])
            .unwrap()
            .into_iter()
            .map(|r| r.relative_path)
            .collect()
    }

    /// `path`'s row as the next batch claims it.
    fn claimed(conn: &Connection, path: &str) -> PendingRow {
        next_pending_batch(conn, 100, 1_000, &["f".to_owned()])
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == path)
            .expect("the row is claimed")
    }

    #[test]
    fn folders_are_claimed_shallowest_first_before_the_files_in_them() {
        let conn = fresh_db();
        queue_create(&conn, "a.txt", false, 100);
        queue_create(&conn, "d/e", true, 200);
        queue_create(&conn, "d", true, 300);
        queue_create(&conn, "d/e/b.txt", false, 50);

        assert_eq!(claim_order(&conn), vec!["d", "d/e", "d/e/b.txt", "a.txt"]);
    }

    #[test]
    fn folder_deletes_are_claimed_last_deepest_first() {
        let conn = fresh_db();
        synced_file(&conn, "x", 3);
        synced_file(&conn, "p/q", 4);
        conn.execute(
            "UPDATE tracked_files SET is_directory = 1, status = 'pending_delete', \
             updated_at = 10 WHERE relative_path IN ('x', 'p/q')",
            [],
        )
        .unwrap();
        queue_create(&conn, "a.txt", false, 500);

        assert_eq!(claim_order(&conn), vec!["a.txt", "p/q", "x"]);
    }

    #[test]
    fn a_file_names_its_folder_the_root_or_its_path() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        settle_at(&conn, "docs", 4);
        let docs = stored_identity(&conn, "docs");
        queue_create(&conn, "new", true, 100);
        let new = stored_identity(&conn, "new");
        queue_create(&conn, "docs/a.txt", false, 200);
        queue_create(&conn, "new/b.txt", false, 200);
        queue_create(&conn, "c.txt", false, 200);
        queue_create(&conn, "loose/d.txt", false, 200);

        assert_eq!(
            claimed(&conn, "docs/a.txt").parent,
            ParentRef::Dir {
                identity: docs,
                sent: true
            }
        );
        assert_eq!(
            claimed(&conn, "new/b.txt").parent,
            ParentRef::Dir {
                identity: new,
                sent: false
            }
        );
        assert_eq!(claimed(&conn, "c.txt").parent, ParentRef::Root);
        assert_eq!(claimed(&conn, "loose/d.txt").parent, ParentRef::ByPath);
    }

    #[test]
    fn a_file_waits_while_its_folders_create_is_not_due() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        queue_create(&conn, "docs/a.txt", false, 200);
        failed_attempts(&conn, "docs", 1, 5_000);

        assert!(
            claim_order(&conn).is_empty(),
            "neither the folder in backoff nor the file in it"
        );

        failed_attempts(&conn, "docs", 1, 10);
        assert_eq!(claim_order(&conn), vec!["docs", "docs/a.txt"]);
    }

    /// A folder waiting on the folder above it is not claimable, so the rows
    /// in it wait too, at every depth: claimed, they could only be left
    /// queued, and enough of them would fill every batch.
    #[test]
    fn rows_wait_while_their_folder_waits_on_the_one_above_it() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        queue_create(&conn, "docs/sub", true, 150);
        queue_create(&conn, "docs/sub/deep", true, 175);
        queue_create(&conn, "docs/sub/deep/a.txt", false, 200);
        failed_attempts(&conn, "docs", 1, 5_000);

        assert!(
            claim_order(&conn).is_empty(),
            "the whole chain waits for docs"
        );

        failed_attempts(&conn, "docs", 1, 10);
        assert_eq!(
            claim_order(&conn),
            vec!["docs", "docs/sub", "docs/sub/deep", "docs/sub/deep/a.txt"]
        );
    }

    #[test]
    fn a_file_stops_waiting_once_its_folders_create_failed_enough_times() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        queue_create(&conn, "docs/a.txt", false, 200);
        failed_attempts(&conn, "docs", PARENT_WAIT_RETRIES, 5_000);

        assert_eq!(claim_order(&conn), vec!["docs/a.txt"]);
        assert_eq!(claimed(&conn, "docs/a.txt").parent, ParentRef::ByPath);
    }

    #[test]
    fn a_delete_never_waits_for_its_folder() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        synced_file(&conn, "docs/a.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET status = 'pending_delete' WHERE relative_path = 'docs/a.txt'",
            [],
        )
        .unwrap();
        failed_attempts(&conn, "docs", 1, 5_000);

        assert_eq!(claim_order(&conn), vec!["docs/a.txt"]);
    }

    #[test]
    fn a_folder_delete_waits_while_a_row_under_it_has_a_change_to_send() {
        let conn = fresh_db();
        synced_file(&conn, "old", 3);
        conn.execute(
            "UPDATE tracked_files SET is_directory = 1, status = 'pending_delete' \
             WHERE relative_path = 'old'",
            [],
        )
        .unwrap();
        queue_create(&conn, "old/new.txt", false, 200);
        queue_create(&conn, "old.txt", false, 210);
        queue_create(&conn, "old2/x.txt", false, 220);

        assert_eq!(
            claim_order(&conn),
            vec!["old/new.txt", "old.txt", "old2/x.txt"],
            "a sibling that shares the name's prefix does not hold the delete"
        );

        settle_at(&conn, "old/new.txt", 5);
        assert_eq!(claim_order(&conn), vec!["old.txt", "old2/x.txt", "old"]);
    }

    /// Mark each of `paths` deleted here: `pending_delete`, a directory when
    /// `is_dir`.
    fn deleted_here(conn: &Connection, paths: &[&str], is_dir: bool) {
        for path in paths {
            conn.execute(
                "UPDATE tracked_files SET status = 'pending_delete', is_directory = ?2 \
                 WHERE relative_path = ?1",
                rusqlite::params![path, i64::from(is_dir)],
            )
            .unwrap();
        }
    }

    /// The identities the delete of `folder` lists, in the order it lists
    /// them.
    fn listed_by(conn: &Connection, folder: &str) -> Vec<String> {
        let row = claimed(conn, folder);
        let list = row
            .deleted_under
            .expect("a directory delete carries a list");
        list.rows.into_iter().map(|l| l.file_identity_id).collect()
    }

    #[test]
    fn a_folder_delete_lists_what_it_deletes_files_first_and_claims_none_of_it() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        let sub = synced_file(&conn, "docs/sub", 3);
        let deep = synced_file(&conn, "docs/sub/deep", 4);
        let a = synced_file(&conn, "docs/a.txt", 5);
        let b = synced_file(&conn, "docs/sub/b.txt", 6);
        deleted_here(&conn, &["docs", "docs/sub", "docs/sub/deep"], true);
        deleted_here(&conn, &["docs/a.txt", "docs/sub/b.txt"], false);

        assert_eq!(claim_order(&conn), vec!["docs"]);
        let listed = listed_by(&conn, "docs");
        assert_eq!(listed.len(), 4);
        assert_eq!(
            listed[..2].iter().collect::<HashSet<_>>(),
            [&a, &b].into_iter().collect()
        );
        assert_eq!(
            listed[2..],
            [deep, sub],
            "folders go deepest first, after the files"
        );
    }

    #[test]
    fn a_file_moved_into_a_deleted_folder_keeps_its_own_delete() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        synced_file(&conn, "other.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'docs/other.txt', old_path = 'other.txt' \
             WHERE relative_path = 'other.txt'",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);
        deleted_here(&conn, &["docs/other.txt"], false);

        assert_eq!(claim_order(&conn), vec!["docs/other.txt", "docs"]);
        assert!(listed_by(&conn, "docs").is_empty());
    }

    #[test]
    fn a_file_moved_out_of_a_deleted_folder_and_deleted_is_listed_under_it() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        let a = synced_file(&conn, "docs/a.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'out/a.txt', old_path = 'docs/a.txt' \
             WHERE relative_path = 'docs/a.txt'",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);
        deleted_here(&conn, &["out/a.txt"], false);

        assert_eq!(claim_order(&conn), vec!["docs"]);
        assert_eq!(listed_by(&conn, "docs"), vec![a]);
    }

    #[test]
    fn a_folder_renamed_and_deleted_lists_what_it_held_under_its_old_name() {
        let conn = fresh_db();
        synced_file(&conn, "work", 2);
        let a = synced_file(&conn, "work/a.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET old_path = 'docs' WHERE relative_path = 'work'",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["work"], true);
        deleted_here(&conn, &["work/a.txt"], false);

        assert_eq!(claim_order(&conn), vec!["work"]);
        assert_eq!(listed_by(&conn, "work"), vec![a]);
    }

    #[test]
    fn a_folder_delete_waits_while_a_rename_out_of_it_is_unsent() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        synced_file(&conn, "docs/a.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'out.txt', old_path = 'docs/a.txt', \
             status = 'pending' WHERE relative_path = 'docs/a.txt'",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);

        assert_eq!(claim_order(&conn), vec!["out.txt"]);
        settle_at(&conn, "out.txt", 7);
        assert_eq!(claim_order(&conn), vec!["docs"]);
    }

    #[test]
    fn a_folder_delete_stops_waiting_on_a_rename_out_that_keeps_failing() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        synced_file(&conn, "docs/a.txt", 3);
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'out.txt', old_path = 'docs/a.txt' \
             WHERE relative_path = 'docs/a.txt'",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);
        failed_attempts(&conn, "out.txt", PARENT_WAIT_RETRIES - 1, 5_000);
        assert!(claim_order(&conn).is_empty());

        failed_attempts(&conn, "out.txt", PARENT_WAIT_RETRIES, 5_000);
        assert_eq!(claim_order(&conn), vec!["docs"]);
    }

    #[test]
    fn a_file_carrying_the_files_it_replaced_goes_alone_before_its_folder() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        let a = synced_file(&conn, "docs/a.txt", 3);
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, held_seq, relative_path, carrier_identity) \
             VALUES ('f', 'replaced', 4, 'docs/a.txt', ?1)",
            [&a],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);
        deleted_here(&conn, &["docs/a.txt"], false);

        assert_eq!(claim_order(&conn), vec!["docs/a.txt"]);
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path = 'docs/a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(delete_if_pending_delete(&conn, id).unwrap());
        conn.execute("DELETE FROM replaced_identities", []).unwrap();
        assert_eq!(claim_order(&conn), vec!["docs"]);
        assert!(listed_by(&conn, "docs").is_empty());
    }

    #[test]
    fn a_folder_delete_waits_for_a_file_replaced_in_it_by_a_file_from_outside() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        conn.execute(
            "INSERT INTO replaced_identities \
             (sync_folder, file_identity_id, held_seq, relative_path, carrier_identity) \
             VALUES ('f', 'replaced', 4, 'docs/y.txt', 'carrier')",
            [],
        )
        .unwrap();
        deleted_here(&conn, &["docs"], true);
        assert!(claim_order(&conn).is_empty());

        conn.execute("DELETE FROM replaced_identities", []).unwrap();
        assert_eq!(claim_order(&conn), vec!["docs"]);
    }

    #[test]
    fn a_long_folder_delete_is_sent_in_parts() {
        let conn = fresh_db();
        synced_file(&conn, "docs", 2);
        for i in 0..=DELETED_UNDER_MAX {
            let path = format!("docs/{i}.txt");
            synced_file(&conn, &path, 3);
            deleted_here(&conn, &[path.as_str()], false);
        }
        deleted_here(&conn, &["docs"], true);

        let first = claimed(&conn, "docs").deleted_under.unwrap();
        assert_eq!(first.rows.len(), DELETED_UNDER_MAX);
        assert!(first.more_follows);
        let ids: Vec<i64> = first.rows.iter().map(|l| l.id).collect();
        assert!(drop_listed_deletes(&conn, &ids).unwrap().is_empty());

        let last = claimed(&conn, "docs").deleted_under.unwrap();
        assert_eq!(last.rows.len(), 1);
        assert!(!last.more_follows);
    }

    #[test]
    fn a_folder_the_relay_does_not_hold_goes_out_again_as_a_create() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        settle_at(&conn, "docs", 4);
        conn.execute(
            "UPDATE tracked_files SET old_path = 'was', retry_count = 3 WHERE relative_path = 'docs'",
            [],
        )
        .unwrap();
        let docs = stored_identity(&conn, "docs");

        assert!(requeue_directory_create(&conn, "f", &docs, 700).unwrap());

        let row = claimed(&conn, "docs");
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.remote_seq, 0, "the relay holds no ordering for it");
        assert!(row.old_path.is_empty(), "a create, not a rename");
        queue_create(&conn, "docs/a.txt", false, 800);
        assert_eq!(
            claimed(&conn, "docs/a.txt").parent,
            ParentRef::Dir {
                identity: docs,
                sent: false
            },
            "the rows in it wait for it again"
        );
    }

    /// A folder whose create is already failing keeps its backoff when a row
    /// in it is refused for it: its children wait out its attempts, then go
    /// out placed by path, which a fresh count on every refusal would never
    /// let happen.
    #[test]
    fn a_folder_already_failing_its_create_keeps_its_backoff_when_requeued() {
        let conn = fresh_db();
        queue_create(&conn, "docs", true, 100);
        failed_attempts(&conn, "docs", PARENT_WAIT_RETRIES, 5_000);
        let docs = stored_identity(&conn, "docs");

        assert!(requeue_directory_create(&conn, "f", &docs, 700).unwrap());

        let (status, retries, due): (String, i64, i64) = conn
            .query_row(
                "SELECT status, retry_count, next_retry_at FROM tracked_files \
                 WHERE relative_path = 'docs'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (status.as_str(), retries, due),
            ("error_upload", PARENT_WAIT_RETRIES, 5_000)
        );
        queue_create(&conn, "docs/a.txt", false, 800);
        assert_eq!(
            claimed(&conn, "docs/a.txt").parent,
            ParentRef::ByPath,
            "past its attempts, the rows in it go out placed by path"
        );
    }

    #[test]
    fn next_pending_batch_names_the_files_a_moved_row_replaced() {
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        synced_file(&conn, "outline.txt", 3);
        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();

        let batch = next_pending_batch(&conn, 10, 1_000, &["f".to_owned()]).unwrap();

        assert_eq!(batch.len(), 1);
        assert_eq!(
            batch[0].replaces,
            vec![Replaced {
                file_identity_id: draft,
                held_content_seq: 7
            }]
        );
    }

    #[test]
    fn a_replaced_file_is_an_orphan_only_once_no_queued_row_carries_it() {
        let conn = fresh_db();
        let draft = synced_file(&conn, "draft.txt", 7);
        synced_file(&conn, "outline.txt", 3);
        rename_watched(
            &conn,
            "f",
            "outline.txt",
            "draft.txt",
            "h_outline.txt",
            10,
            5,
            200,
        )
        .unwrap();
        assert!(
            replaced_identities::orphans(&conn, 10, &["f".to_owned()])
                .unwrap()
                .is_empty()
        );

        // The carrier settled without naming it (or left the queue some other way).
        settle_at(&conn, "draft.txt", 8);

        let orphans = replaced_identities::orphans(&conn, 10, &["f".to_owned()]).unwrap();
        assert_eq!(
            orphans,
            vec![replaced_identities::OrphanReplaced {
                sync_folder: "f".to_owned(),
                file_identity_id: draft.clone(),
                held_seq: 7,
                held_content_seq: 7,
                relative_path: "draft.txt".to_owned(),
            }]
        );
        assert!(
            replaced_identities::orphans(&conn, 10, &[])
                .unwrap()
                .is_empty(),
            "a folder not served keeps its orphans waiting"
        );

        replaced_identities::forget(&conn, "f", &[draft]).unwrap();
        assert!(
            replaced_identities::orphans(&conn, 10, &["f".to_owned()])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn rename_watched_moves_row_and_sets_old_path() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "old.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "old.txt", "h", 3);
        let identity: String = conn
            .query_row(
                "SELECT file_identity_id FROM tracked_files WHERE relative_path='old.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        rename_watched(&conn, "f", "old.txt", "new.txt", "h", 3, 9, 200).unwrap();
        assert_eq!(status_of(&conn, "old.txt"), None);
        let (new_identity, old_path): (String, String) = conn
            .query_row(
                "SELECT file_identity_id, old_path FROM tracked_files WHERE relative_path='new.txt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(new_identity, identity, "identity preserved through rename");
        assert_eq!(old_path, "old.txt");
        assert_eq!(status_of(&conn, "new.txt"), Some(FileStatus::Pending));
    }

    /// The stored `old_path` for a path.
    fn stored_old_path(conn: &Connection, path: &str) -> String {
        conn.query_row(
            "SELECT old_path FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn unsent_creates_lists_only_the_folder_s_creates_the_relay_never_saw() {
        let conn = fresh_db();
        for path in ["b.txt", "a.txt", "claimed.txt", "moved.txt", "synced.txt"] {
            upsert_at_rest(&conn, "main", &scan_row(path, "h", 3, 1), 1).unwrap();
        }
        upsert_at_rest(&conn, "other", &scan_row("elsewhere.txt", "h", 3, 1), 1).unwrap();
        conn.execute_batch(
            "UPDATE tracked_files SET sent_to_relay = 1 WHERE relative_path = 'claimed.txt';
             UPDATE tracked_files SET old_path = 'was.txt' WHERE relative_path = 'moved.txt';
             UPDATE tracked_files SET status = 'synced' WHERE relative_path = 'synced.txt';",
        )
        .unwrap();

        let listed: Vec<String> = unsent_creates(&conn, "main")
            .unwrap()
            .into_iter()
            .map(|c| c.relative_path)
            .collect();

        assert_eq!(listed, vec!["a.txt".to_owned(), "b.txt".to_owned()]);
    }

    #[test]
    fn a_folder_holding_only_rows_the_relay_has_seen_has_no_unsent_creates() {
        let conn = fresh_db();
        assert!(
            !has_unsent_creates(&conn, "main").unwrap(),
            "an empty folder"
        );
        upsert_at_rest(&conn, "main", &scan_row("claimed.txt", "h", 3, 1), 1).unwrap();
        upsert_at_rest(&conn, "other", &scan_row("elsewhere.txt", "h", 3, 1), 1).unwrap();
        assert!(has_unsent_creates(&conn, "main").unwrap());
        conn.execute_batch(
            "UPDATE tracked_files SET sent_to_relay = 1 WHERE relative_path = 'claimed.txt'",
        )
        .unwrap();
        assert!(
            !has_unsent_creates(&conn, "main").unwrap(),
            "another folder's create is not this folder's"
        );
    }

    /// Whether the row at `path` is marked as having reached the relay.
    fn stored_sent(conn: &Connection, path: &str) -> bool {
        conn.query_row(
            "SELECT sent_to_relay FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            != 0
    }

    /// Rename the file at `from` to `to` as the watcher does, same content.
    fn rename_file(conn: &Connection, from: &str, to: &str, now: i64) {
        rename_watched(conn, "f", from, to, "h", 3, 5, now).unwrap();
    }

    /// A settled folder `proj` holding a settled `proj/a.txt`; the folder is
    /// renamed to `work` and not sent, and the file follows it on the ledger
    /// by path alone, as the watcher's expansion of the folder rename moves it.
    fn file_under_an_unsent_folder_rename(conn: &Connection) {
        upsert_watched(conn, "f", "proj", "", 0, 5, true, 100).unwrap();
        settle_announced(conn, "proj", 1);
        upsert_watched(conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(conn, "proj/a.txt", "h", 2);
        rename_watched_dir(conn, "f", "proj", "work", 5, 200).unwrap();
        conn.execute(
            "UPDATE tracked_files SET relative_path = 'work/a.txt' \
             WHERE relative_path = 'proj/a.txt'",
            [],
        )
        .unwrap();
    }

    #[test]
    fn a_row_renamed_twice_before_sending_announces_its_first_source() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "proj.txt", "h", 3);

        rename_file(&conn, "proj.txt", "mid.txt", 200);
        rename_file(&conn, "mid.txt", "final.txt", 300);

        assert_eq!(stored_old_path(&conn, "final.txt"), "proj.txt");
    }

    #[test]
    fn a_rename_in_flight_is_the_source_of_the_next_one() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "a.txt", "h", 3);
        rename_file(&conn, "a.txt", "b.txt", 200);
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path = 'b.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(mark_uploading(&conn, id).unwrap());

        rename_file(&conn, "b.txt", "c.txt", 300);

        assert_eq!(
            stored_old_path(&conn, "c.txt"),
            "b.txt",
            "a rename in flight is taken as committed: the relay holds the file at b.txt"
        );
    }

    #[test]
    fn a_create_never_sent_stays_a_create_through_renames_and_drops_on_delete() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h", 3, 5, false, 100).unwrap();
        let version = stored_version(&conn, "a.txt");

        rename_file(&conn, "a.txt", "b.txt", 200);
        rename_file(&conn, "b.txt", "c.txt", 300);

        assert_eq!(stored_old_path(&conn, "c.txt"), "");
        assert_eq!(stored_version(&conn, "c.txt"), version);
        assert_eq!(
            delete_watched(&conn, "f", "c.txt", 400).unwrap(),
            Some(false)
        );
        assert_eq!(status_of(&conn, "c.txt"), None, "nothing to tombstone");
    }

    #[test]
    fn a_claimed_row_is_marked_sent() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h", 3, 5, false, 100).unwrap();
        assert!(!stored_sent(&conn, "a.txt"));
        let id: i64 = conn
            .query_row("SELECT id FROM tracked_files", [], |r| r.get(0))
            .unwrap();

        assert!(mark_uploading(&conn, id).unwrap());

        assert!(stored_sent(&conn, "a.txt"));
    }

    #[test]
    fn a_rename_inside_an_unsent_folder_rename_names_the_relays_path() {
        let conn = fresh_db();
        file_under_an_unsent_folder_rename(&conn);

        rename_file(&conn, "work/a.txt", "work/b.txt", 300);

        assert_eq!(
            stored_old_path(&conn, "work/b.txt"),
            "proj/a.txt",
            "the relay still holds the folder, and the file in it, under proj"
        );
    }

    #[test]
    fn a_committed_folder_rename_rebases_the_unsent_renames_under_it() {
        let conn = fresh_db();
        file_under_an_unsent_folder_rename(&conn);
        rename_file(&conn, "work/a.txt", "work/b.txt", 300);

        assert_eq!(
            rebase_unsent_old_paths(&conn, "f", "proj", "work").unwrap(),
            1
        );

        assert_eq!(stored_old_path(&conn, "work/b.txt"), "work/a.txt");
    }

    /// Two nested folder renames settled one after the other in one batch:
    /// the outer settle rebases the inner folder's `old_path` too, so the inner
    /// one has to rebase from where the ledger holds it now, not from the
    /// claim's copy, or a rename under it is left naming a path the relay has
    /// moved past.
    #[test]
    fn nested_folder_renames_committed_in_turn_rebase_what_is_under_both() {
        let conn = fresh_db();
        for dir in ["a", "a/s"] {
            upsert_watched(&conn, "f", dir, "", 0, 5, true, 100).unwrap();
            settle_announced(&conn, dir, 1);
        }
        upsert_watched(&conn, "f", "a/s/g.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "a/s/g.txt", "h", 2);
        rename_watched_dir(&conn, "f", "a", "b", 5, 200).unwrap();
        assert!(repoint_carried_child(&conn, "f", "a/s", "b/s", None, 200).unwrap());
        assert!(repoint_carried_child(&conn, "f", "a/s/g.txt", "b/s/g.txt", None, 200).unwrap());
        rename_watched_dir(&conn, "f", "b/s", "b/t", 5, 300).unwrap();
        assert!(repoint_carried_child(&conn, "f", "b/s/g.txt", "b/t/g.txt", None, 300).unwrap());
        rename_file(&conn, "b/t/g.txt", "b/t/h.txt", 400);
        assert_eq!(stored_old_path(&conn, "b/t/h.txt"), "a/s/g.txt");
        let id_of = |rel: &str| -> i64 {
            conn.query_row(
                "SELECT id FROM tracked_files WHERE relative_path = ?1",
                [rel],
                |r| r.get(0),
            )
            .unwrap()
        };
        let (outer, inner) = (id_of("b"), id_of("b/t"));

        rebase_under_committed_rename(&conn, "f", outer, "b").unwrap();
        rebase_under_committed_rename(&conn, "f", inner, "b/t").unwrap();

        assert_eq!(stored_old_path(&conn, "b/t/h.txt"), "b/t/g.txt");
    }

    #[test]
    fn a_committed_folder_rename_rebases_the_rename_an_ignore_caught_under_it() {
        let conn = fresh_db();
        file_under_an_unsent_folder_rename(&conn);
        rename_file(&conn, "work/a.txt", "work/a.nds", 300);
        mark_ignored(&conn, "f", "work/a.nds", 400).unwrap();

        assert_eq!(
            rebase_unsent_old_paths(&conn, "f", "proj", "work").unwrap(),
            1
        );

        assert_eq!(stored_old_path(&conn, "work/a.nds"), "work/a.txt");
    }

    #[test]
    fn a_folder_rename_rebases_nothing_beside_it_sharing_its_name_as_a_prefix() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "projx/a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "projx/a.txt", "h", 3);
        rename_file(&conn, "projx/a.txt", "projx/b.txt", 200);

        assert_eq!(
            rebase_unsent_old_paths(&conn, "f", "proj", "work").unwrap(),
            0
        );

        assert_eq!(stored_old_path(&conn, "projx/b.txt"), "projx/a.txt");
    }

    #[test]
    fn a_peers_folder_rename_rebases_the_unsent_renames_under_it() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj", "", 0, 5, true, 100).unwrap();
        settle_announced(&conn, "proj", 1);
        let folder = stored_identity(&conn, "proj");
        upsert_watched(&conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "proj/a.txt", "h", 2);
        rename_file(&conn, "proj/a.txt", "proj/b.txt", 200);

        apply_local_rename(
            &conn,
            "f",
            &folder,
            "work",
            RemoteVersion::path_only(9),
            300,
        )
        .unwrap();

        assert_eq!(status_of(&conn, "work/b.txt"), Some(FileStatus::Pending));
        assert_eq!(stored_old_path(&conn, "work/b.txt"), "work/a.txt");
    }

    #[test]
    fn a_carried_row_keeps_everything_but_its_path() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "proj/a.txt", "h", 4);
        rename_file(&conn, "proj/a.txt", "proj/b.txt", 200);
        let identity = stored_identity(&conn, "proj/b.txt");
        let version = stored_version(&conn, "proj/b.txt");

        assert!(repoint_carried_child(&conn, "f", "proj/b.txt", "work/b.txt", None, 300).unwrap());

        assert_eq!(status_of(&conn, "proj/b.txt"), None);
        assert_eq!(stored_identity(&conn, "work/b.txt"), identity);
        assert_eq!(status_of(&conn, "work/b.txt"), Some(FileStatus::Pending));
        assert_eq!(
            stored_old_path(&conn, "work/b.txt"),
            "proj/a.txt",
            "still where the relay holds it until the folder's rename commits"
        );
        assert_eq!(stored_version(&conn, "work/b.txt"), version);
        assert!(stored_sent(&conn, "work/b.txt"));
    }

    #[test]
    fn a_carried_file_edited_on_the_way_queues_its_content() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "proj/a.txt", "h", 4);
        let edit = CarriedEdit {
            hash: "h2",
            size: 9,
            mtime: 7,
        };

        assert!(
            repoint_carried_child(&conn, "f", "proj/a.txt", "work/a.txt", Some(edit), 300).unwrap()
        );

        assert_eq!(status_of(&conn, "work/a.txt"), Some(FileStatus::Pending));
        assert_eq!(stored_old_path(&conn, "work/a.txt"), "");
        let hash: String = conn
            .query_row(
                "SELECT file_hash FROM tracked_files WHERE relative_path = 'work/a.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hash, "h2");
    }

    #[test]
    fn a_carried_row_does_not_displace_a_row_at_its_new_path() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        upsert_watched(&conn, "f", "work/a.txt", "h", 3, 5, false, 100).unwrap();
        let young = stored_identity(&conn, "work/a.txt");

        assert!(!repoint_carried_child(&conn, "f", "proj/a.txt", "work/a.txt", None, 300).unwrap());

        assert!(status_of(&conn, "proj/a.txt").is_some());
        assert_eq!(stored_identity(&conn, "work/a.txt"), young);
    }

    #[test]
    fn a_row_being_fetched_is_not_carried() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "proj/a.txt", "h", 3, 5, false, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'downloading', sent_to_relay = 1",
            [],
        )
        .unwrap();

        assert!(!repoint_carried_child(&conn, "f", "proj/a.txt", "work/a.txt", None, 300).unwrap());

        assert!(status_of(&conn, "proj/a.txt").is_some());
    }

    #[test]
    fn a_path_is_rebased_through_the_longest_move_above_it() {
        let moves = [("a", "b"), ("a/c", "b/d")];
        assert_eq!(
            rebase_under_longest_prefix("a/c/x", &moves).as_deref(),
            Some("b/d/x")
        );
        assert_eq!(
            rebase_under_longest_prefix("a/y", &moves).as_deref(),
            Some("b/y")
        );
        assert_eq!(rebase_under_longest_prefix("a", &moves), None);
        assert_eq!(rebase_under_longest_prefix("ab/x", &moves), None);
    }

    #[test]
    fn two_folders_swapping_names_rebase_each_path_once() {
        let moves = [("a", "b"), ("b", "a")];
        assert_eq!(
            rebase_under_longest_prefix("a/x", &moves).as_deref(),
            Some("b/x")
        );
        assert_eq!(
            rebase_under_longest_prefix("b/x", &moves).as_deref(),
            Some("a/x")
        );
    }

    /// Settle a row the way an announce does: `synced`, carrying the relay
    /// ordering it was assigned, so the row counts as having reached the relay.
    fn settle_announced(conn: &Connection, rel: &str, remote_seq: i64) {
        settle_content(conn, rel, "", remote_seq);
    }

    /// The same, for a row that holds content: the settle's CAS is on the row's
    /// `file_hash`, so a file has to name it.
    fn settle_content(conn: &Connection, rel: &str, hash: &str, remote_seq: i64) {
        let id: i64 = conn
            .query_row(
                "SELECT id FROM tracked_files WHERE relative_path = ?1",
                [rel],
                |r| r.get(0),
            )
            .unwrap();
        mark_uploading(conn, id).unwrap();
        assert!(
            mark_synced_if_hash(
                conn,
                id,
                hash,
                hash,
                RemoteVersion::content(remote_seq, remote_seq)
            )
            .unwrap()
        );
    }

    /// A moved directory keeps its identity through a path-only repoint that
    /// records `old_path`, so the worker announces a rename, not a tombstone.
    #[test]
    fn rename_watched_dir_repoints_the_directory_by_identity() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src/empty", "", 0, 5, true, 100).unwrap();
        settle_announced(&conn, "src/empty", 42);
        let identity = stored_identity(&conn, "src/empty");

        let outcome = rename_watched_dir(&conn, "f", "src/empty", "dst/empty", 77, 200).unwrap();

        assert_eq!(outcome, DirRepoint::Moved, "the destination was free");
        assert_eq!(status_of(&conn, "src/empty"), None);
        let (id_after, old_path, mtime, is_dir, remote_seq): (String, String, i64, i64, i64) = conn
            .query_row(
                "SELECT file_identity_id, old_path, last_modified, is_directory, remote_seq \
                 FROM tracked_files WHERE relative_path='dst/empty'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(id_after, identity, "the fleet's identity survived the move");
        assert_eq!(old_path, "src/empty", "so the announce is a rename");
        assert_eq!(mtime, 77, "the destination's own mtime");
        assert_eq!(is_dir, 1, "still a directory entity");
        assert_eq!(
            remote_seq, 42,
            "the held ordering is untouched: it is what the relay's rename CAS compares"
        );
        assert_eq!(status_of(&conn, "dst/empty"), Some(FileStatus::Pending));
        assert_eq!(
            derive_event_type(FileStatus::Pending, &old_path, 2),
            FileEventType::Renamed
        );
    }

    /// Rename-wins over a young identity at the destination the relay has
    /// already seen: it is tombstoned at the vacated path, so its delete is
    /// announced.
    #[test]
    fn rename_watched_dir_tombstones_an_announced_young_row_it_displaces() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        settle_announced(&conn, "src", 10);
        let moved = stored_identity(&conn, "src");
        // The destination, tracked and announced by this device's own watcher
        // before the source's disappearance settled.
        upsert_watched(&conn, "f", "dst", "", 0, 9, true, 110).unwrap();
        settle_announced(&conn, "dst", 11);
        let young = stored_identity(&conn, "dst");
        assert_ne!(moved, young);

        let outcome = rename_watched_dir(&conn, "f", "src", "dst", 77, 200).unwrap();

        assert_eq!(outcome, DirRepoint::MovedTombstoningYoungRow);
        assert_eq!(
            stored_identity(&conn, "dst"),
            moved,
            "the OLD identity — the one every peer knows — holds the destination"
        );
        // Exactly one row per path: the UNIQUE invariant, and what makes the
        // relay's own no-duplicate-paths gate meaningful.
        let at_dst: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tracked_files WHERE relative_path='dst'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(at_dst, 1);
        // The young identity is parked at the vacated source path as a tombstone,
        // carrying the ordering this device held for it so the announce is honest.
        let (parked_identity, parked_seq, parked_is_dir): (String, i64, i64) = conn
            .query_row(
                "SELECT file_identity_id, remote_seq, is_directory FROM tracked_files \
                 WHERE relative_path='src'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(parked_identity, young);
        assert_eq!(parked_seq, 11);
        assert_eq!(parked_is_dir, 1);
        assert_eq!(status_of(&conn, "src"), Some(FileStatus::PendingDelete));
        // It waits while the move out of its path is unsent (the relay would
        // otherwise read the moved folder as a row it never saw), then it is
        // claimable, or nothing would ever retract it.
        let first = next_pending_batch(&conn, 10, 1_000, &["f".to_owned()]).unwrap();
        assert!(first.iter().all(|r| r.file_identity_id != young));
        settle_announced(&conn, "dst", 12);
        let queued = next_pending_batch(&conn, 10, 1_000, &["f".to_owned()]).unwrap();
        let tombstone = queued
            .iter()
            .find(|r| r.file_identity_id == young)
            .expect("the displaced identity's tombstone is queued for its announce");
        assert_eq!(tombstone.event_type(), FileEventType::Deleted);
        assert_eq!(tombstone.remote_seq, 11);
    }

    /// A committed version is recorded on a row of the identity that still
    /// holds an unsent change (a tombstone, a renamed row), only ever upward,
    /// and never on a settled row: a settled row's ordering is its own
    /// settle's to write, together with its status.
    #[test]
    fn record_committed_version_only_raises_a_queued_rows_ordering() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "gone.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "gone.txt", "h", 10);
        let gone = stored_identity(&conn, "gone.txt");
        delete_watched(&conn, "f", "gone.txt", 110).unwrap();
        upsert_watched(&conn, "f", "moved.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "moved.txt", "h", 30);
        let moved = stored_identity(&conn, "moved.txt");
        rename_watched(&conn, "f", "moved.txt", "again.txt", "h", 3, 5, 120).unwrap();
        upsert_watched(&conn, "f", "live.txt", "h", 3, 5, false, 100).unwrap();
        settle_content(&conn, "live.txt", "h", 20);
        let live = stored_identity(&conn, "live.txt");
        let ordering = |rel: &str| -> (i64, String) {
            conn.query_row(
                "SELECT remote_seq, remote_hash FROM tracked_files WHERE relative_path = ?1",
                [rel],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };

        assert!(
            record_committed_version(&conn, "f", &gone, "w12", RemoteVersion::content(12, 12))
                .unwrap()
        );
        assert_eq!(ordering("gone.txt"), (12, "w12".to_owned()));
        assert!(
            !record_committed_version(&conn, "f", &gone, "w11", RemoteVersion::content(11, 11))
                .unwrap(),
            "an older version arriving late does not lower it"
        );
        assert_eq!(ordering("gone.txt"), (12, "w12".to_owned()));

        assert!(
            record_committed_version(&conn, "f", &moved, "w31", RemoteVersion::content(31, 31))
                .unwrap()
        );
        assert_eq!(
            ordering("again.txt"),
            (31, "w31".to_owned()),
            "a row renamed again carries the version its next announce builds on"
        );
        assert_eq!(status_of(&conn, "again.txt"), Some(FileStatus::Pending));

        assert!(
            !record_committed_version(&conn, "f", &live, "w99", RemoteVersion::content(99, 99))
                .unwrap()
        );
        assert_eq!(ordering("live.txt"), (20, "h".to_owned()));
        assert_eq!(status_of(&conn, "live.txt"), Some(FileStatus::Synced));
    }

    /// The SQL list the writes spare is exactly the statuses the reconcile
    /// treats as holding an unsent change.
    #[test]
    fn the_unsent_status_list_matches_the_predicate() {
        for status in FileStatus::ALL {
            let quoted = format!("'{}'", status.as_db_str());
            assert_eq!(
                UNSENT_LOCAL_CHANGE_SQL.contains(&quoted),
                status.holds_unsent_local_change(),
                "{status:?}"
            );
        }
    }

    /// A directory adopt waits on the rows the plan holds a directory for, and
    /// on no other: the SQL test and the plan's test agree on every status,
    /// with and without a rename of the row's own.
    #[test]
    fn a_directory_waits_for_the_changes_the_plan_holds_it_for() {
        let conn = fresh_db();
        for status in FileStatus::ALL {
            for old_path in ["", "before"] {
                conn.execute("DELETE FROM tracked_files", []).unwrap();
                conn.execute(
                    "INSERT INTO tracked_files \
                     (file_identity_id, relative_path, sync_folder, old_path, status, \
                      file_size, file_hash, remote_hash, is_directory, last_modified, version, \
                      retry_count, next_retry_at, created_at, updated_at) \
                     VALUES ('mine', 'dir', 'f', ?1, ?2, 0, '', '', 1, 7, 1, 0, 0, 1, 1)",
                    rusqlite::params![old_path, status.as_db_str()],
                )
                .unwrap();
                let row = find_in_folder_by_identity(&conn, "f", "mine")
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    holds_a_change_a_directory_waits_for(&conn, "f", "dir", "peer").unwrap(),
                    row.status.holds_unsent_local_change() && !row.holds_only_an_unsent_create(),
                    "{status:?} old_path={old_path:?}"
                );
                assert!(
                    !holds_a_change_a_directory_waits_for(&conn, "f", "dir", "mine").unwrap(),
                    "the row's own identity never waits on itself: {status:?}"
                );
            }
        }
    }

    /// A peer's directory is not adopted over the user's queued rename at its
    /// path: the row keeps its identity and its move, so the rename is still
    /// announced.
    #[test]
    fn a_directory_adopt_spares_a_queued_rename_at_its_path() {
        let conn = fresh_db();
        conn.execute(
            "INSERT INTO tracked_files \
             (file_identity_id, relative_path, sync_folder, old_path, status, \
              file_size, file_hash, remote_hash, is_directory, last_modified, version, \
              retry_count, next_retry_at, created_at, updated_at) \
             VALUES ('mine', 'dir', 'f', 'before', 'pending', 0, '', '', 1, 7, 1, 0, 0, 1, 1)",
            [],
        )
        .unwrap();
        assert!(
            !adopt_dir_synced(
                &conn,
                "f",
                "dir",
                "peer",
                RemoteVersion::content(9, 9),
                7,
                2
            )
            .unwrap()
        );
        let row = find_in_folder_by_identity(&conn, "f", "mine")
            .unwrap()
            .expect("the renamed row keeps its identity");
        assert_eq!(row.status, FileStatus::Pending);
        assert_eq!(row.old_path, "before");
        assert!(
            find_in_folder_by_identity(&conn, "f", "peer")
                .unwrap()
                .is_none()
        );
    }

    /// The other half of rename-wins: a young row the relay has never seen is
    /// dropped outright, with nothing to retract.
    #[test]
    fn rename_watched_dir_drops_a_never_announced_young_row_it_displaces() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        settle_announced(&conn, "src", 10);
        let moved = stored_identity(&conn, "src");
        // Tracked but never drained: `pending`, version 1, no old_path.
        upsert_watched(&conn, "f", "dst", "", 0, 9, true, 110).unwrap();
        assert_eq!(status_of(&conn, "dst"), Some(FileStatus::Pending));

        let outcome = rename_watched_dir(&conn, "f", "src", "dst", 77, 200).unwrap();

        assert_eq!(outcome, DirRepoint::MovedDroppingYoungRow);
        assert_eq!(stored_identity(&conn, "dst"), moved);
        assert_eq!(
            status_of(&conn, "src"),
            None,
            "no tombstone parked: the relay never held the dropped identity"
        );
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM tracked_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1, "one identity, one row, one path");
    }

    /// No source row means there is nothing to repoint, and the destination's
    /// own row is left exactly as it is.
    #[test]
    fn rename_watched_dir_without_a_source_changes_nothing() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "dst", "", 0, 9, true, 110).unwrap();
        let young = stored_identity(&conn, "dst");

        let outcome = rename_watched_dir(&conn, "f", "src", "dst", 77, 200).unwrap();

        assert_eq!(outcome, DirRepoint::NoSource);
        assert_eq!(stored_identity(&conn, "dst"), young);
        assert_eq!(status_of(&conn, "dst"), Some(FileStatus::Pending));
    }

    /// The receiver's half of the same collision: a peer's directory rename moves
    /// an identity onto a path where this device already adopted the young one,
    /// which is dropped so the young identity's tombstone finds no local row.
    #[test]
    fn apply_local_rename_displaces_the_row_at_its_destination() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        let moved = stored_identity(&conn, "src");
        upsert_watched(&conn, "f", "dst", "", 0, 9, true, 110).unwrap();
        let young = stored_identity(&conn, "dst");

        apply_local_rename(
            &conn,
            "f",
            &moved,
            "dst",
            RemoteVersion::content(55, 55),
            200,
        )
        .unwrap();

        assert_eq!(status_of(&conn, "src"), None);
        assert_eq!(stored_identity(&conn, "dst"), moved);
        let young_rows: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tracked_files WHERE file_identity_id = ?1",
                [&young],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            young_rows, 0,
            "the displaced identity holds no row, so its tombstone is a no-op"
        );
        let seq: i64 = conn
            .query_row(
                "SELECT remote_seq FROM tracked_files WHERE relative_path='dst'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seq, 55, "the rename entry's ordering is now held");
    }

    /// And it does not displace the row it is moving: an identity already at the
    /// manifest path (a re-applied rename, or two rows sharing an identity) is
    /// the one being updated, not a rival.
    #[test]
    fn apply_local_rename_never_displaces_its_own_identity() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "dst", "", 0, 5, true, 100).unwrap();
        let identity = stored_identity(&conn, "dst");

        apply_local_rename(
            &conn,
            "f",
            &identity,
            "dst",
            RemoteVersion::content(55, 55),
            200,
        )
        .unwrap();

        assert_eq!(stored_identity(&conn, "dst"), identity);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM tracked_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    /// A directory whose subtree a peer's rename moved in one `fs::rename`: the
    /// rows that describe the subtree move with it, untouched but for the path.
    #[test]
    fn apply_local_rename_carries_a_renamed_directorys_descendant_rows() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        let moved = stored_identity(&conn, "src");
        settle_announced(&conn, "src", 10);
        upsert_watched(&conn, "f", "src/keep.txt", "h1", 11, 6, false, 100).unwrap();
        settle_content(&conn, "src/keep.txt", "h1", 11);
        let keep = stored_identity(&conn, "src/keep.txt");
        upsert_watched(&conn, "f", "src/sub", "", 0, 7, true, 100).unwrap();
        settle_announced(&conn, "src/sub", 12);
        upsert_watched(&conn, "f", "src/sub/deep.txt", "h2", 12, 8, false, 100).unwrap();
        settle_content(&conn, "src/sub/deep.txt", "h2", 13);

        let carried = apply_local_rename(
            &conn,
            "f",
            &moved,
            "dst",
            RemoteVersion::content(55, 55),
            200,
        )
        .unwrap();

        assert_eq!(
            carried,
            CarriedChildren {
                moved: 3,
                blocked: 0
            }
        );
        assert_eq!(stored_identity(&conn, "dst"), moved);
        assert_eq!(stored_identity(&conn, "dst/keep.txt"), keep);
        assert!(stored_identity_opt(&conn, "src/keep.txt").is_none());
        assert!(stored_identity_opt(&conn, "src/sub/deep.txt").is_none());
        // Path-only: the descendant keeps its content, its status and the relay
        // ordering it holds. Its own entry is what advances those.
        let (hash, status, seq): (String, String, i64) = conn
            .query_row(
                "SELECT file_hash, status, remote_seq FROM tracked_files \
                 WHERE relative_path = 'dst/sub/deep.txt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(hash, "h2");
        assert_eq!(FileStatus::from_db_str(&status), FileStatus::Synced);
        assert_eq!(seq, 13, "the descendant's held ordering is not rewritten");
    }

    /// A descendant whose destination another identity's row already holds is
    /// left where it is: `UNIQUE(relative_path, sync_folder)` admits one of the
    /// pair, and nothing in a parent's rename says the other row lost its path.
    /// The count is what a log line names.
    #[test]
    fn apply_local_rename_leaves_a_descendant_whose_destination_is_taken() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        let moved = stored_identity(&conn, "src");
        upsert_watched(&conn, "f", "src/keep.txt", "h1", 11, 6, false, 100).unwrap();
        let stranded = stored_identity(&conn, "src/keep.txt");
        upsert_watched(&conn, "f", "dst/keep.txt", "h9", 9, 7, false, 100).unwrap();
        let occupant = stored_identity(&conn, "dst/keep.txt");

        let carried = apply_local_rename(
            &conn,
            "f",
            &moved,
            "dst",
            RemoteVersion::content(55, 55),
            200,
        )
        .unwrap();

        assert_eq!(
            carried,
            CarriedChildren {
                moved: 0,
                blocked: 1
            }
        );
        assert_eq!(stored_identity(&conn, "dst/keep.txt"), occupant);
        assert_eq!(stored_identity(&conn, "src/keep.txt"), stranded);
    }

    /// The carried set is a whole path segment under the renamed directory: a
    /// sibling whose name merely starts with it is not part of the subtree, and a
    /// row that is not a directory carries nothing (the second row below).
    #[test]
    fn apply_local_rename_carries_only_the_renamed_directorys_own_subtree() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "src", "", 0, 5, true, 100).unwrap();
        let dir = stored_identity(&conn, "src");
        upsert_watched(&conn, "f", "src2/out.txt", "h9", 9, 6, false, 100).unwrap();
        upsert_watched(&conn, "f", "notes.txt", "h1", 11, 7, false, 100).unwrap();
        let file = stored_identity(&conn, "notes.txt");
        upsert_watched(&conn, "f", "notes.txt/ghost", "h2", 12, 8, false, 100).unwrap();

        let dir_carried =
            apply_local_rename(&conn, "f", &dir, "dst", RemoteVersion::content(55, 55), 200)
                .unwrap();
        let file_carried = apply_local_rename(
            &conn,
            "f",
            &file,
            "renamed.txt",
            RemoteVersion::content(56, 56),
            201,
        )
        .unwrap();

        assert_eq!(dir_carried, CarriedChildren::default());
        assert_eq!(file_carried, CarriedChildren::default());
        assert!(stored_identity_opt(&conn, "src2/out.txt").is_some());
        assert!(stored_identity_opt(&conn, "notes.txt/ghost").is_some());
    }

    /// Track a path and untrack it the way an ignore add does, leaving the row
    /// `ignored` with `remote_hash` intact (the shape [`restore_ignored_or_drop`]
    /// decides on). `remote_hash` empty = never confirmed on the relay, so the
    /// row was `pending` when ignored; otherwise it was `synced`.
    fn ignored_row(conn: &Connection, path: &str, remote_hash: &str, is_dir: bool) {
        let before = if remote_hash.is_empty() {
            FileStatus::Pending
        } else {
            FileStatus::Synced
        };
        ignored_row_from(conn, path, remote_hash, is_dir, before);
    }

    /// [`ignored_row`] for a row that was in `before` when its path was ignored.
    fn ignored_row_from(
        conn: &Connection,
        path: &str,
        remote_hash: &str,
        is_dir: bool,
        before: FileStatus,
    ) {
        let (hash, size) = if is_dir { ("", 0) } else { ("h1", 10) };
        upsert_watched(conn, "f", path, hash, size, 5, is_dir, 100).unwrap();
        conn.execute(
            "UPDATE tracked_files SET remote_hash = ?1, status = ?2 WHERE relative_path = ?3",
            rusqlite::params![remote_hash, before.as_db_str(), path],
        )
        .unwrap();
        mark_ignored(conn, "f", path, 200).unwrap();
        assert_eq!(stored_status_opt(conn, path), Some(FileStatus::Ignored));
    }

    /// The status recorded on the row as the one it had before its ignore.
    fn ignored_from_of(conn: &Connection, path: &str) -> String {
        conn.query_row(
            "SELECT ignored_from FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Un-ignore `path` with its file `present` or not, and check the outcome
    /// and the status the row comes back in (`None`: dropped).
    fn expect_un_ignore(
        conn: &Connection,
        path: &str,
        present: bool,
        outcome: IgnoredRestore,
        status: Option<FileStatus>,
    ) {
        assert_eq!(
            restore_ignored_or_drop(conn, "f", path, 300, || present).unwrap(),
            outcome
        );
        assert_eq!(stored_status_opt(conn, path), status);
    }

    /// An edit still unsent when its path was ignored comes back queued: the
    /// row's hash is already the edited one, so no later scan would queue it.
    #[test]
    fn un_ignore_restores_a_row_ignored_with_an_unsent_edit_to_pending() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::Pending);

        expect_un_ignore(
            &conn,
            "notes.txt",
            true,
            IgnoredRestore::RestoredPending,
            Some(FileStatus::Pending),
        );
    }

    #[test]
    fn un_ignore_restores_a_row_ignored_while_its_upload_waited_for_a_retry_to_pending() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::ErrorUpload);

        expect_un_ignore(
            &conn,
            "notes.txt",
            true,
            IgnoredRestore::RestoredPending,
            Some(FileStatus::Pending),
        );
    }

    #[test]
    fn un_ignore_restores_a_row_ignored_mid_upload_to_pending() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::Uploading);

        expect_un_ignore(
            &conn,
            "notes.txt",
            true,
            IgnoredRestore::RestoredPending,
            Some(FileStatus::Pending),
        );
    }

    /// A rename still unsent when its path was ignored comes back queued with
    /// the path it moved from, so it uploads as the rename it is.
    #[test]
    fn un_ignore_restores_a_row_ignored_with_an_unsent_rename_to_pending_keeping_its_old_path() {
        let conn = fresh_db();
        ignored_row_from(&conn, "b.txt", "wireh", false, FileStatus::Pending);
        conn.execute(
            "UPDATE tracked_files SET old_path = 'a.txt' WHERE relative_path = 'b.txt'",
            [],
        )
        .unwrap();

        expect_un_ignore(
            &conn,
            "b.txt",
            true,
            IgnoredRestore::RestoredPending,
            Some(FileStatus::Pending),
        );
        let old_path: String = conn
            .query_row(
                "SELECT old_path FROM tracked_files WHERE relative_path = 'b.txt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(old_path, "a.txt");
    }

    /// A delete the user made while the path still synced, unsent when it was
    /// ignored, is sent once the pattern goes.
    #[test]
    fn un_ignore_sends_a_delete_made_before_the_ignore() {
        let conn = fresh_db();
        ignored_row_from(
            &conn,
            "notes.txt",
            "wireh",
            false,
            FileStatus::PendingDelete,
        );

        expect_un_ignore(
            &conn,
            "notes.txt",
            false,
            IgnoredRestore::RestoredDelete,
            Some(FileStatus::PendingDelete),
        );
    }

    /// A file deleted before the ignore and put back while it was ignored is
    /// a change the relay never got: it comes back queued, on its identity.
    #[test]
    fn un_ignore_restores_a_file_deleted_before_the_ignore_and_back_since_to_pending() {
        let conn = fresh_db();
        ignored_row_from(
            &conn,
            "notes.txt",
            "wireh",
            false,
            FileStatus::PendingDelete,
        );

        expect_un_ignore(
            &conn,
            "notes.txt",
            true,
            IgnoredRestore::RestoredPending,
            Some(FileStatus::Pending),
        );
    }

    /// A synced directory holds no relay hash, and still comes back `synced`:
    /// nothing about it is unsent.
    #[test]
    fn un_ignore_restores_a_synced_directory_to_synced() {
        let conn = fresh_db();
        ignored_row_from(&conn, "photos", "", true, FileStatus::Synced);

        expect_un_ignore(
            &conn,
            "photos",
            true,
            IgnoredRestore::RestoredSynced,
            Some(FileStatus::Synced),
        );
    }

    /// A row ignored before the ledger recorded the status it left goes by its
    /// relay hash.
    #[test]
    fn un_ignore_of_a_row_ignored_before_its_status_was_recorded_goes_by_its_relay_hash() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::Pending);
        conn.execute("UPDATE tracked_files SET ignored_from = ''", [])
            .unwrap();

        expect_un_ignore(
            &conn,
            "notes.txt",
            true,
            IgnoredRestore::RestoredSynced,
            Some(FileStatus::Synced),
        );
    }

    #[test]
    fn marking_an_ignored_row_again_keeps_its_pre_ignore_status() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::ErrorUpload);

        mark_ignored(&conn, "f", "notes.txt", 250).unwrap();

        assert_eq!(ignored_from_of(&conn, "notes.txt"), "error_upload");
    }

    #[test]
    fn un_ignore_forgets_the_pre_ignore_status() {
        let conn = fresh_db();
        ignored_row_from(&conn, "notes.txt", "wireh", false, FileStatus::Pending);

        restore_ignored_or_drop(&conn, "f", "notes.txt", 300, || true).unwrap();

        assert_eq!(ignored_from_of(&conn, "notes.txt"), "");
    }

    /// The row's status, or `None` when there is no row at all.
    fn stored_status_opt(conn: &Connection, path: &str) -> Option<FileStatus> {
        conn.query_row(
            "SELECT status FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|s| FileStatus::from_db_str(&s))
    }

    #[test]
    fn un_ignore_restores_a_present_confirmed_row_to_synced() {
        let conn = fresh_db();
        ignored_row(&conn, "notes.txt", "wireh", false);

        let outcome = restore_ignored_or_drop(&conn, "f", "notes.txt", 300, || true).unwrap();

        assert_eq!(outcome, IgnoredRestore::RestoredSynced);
        assert_eq!(
            stored_status_opt(&conn, "notes.txt"),
            Some(FileStatus::Synced)
        );
    }

    /// A row that never confirmed a version on the relay comes back `pending`,
    /// so its bytes upload rather than being lost.
    #[test]
    fn un_ignore_restores_a_present_unconfirmed_row_to_pending() {
        let conn = fresh_db();
        ignored_row(&conn, "draft.txt", "", false);

        let outcome = restore_ignored_or_drop(&conn, "f", "draft.txt", 300, || true).unwrap();

        assert_eq!(outcome, IgnoredRestore::RestoredPending);
        assert_eq!(
            stored_status_opt(&conn, "draft.txt"),
            Some(FileStatus::Pending)
        );
    }

    /// The row of a file the user removed while it was ignored is dropped, never
    /// restored, so the reconcile downloads the relay's copy again.
    #[test]
    fn un_ignore_drops_the_row_of_a_file_removed_while_ignored() {
        let conn = fresh_db();
        ignored_row(&conn, "notes.txt", "wireh", false);

        let outcome = restore_ignored_or_drop(&conn, "f", "notes.txt", 300, || false).unwrap();

        assert_eq!(outcome, IgnoredRestore::Dropped);
        assert_eq!(
            stored_status_opt(&conn, "notes.txt"),
            None,
            "the row is gone from the ledger, NOT tombstoned"
        );
    }

    /// A row that never reached the relay and whose file is gone has nothing
    /// anywhere: the same drop is the whole of its convergence (no ghost row,
    /// nothing to upload).
    #[test]
    fn un_ignore_drops_an_unconfirmed_row_whose_file_is_gone() {
        let conn = fresh_db();
        ignored_row(&conn, "scratch.tmp", "", false);

        let outcome = restore_ignored_or_drop(&conn, "f", "scratch.tmp", 300, || false).unwrap();

        assert_eq!(outcome, IgnoredRestore::Dropped);
        assert_eq!(stored_status_opt(&conn, "scratch.tmp"), None);
    }

    /// The `status = 'ignored'` guard: a row in any other status is untouched,
    /// whatever the probe would answer.
    #[test]
    fn un_ignore_is_a_no_op_on_a_row_that_is_not_ignored() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "live.txt", "h1", 10, 5, false, 100).unwrap();

        let absent = restore_ignored_or_drop(&conn, "f", "live.txt", 300, || false).unwrap();
        let present = restore_ignored_or_drop(&conn, "f", "live.txt", 301, || true).unwrap();
        let missing = restore_ignored_or_drop(&conn, "f", "nosuch.txt", 302, || true).unwrap();

        assert_eq!(absent, IgnoredRestore::NoOp);
        assert_eq!(present, IgnoredRestore::NoOp);
        assert_eq!(missing, IgnoredRestore::NoOp);
        assert_eq!(
            stored_status_opt(&conn, "live.txt"),
            Some(FileStatus::Pending),
            "a live row keeps its own status"
        );
    }

    /// Directory rows and the rows beneath them take the identical rule: each is
    /// probed on its own path, so a vanished directory drops and so does every
    /// child under it, while a sibling that survived is restored.
    #[test]
    fn un_ignore_drops_a_vanished_directory_and_its_children() {
        let conn = fresh_db();
        ignored_row(&conn, "logs", "", true);
        ignored_row(&conn, "logs/app.log", "wireh", false);
        ignored_row(&conn, "keep.log", "wireh", false);

        // The probe answers for the path it is handed: nothing under `logs/`
        // exists any more, `keep.log` does.
        for path in ["logs", "logs/app.log"] {
            assert_eq!(
                restore_ignored_or_drop(&conn, "f", path, 300, || false).unwrap(),
                IgnoredRestore::Dropped,
                "{path} is gone from disk"
            );
        }
        assert_eq!(
            restore_ignored_or_drop(&conn, "f", "keep.log", 300, || true).unwrap(),
            IgnoredRestore::RestoredSynced
        );

        assert_eq!(stored_status_opt(&conn, "logs"), None);
        assert_eq!(stored_status_opt(&conn, "logs/app.log"), None);
        assert_eq!(
            stored_status_opt(&conn, "keep.log"),
            Some(FileStatus::Synced)
        );
    }

    fn file_id(number: u64, birth_ns: Option<i64>) -> FileId {
        FileId::from_stored(number.to_be_bytes().to_vec(), birth_ns)
    }

    fn stored_updated_at(conn: &Connection, path: &str) -> i64 {
        conn.query_row(
            "SELECT updated_at FROM tracked_files WHERE relative_path = ?1",
            [path],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// A move's source is the recorded node only while the row still records
    /// it, of the same kind, in a status whose node was on this disk.
    #[test]
    fn a_row_holds_its_node_only_while_it_records_it_on_this_disk() {
        let conn = fresh_db();
        let mut row = scan_row("a.txt", "h", 1, 10);
        row.file_id = Some(file_id(7, Some(100)));
        upsert_at_rest(&conn, "f", &row, 50).unwrap();
        let node = NodeProof::FileId(file_id(7, Some(100)));

        assert!(still_holds_node(&conn, "f", "a.txt", false, &node).unwrap());
        assert!(
            !still_holds_node(&conn, "f", "a.txt", true, &node).unwrap(),
            "another kind"
        );
        assert!(
            !still_holds_node(
                &conn,
                "f",
                "a.txt",
                false,
                &NodeProof::FileId(file_id(7, Some(101)))
            )
            .unwrap(),
            "another node with the same number"
        );
        assert!(
            !still_holds_node(&conn, "f", "b.txt", false, &node).unwrap(),
            "no row"
        );
    }

    /// Without a file ID, a file row still records the node a walk found when
    /// it recorded exactly the bytes the walk read there.
    #[test]
    fn a_row_holds_a_node_by_content_only_while_it_records_those_bytes() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("a.txt", "h", 1, 10), 50).unwrap();

        assert!(
            still_holds_node(
                &conn,
                "f",
                "a.txt",
                false,
                &NodeProof::Content("h".to_owned())
            )
            .unwrap()
        );
        assert!(
            !still_holds_node(
                &conn,
                "f",
                "a.txt",
                false,
                &NodeProof::Content("other".to_owned())
            )
            .unwrap(),
            "other bytes"
        );
        assert!(
            !still_holds_node(&conn, "f", "a.txt", true, &NodeProof::MovedFiles).unwrap(),
            "a file is no directory the moved files proved"
        );
    }

    /// A directory row has no bytes of its own: the files that moved with it
    /// are its whole proof.
    #[test]
    fn a_directory_row_holds_the_node_its_moved_files_proved() {
        let conn = fresh_db();
        let dir = ScanRow {
            is_directory: true,
            ..scan_row("docs", "", 0, 10)
        };
        upsert_at_rest(&conn, "f", &dir, 50).unwrap();

        assert!(still_holds_node(&conn, "f", "docs", true, &NodeProof::MovedFiles).unwrap());
        assert!(
            !still_holds_node(&conn, "f", "docs", false, &NodeProof::MovedFiles).unwrap(),
            "a directory is no file"
        );
    }

    /// Give the row at `rel` the identity `identity` and the status `status`.
    fn own_row(conn: &Connection, rel: &str, identity: &str, status: FileStatus) {
        conn.execute(
            "UPDATE tracked_files SET file_identity_id = ?1, status = ?2 WHERE relative_path = ?3",
            rusqlite::params![identity, status.as_db_str(), rel],
        )
        .unwrap();
    }

    #[test]
    fn the_rows_an_identity_holds_beside_its_placed_one_are_stale() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("docs/x.txt", "old", 3, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("docs/y.txt", "new", 3, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("other.txt", "old", 3, 10), 50).unwrap();
        own_row(&conn, "docs/x.txt", "x", FileStatus::Synced);
        own_row(&conn, "docs/y.txt", "x", FileStatus::Synced);
        own_row(&conn, "other.txt", "o", FileStatus::Synced);
        assert_eq!(
            stale_rows_of_identity(&conn, "f", "x", "docs/y.txt").unwrap(),
            vec![StaleRow {
                relative_path: "docs/x.txt".to_owned(),
                file_hash: "old".to_owned()
            }]
        );
    }

    #[test]
    fn a_row_holding_an_unsent_change_is_not_stale() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("x.txt", "edited", 6, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("y.txt", "new", 3, 10), 50).unwrap();
        own_row(&conn, "x.txt", "x", FileStatus::Pending);
        own_row(&conn, "y.txt", "x", FileStatus::Synced);
        assert!(
            stale_rows_of_identity(&conn, "f", "x", "y.txt")
                .unwrap()
                .is_empty()
        );
    }

    /// An ignored file is outside sync: a download of its identity elsewhere
    /// never removes it as a stale path.
    #[test]
    fn an_ignored_row_is_not_stale() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("x.nds", "old", 3, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("y.txt", "new", 3, 10), 50).unwrap();
        own_row(&conn, "x.nds", "x", FileStatus::Ignored);
        own_row(&conn, "y.txt", "x", FileStatus::Synced);
        assert!(
            stale_rows_of_identity(&conn, "f", "x", "y.txt")
                .unwrap()
                .is_empty()
        );
    }

    /// The identity the relay holds a peer's file under; what the ignored row
    /// of this device last knew of it.
    fn relay_known_ignored_row(conn: &Connection) {
        upsert_at_rest(conn, "f", &scan_row("a.nds", "h1", 3, 10), 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET file_identity_id = 'x', status = 'ignored', \
             ignored_from = 'pending', old_path = 'a.txt', remote_hash = 'h1', remote_seq = 5, \
             remote_content_seq = 4, sent_to_relay = 1 WHERE relative_path = 'a.nds'",
            [],
        )
        .unwrap();
    }

    #[test]
    fn a_detached_ignored_row_holds_nothing_of_the_relay() {
        let conn = fresh_db();
        relay_known_ignored_row(&conn);

        assert!(detach_ignored(&conn, "f", "x", 60).unwrap());

        let row: (String, String, String, String, i64, i64, i64, String) = conn
            .query_row(
                "SELECT file_identity_id, status, old_path, remote_hash, remote_seq, \
                 remote_content_seq, sent_to_relay, ignored_from \
                 FROM tracked_files WHERE relative_path = 'a.nds'",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .unwrap();
        assert_ne!(row.0, "x");
        assert_eq!(
            (row.1, row.2, row.3, row.4, row.5, row.6, row.7),
            (
                "ignored".to_owned(),
                String::new(),
                String::new(),
                0,
                0,
                0,
                "pending".to_owned()
            )
        );
    }

    /// A detached row uploads as the separate file it is once un-ignored.
    #[test]
    fn a_detached_ignored_row_comes_back_as_a_new_file() {
        let conn = fresh_db();
        relay_known_ignored_row(&conn);
        detach_ignored(&conn, "f", "x", 60).unwrap();

        assert_eq!(
            restore_ignored_or_drop(&conn, "f", "a.nds", 70, || true).unwrap(),
            IgnoredRestore::RestoredPending
        );
    }

    #[test]
    fn a_row_no_longer_ignored_is_not_detached() {
        let conn = fresh_db();
        relay_known_ignored_row(&conn);
        own_row(&conn, "a.nds", "x", FileStatus::Pending);

        assert!(!detach_ignored(&conn, "f", "x", 60).unwrap());
    }

    /// Two ignored rows of one identity take an identity each: neither names
    /// the other's file.
    #[test]
    fn detached_ignored_rows_take_an_identity_each() {
        let conn = fresh_db();
        relay_known_ignored_row(&conn);
        upsert_at_rest(&conn, "f", &scan_row("b.nds", "h1", 3, 10), 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET file_identity_id = 'x', status = 'ignored' \
             WHERE relative_path = 'b.nds'",
            [],
        )
        .unwrap();

        assert!(detach_ignored(&conn, "f", "x", 60).unwrap());

        let identities: Vec<String> = conn
            .prepare("SELECT file_identity_id FROM tracked_files ORDER BY relative_path")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(identities.len(), 2);
        assert!(!identities.contains(&"x".to_owned()));
        assert_ne!(identities[0], identities[1]);
    }

    #[test]
    fn no_download_claims_an_ignored_path() {
        let conn = fresh_db();
        ignored_row(&conn, "a.nds", "h1", false);

        assert_eq!(
            begin_download(&conn, "f", "a.nds", "id-peer", 60).unwrap(),
            DownloadClaim::Refused
        );
        assert_eq!(
            status_at_path(&conn, "f", "a.nds").unwrap(),
            Some(FileStatus::Ignored)
        );
    }

    #[test]
    fn a_hash_equal_adopt_leaves_an_ignored_path_alone() {
        let conn = fresh_db();
        ignored_row(&conn, "a.nds", "h1", false);

        let prior = adopt_synced_same_hash(
            &conn,
            "f",
            "a.nds",
            "id-peer",
            "h1",
            "h1",
            RemoteVersion::content(9, 9),
            3,
            1,
            60,
        )
        .unwrap();

        assert_eq!(prior, Some(FileStatus::Ignored));
        assert_eq!(
            status_at_path(&conn, "f", "a.nds").unwrap(),
            Some(FileStatus::Ignored)
        );
    }

    #[test]
    fn a_directory_adopt_leaves_an_ignored_path_alone() {
        let conn = fresh_db();
        ignored_row(&conn, "build", "", true);

        let adopted = adopt_dir_synced(
            &conn,
            "f",
            "build",
            "id-peer",
            RemoteVersion::content(9, 9),
            1,
            60,
        )
        .unwrap();

        assert!(!adopted);
        assert_eq!(
            status_at_path(&conn, "f", "build").unwrap(),
            Some(FileStatus::Ignored)
        );
    }

    #[test]
    fn a_download_kept_at_its_held_spelling_replaces_the_stale_row() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("notes.txt", "old", 3, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("Notes.txt", "new", 3, 10), 50).unwrap();
        own_row(&conn, "notes.txt", "x", FileStatus::Synced);
        own_row(&conn, "Notes.txt", "x", FileStatus::Synced);
        keep_at_held_spelling(&conn, "f", "notes.txt", "Notes.txt", "notes.txt", 60).unwrap();
        assert_eq!(
            content_at_path(&conn, "f", "notes.txt")
                .unwrap()
                .map(|c| c.file_hash),
            Some("new".to_owned())
        );
        assert!(content_at_path(&conn, "f", "Notes.txt").unwrap().is_none());
    }

    #[test]
    fn a_download_is_not_moved_over_a_stale_row_holding_an_unsent_change() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("notes.txt", "edited", 6, 10), 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("Notes.txt", "new", 3, 10), 50).unwrap();
        own_row(&conn, "notes.txt", "x", FileStatus::Pending);
        own_row(&conn, "Notes.txt", "x", FileStatus::Synced);
        keep_at_held_spelling(&conn, "f", "notes.txt", "Notes.txt", "notes.txt", 60).unwrap();
        assert_eq!(
            content_at_path(&conn, "f", "notes.txt")
                .unwrap()
                .map(|c| c.file_hash),
            Some("edited".to_owned())
        );
        assert_eq!(
            content_at_path(&conn, "f", "Notes.txt")
                .unwrap()
                .map(|c| c.file_hash),
            Some("new".to_owned())
        );
    }

    /// A file whose fetch of a newer version is in flight still records the
    /// node its placed version lives in, so a move of it keeps the identity.
    #[test]
    fn a_row_fetching_a_newer_version_still_holds_its_placed_node() {
        let conn = fresh_db();
        let mut row = scan_row("a.txt", "h", 1, 10);
        row.file_id = Some(file_id(7, Some(100)));
        upsert_at_rest(&conn, "f", &row, 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'downloading' WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();
        assert!(
            still_holds_node(
                &conn,
                "f",
                "a.txt",
                false,
                &NodeProof::FileId(file_id(7, Some(100)))
            )
            .unwrap()
        );
    }

    /// A first fetch took the path over: it holds no content, so no node of it
    /// was ever placed here.
    #[test]
    fn a_row_a_first_fetch_took_over_holds_no_node() {
        let conn = fresh_db();
        let mut row = scan_row("a.txt", "h", 1, 10);
        row.file_id = Some(file_id(7, Some(100)));
        upsert_at_rest(&conn, "f", &row, 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'downloading', file_hash = '' WHERE relative_path = 'a.txt'",
            [],
        )
        .unwrap();
        assert!(
            !still_holds_node(
                &conn,
                "f",
                "a.txt",
                false,
                &NodeProof::FileId(file_id(7, Some(100)))
            )
            .unwrap()
        );
    }

    /// Only a row that still describes synced or syncing content counts as
    /// live under a prefix: an ignored row and a tombstone do not.
    #[test]
    fn a_prefix_holding_only_ignored_rows_and_tombstones_has_no_live_rows() {
        let conn = fresh_db();
        ignored_row(&conn, "logs/app.log", "wireh", false);
        upsert_at_rest(&conn, "f", &scan_row("gone/a.txt", "h", 1, 10), 50).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = 'pending_delete' WHERE relative_path = 'gone/a.txt'",
            [],
        )
        .unwrap();
        upsert_at_rest(&conn, "f", &scan_row("docs/b.txt", "h", 1, 10), 50).unwrap();

        for prefix in ["logs", "gone"] {
            assert!(has_rows_under_prefix(&conn, "f", prefix).unwrap());
            assert!(
                !has_live_rows_under_prefix(&conn, "f", prefix).unwrap(),
                "{prefix} holds no live row"
            );
        }
        assert!(has_live_rows_under_prefix(&conn, "f", "docs").unwrap());
    }

    /// A walk records the node's ID with the row, and a row found by that
    /// number is every other row holding it, with the birth time it recorded.
    #[test]
    fn a_scanned_row_records_its_file_id_and_is_found_by_it() {
        let conn = fresh_db();
        let mut row = scan_row("a.txt", "h", 1, 10);
        row.file_id = Some(file_id(7, Some(100)));
        upsert_at_rest(&conn, "f", &row, 50).unwrap();
        upsert_at_rest(&conn, "f", &scan_row("b.txt", "h", 1, 10), 50).unwrap();

        let found = rows_holding_file_id(&conn, "f", &7u64.to_be_bytes(), "").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].relative_path, "a.txt");
        assert_eq!(found[0].file_id, file_id(7, Some(100)));
        assert!(
            rows_holding_file_id(&conn, "f", &7u64.to_be_bytes(), "a.txt")
                .unwrap()
                .is_empty(),
            "the row at the excepted path is left out"
        );
        assert!(
            rows_holding_file_id(&conn, "other", &7u64.to_be_bytes(), "")
                .unwrap()
                .is_empty(),
            "another folder's rows are left out"
        );
    }

    /// Recording or clearing an ID is not a change to sync: the row's write
    /// time stays, so a walk that read the row before is not made stale.
    #[test]
    fn recording_a_file_id_leaves_the_write_time_alone() {
        let conn = fresh_db();
        upsert_at_rest(&conn, "f", &scan_row("a.txt", "h", 1, 10), 50).unwrap();
        let written = stored_updated_at(&conn, "a.txt");

        record_file_id(&conn, "f", "a.txt", Some(&file_id(7, None))).unwrap();
        assert_eq!(stored_updated_at(&conn, "a.txt"), written);
        assert_eq!(
            rows_holding_file_id(&conn, "f", &7u64.to_be_bytes(), "").unwrap()[0].file_id,
            file_id(7, None)
        );

        record_file_id(&conn, "f", "a.txt", None).unwrap();
        assert!(
            rows_holding_file_id(&conn, "f", &7u64.to_be_bytes(), "")
                .unwrap()
                .is_empty(),
            "a node that records no ID clears the one the row held"
        );
    }

    /// A walked reading with a change time, as the walk takes it.
    fn walked(path: &str, hash: &str, mtime: i64, ctime: i64) -> ScanRow {
        ScanRow {
            ctime_nanos: ctime,
            ..scan_row(path, hash, 10, mtime)
        }
    }

    /// What the ledger vouches for at `path` in folder `f`, if anything.
    fn recorded(conn: &Connection, path: &str) -> Option<RecordedFile> {
        recorded_files(conn, "f").unwrap().remove(path)
    }

    #[test]
    fn a_walked_file_is_recorded_for_the_next_walk() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        assert_eq!(
            recorded(&conn, "a.txt"),
            Some(RecordedFile {
                file_hash: "h1".to_owned(),
                file_size: 10,
                mtime_nanos: 5,
                ctime_nanos: 6,
                hashed_at: 1_000,
                file_id: None,
            })
        );
    }

    /// A file touched without a change of content is read once more, and its
    /// new stat recorded, so the walk after it reads nothing.
    #[test]
    fn an_unchanged_walked_file_records_its_new_stat() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        let outcome =
            upsert_scanned(&conn, "f", &walked("a.txt", "h1", 9, 10), 200, 2_000).unwrap();
        assert_eq!(outcome, UpsertOutcome::Unchanged);
        let known = recorded(&conn, "a.txt").unwrap();
        assert_eq!(
            (known.mtime_nanos, known.ctime_nanos, known.hashed_at),
            (9, 10, 2_000)
        );
    }

    #[test]
    fn a_modified_walked_file_records_the_stat_of_its_new_content() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        let outcome =
            upsert_scanned(&conn, "f", &walked("a.txt", "h2", 9, 10), 200, 2_000).unwrap();
        assert_eq!(outcome, UpsertOutcome::Modified);
        let known = recorded(&conn, "a.txt").unwrap();
        assert_eq!((known.file_hash.as_str(), known.hashed_at), ("h2", 2_000));
    }

    /// A reading the walk took from the ledger adds nothing to it.
    #[test]
    fn a_reused_reading_records_nothing() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        let reused = ScanRow {
            reused: true,
            ..walked("a.txt", "h1", 9, 10)
        };
        upsert_scanned(&conn, "f", &reused, 200, 2_000).unwrap();
        let known = recorded(&conn, "a.txt").unwrap();
        assert_eq!((known.mtime_nanos, known.hashed_at), (5, 1_000));
    }

    /// A stat is recorded only over the content it was read with: a row that
    /// holds other bytes by the time the reading is written keeps no stat to
    /// vouch with.
    #[test]
    fn a_stat_is_recorded_only_over_the_content_it_was_read_with() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h1", 10, 5, false, 100).unwrap();
        record_hashed_stat(&conn, "f", &walked("a.txt", "h2", 9, 10), 2_000).unwrap();
        assert_eq!(recorded(&conn, "a.txt"), None);
    }

    /// The watcher records no stat: the next walk reads what it wrote.
    #[test]
    fn a_row_no_walk_read_is_not_recorded() {
        let conn = fresh_db();
        upsert_watched(&conn, "f", "a.txt", "h1", 10, 5, false, 100).unwrap();
        assert_eq!(recorded(&conn, "a.txt"), None);
    }

    #[test]
    fn a_tombstone_is_not_recorded() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = ?1 WHERE relative_path = 'a.txt'",
            [FileStatus::PendingDelete.as_db_str()],
        )
        .unwrap();
        assert_eq!(recorded(&conn, "a.txt"), None);
    }

    #[test]
    fn a_row_a_download_owns_is_not_recorded() {
        let conn = fresh_db();
        upsert_scanned(&conn, "f", &walked("a.txt", "h1", 5, 6), 100, 1_000).unwrap();
        conn.execute(
            "UPDATE tracked_files SET status = ?1 WHERE relative_path = 'a.txt'",
            [FileStatus::Downloading.as_db_str()],
        )
        .unwrap();
        assert_eq!(recorded(&conn, "a.txt"), None);
    }

    // --- Deletion diff ---

    #[test]
    fn a_vanished_synced_file_is_tombstoned_with_its_kind() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        assert_eq!(
            delete_watched_if_vanished(&conn, "main", "a.txt", 100, || false).unwrap(),
            Some(false)
        );
        assert_eq!(
            stored_status_opt(&conn, "a.txt"),
            Some(FileStatus::PendingDelete)
        );
    }

    #[test]
    fn a_vanished_tombstone_is_not_tombstoned_again() {
        let conn = fresh_db();
        tombstoned_file(&conn, "gone.txt");
        assert_eq!(
            delete_watched_if_vanished(&conn, "main", "gone.txt", 200, || false).unwrap(),
            None,
            "the tombstone waiting to be announced is no new delete"
        );
    }

    // --- Folder stats ---

    /// The stats of folder `main`, the folder [`synced_at`] writes to.
    fn main_stats(conn: &Connection) -> SyncStatsRow {
        sync_stats(conn, Some("main")).unwrap()
    }

    #[test]
    fn sync_stats_counts_the_folders_files_and_their_bytes() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        synced_at(&conn, "b.txt", "h2", 50);
        let stats = main_stats(&conn);
        assert_eq!((stats.total_files, stats.total_size), (2, 20));
        assert_eq!(stats.synced, 2);
    }

    #[test]
    fn sync_stats_leaves_out_directories() {
        let conn = fresh_db();
        synced_at(&conn, "docs/a.txt", "h1", 50);
        upsert_watched(&conn, "main", "docs", "", 0, 5, true, 50).unwrap();
        let stats = main_stats(&conn);
        assert_eq!((stats.total_files, stats.total_size), (1, 10));
        assert_eq!(
            stats.pending, 0,
            "the directory is not a file waiting to sync"
        );
    }

    #[test]
    fn sync_stats_leaves_out_ignored_files() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        synced_at(&conn, "skip.log", "h2", 50);
        mark_ignored(&conn, "main", "skip.log", 100).unwrap();
        let stats = main_stats(&conn);
        assert_eq!((stats.total_files, stats.total_size), (1, 10));
    }

    #[test]
    fn sync_stats_leaves_out_files_being_deleted() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        tombstoned_file(&conn, "gone.txt");
        let stats = main_stats(&conn);
        assert_eq!((stats.total_files, stats.total_size), (1, 10));
    }

    #[test]
    fn sync_stats_counts_only_the_folder_asked_for() {
        let conn = fresh_db();
        synced_at(&conn, "a.txt", "h1", 50);
        upsert_watched(&conn, "other", "b.txt", "h2", 10, 5, false, 50).unwrap();
        assert_eq!(main_stats(&conn).total_files, 1);
        assert_eq!(sync_stats(&conn, None).unwrap().total_files, 2);
    }
}
