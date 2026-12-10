//! The settings store: the daemon side of cross-device ignore-pattern sync.
//! Patterns live in versioned per-scope documents on the relay (`user`, and
//! `folder:<id>` with the folder's [`FolderRules`]). The store keeps a local
//! mirror plus a durable log of idempotent local edits, pushes with optimistic
//! concurrency on the document version, and on a conflict rebases the
//! unpushed edits onto the fresh document. Syncs return which scopes changed;
//! [`crate::folder_ops`] retunes the affected folders.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use syncden_ipc_contract::folders::FolderMode;
use tokio::sync::{Mutex, Notify, watch};

use crate::db::DbHandle;
use crate::db::settings::Mirror;
use crate::relay::RelayClient;
use crate::relay::client::PutSettingsOutcome;
use crate::relay::wire::SettingsPayload;
use crate::scan::ignore::{FolderRules, NO_RULES};

/// The account-global scope (all folders share these patterns).
pub const USER_SCOPE: &str = "user";

/// The per-folder scope key for `folder_id`.
#[must_use]
pub fn folder_scope(folder_id: &str) -> String {
    format!("folder:{folder_id}")
}

/// If `scope` is a `folder:<id>` key, return `<id>`.
#[must_use]
pub fn folder_id_of(scope: &str) -> Option<&str> {
    scope.strip_prefix("folder:")
}

/// What a pull does when the relay's document of a folder scope is older
/// than the base this device holds, which means the relay emptied the folder.
#[derive(Debug, Clone, Copy)]
enum WhenEmptied {
    /// The folder syncs here: its rules become an [`Op::Restore`].
    Restore,
    /// The folder does not sync here: the relay's document replaces the base.
    Adopt,
}

/// Max rebase→push retries before leaving the ops queued for the next poll.
const MAX_PUSH_ATTEMPTS: usize = 5;

/// How long the boot upload drain and initial reconcile wait on the bootstrap
/// gate before proceeding anyway.
pub const BOOTSTRAP_GATE_TIMEOUT: Duration = Duration::from_secs(10);

/// One durable local edit not yet confirmed by the relay.
#[derive(Debug, Clone)]
struct PendingOp {
    /// Autoincrement id: the replay order and the fold cutoff.
    id: i64,
    scope: String,
    op: Op,
}

/// One edit of a scope's document. Idempotent by construction: add-if-absent,
/// remove-if-present, and ops that set a field whatever it held.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Op {
    /// A skip line, added if absent.
    Add(String),
    /// A skip line, removed if present.
    Remove(String),
    /// The whole skip list.
    Replace(Vec<String>),
    /// Sync only these lines: an `except` folder switches to `only` with them
    /// as its whole include list; an `only` folder adds each line if absent.
    Only(Vec<String>),
    /// The folder's mode, include list and skip list together.
    Rules(FolderRules),
    /// This device's rules for a folder the relay emptied: set like
    /// [`Op::Rules`], but only over a base at version 0 ([`compose`]).
    Restore(FolderRules),
}

/// A `rules` op's log column: its fields, named as the document names them.
#[derive(Serialize, Deserialize)]
struct RulesColumn {
    mode: FolderMode,
    include: Vec<String>,
    patterns: Vec<String>,
}

impl RulesColumn {
    /// The rules a column holds, or `None` when it does not parse.
    fn parse(column: &str) -> Option<FolderRules> {
        serde_json::from_str::<Self>(column)
            .ok()
            .map(|c| FolderRules {
                mode: c.mode,
                include: c.include,
                ignore: c.patterns,
            })
    }
}

impl Op {
    /// The log's `op` column.
    fn kind(&self) -> &'static str {
        match self {
            Self::Add(_) => "add",
            Self::Remove(_) => "remove",
            Self::Replace(_) => "replace",
            Self::Only(_) => "only",
            Self::Rules(_) => "rules",
            Self::Restore(_) => "restore",
        }
    }

    /// The log's `pattern` column: the line, a list as the JSON array of its
    /// lines, or a `rules` or `restore` op as a JSON object.
    fn column(&self) -> String {
        match self {
            Self::Add(line) | Self::Remove(line) => line.clone(),
            Self::Replace(list) | Self::Only(list) => {
                serde_json::to_string(list).unwrap_or_else(|_| "[]".to_owned())
            }
            Self::Rules(rules) | Self::Restore(rules) => serde_json::to_string(&RulesColumn {
                mode: rules.mode,
                include: rules.include.clone(),
                patterns: rules.ignore.clone(),
            })
            .unwrap_or_else(|_| "{}".to_owned()),
        }
    }

    /// The op a log row holds, or `None` for a kind this build does not know
    /// or a column that does not parse.
    fn from_row(kind: &str, column: String) -> Option<Self> {
        match kind {
            "add" => Some(Self::Add(column)),
            "remove" => Some(Self::Remove(column)),
            "replace" => serde_json::from_str(&column).ok().map(Self::Replace),
            "only" => serde_json::from_str(&column).ok().map(Self::Only),
            "rules" => RulesColumn::parse(&column).map(Self::Rules),
            "restore" => RulesColumn::parse(&column).map(Self::Restore),
            _ => None,
        }
    }

    /// The ops that join `rules` to a scope's document: in `only` mode the
    /// include list ([`Op::Only`]), then each skip line added if absent. An
    /// `except` add leaves a joined folder's mode and include list as they
    /// were.
    fn joining(rules: &FolderRules) -> Vec<Self> {
        let only = (rules.mode == FolderMode::Only).then(|| Self::Only(rules.include.clone()));
        only.into_iter()
            .chain(rules.ignore.iter().cloned().map(Self::Add))
            .collect()
    }
}

/// The last relay document pulled for a scope.
#[derive(Debug, Clone, Default)]
struct ScopeState {
    /// The relay version this base reflects (`0` = never fetched).
    version: i64,
    /// The base document.
    base: SettingsPayload,
}

/// The in-memory mirror: base docs keyed by scope + the ordered pending log.
#[derive(Debug, Default)]
struct SettingsCache {
    scopes: HashMap<String, ScopeState>,
    pending: Vec<PendingOp>,
}

/// A read-only projection of the effective documents (base plus pending
/// edits), handed to the ignorer composition.
#[derive(Debug, Clone, Default)]
pub struct SettingsSnapshot {
    user: Vec<String>,
    folder: HashMap<String, FolderRules>,
}

impl SettingsSnapshot {
    /// The effective account-global patterns.
    #[must_use]
    pub fn user(&self) -> &[String] {
        &self.user
    }

    /// The effective rules of `folder_id` (none if it has no document).
    #[must_use]
    pub fn folder(&self, folder_id: &str) -> &FolderRules {
        self.folder.get(folder_id).unwrap_or(&NO_RULES)
    }
}

/// The settings store: the local mirror plus the relay reconciliation logic.
pub struct SettingsStore {
    db: DbHandle,
    /// Base documents and the in-memory pending log; never held across an await.
    inner: RwLock<SettingsCache>,
    /// Serializes the network passes. Local edits do not take it, and a push
    /// clears only the edits it folded in.
    apply_lock: Mutex<()>,
    /// The bootstrap gate that uploads wait on.
    ready: AtomicBool,
    ready_notify: Notify,
    /// Bumped each time patterns learned from the relay took effect here
    /// ([`Self::note_remote_change`]).
    remote_changes: watch::Sender<u64>,
}

impl SettingsStore {
    /// Rebuild the store from the on-disk mirror. A load error degrades to an
    /// empty cache (the next poll re-pulls) rather than failing boot.
    pub async fn load(db: DbHandle) -> Arc<Self> {
        let mirror = db.load_settings().await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "failed to load settings mirror; starting empty");
            Mirror::default()
        });
        Arc::new(Self {
            db,
            inner: RwLock::new(cache_from_rows(mirror)),
            apply_lock: Mutex::new(()),
            ready: AtomicBool::new(false),
            ready_notify: Notify::new(),
            remote_changes: watch::Sender::new(0),
        })
    }

    /// Hand the mirror to a relay that has not seen it: under the apply lock,
    /// run `rewrite` (which turns each held scope into one [`whole_edit`] and
    /// returns the new mirror), then rebuild the cache from it. The effective
    /// rules stay the same; a failed rewrite changes nothing.
    pub(crate) async fn hand_over<F>(&self, rewrite: F) -> Result<(), crate::db::DbError>
    where
        F: std::future::Future<Output = Result<Mirror, crate::db::DbError>>,
    {
        let _guard = self.apply_lock.lock().await;
        self.replace_mirror(rewrite).await
    }

    /// [`Self::hand_over`]'s work, for a caller that holds the apply lock. The
    /// cache keeps every local edit newer than the rewritten mirror.
    async fn replace_mirror<F>(&self, rewrite: F) -> Result<(), crate::db::DbError>
    where
        F: std::future::Future<Output = Result<Mirror, crate::db::DbError>>,
    {
        let mirror = rewrite.await?;
        let last_op_id = mirror.last_op_id;
        let mut cache = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let later: Vec<PendingOp> = cache
            .pending
            .drain(..)
            .filter(|op| op.id > last_op_id)
            .collect();
        *cache = cache_from_rows(mirror);
        cache.pending.extend(later);
        Ok(())
    }

    /// Record that patterns learned from the relay (a poll, the boot pull, a
    /// push's rebase) changed what this device ignores.
    pub fn note_remote_change(&self) {
        self.remote_changes
            .send_modify(|generation| *generation += 1);
    }

    /// Wakes on each [`Self::note_remote_change`].
    #[must_use]
    pub fn remote_changes(&self) -> watch::Receiver<u64> {
        self.remote_changes.subscribe()
    }

    /// The current effective patterns per scope, for ignorer composition.
    #[must_use]
    pub fn snapshot(&self) -> SettingsSnapshot {
        let cache = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let user = effective_for(&cache, USER_SCOPE).patterns;

        // Every folder that appears in either a base scope or a pending op.
        let mut folder_ids: HashSet<String> = HashSet::new();
        for scope in cache.scopes.keys() {
            if let Some(id) = folder_id_of(scope) {
                folder_ids.insert(id.to_owned());
            }
        }
        for op in &cache.pending {
            if let Some(id) = folder_id_of(&op.scope) {
                folder_ids.insert(id.to_owned());
            }
        }
        let folder = folder_ids
            .into_iter()
            .map(|id| {
                let rules = rules_of(&effective_for(&cache, &folder_scope(&id)));
                (id, rules)
            })
            .collect();

        SettingsSnapshot { user, folder }
    }

    /// Join `rules` to the document of `scope` as one atomic durable edit
    /// ([`Op::joining`]). Returns the ops' ids, for [`Self::discard_local_edits`].
    pub async fn join_rules(
        &self,
        scope: &str,
        rules: &FolderRules,
    ) -> Result<Vec<i64>, crate::db::DbError> {
        self.apply_local_edits(scope, Op::joining(rules)).await
    }

    /// Queue a local edit that makes `patterns`, in this order, the whole skip
    /// list of `scope`. Takes effect in the snapshot immediately; the relay
    /// push is a separate [`Self::sync_scope`].
    pub async fn replace_patterns(
        &self,
        scope: &str,
        patterns: &[String],
    ) -> Result<(), crate::db::DbError> {
        self.apply_local_edits(scope, vec![Op::Replace(patterns.to_vec())])
            .await
            .map(drop)
    }

    /// Queue a local edit that makes `rules` the whole of a folder scope's
    /// rules: its mode, include list and skip list, saved together. Returns
    /// the op's id, for [`Self::discard_local_edits`].
    pub async fn replace_rules(
        &self,
        scope: &str,
        rules: &FolderRules,
    ) -> Result<Vec<i64>, crate::db::DbError> {
        self.apply_local_edits(scope, vec![Op::Rules(rules.clone())])
            .await
    }

    /// The effective skip list of `scope` right now.
    #[must_use]
    pub fn patterns_of(&self, scope: &str) -> Vec<String> {
        self.rules_of(scope).ignore
    }

    /// The effective rules of `scope` right now: what this build reads from
    /// its document.
    #[must_use]
    pub fn rules_of(&self, scope: &str) -> FolderRules {
        let cache = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        rules_of(&effective_for(&cache, scope))
    }

    /// The effective rules of `scope`, or `None` while they are not known
    /// whole: the document was never pulled and no pending edit sets the
    /// whole rules.
    #[must_use]
    pub fn known_rules(&self, scope: &str) -> Option<FolderRules> {
        let cache = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let known = cache.scopes.contains_key(scope)
            || cache
                .pending
                .iter()
                .any(|op| op.scope == scope && matches!(op.op, Op::Rules(_) | Op::Restore(_)));
        known.then(|| rules_of(&effective_for(&cache, scope)))
    }

    /// Drop the local edits with these ids from the durable log and the
    /// snapshot. An id already pushed is a no-op.
    pub async fn discard_local_edits(&self, ids: &[i64]) -> Result<(), crate::db::DbError> {
        if ids.is_empty() {
            return Ok(());
        }
        self.db.delete_settings_pending_ops(ids.to_vec()).await?;
        let mut cache = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.pending.retain(|op| !ids.contains(&op.id));
        Ok(())
    }

    /// Record `ops` for `scope` as one durable edit.
    async fn apply_local_edits(
        &self,
        scope: &str,
        ops: Vec<Op>,
    ) -> Result<Vec<i64>, crate::db::DbError> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        // Persist first, then reflect in memory; no `apply_lock`, so an edit never waits on a push.
        let ids = self
            .db
            .insert_settings_pending_ops(
                scope.to_owned(),
                ops.iter()
                    .map(|op| (op.kind().to_owned(), op.column()))
                    .collect(),
            )
            .await?;
        let mut cache = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache
            .pending
            .extend(ids.iter().zip(ops).map(|(&id, op)| PendingOp {
                id,
                scope: scope.to_owned(),
                op,
            }));
        Ok(ids)
    }

    /// Push one scope's local edits to the relay (rebasing on 409). Returns true
    /// iff this scope's effective rules changed. Serialized under `apply_lock`.
    pub async fn sync_scope(&self, relay: &RelayClient, scope: &str) -> bool {
        let _guard = self.apply_lock.lock().await;
        self.sync_one(relay, scope, None, false, WhenEmptied::Restore)
            .await
    }

    /// Reconcile against the versions advertised on a poll: pull every scope the
    /// relay is ahead on and flush every scope with pending edits. Returns the
    /// scopes whose effective rules changed (for the caller's retune).
    pub async fn apply_versions(
        &self,
        relay: &RelayClient,
        versions: &HashMap<String, i64>,
    ) -> Vec<String> {
        let _guard = self.apply_lock.lock().await;
        let mut changed = Vec::new();
        for scope in self.scopes_needing_sync(versions) {
            let advertised = versions.get(&scope).copied();
            if self
                .sync_one(relay, &scope, advertised, false, WhenEmptied::Restore)
                .await
            {
                changed.push(scope);
            }
        }
        changed
    }

    /// Force an initial pull (+ flush any pending) for each configured scope at
    /// boot. Returns the scopes whose effective rules changed.
    pub async fn bootstrap_pull(&self, relay: &RelayClient, scopes: &[String]) -> Vec<String> {
        let _guard = self.apply_lock.lock().await;
        let mut changed = Vec::new();
        for scope in scopes {
            if self
                .sync_one(relay, scope, None, true, WhenEmptied::Restore)
                .await
            {
                changed.push(scope.clone());
            }
        }
        changed
    }

    /// Pull a folder scope this device does not sync (and flush any pending
    /// edits). The relay's document replaces the base even when the relay
    /// emptied the folder. Returns whether the effective rules changed.
    pub async fn pull_unsynced(&self, relay: &RelayClient, scope: &str) -> bool {
        let _guard = self.apply_lock.lock().await;
        self.sync_one(relay, scope, None, true, WhenEmptied::Adopt)
            .await
    }

    /// The bootstrap gate is open (uploads may proceed).
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    /// Open the bootstrap gate and wake every waiter. Idempotent.
    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
        self.ready_notify.notify_waiters();
    }

    /// Wait up to `timeout` for the bootstrap gate to open; on timeout it returns anyway.
    pub async fn wait_ready(&self, timeout: Duration) {
        let notified = self.ready_notify.notified();
        tokio::pin!(notified);
        // Registered before the check, so a `mark_ready` in between is not missed.
        notified.as_mut().enable();
        if self.is_ready() {
            return;
        }
        let _ = tokio::time::timeout(timeout, notified).await;
    }

    // --- internals (all assume `apply_lock` is held) ---

    /// The scopes to touch this pass: any the relay advertises ahead of our base,
    /// plus any with un-pushed local edits. Deterministic order for stable logs.
    fn scopes_needing_sync(&self, versions: &HashMap<String, i64>) -> Vec<String> {
        let cache = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut set: BTreeSet<String> = BTreeSet::new();
        for (scope, &advertised) in versions {
            let base = cache.scopes.get(scope).map_or(0, |s| s.version);
            if advertised > base {
                set.insert(scope.clone());
            }
        }
        for op in &cache.pending {
            set.insert(op.scope.clone());
        }
        set.into_iter().collect()
    }

    /// Pull (if the relay is ahead or `force_pull`), then rebase-and-push any
    /// pending ops for `scope`. Returns whether the effective rules changed:
    /// a key only a later build reads changes nothing here.
    async fn sync_one(
        &self,
        relay: &RelayClient,
        scope: &str,
        advertised: Option<i64>,
        force_pull: bool,
        emptied: WhenEmptied,
    ) -> bool {
        let before = self.rules_of(scope);
        let held_version = self.scope_snapshot(scope).0;
        let need_pull = force_pull || advertised.is_some_and(|v| v > held_version);
        if need_pull {
            self.pull(relay, scope, emptied).await;
        }
        // Read after the pull, which may have handed the scope over.
        let (mut base_version, mut base, mut ops, mut max_folded) = self.scope_snapshot(scope);

        if ops.is_empty() {
            // Pure pull (or nothing to do): the base is the whole story.
            return self.rules_of(scope) != before;
        }

        for _ in 0..MAX_PUSH_ATTEMPTS {
            let effective = compose(base_version, &base, &ops);
            if base_version > 0 && effective == base {
                // The base already reflects the ops: clear them without a push.
                self.commit(scope, base_version, &base, max_folded).await;
                break;
            }
            match relay
                .put_settings(scope, base_version, effective.clone())
                .await
            {
                Ok(PutSettingsOutcome::Committed(version)) => {
                    self.commit(scope, version, &effective, max_folded).await;
                    break;
                }
                Ok(PutSettingsOutcome::Conflict) => {
                    tracing::debug!(scope, "settings push conflict; rebasing");
                    if !self.pull(relay, scope, emptied).await {
                        break; // pull failed; leave ops for the next poll
                    }
                    (base_version, base, ops, max_folded) = self.scope_snapshot(scope);
                }
                Err(e) => {
                    tracing::warn!(error = %e, scope, "settings push failed; will retry next poll");
                    break;
                }
            }
        }

        self.rules_of(scope) != before
    }

    /// GET a scope's document and store it as the new base; pending edits stay
    /// and rebase onto it. Returns whether it was pulled. A relay document older
    /// than the base means the relay emptied the folder; with
    /// [`WhenEmptied::Restore`] the scope's rules first become a restore edit.
    async fn pull(&self, relay: &RelayClient, scope: &str, emptied: WhenEmptied) -> bool {
        let resp = match relay.get_settings(scope).await {
            Ok(resp) => resp,
            Err(e) => {
                tracing::warn!(error = %e, scope, "settings pull failed");
                return false;
            }
        };
        let held_version = self.scope_snapshot(scope).0;
        if resp.version < held_version
            && matches!(emptied, WhenEmptied::Restore)
            && folder_id_of(scope).is_some()
        {
            tracing::warn!(
                scope,
                held_version,
                relay_version = resp.version,
                "the relay no longer holds the settings document this device pulled (its folder was emptied); this device's rules are given back unless another device set the folder's rules since"
            );
            let rewrite = self
                .db
                .hand_over_settings_scope(scope.to_owned(), restore_edit);
            if let Err(e) = self.replace_mirror(rewrite).await {
                tracing::warn!(error = %e, scope, "could not hand the settings scope over; the next pull tries again");
                return false;
            }
        }
        self.persist_base(scope, resp.version, &resp.payload).await;
        true
    }

    async fn persist_base(&self, scope: &str, version: i64, payload: &SettingsPayload) {
        if let Err(e) = self
            .db
            .persist_settings_base(scope.to_owned(), version, payload_json(payload))
            .await
        {
            tracing::warn!(error = %e, scope, "failed to persist settings base");
        }
        let mut cache = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.scopes.insert(
            scope.to_owned(),
            ScopeState {
                version,
                base: payload.clone(),
            },
        );
    }

    async fn commit(&self, scope: &str, version: i64, payload: &SettingsPayload, up_to_id: i64) {
        if let Err(e) = self
            .db
            .commit_settings_push(scope.to_owned(), version, payload_json(payload), up_to_id)
            .await
        {
            // The cache is left untouched; the next poll pushes again.
            tracing::warn!(error = %e, scope, "failed to commit settings push");
            return;
        }
        let mut cache = self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.scopes.insert(
            scope.to_owned(),
            ScopeState {
                version,
                base: payload.clone(),
            },
        );
        cache
            .pending
            .retain(|op| !(op.scope == scope && op.id <= up_to_id));
    }

    /// Snapshot one scope's base + its pending ops + the highest folded id,
    /// under a brief read lock.
    fn scope_snapshot(&self, scope: &str) -> (i64, SettingsPayload, Vec<Op>, i64) {
        let cache = self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = cache.scopes.get(scope);
        let version = state.map_or(0, |s| s.version);
        let base = state.map(|s| s.base.clone()).unwrap_or_default();
        let mut ops = Vec::new();
        let mut max_id = 0;
        for op in cache.pending.iter().filter(|o| o.scope == scope) {
            ops.push(op.op.clone());
            max_id = max_id.max(op.id);
        }
        (version, base, ops, max_id)
    }
}

/// The cache the mirror's rows describe. A base this build cannot read is left
/// out, as never fetched, and an unreadable pending edit is skipped.
fn cache_from_rows(mirror: Mirror) -> SettingsCache {
    let mut scopes = HashMap::new();
    for row in mirror.scopes {
        match parse_payload(&row.payload) {
            Ok(base) => {
                scopes.insert(
                    row.scope,
                    ScopeState {
                        version: row.version,
                        base,
                    },
                );
            }
            Err(e) => {
                tracing::error!(error = %e, scope = row.scope, "stored settings base does not parse; pulling it again");
            }
        }
    }
    let pending = mirror
        .pending
        .into_iter()
        .filter_map(|r| {
            let Some(op) = Op::from_row(&r.op, r.pattern) else {
                tracing::warn!(
                    id = r.id,
                    scope = r.scope,
                    kind = r.op,
                    "pending settings edit this build cannot read; skipping it"
                );
                return None;
            };
            Some(PendingOp {
                id: r.id,
                scope: r.scope,
                op,
            })
        })
        .collect();
    SettingsCache { scopes, pending }
}

/// The one op, as its log `op` and column, that sets the whole document `base`
/// and `ops` compose to: [`Op::Replace`] for the user scope, [`Op::Rules`] for
/// a folder, or `None` for a folder with no rules.
pub(crate) fn whole_edit(
    base: &crate::db::settings::ScopeRow,
    ops: &[crate::db::settings::PendingOpRow],
) -> Option<(String, String)> {
    let base_doc = parse_payload(&base.payload).unwrap_or_default();
    let ops: Vec<Op> = ops
        .iter()
        .filter_map(|r| Op::from_row(&r.op, r.pattern.clone()))
        .collect();
    let rules = rules_of(&compose(base.version, &base_doc, &ops));
    let whole = if base.scope == USER_SCOPE {
        Op::Replace(rules.ignore)
    } else if rules == NO_RULES {
        return None;
    } else {
        Op::Rules(rules)
    };
    Some((whole.kind().to_owned(), whole.column()))
}

/// Apply the pending ops for `scope` to its base, yielding the effective
/// document.
fn effective_for(cache: &SettingsCache, scope: &str) -> SettingsPayload {
    let state = cache.scopes.get(scope);
    let ops: Vec<Op> = cache
        .pending
        .iter()
        .filter(|o| o.scope == scope)
        .map(|o| o.op.clone())
        .collect();
    compose(
        state.map_or(0, |s| s.version),
        &state.map(|s| s.base.clone()).unwrap_or_default(),
        &ops,
    )
}

/// The document a base at `version` and the pending `ops` make. An
/// [`Op::Restore`] applies only over a base at version 0.
fn compose(version: i64, base: &SettingsPayload, ops: &[Op]) -> SettingsPayload {
    if version == 0 {
        return apply_ops(base, ops);
    }
    let held: Vec<Op> = ops
        .iter()
        .filter(|op| !matches!(op, Op::Restore(_)))
        .cloned()
        .collect();
    apply_ops(base, &held)
}

/// The [`Op::Restore`], as its log `op` and column, that gives back the rules
/// of a folder scope's `base` after the relay emptied the folder; `None` when
/// the base has no rules.
pub(crate) fn restore_edit(base: &crate::db::settings::ScopeRow) -> Option<(String, String)> {
    let rules = rules_of(&parse_payload(&base.payload).unwrap_or_default());
    if rules == NO_RULES {
        return None;
    }
    let restore = Op::Restore(rules);
    Some((restore.kind().to_owned(), restore.column()))
}

/// The rebase kernel: replay ordered idempotent ops onto `base`, so replaying
/// an op twice is a no-op. Keys no op touches keep the base's values.
fn apply_ops(base: &SettingsPayload, ops: &[Op]) -> SettingsPayload {
    let mut out = base.clone();
    for op in ops {
        match op {
            Op::Add(line) => add_if_absent(&mut out.patterns, line),
            Op::Remove(line) => out.patterns.retain(|p| p != line),
            Op::Replace(list) => out.patterns.clone_from(list),
            Op::Only(lines) => {
                if out.mode.is_except() {
                    out.mode = FolderMode::Only;
                    out.include.clear();
                }
                for line in lines {
                    add_if_absent(&mut out.include, line);
                }
            }
            Op::Rules(rules) | Op::Restore(rules) => {
                out.mode = rules.mode;
                out.include.clone_from(&rules.include);
                out.patterns.clone_from(&rules.ignore);
            }
        }
    }
    out
}

fn add_if_absent(list: &mut Vec<String>, line: &str) {
    if !list.iter().any(|p| p == line) {
        list.push(line.to_owned());
    }
}

/// A folder document's rules.
fn rules_of(payload: &SettingsPayload) -> FolderRules {
    FolderRules {
        mode: payload.mode,
        include: payload.include.clone(),
        ignore: payload.patterns.clone(),
    }
}

/// The JSON a document is stored as.
fn payload_json(payload: &SettingsPayload) -> String {
    serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_owned())
}

/// Parse a stored payload JSON back to its document.
fn parse_payload(payload: &str) -> serde_json::Result<SettingsPayload> {
    serde_json::from_str(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(p: &str) -> Op {
        Op::Add(p.to_owned())
    }
    fn remove(p: &str) -> Op {
        Op::Remove(p.to_owned())
    }
    fn replace(list: &[&str]) -> Op {
        Op::Replace(lines(list))
    }
    fn lines(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| (*p).to_owned()).collect()
    }
    /// A document holding the skip list `patterns` and nothing else.
    fn doc(patterns: &[&str]) -> SettingsPayload {
        SettingsPayload {
            patterns: lines(patterns),
            ..SettingsPayload::default()
        }
    }
    fn only(include: &[&str], ignore: &[&str]) -> FolderRules {
        FolderRules {
            mode: FolderMode::Only,
            include: lines(include),
            ignore: lines(ignore),
        }
    }

    #[test]
    fn apply_ops_add_is_append_if_absent() {
        let out = apply_ops(&doc(&["*.log"]), &[add("*.tmp"), add("*.log")]);
        assert_eq!(
            out.patterns,
            vec!["*.log", "*.tmp"],
            "existing pattern not duplicated"
        );
    }

    #[test]
    fn apply_ops_remove_is_delete_if_present() {
        let out = apply_ops(&doc(&["a", "b"]), &[remove("a"), remove("missing")]);
        assert_eq!(out.patterns, vec!["b"]);
    }

    #[test]
    fn apply_ops_add_then_remove_nets_absent() {
        let out = apply_ops(&doc(&[]), &[add("x"), remove("x")]);
        assert!(out.patterns.is_empty());
    }

    #[test]
    fn apply_ops_is_idempotent_under_replay() {
        // Replaying ops over a base that already reflects them is a no-op.
        let ops = [add("keep"), remove("gone"), Op::Only(lines(&["*.sav"]))];
        let once = apply_ops(&doc(&["keep"]), &ops);
        let twice = apply_ops(&once, &ops);
        assert_eq!(once, twice);
        assert_eq!(once.patterns, vec!["keep"]);
        assert_eq!(once.include, vec!["*.sav"]);
    }

    #[test]
    fn payload_round_trips() {
        let payload = SettingsPayload {
            patterns: lines(&["*.log", "build/"]),
            mode: FolderMode::Only,
            include: lines(&["*.sav"]),
            ..SettingsPayload::default()
        };
        assert_eq!(parse_payload(&payload_json(&payload)).unwrap(), payload);
        assert_eq!(parse_payload("{}").unwrap(), SettingsPayload::default());
        assert!(parse_payload("not json").is_err());
        assert!(parse_payload(r#"{"mode":"sometimes"}"#).is_err());
    }

    #[test]
    fn offline_concurrent_merge_converges_to_union() {
        // A and B each add a pattern offline against the same base; B pushes
        // second and rebases onto A's committed base.
        let a_effective = apply_ops(&doc(&["seed"]), &[add("a")]);
        assert_eq!(a_effective.patterns, vec!["seed", "a"]);
        // The result is the union.
        let b_effective = apply_ops(&a_effective, &[add("b")]);
        assert_eq!(b_effective.patterns, vec!["seed", "a", "b"]);
    }

    #[test]
    fn a_replace_sets_the_list_over_any_base() {
        let base = doc(&["a", "b"]);
        assert_eq!(
            apply_ops(&base, &[replace(&["*", "!*.sav"])]).patterns,
            vec!["*", "!*.sav"]
        );
        assert!(apply_ops(&base, &[replace(&[])]).patterns.is_empty());
    }

    #[test]
    fn a_folder_replace_is_replayed_over_the_remote_base() {
        // B saved its rules offline; A's save reached the relay first. B's
        // rebase replays its rules over A's base: the last save wins, mode and
        // include list included.
        let a_saved = apply_ops(&doc(&[]), &[Op::Rules(only(&["*.sav"], &["old/"]))]);
        let b_effective = apply_ops(
            &a_saved,
            &[Op::Rules(FolderRules::skipping(lines(&["*.nds"])))],
        );
        assert_eq!(
            rules_of(&b_effective),
            FolderRules::skipping(lines(&["*.nds"]))
        );
    }

    #[test]
    fn a_skip_list_replace_keeps_the_mode_and_the_include_list() {
        let saved = apply_ops(&doc(&[]), &[Op::Rules(only(&["*.sav"], &[]))]);
        let replaced = apply_ops(&saved, &[replace(&["old/"])]);
        assert_eq!(rules_of(&replaced), only(&["*.sav"], &["old/"]));
    }

    #[test]
    fn every_op_keeps_the_keys_it_does_not_know() {
        let mut base = doc(&["*.tmp"]);
        base.unknown
            .insert("later".to_owned(), serde_json::json!({"x": 1}));
        let out = apply_ops(
            &base,
            &[
                add("a"),
                Op::Rules(FolderRules::skipping(lines(&["*.sav"]))),
                Op::Only(lines(&["*.srm"])),
            ],
        );
        assert_eq!(out.unknown["later"]["x"], 1);
    }

    #[test]
    fn joining_an_allow_list_unions_with_a_sync_only_folder() {
        let held = apply_ops(&doc(&["old/"]), &[Op::Rules(only(&["*.sav"], &["old/"]))]);
        let joined = apply_ops(&held, &Op::joining(&only(&["*.srm", "*.sav"], &["tmp/"])));
        assert_eq!(
            rules_of(&joined),
            only(&["*.sav", "*.srm"], &["old/", "tmp/"])
        );
    }

    #[test]
    fn joining_an_allow_list_replaces_the_list_an_except_folder_left_unused() {
        let mut held = apply_ops(&doc(&[]), &[Op::Rules(only(&["*.nds"], &["old/"]))]);
        held.mode = FolderMode::Except;
        let joined = apply_ops(&held, &Op::joining(&only(&["*.sav"], &[])));
        assert_eq!(rules_of(&joined), only(&["*.sav"], &["old/"]));
    }

    #[test]
    fn joining_an_except_add_drops_its_include_lines() {
        let rules = FolderRules {
            mode: FolderMode::Except,
            include: lines(&["*.sav"]),
            ignore: lines(&["*.nds"]),
        };
        assert_eq!(Op::joining(&rules), [add("*.nds")]);
    }

    #[test]
    fn joining_an_except_add_leaves_the_folders_mode() {
        let held = apply_ops(&doc(&[]), &[Op::Rules(only(&["*.sav"], &[]))]);
        let joined = apply_ops(
            &held,
            &Op::joining(&FolderRules::skipping(lines(&["*.nds"]))),
        );
        assert_eq!(rules_of(&joined), only(&["*.sav"], &["*.nds"]));
    }

    #[test]
    fn a_replace_keeps_order_and_repeats() {
        assert_eq!(
            apply_ops(&doc(&[]), &[replace(&["*.log", "!keep.log", "*.log"])]).patterns,
            vec!["*.log", "!keep.log", "*.log"]
        );
    }

    #[test]
    fn ops_round_trip_through_the_log_columns() {
        for op in [
            add("*.log"),
            remove("build/"),
            replace(&["*", "!*.sav"]),
            Op::Only(lines(&["*.doc", "!test.doc"])),
            Op::Rules(only(&["*.sav"], &["old/"])),
        ] {
            assert_eq!(Op::from_row(op.kind(), op.column()), Some(op));
        }
        assert_eq!(Op::from_row("replace", "not json".to_owned()), None);
        assert_eq!(Op::from_row("rules", "[]".to_owned()), None);
        assert_eq!(Op::from_row("only", "*.sav".to_owned()), None);
        assert_eq!(Op::from_row("rename", "x".to_owned()), None);
    }

    /// A change learned from the relay wakes its subscribers; this device's
    /// own edits do not, since their route tells the apps itself.
    #[tokio::test]
    async fn only_a_remote_change_wakes_the_subscribers() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        let mut changes = store.remote_changes();
        store
            .replace_patterns(USER_SCOPE, &["*.log".to_owned()])
            .await
            .unwrap();
        assert!(!changes.has_changed().unwrap());
        store.note_remote_change();
        assert!(changes.has_changed().unwrap());
        changes.mark_unchanged();
    }

    #[tokio::test]
    async fn store_load_reflects_pending_edits_in_snapshot() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        store
            .join_rules(USER_SCOPE, &FolderRules::skipping(lines(&["*.log"])))
            .await
            .unwrap();
        store
            .replace_rules(&folder_scope("main"), &only(&["*.sav"], &["build/"]))
            .await
            .unwrap();

        let snap = store.snapshot();
        assert_eq!(snap.user(), &["*.log".to_owned()]);
        assert_eq!(snap.folder("main"), &only(&["*.sav"], &["build/"]));
        assert_eq!(snap.folder("other"), &NO_RULES);
    }

    #[tokio::test]
    async fn pending_edits_survive_reload() {
        // A crash before any push: the edit is durable and reconstructs on load.
        let path = scratch_db();
        {
            let db = crate::db::open(&path).await.unwrap();
            let store = SettingsStore::load(db).await;
            store
                .replace_patterns(USER_SCOPE, &["*".to_owned(), "!*.sav".to_owned()])
                .await
                .unwrap();
        }
        let db = crate::db::open(&path).await.unwrap();
        let store = SettingsStore::load(db).await;
        assert_eq!(
            store.snapshot().user(),
            &["*".to_owned(), "!*.sav".to_owned()]
        );
    }

    #[tokio::test]
    async fn several_patterns_are_recorded_as_one_durable_edit() {
        let path = scratch_db();
        let scope = folder_scope("roms");
        let rules = only(&["*.sav"], &["*.nds", "build/"]);
        {
            let db = crate::db::open(&path).await.unwrap();
            let store = SettingsStore::load(db).await;
            let ids = store.join_rules(&scope, &rules).await.unwrap();
            assert_eq!(ids.len(), 3, "the include list and two skip lines");
            assert_eq!(store.snapshot().folder("roms"), &rules);
        }
        let db = crate::db::open(&path).await.unwrap();
        let store = SettingsStore::load(db).await;
        assert_eq!(
            store.snapshot().folder("roms"),
            &rules,
            "the edit survives a reload"
        );
    }

    #[tokio::test]
    async fn discarded_edits_leave_the_snapshot_and_the_log() {
        let path = scratch_db();
        {
            let db = crate::db::open(&path).await.unwrap();
            let store = SettingsStore::load(db).await;
            store
                .join_rules(USER_SCOPE, &FolderRules::skipping(lines(&["*.log"])))
                .await
                .unwrap();
            let ids = store
                .join_rules(&folder_scope("roms"), &only(&["*.sav"], &["*.nds"]))
                .await
                .unwrap();
            store.discard_local_edits(&ids).await.unwrap();
            let snap = store.snapshot();
            assert_eq!(snap.folder("roms"), &NO_RULES);
            assert_eq!(snap.user(), &["*.log".to_owned()], "other edits stay");
        }
        let db = crate::db::open(&path).await.unwrap();
        let store = SettingsStore::load(db).await;
        assert_eq!(
            store.snapshot().folder("roms"),
            &NO_RULES,
            "gone from the log too"
        );
        assert_eq!(store.snapshot().user(), &["*.log".to_owned()]);
    }

    #[tokio::test]
    async fn a_stored_base_that_does_not_parse_loads_as_never_fetched() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        db.persist_settings_base(
            USER_SCOPE.to_owned(),
            5,
            r#"{"mode":"sometimes"}"#.to_owned(),
        )
        .await
        .unwrap();
        let store = SettingsStore::load(db).await;
        let (version, base, _, _) = store.scope_snapshot(USER_SCOPE);
        assert_eq!(version, 0, "the boot pull fetches it again");
        assert_eq!(base, SettingsPayload::default());
        assert_eq!(store.known_rules(USER_SCOPE), None);
    }

    #[tokio::test]
    async fn rules_of_a_scope_never_fetched_are_not_known() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        assert_eq!(store.known_rules(&folder_scope("roms")), None);
    }

    #[tokio::test]
    async fn rules_of_a_scope_pulled_and_absent_are_known_and_empty() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        db.persist_settings_base(folder_scope("roms"), 0, "{}".to_owned())
            .await
            .unwrap();
        let store = SettingsStore::load(db).await;
        assert_eq!(
            store.known_rules(&folder_scope("roms")),
            Some(FolderRules::default())
        );
    }

    #[tokio::test]
    async fn rules_of_a_scope_with_only_a_joined_edit_are_not_known() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        store
            .join_rules(
                &folder_scope("roms"),
                &FolderRules::skipping(lines(&["*.log"])),
            )
            .await
            .unwrap();
        assert_eq!(store.known_rules(&folder_scope("roms")), None);
    }

    #[tokio::test]
    async fn rules_of_a_scope_with_a_local_edit_are_known() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        let rules = only(&["*.sav"], &["old/"]);
        store
            .replace_rules(&folder_scope("roms"), &rules)
            .await
            .unwrap();
        assert_eq!(store.known_rules(&folder_scope("roms")), Some(rules));
    }

    #[tokio::test]
    async fn a_replace_of_a_folders_rules_answers_its_id() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        let scope = folder_scope("roms");
        store
            .join_rules(&scope, &FolderRules::skipping(lines(&["*.log"])))
            .await
            .unwrap();
        let ids = store
            .replace_rules(&scope, &only(&["*.sav"], &[]))
            .await
            .unwrap();
        assert_eq!(ids.len(), 1, "one rules op");
        store.discard_local_edits(&ids).await.unwrap();
        assert_eq!(
            store.rules_of(&scope),
            FolderRules::skipping(lines(&["*.log"])),
            "the discard leaves the earlier edit"
        );
    }

    /// A pulled base row of `scope` holding `payload`.
    fn base_row(scope: &str, payload: &SettingsPayload) -> crate::db::settings::ScopeRow {
        crate::db::settings::ScopeRow {
            scope: scope.to_owned(),
            version: 7,
            payload: payload_json(payload),
        }
    }

    /// A pending op row of `scope` holding `op`.
    fn op_row(scope: &str, op: &Op) -> crate::db::settings::PendingOpRow {
        crate::db::settings::PendingOpRow {
            id: 1,
            scope: scope.to_owned(),
            op: op.kind().to_owned(),
            pattern: op.column(),
        }
    }

    /// The op a [`whole_edit`] answer names.
    fn whole_op(answer: Option<(String, String)>) -> Option<Op> {
        answer.and_then(|(kind, column)| Op::from_row(&kind, column))
    }

    #[test]
    fn the_global_list_is_handed_over_as_its_whole_effective_list() {
        let whole = whole_edit(
            &base_row(USER_SCOPE, &doc(&["*.log", "*.tmp"])),
            &[op_row(USER_SCOPE, &remove("*.tmp"))],
        );
        assert_eq!(whole_op(whole), Some(replace(&["*.log"])));
    }

    #[test]
    fn an_emptied_global_list_is_handed_over_empty() {
        let whole = whole_edit(
            &base_row(USER_SCOPE, &doc(&["*.log"])),
            &[op_row(USER_SCOPE, &replace(&[]))],
        );
        assert_eq!(whole_op(whole), Some(replace(&[])));
    }

    #[test]
    fn a_folders_rules_are_handed_over_whole() {
        let scope = folder_scope("roms");
        let whole = whole_edit(
            &base_row(&scope, &doc(&["*.nds"])),
            &[op_row(&scope, &Op::Only(lines(&["*.sav"])))],
        );
        assert_eq!(
            whole_op(whole),
            Some(Op::Rules(only(&["*.sav"], &["*.nds"])))
        );
    }

    #[test]
    fn a_folder_whose_rules_say_nothing_is_not_handed_over() {
        let scope = folder_scope("roms");
        assert_eq!(whole_edit(&base_row(&scope, &doc(&[])), &[]), None);
    }

    /// The mirror handed over keeps this device's rules: the pulled base is
    /// gone (never fetched, version 0) and one edit sets each scope's whole
    /// document, so the next push sends it rather than a pull replacing it.
    #[tokio::test]
    async fn a_handed_over_mirror_keeps_its_rules_as_edits() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let rules = only(&["*.sav"], &["*.nds"]);
        db.persist_settings_base(USER_SCOPE.to_owned(), 4, payload_json(&doc(&["*.log"])))
            .await
            .unwrap();
        let store = SettingsStore::load(db.clone()).await;
        store
            .replace_rules(&folder_scope("roms"), &rules)
            .await
            .unwrap();

        store
            .hand_over(db.start_account("acct".to_owned(), whole_edit))
            .await
            .unwrap();

        let snap = store.snapshot();
        assert_eq!(snap.user(), &["*.log".to_owned()]);
        assert_eq!(snap.folder("roms"), &rules);
        let (version, _, ops, _) = store.scope_snapshot(USER_SCOPE);
        assert_eq!(version, 0, "the base is gone");
        assert_eq!(ops, vec![replace(&["*.log"])]);
        let (_, _, ops, _) = store.scope_snapshot(&folder_scope("roms"));
        assert_eq!(
            ops,
            vec![Op::Rules(rules)],
            "a scope never pulled keeps its edit"
        );
    }

    /// A relay that answers every pull with `held` and takes every push as
    /// version 1, keeping each push's body.
    async fn relay_holding(
        held: serde_json::Value,
        puts: Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    ) -> RelayClient {
        let app = axum::Router::new().fallback(move |method: axum::http::Method, body: String| {
            let puts = Arc::clone(&puts);
            let held = held.clone();
            async move {
                if method == axum::http::Method::PUT {
                    puts.lock()
                        .unwrap()
                        .push(serde_json::from_str(&body).unwrap());
                    return axum::Json(serde_json::json!({ "version": 1 }));
                }
                axum::Json(held)
            }
        });
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        RelayClient::new(
            format!("http://{addr}"),
            "tok".to_owned(),
            "dev123".to_owned(),
        )
        .unwrap()
    }

    /// A pull that finds the relay's document older than the base held (the
    /// relay emptied the folder) keeps this device's rules and pushes them
    /// back, instead of taking the relay's empty document as the rules.
    #[tokio::test]
    async fn a_pull_of_an_emptied_scope_pushes_the_rules_back() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let scope = folder_scope("roms");
        db.persist_settings_base(scope.clone(), 5, payload_json(&doc(&["*.nds"])))
            .await
            .unwrap();
        let store = SettingsStore::load(db).await;
        let puts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let relay = relay_holding(
            serde_json::json!({ "version": 0, "payload": {} }),
            Arc::clone(&puts),
        )
        .await;

        store
            .bootstrap_pull(&relay, std::slice::from_ref(&scope))
            .await;

        assert_eq!(store.rules_of(&scope).ignore, ["*.nds"]);
        let puts = puts.lock().unwrap();
        assert_eq!(puts.len(), 1, "the rules are pushed back once");
        assert_eq!(puts[0]["expected_version"], 0);
        assert_eq!(puts[0]["payload"]["patterns"], serde_json::json!(["*.nds"]));
        let (version, _, ops, _) = store.scope_snapshot(&scope);
        assert_eq!(version, 1, "the push's version is the new base");
        assert!(ops.is_empty());
    }

    /// A pull that finds the relay's document older than the base held, but
    /// a document all the same (another device made the folder again with
    /// its own rules), keeps that device's rules and pushes nothing.
    #[tokio::test]
    async fn a_pull_of_a_scope_made_again_keeps_the_other_devices_rules() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let scope = folder_scope("roms");
        db.persist_settings_base(scope.clone(), 5, payload_json(&doc(&["*.nds"])))
            .await
            .unwrap();
        let store = SettingsStore::load(db).await;
        let puts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let relay = relay_holding(
            serde_json::json!({ "version": 2, "payload": { "patterns": ["*.iso"] } }),
            Arc::clone(&puts),
        )
        .await;

        store
            .bootstrap_pull(&relay, std::slice::from_ref(&scope))
            .await;

        assert_eq!(store.rules_of(&scope).ignore, ["*.iso"]);
        assert!(puts.lock().unwrap().is_empty(), "nothing is pushed over it");
        let (version, _, ops, _) = store.scope_snapshot(&scope);
        assert_eq!(version, 2);
        assert!(
            ops.is_empty(),
            "the restore is dropped once the relay's document is pulled"
        );
    }

    /// The add form's pull of a folder this device does not sync takes the
    /// emptied document as it is: the rules this device kept are not given
    /// back to a folder it does not sync.
    #[tokio::test]
    async fn an_unsynced_folders_pull_gives_no_rules_back() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let scope = folder_scope("roms");
        db.persist_settings_base(scope.clone(), 5, payload_json(&doc(&["*.nds"])))
            .await
            .unwrap();
        let store = SettingsStore::load(db).await;
        let puts = Arc::new(std::sync::Mutex::new(Vec::new()));
        let relay = relay_holding(
            serde_json::json!({ "version": 0, "payload": {} }),
            Arc::clone(&puts),
        )
        .await;

        store.pull_unsynced(&relay, &scope).await;

        assert!(store.rules_of(&scope).ignore.is_empty());
        assert!(puts.lock().unwrap().is_empty());
        let (version, _, ops, _) = store.scope_snapshot(&scope);
        assert_eq!(version, 0);
        assert!(ops.is_empty());
    }

    #[test]
    fn a_restore_applies_only_over_a_document_the_relay_does_not_hold() {
        let ops = [
            Op::Restore(FolderRules {
                mode: FolderMode::Except,
                include: Vec::new(),
                ignore: lines(&["*.nds"]),
            }),
            add("*.tmp"),
        ];
        assert_eq!(compose(0, &doc(&[]), &ops).patterns, ["*.nds", "*.tmp"]);
        assert_eq!(
            compose(3, &doc(&["*.iso"]), &ops).patterns,
            ["*.iso", "*.tmp"]
        );
    }

    /// A local edit takes no apply lock, so it can be recorded while a hand
    /// over rewrites the mirror; the cache keeps it whichever writes first.
    #[tokio::test]
    async fn an_edit_recorded_during_a_hand_over_stays() {
        let db = crate::db::open(&scratch_db()).await.unwrap();
        let store = SettingsStore::load(db).await;
        let ids = store
            .apply_local_edits(USER_SCOPE, vec![add("*.tmp")])
            .await
            .unwrap();

        let read_before_the_edit = Mirror {
            last_op_id: ids[0] - 1,
            ..Mirror::default()
        };
        store
            .hand_over(async { Ok(read_before_the_edit) })
            .await
            .unwrap();

        assert_eq!(store.rules_of(USER_SCOPE).ignore, ["*.tmp"]);
    }

    fn scratch_db() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-settings-test-{}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p.push("syncden.db");
        p
    }
}
