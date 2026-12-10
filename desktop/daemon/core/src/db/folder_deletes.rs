//! A folder delete and the rows it deletes with it, each listed with the
//! orderings a delete of that row alone would carry, so the relay judges each
//! row on its own. Rows are compared by their relay path, and a `pending_delete`
//! row under a queued folder delete is listed by the outermost such folder.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use syncden_ipc_contract::files::FailReason;

use super::DbError;
use super::tracked_files::{PARENT_WAIT_RETRIES, delete_if_pending_delete};

/// How many rows one folder delete lists; the relay takes as many in one
/// announce, and a longer list is sent in parts ([`DeletedUnder::more_follows`]).
pub const DELETED_UNDER_MAX: usize = 1000;

/// The CTE `unsent_moves`: every directory the relay holds at its `old_path`
/// rather than this disk's path. A rename claimed for sending counts as sent.
const UNSENT_MOVES_CTE: &str = "unsent_moves AS MATERIALIZED ( \
       SELECT sync_folder, relative_path, old_path FROM tracked_files \
       WHERE is_directory = 1 AND old_path <> '' \
         AND status IN ('pending','error_upload','pending_delete') \
     )";

/// The path the relay holds row `t` at, over [`UNSENT_MOVES_CTE`]: its own
/// `old_path` while a rename of it is unsent, else its path rewritten through
/// the deepest folder above it that the relay holds elsewhere.
const RELAY_PATH_SQL: &str = "CASE WHEN t.old_path <> '' THEN t.old_path ELSE COALESCE(( \
       SELECT m.old_path || substr(t.relative_path, length(m.relative_path) + 1) \
       FROM unsent_moves m \
       WHERE m.sync_folder = t.sync_folder \
         AND t.relative_path >= m.relative_path || '/' \
         AND t.relative_path < m.relative_path || '0' \
       ORDER BY length(m.relative_path) DESC LIMIT 1), t.relative_path) END";

/// One row a folder's delete lists, with what this device had seen of it: the
/// orderings a delete of the row alone would carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDelete {
    /// The ledger row, dropped once the relay has answered the delete.
    pub id: i64,
    pub file_identity_id: String,
    pub remote_seq: i64,
    pub remote_content_seq: i64,
}

/// What a folder's delete deletes with it: the first [`DELETED_UNDER_MAX`]
/// rows it lists, files first and then folders deepest first. `more_follows`
/// says the list goes on in a later part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletedUnder {
    pub rows: Vec<ListedDelete>,
    pub more_follows: bool,
}

/// The queued folder deletes, read for one claim: what each lists, and the
/// rows the claim leaves queued (`held`). Held are every listed row, and every
/// folder delete that waits for an unsent rename out of it (until it fails
/// [`PARENT_WAIT_RETRIES`] times) or for a replaced file in it to be retired.
#[derive(Debug, Default)]
pub struct FolderDeletes {
    held: Vec<i64>,
    lists: HashMap<i64, Vec<Entry>>,
}

/// A listed row and what its place in the list is ordered by.
#[derive(Debug)]
struct Entry {
    listed: ListedDelete,
    is_dir: bool,
    depth: usize,
}

/// A queued `pending_delete` row, where the relay holds it.
struct Queued {
    folder: String,
    relay_path: String,
    entry: Entry,
}

/// The queued folder deletes of each sync folder, by relay path.
type DeletedFolders = HashMap<String, HashMap<String, i64>>;

impl FolderDeletes {
    /// Read the queued deletes and plan every folder delete among them.
    pub fn read(conn: &Connection) -> Result<Self, DbError> {
        if !any_folder_delete(conn)? {
            return Ok(Self::default());
        }
        let queued = queued_deletes(conn)?;
        let folders = deleted_folders(&queued);
        let replaced = replaced(conn)?;
        let mut plan = Self::default();
        let mut waiting = HashSet::new();
        let mut carriers: HashMap<&str, HashSet<&str>> = HashMap::new();
        for entry in &replaced {
            waiting.extend(deleted_at_or_above(
                &folders,
                &entry.folder,
                parent_of(&entry.path),
            ));
            carriers
                .entry(entry.folder.as_str())
                .or_default()
                .insert(entry.carrier.as_str());
        }
        for row in queued {
            let Some(owner) = outermost_above(&folders, &row.folder, &row.relay_path) else {
                continue;
            };
            if carriers
                .get(row.folder.as_str())
                .is_some_and(|ids| ids.contains(row.entry.listed.file_identity_id.as_str()))
            {
                continue;
            }
            plan.held.push(row.entry.listed.id);
            plan.lists.entry(owner).or_default().push(row.entry);
        }
        for (folder, old_path) in renames_out(conn)? {
            waiting.extend(deleted_at_or_above(&folders, &folder, &old_path));
        }
        plan.held.extend(waiting);
        for list in plan.lists.values_mut() {
            list.sort_by_key(|e| (e.is_dir, std::cmp::Reverse(e.depth), e.listed.id));
        }
        Ok(plan)
    }

    /// The held row ids as a JSON array, for the claim's `json_each`.
    pub fn held_json(&self) -> String {
        let ids: Vec<String> = self.held.iter().map(i64::to_string).collect();
        format!("[{}]", ids.join(","))
    }

    /// The list the delete of folder row `folder` carries, its first part when
    /// it is longer than one.
    pub fn take(&mut self, folder: i64) -> DeletedUnder {
        let mut rows: Vec<ListedDelete> = self
            .lists
            .remove(&folder)
            .unwrap_or_default()
            .into_iter()
            .map(|e| e.listed)
            .collect();
        let more_follows = rows.len() > DELETED_UNDER_MAX;
        rows.truncate(DELETED_UNDER_MAX);
        DeletedUnder { rows, more_follows }
    }
}

/// Whether any folder delete is queued.
fn any_folder_delete(conn: &Connection) -> Result<bool, DbError> {
    let found = conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM tracked_files \
             WHERE status = 'pending_delete' AND is_directory = 1)",
        )?
        .query_row([], |r| r.get(0))?;
    Ok(found)
}

/// Every queued `pending_delete` row, with its relay path.
fn queued_deletes(conn: &Connection) -> Result<Vec<Queued>, DbError> {
    let mut stmt = conn.prepare_cached(&format!(
        "WITH {UNSENT_MOVES_CTE} \
         SELECT t.id, t.file_identity_id, t.remote_seq, t.remote_content_seq, t.is_directory, \
           t.sync_folder, {RELAY_PATH_SQL} \
         FROM tracked_files t WHERE t.status = 'pending_delete'"
    ))?;
    let rows = stmt
        .query_map([], |r| {
            let relay_path: String = r.get(6)?;
            Ok(Queued {
                folder: r.get(5)?,
                entry: Entry {
                    listed: ListedDelete {
                        id: r.get(0)?,
                        file_identity_id: r.get(1)?,
                        remote_seq: r.get(2)?,
                        remote_content_seq: r.get(3)?,
                    },
                    is_dir: r.get::<_, i64>(4)? != 0,
                    depth: relay_path.matches('/').count(),
                },
                relay_path,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The queued folder deletes by relay path. Two at one path (a folder made
/// again where an unsent rename left) resolve to the older row.
fn deleted_folders(queued: &[Queued]) -> DeletedFolders {
    let mut folders = DeletedFolders::new();
    for row in queued.iter().filter(|q| q.entry.is_dir) {
        folders
            .entry(row.folder.clone())
            .or_default()
            .entry(row.relay_path.clone())
            .and_modify(|id| *id = (*id).min(row.entry.listed.id))
            .or_insert(row.entry.listed.id);
    }
    folders
}

/// A file this device replaced, waiting for its carrier to have the relay
/// retire it.
struct Replaced {
    folder: String,
    path: String,
    carrier: String,
}

/// Every replaced file waiting to be retired.
fn replaced(conn: &Connection) -> Result<Vec<Replaced>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT sync_folder, relative_path, carrier_identity FROM replaced_identities",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Replaced {
                folder: r.get(0)?,
                path: r.get(1)?,
                carrier: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Every unsent rename still being tried, by the path the relay holds its row
/// at. A rename parked as over the per-file limit is not being tried.
fn renames_out(conn: &Connection) -> Result<Vec<(String, String)>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT sync_folder, old_path FROM tracked_files \
         WHERE old_path <> '' AND (status IN ('pending','uploading') \
           OR (status = 'error_upload' AND retry_count < ?1 AND fail_reason <> ?2))",
    )?;
    let rows = stmt
        .query_map(
            rusqlite::params![PARENT_WAIT_RETRIES, FailReason::FileTooLarge.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// The outermost queued folder delete strictly above `path`.
fn outermost_above(folders: &DeletedFolders, folder: &str, path: &str) -> Option<i64> {
    let by_path = folders.get(folder)?;
    path.match_indices('/')
        .find_map(|(end, _)| by_path.get(&path[..end]).copied())
}

/// Every queued folder delete at `path` or above it.
fn deleted_at_or_above(folders: &DeletedFolders, folder: &str, path: &str) -> Vec<i64> {
    let Some(by_path) = folders.get(folder) else {
        return Vec::new();
    };
    path.match_indices('/')
        .map(|(end, _)| &path[..end])
        .chain(std::iter::once(path))
        .filter_map(|p| by_path.get(p).copied())
        .collect()
}

/// The folder `path` is in, `""` at the root.
fn parent_of(path: &str) -> &str {
    path.rfind('/').map_or("", |end| &path[..end])
}

/// Drop the listed rows a folder delete's answer settled, each only while it
/// is still `pending_delete` (a file brought back meanwhile is queued again).
/// Answers the ids it did not drop.
pub fn drop_listed_deletes(conn: &Connection, ids: &[i64]) -> Result<Vec<i64>, DbError> {
    let mut kept = Vec::new();
    for &id in ids {
        if !delete_if_pending_delete(conn, id)? {
            kept.push(id);
        }
    }
    Ok(kept)
}
