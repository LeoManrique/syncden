//! Storage for the local settings mirror: `settings` holds the last pulled relay
//! document per scope, and `settings_pending_ops` the `id`-ordered log of local
//! edits the relay has not confirmed. The composition lives in [`crate::settings`].

use rusqlite::{Connection, OptionalExtension};

use super::DbError;

/// One row of the `settings` base table: the last relay document pulled for a
/// scope.
#[derive(Debug, Clone)]
pub struct ScopeRow {
    /// `'user'` or `'folder:<id>'`.
    pub scope: String,
    /// The relay version this base reflects (`0` = never fetched).
    pub version: i64,
    /// The raw settings-document JSON as stored by the relay (opaque here).
    pub payload: String,
}

/// One row of the `settings_pending_ops` log: a single un-pushed local edit.
#[derive(Debug, Clone)]
pub struct PendingOpRow {
    /// Autoincrement id; the replay order and the fold-cutoff key.
    pub id: i64,
    /// The scope this op targets.
    pub scope: String,
    /// `"add"` or `"remove"`.
    pub op: String,
    /// The ignore pattern being added/removed.
    pub pattern: String,
}

/// The whole settings mirror as the database holds it: every base, every
/// pending edit in id order, and the last id the log has handed out.
#[derive(Debug, Default)]
pub struct Mirror {
    /// Every base scope row.
    pub scopes: Vec<ScopeRow>,
    /// Every pending op, in id order.
    pub pending: Vec<PendingOpRow>,
    /// The highest id the pending log has handed out (0 for none).
    pub last_op_id: i64,
}

/// Read the whole mirror ([`Mirror`]).
pub fn load_mirror(conn: &Connection) -> Result<Mirror, DbError> {
    let last_op_id = conn
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'settings_pending_ops'",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    Ok(Mirror {
        scopes: load_scopes(conn)?,
        pending: load_pending_ops(conn)?,
        last_op_id,
    })
}

/// Load every base scope row, unordered.
pub fn load_scopes(conn: &Connection) -> Result<Vec<ScopeRow>, DbError> {
    let mut stmt = conn.prepare("SELECT scope, version, payload FROM settings")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ScopeRow {
                scope: r.get(0)?,
                version: r.get(1)?,
                payload: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Load every pending op in `id` order, the order the rebase replays them in.
pub fn load_pending_ops(conn: &Connection) -> Result<Vec<PendingOpRow>, DbError> {
    let mut stmt =
        conn.prepare("SELECT id, scope, op, pattern FROM settings_pending_ops ORDER BY id ASC")?;
    let rows = stmt
        .query_map([], |r| {
            Ok(PendingOpRow {
                id: r.get(0)?,
                scope: r.get(1)?,
                op: r.get(2)?,
                pattern: r.get(3)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Append a pending op and return its new autoincrement id (the id the caller
/// records in memory and later folds against).
pub fn insert_pending_op(
    conn: &Connection,
    scope: &str,
    op: &str,
    pattern: &str,
    now: i64,
) -> Result<i64, DbError> {
    conn.execute(
        "INSERT INTO settings_pending_ops (scope, op, pattern, created_at) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![scope, op, pattern, now],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Append `ops` (each its kind and its column), in order, in one transaction,
/// and return the new ids in the same order.
pub fn insert_pending_ops(
    conn: &Connection,
    scope: &str,
    ops: &[(String, String)],
    now: i64,
) -> Result<Vec<i64>, DbError> {
    let tx = conn.unchecked_transaction()?;
    let ids = ops
        .iter()
        .map(|(op, column)| insert_pending_op(&tx, scope, op, column, now))
        .collect::<Result<Vec<_>, _>>()?;
    tx.commit()?;
    Ok(ids)
}

/// Delete the pending ops with these ids, in one transaction.
pub fn delete_pending_ops(conn: &Connection, ids: &[i64]) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    for id in ids {
        tx.execute(
            "DELETE FROM settings_pending_ops WHERE id = ?1",
            rusqlite::params![id],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Upsert a scope's base document (the pulled relay version + payload).
pub fn upsert_scope(
    conn: &Connection,
    scope: &str,
    version: i64,
    payload: &str,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO settings (scope, version, payload, updated_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(scope) DO UPDATE SET version = excluded.version, \
         payload = excluded.payload, updated_at = excluded.updated_at",
        rusqlite::params![scope, version, payload, now],
    )?;
    Ok(())
}

/// Commit a push in one transaction: advance the scope's base to
/// `(version, payload)` and delete the pending ops folded into it
/// (`id <= up_to_id`). Later ops survive for the next push.
pub fn commit_push(
    conn: &Connection,
    scope: &str,
    version: i64,
    payload: &str,
    up_to_id: i64,
    now: i64,
) -> Result<(), DbError> {
    let tx = conn.unchecked_transaction()?;
    upsert_scope(&tx, scope, version, payload, now)?;
    tx.execute(
        "DELETE FROM settings_pending_ops WHERE scope = ?1 AND id <= ?2",
        rusqlite::params![scope, up_to_id],
    )?;
    tx.commit()?;
    Ok(())
}

/// Fold a scope's base and its pending ops into the one op that sets its whole
/// document (its `op` and its column), or `None` when the document says
/// nothing worth carrying. Supplied by [`crate::settings`], which owns the
/// composition.
pub type WholeEdit = fn(&ScopeRow, &[PendingOpRow]) -> Option<(String, String)>;

/// Hand the mirror to a relay account that has never seen it, on the caller's
/// transaction: every scope with a base loses it, and its pending ops become
/// the one op `whole` folds them into. A scope with no base keeps its ops.
pub fn hand_over(conn: &Connection, whole: WholeEdit, now: i64) -> Result<(), DbError> {
    let pending = load_pending_ops(conn)?;
    for base in load_scopes(conn)? {
        fold_base(conn, &base, &pending, whole, now)?;
    }
    conn.execute("DELETE FROM settings", [])?;
    Ok(())
}

/// The op that restores a folder scope's base once the relay emptied the
/// folder (its `op` and its column), or `None` when the base says nothing.
/// Supplied by [`crate::settings`], which owns the composition.
pub type RestoreEdit = fn(&ScopeRow) -> Option<(String, String)>;

/// Hand one folder scope over, on the caller's transaction, once the relay
/// emptied the folder: the base row goes, and the op `restore` makes of it is
/// recorded before the scope's pending ops. A scope with no base is left as is.
pub fn hand_over_scope(
    conn: &Connection,
    scope: &str,
    restore: RestoreEdit,
    now: i64,
) -> Result<(), DbError> {
    let base = conn
        .query_row(
            "SELECT scope, version, payload FROM settings WHERE scope = ?1",
            [scope],
            |r| {
                Ok(ScopeRow {
                    scope: r.get(0)?,
                    version: r.get(1)?,
                    payload: r.get(2)?,
                })
            },
        )
        .optional()?;
    let Some(base) = base else {
        return Ok(());
    };
    let ops: Vec<PendingOpRow> = load_pending_ops(conn)?
        .into_iter()
        .filter(|op| op.scope == scope)
        .collect();
    conn.execute("DELETE FROM settings_pending_ops WHERE scope = ?1", [scope])?;
    if let Some((op, column)) = restore(&base) {
        insert_pending_op(conn, scope, &op, &column, now)?;
    }
    for op in &ops {
        insert_pending_op(conn, scope, &op.op, &op.pattern, now)?;
    }
    conn.execute("DELETE FROM settings WHERE scope = ?1", [scope])?;
    Ok(())
}

/// Replace the pending ops of `base`'s scope (out of `pending`) with the one
/// op `whole` folds them into with the base, if any. The base row stays for
/// the caller to delete.
fn fold_base(
    conn: &Connection,
    base: &ScopeRow,
    pending: &[PendingOpRow],
    whole: WholeEdit,
    now: i64,
) -> Result<(), DbError> {
    let ops: Vec<PendingOpRow> = pending
        .iter()
        .filter(|op| op.scope == base.scope)
        .cloned()
        .collect();
    conn.execute(
        "DELETE FROM settings_pending_ops WHERE scope = ?1",
        [&base.scope],
    )?;
    if let Some((op, column)) = whole(base, &ops) {
        insert_pending_op(conn, &base.scope, &op, &column, now)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema::migrate(&c).unwrap();
        c
    }

    #[test]
    fn pending_ops_round_trip_in_id_order() {
        let c = conn();
        let id1 = insert_pending_op(&c, "user", "add", "*.log", 1).unwrap();
        let id2 = insert_pending_op(&c, "user", "remove", "*.log", 2).unwrap();
        assert!(id2 > id1);
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].pattern, "*.log");
        assert_eq!(ops[0].op, "add");
        assert_eq!(ops[1].op, "remove");
    }

    #[test]
    fn commit_push_advances_base_and_clears_folded_ops_only() {
        let c = conn();
        let id1 = insert_pending_op(&c, "user", "add", "a", 1).unwrap();
        // A second op appended "after the fold snapshot" (higher id).
        let id2 = insert_pending_op(&c, "user", "add", "b", 2).unwrap();

        commit_push(&c, "user", 5, "{\"patterns\":[\"a\"]}", id1, 3).unwrap();

        let scopes = load_scopes(&c).unwrap();
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].version, 5);

        // Only the folded op (id1) was cleared; id2 survives for the next push.
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, id2);
        assert_eq!(ops[0].pattern, "b");
    }

    #[test]
    fn several_ops_are_recorded_in_order() {
        let c = conn();
        let added = [
            ("only".to_owned(), r#"["*.sav"]"#.to_owned()),
            ("add".to_owned(), "*.nds".to_owned()),
            ("add".to_owned(), "build/".to_owned()),
        ];
        let ids = insert_pending_ops(&c, "folder:roms", &added, 1).unwrap();
        assert_eq!(ids.len(), 3);
        assert!(ids[0] < ids[1] && ids[1] < ids[2]);
        let ops = load_pending_ops(&c).unwrap();
        let recorded: Vec<(&str, &str)> = ops
            .iter()
            .map(|o| (o.op.as_str(), o.pattern.as_str()))
            .collect();
        assert_eq!(
            recorded,
            [
                ("only", r#"["*.sav"]"#),
                ("add", "*.nds"),
                ("add", "build/")
            ]
        );
    }

    #[test]
    fn deleting_ops_leaves_the_others() {
        let c = conn();
        let kept = insert_pending_op(&c, "user", "add", "*.log", 1).unwrap();
        let dropped = insert_pending_ops(
            &c,
            "folder:roms",
            &[("add".to_owned(), "*.nds".to_owned())],
            2,
        )
        .unwrap();
        delete_pending_ops(&c, &dropped).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, kept);
    }

    /// A stand-in fold: a `whole` op naming the scope's base payload and how
    /// many ops it folded, or nothing for a base holding `{}`.
    fn fold_for_test(base: &ScopeRow, ops: &[PendingOpRow]) -> Option<(String, String)> {
        (base.payload != "{}").then(|| {
            (
                "whole".to_owned(),
                format!("{}+{}", base.payload, ops.len()),
            )
        })
    }

    #[test]
    fn hand_over_drops_every_base() {
        let c = conn();
        upsert_scope(&c, "user", 4, "{\"patterns\":[\"a\"]}", 1).unwrap();
        upsert_scope(&c, "folder:roms", 2, "{}", 1).unwrap();
        hand_over(&c, fold_for_test, 2).unwrap();
        assert!(load_scopes(&c).unwrap().is_empty());
    }

    #[test]
    fn hand_over_replaces_a_pulled_scopes_ops_with_its_whole_edit() {
        let c = conn();
        upsert_scope(&c, "user", 4, "{\"patterns\":[\"a\"]}", 1).unwrap();
        insert_pending_op(&c, "user", "add", "b", 1).unwrap();
        insert_pending_op(&c, "user", "remove", "a", 1).unwrap();
        hand_over(&c, fold_for_test, 2).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].op, "whole");
        assert_eq!(ops[0].pattern, "{\"patterns\":[\"a\"]}+2");
    }

    #[test]
    fn hand_over_drops_the_ops_of_a_scope_that_says_nothing() {
        let c = conn();
        upsert_scope(&c, "folder:roms", 2, "{}", 1).unwrap();
        insert_pending_op(&c, "folder:roms", "remove", "*.nds", 1).unwrap();
        hand_over(&c, fold_for_test, 2).unwrap();
        assert!(load_pending_ops(&c).unwrap().is_empty());
    }

    #[test]
    fn hand_over_keeps_the_edits_of_a_scope_never_pulled() {
        let c = conn();
        let kept = insert_pending_op(&c, "folder:new", "add", "*.tmp", 1).unwrap();
        hand_over(&c, fold_for_test, 2).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, kept);
        assert_eq!(ops[0].op, "add");
    }

    /// A stand-in restore: a `restore` op naming the base payload, or nothing
    /// for a base holding `{}`.
    fn restore_for_test(base: &ScopeRow) -> Option<(String, String)> {
        (base.payload != "{}").then(|| ("restore".to_owned(), base.payload.clone()))
    }

    #[test]
    fn hand_over_scope_hands_over_only_its_scope() {
        let c = conn();
        upsert_scope(&c, "folder:roms", 4, "{\"rules\":1}", 1).unwrap();
        upsert_scope(&c, "user", 2, "{\"patterns\":[\"a\"]}", 1).unwrap();
        let other = insert_pending_op(&c, "user", "add", "b", 1).unwrap();
        hand_over_scope(&c, "folder:roms", restore_for_test, 2).unwrap();
        let scopes: Vec<String> = load_scopes(&c)
            .unwrap()
            .into_iter()
            .map(|s| s.scope)
            .collect();
        assert_eq!(
            scopes,
            ["user"],
            "only the scope handed over loses its base"
        );
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].id, other, "another scope's edit is left as it was");
        assert_eq!(ops[1].scope, "folder:roms");
        assert_eq!(ops[1].op, "restore");
        assert_eq!(ops[1].pattern, "{\"rules\":1}");
    }

    #[test]
    fn hand_over_scope_records_the_restore_before_the_scopes_edits() {
        let c = conn();
        upsert_scope(&c, "folder:roms", 4, "{\"rules\":1}", 1).unwrap();
        let first = insert_pending_op(&c, "folder:roms", "add", "*.nds", 1).unwrap();
        insert_pending_op(&c, "folder:roms", "remove", "*.sav", 1).unwrap();
        hand_over_scope(&c, "folder:roms", restore_for_test, 2).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        let kinds: Vec<(&str, &str)> = ops
            .iter()
            .map(|op| (op.op.as_str(), op.pattern.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("restore", "{\"rules\":1}"),
                ("add", "*.nds"),
                ("remove", "*.sav")
            ],
            "the edits replay on top of the restore, in their order"
        );
        assert!(
            ops.iter().all(|op| op.id > first),
            "the edits are recorded again after it"
        );
    }

    #[test]
    fn hand_over_scope_of_a_base_saying_nothing_keeps_only_the_edits() {
        let c = conn();
        upsert_scope(&c, "folder:roms", 4, "{}", 1).unwrap();
        insert_pending_op(&c, "folder:roms", "add", "*.nds", 1).unwrap();
        hand_over_scope(&c, "folder:roms", restore_for_test, 2).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].op, "add");
        assert!(load_scopes(&c).unwrap().is_empty());
    }

    #[test]
    fn hand_over_scope_keeps_the_edits_of_a_scope_never_pulled() {
        let c = conn();
        let kept = insert_pending_op(&c, "folder:new", "add", "*.tmp", 1).unwrap();
        hand_over_scope(&c, "folder:new", restore_for_test, 2).unwrap();
        let ops = load_pending_ops(&c).unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].id, kept);
    }

    #[test]
    fn the_mirror_names_the_last_id_handed_out() {
        let c = conn();
        assert_eq!(load_mirror(&c).unwrap().last_op_id, 0);
        insert_pending_op(&c, "user", "add", "a", 1).unwrap();
        let last = insert_pending_op(&c, "user", "add", "b", 1).unwrap();
        delete_pending_ops(&c, &[last]).unwrap();
        let mirror = load_mirror(&c).unwrap();
        assert_eq!(mirror.pending.len(), 1);
        assert_eq!(
            mirror.last_op_id, last,
            "an id handed out counts after its row is gone"
        );
    }

    #[test]
    fn upsert_scope_replaces_on_conflict() {
        let c = conn();
        upsert_scope(&c, "user", 1, "{}", 1).unwrap();
        upsert_scope(&c, "user", 2, "{\"patterns\":[\"x\"]}", 2).unwrap();
        let scopes = load_scopes(&c).unwrap();
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].version, 2);
        assert_eq!(scopes[0].payload, "{\"patterns\":[\"x\"]}");
    }
}
