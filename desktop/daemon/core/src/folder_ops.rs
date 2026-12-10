//! Folder and ignore-rule mutations: each IPC-driven change updates, in one
//! place, the persisted folder config, the engine's runtime roots and
//! ignorers, the armed watchers, the database ledger and the relay
//! subscription. The config write lock is held only for the in-memory change
//! and the file save. Most operations fail with a message string;
//! [`AddFolderError`] and [`UpdateFolderError`] carry a status per cause.

mod validate;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;

use syncden_ipc_contract::folders::{AddFolderRequest, FolderRulesResponse, IgnoreListRequest};

use crate::config::folders::{Folders, FoldersFile};
use crate::relay_state::{RelayState, RelayStatus};
use crate::scan;
use crate::scan::ignore::FolderRules;
use crate::settings::{SettingsSnapshot, USER_SCOPE, folder_id_of, folder_scope};
use crate::sync::SyncEngine;
use crate::sync::folder_generations::FolderReset;
use crate::sync::ignore_runtime::RetrackCause;
use crate::watch::{self, WatcherManager};

use validate::Rejection;

/// Why the root a host resolved for the configured folder `id` cannot be
/// its root ([`validate::validate_relocation`]); `None` when it can.
pub(crate) fn relocation_refused(cfg: &Folders, id: &str, path: &str) -> Option<String> {
    validate::validate_relocation(cfg, id, path)
        .err()
        .map(|(Rejection::BadRequest(reason) | Rejection::Conflict(reason))| reason)
}

/// Why `POST /api/folders` failed, each with its contract status: `400` for a
/// malformed request, `409` for a collision with a configured folder, `500`
/// when the daemon could not persist the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddFolderError {
    BadRequest(String),
    Conflict(String),
    Internal(String),
}

impl From<Rejection> for AddFolderError {
    fn from(rejection: Rejection) -> Self {
        match rejection {
            Rejection::BadRequest(m) => Self::BadRequest(m),
            Rejection::Conflict(m) => Self::Conflict(m),
        }
    }
}

/// Build the effective [`scan::ignore::Ignorer`] for a folder from the relay-owned
/// [`SettingsSnapshot`] (system + synced-global + the synced folder's rules).
fn effective_ignorer(snapshot: &SettingsSnapshot, folder_id: &str) -> scan::ignore::Ignorer {
    scan::ignore::Ignorer::effective(snapshot.user(), snapshot.folder(folder_id))
}

/// Announce a folder change to the relay in the background
/// ([`SyncEngine::announce_folders`]). A failure is logged; the periodic
/// re-register retries it.
fn spawn_announce(engine: &SyncEngine) {
    let engine = engine.clone();
    tokio::spawn(async move {
        if let Err(e) = engine.announce_folders().await {
            tracing::warn!(error = %e, "announcing the folder change to the relay failed; the re-register loop is the backstop");
        }
    });
}

/// `POST /api/folders`: validate the folder and its rules, record the rules
/// as one durable edit, re-check and save the config under the write lock,
/// then arm the folder. Announcing it and settling its rules with the relay
/// happen in the background before its first walk.
pub async fn add_folder(
    engine: &SyncEngine,
    manager: &Arc<WatcherManager>,
    folders: &Arc<RwLock<Folders>>,
    file: &FoldersFile,
    relay_state: &Arc<RelayState>,
    request: &AddFolderRequest,
) -> Result<(), AddFolderError> {
    // Validated outside the lock: the checks touch the filesystem and can block.
    let snapshot = folders.read().await.clone();
    let valid = validate::validate_new_folder(&snapshot, &request.id, &request.path)?;
    let rules = validate::validate_rules(request.mode, &request.include, &request.ignore)?;
    if !request.replace {
        let held = engine.settings().rules_of(&folder_scope(&valid.id));
        validate::validate_added(&held, &rules)?;
    }
    let recorded = record_rules(engine, &valid.id, &rules, request.replace).await?;
    let configured = {
        let mut cfg = folders.write().await;
        configure_folder(
            &mut cfg,
            file,
            &snapshot,
            &valid,
            request.description.trim(),
        )
    };
    match configured {
        Ok(()) => {}
        Err(NotConfigured::Untouched(refused)) => {
            if let Err(e) = engine.settings().discard_local_edits(&recorded).await {
                tracing::warn!(folder = %valid.id, error = %e, "the refused add could not discard the patterns it recorded");
            }
            return Err(refused);
        }
        // The file may list the folder anyway, so its recorded rules are kept.
        Err(NotConfigured::Uncertain(failed)) => return Err(failed),
    }
    let ignorer = effective_ignorer(&engine.settings().snapshot(), &valid.id);
    // Uploads wait for the first reconcile; `insert_runtime` holds them before the watcher arms.
    if let Err(e) = engine.db().forget_first_reconcile(valid.id.clone()).await {
        tracing::warn!(folder = %valid.id, error = %e, "could not clear the folder's first reconcile; a restart may let its uploads start before one");
    }
    engine.insert_runtime(valid.id.clone(), valid.root(), ignorer);
    // A pending leave of this id would empty the folder on the relay: cancel it first.
    engine.cancel_leave(&valid.id).await;
    engine.mark_unannounced(&valid.id);
    manager.add_folder(engine, &valid.id, valid.root()).await;
    spawn_announce(engine);
    spawn_join_then_prime(engine, manager, folders, relay_state, &valid.id);
    Ok(())
}

/// Record the new folder's `rules` as one durable edit, joined to what its
/// scope holds or, with `replace`, as its whole rules. Returns the edit's ids;
/// a failed write refuses the add.
async fn record_rules(
    engine: &SyncEngine,
    folder_id: &str,
    rules: &FolderRules,
    replace: bool,
) -> Result<Vec<i64>, AddFolderError> {
    let settings = engine.settings();
    let scope = folder_scope(folder_id);
    let recorded = if replace {
        settings.replace_rules(&scope, rules).await
    } else {
        settings.join_rules(&scope, rules).await
    };
    recorded.map_err(|e| {
        AddFolderError::Internal(format!(
            "could not record the folder's ignore patterns: {e}"
        ))
    })
}

/// Why [`configure_folder`] did not configure the folder.
enum NotConfigured {
    /// The file certainly does not list the folder: the second look refused
    /// it, or the save was refused before it wrote anything.
    Untouched(AddFolderError),
    /// The save failed, but the file may list the folder all the same.
    Uncertain(AddFolderError),
}

/// Under the config write lock: re-check, add the folder to the config and
/// save it. A failed save takes the folder back out of the in-memory config.
fn configure_folder(
    cfg: &mut Folders,
    file: &FoldersFile,
    snapshot: &Folders,
    valid: &validate::ValidFolder,
    description: &str,
) -> Result<(), NotConfigured> {
    validate::recheck_under_lock(snapshot, cfg, valid)
        .map_err(|refused| NotConfigured::Untouched(refused.into()))?;
    cfg.add_folder(&valid.id, &valid.path, description);
    if let Err(e) = file.save(cfg) {
        cfg.remove_folder(&valid.id);
        let failed = AddFolderError::Internal(e.to_string());
        return Err(if e.left_the_file_unchanged() {
            NotConfigured::Untouched(failed)
        } else {
            NotConfigured::Uncertain(failed)
        });
    }
    Ok(())
}

/// In the background, wait for any in-flight leave of the folder, pull and
/// push its rules with the relay (bounded by
/// [`BOOTSTRAP_GATE_TIMEOUT`](crate::settings::BOOTSTRAP_GATE_TIMEOUT)), then
/// prime it. Signed out or offline, the prime starts at once.
fn spawn_join_then_prime(
    engine: &SyncEngine,
    manager: &Arc<WatcherManager>,
    folders: &Arc<RwLock<Folders>>,
    relay_state: &Arc<RelayState>,
    folder_id: &str,
) {
    let engine = engine.clone();
    let manager = Arc::clone(manager);
    let folders = Arc::clone(folders);
    let relay_state = Arc::clone(relay_state);
    let folder_id = folder_id.to_owned();
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        engine.leave_settled(&folder_id).await;
        let offline = relay_state.snapshot().status == RelayStatus::Offline;
        if let Some(relay) = engine.relay().filter(|_| !offline) {
            let scope = folder_scope(&folder_id);
            let settled = tokio::time::timeout(
                crate::settings::BOOTSTRAP_GATE_TIMEOUT,
                engine
                    .settings()
                    .bootstrap_pull(&relay, std::slice::from_ref(&scope)),
            )
            .await;
            match settled {
                Ok(changed) if !changed.is_empty() => {
                    apply_local_retune(&engine, &folders, &changed).await;
                }
                Ok(_) => {}
                Err(_) => {
                    tracing::warn!(folder = %folder_id, "the relay did not answer for the new folder's patterns in time; walking with the patterns this device holds");
                }
            }
        }
        manager.spawn_prime(&engine, &folder_id);
    });
}

/// How long [`stored_rules`] waits for the relay's copy of a folder's rules
/// before answering with what this device holds. The add form waits on it, so
/// it is shorter than the bootstrap gate.
const RULES_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// `GET /api/folders/{id}/rules`: the rules stored for `folder_id`, whether
/// or not this device syncs it. Online, the relay's copy is pulled first,
/// waiting at most [`RULES_READ_TIMEOUT`]. `known` is false while the rules
/// were never learned.
pub async fn stored_rules(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    relay_state: &RelayState,
    folder_id: &str,
) -> Result<FolderRulesResponse, String> {
    let folder_id =
        validate::validate_folder_id(folder_id).map_err(|rejection| match rejection {
            Rejection::BadRequest(m) | Rejection::Conflict(m) => m,
        })?;
    let scope = folder_scope(folder_id);
    let offline = relay_state.snapshot().status == RelayStatus::Offline;
    if let Some(relay) = engine.relay().filter(|_| !offline) {
        let pull = spawn_rules_pull(engine, folders, relay, folder_id);
        match tokio::time::timeout(RULES_READ_TIMEOUT, pull).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!(folder = %folder_id, error = %e, "the pull of the folder's rules failed; answering with the rules this device holds");
            }
            Err(_) => {
                tracing::warn!(folder = %folder_id, "the relay did not answer for the folder's rules in time; answering with the rules this device holds");
            }
        }
    }
    let known = engine.settings().known_rules(&scope);
    let rules = known.clone().unwrap_or_default();
    Ok(FolderRulesResponse {
        mode: rules.mode,
        include: rules.include,
        ignore: rules.ignore,
        known: known.is_some(),
    })
}

/// Pull `folder_id`'s rules from the relay, push any pending edit of them and
/// re-tune what changed, as its own task so a caller that stops waiting does
/// not cut it short.
fn spawn_rules_pull(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    relay: crate::relay::RelayClient,
    folder_id: &str,
) -> tokio::task::JoinHandle<()> {
    let engine = engine.clone();
    let folders = Arc::clone(folders);
    let folder_id = folder_id.to_owned();
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        let scope = folder_scope(&folder_id);
        let changed = if engine.root_of(&folder_id).is_some() {
            engine
                .settings()
                .bootstrap_pull(&relay, std::slice::from_ref(&scope))
                .await
        } else if engine.settings().pull_unsynced(&relay, &scope).await {
            vec![scope]
        } else {
            Vec::new()
        };
        if !changed.is_empty() {
            retune_after_settings_change(&engine, &folders, &changed).await;
        }
    })
}

/// Best-effort removal of a forgotten folder's marker file. A failure is
/// logged, never returned.
async fn forget_marker(folder_id: &str, root: Option<PathBuf>) {
    let Some(root) = root else {
        return;
    };
    let target = root.clone();
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || scan::marker::remove(&target)).await {
        tracing::warn!(folder = %folder_id, path = %root.display(), error = %e, "could not remove the folder marker");
    }
}

/// Once the folder's halt is up, wait until every task working on it reaches
/// its next checkpoint and releases its claim, so nothing writes the folder's
/// rows after the caller purges them. Logged only when it actually waited.
async fn await_folder_quiet(engine: &SyncEngine, folder_id: &str) {
    let gate = engine.gates().gate_for(folder_id);
    let Some(busy) = gate.busy_with() else {
        return;
    };
    let started = std::time::Instant::now();
    gate.wait_idle().await;
    tracing::info!(
        folder = %folder_id,
        waited_for = busy,
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "folder teardown: waited for the folder's work to stop"
    );
}

/// A remove's teardown, after the caller raised the halt
/// ([`SyncEngine::begin_removal`]): stop the watcher, wait for the folder's
/// work, drop its runtime, purge its ledger, remove its marker and push the
/// queue depth. Returns the purge's result.
async fn tear_down_folder(
    engine: &SyncEngine,
    manager: &WatcherManager,
    id: &str,
) -> Result<(), crate::db::DbError> {
    manager.remove_folder(id);
    await_folder_quiet(engine, id).await;
    // A re-add during the wait lifts the halt; the id then belongs to the new folder.
    if engine.halt_reason(id) != Some(crate::sync::Halt::Removing) {
        tracing::warn!(folder = %id, "folder teardown abandoned: the id was re-added while the removal waited");
        return Ok(());
    }
    // Captured before the runtime is dropped: the marker lives at the root.
    let root = engine.root_of(id);
    engine.remove_runtime(id);
    // Purges the ledger and records the folder's leave in one transaction.
    let purged = engine.db().delete_by_folder_and_leave(id.to_owned()).await;
    forget_marker(id, root).await;
    // Pushed before the route's `config:changed`, so a stale count never lands after it.
    engine.emit_queue_stats().await;
    purged
}

/// `DELETE /api/folders/{id}`: stop and forget a folder and drop its ledger.
/// The halt is raised under the config write lock by the one request that
/// removed the folder from the config, before the teardown.
pub async fn remove_folder(
    engine: &SyncEngine,
    manager: &WatcherManager,
    folders: &Arc<RwLock<Folders>>,
    file: &FoldersFile,
    id: &str,
) -> Result<(), String> {
    {
        let mut cfg = folders.write().await;
        if !cfg.remove_folder(id) {
            // Not this request's folder: the halt is left as it was.
            return Err(format!("folder not found: {id}"));
        }
        // On a save failure the prior halt is put back (a pause stays a pause).
        let prior_halt = engine.begin_removal(id);
        if let Err(e) = file.save(&cfg) {
            engine.gates().restore_halt(id, prior_halt);
            return Err(e.to_string());
        }
    }
    let purged = tear_down_folder(engine, manager, id).await;
    purged.map_err(|e| e.to_string())?;
    // The announce delivers the leave the teardown recorded before its register.
    spawn_announce(engine);
    Ok(())
}

/// Restart every folder as if removed and added again, keeping its config,
/// rules, marker, watcher and files. Under the config read lock: halt each
/// folder, wait for it to go quiet, run `forget` (the database job that drops
/// the rows), hold uploads for a first reconcile, restore the halts and walk
/// the unpaused folders. A failed `forget` changes nothing.
pub(crate) async fn restart_folders<T>(
    engine: &SyncEngine,
    manager: &WatcherManager,
    folders: &Arc<RwLock<Folders>>,
    forget: impl std::future::Future<Output = Result<T, crate::db::DbError>>,
) -> Result<T, crate::db::DbError> {
    restart_folders_in(engine, manager, folders, |_| true, |_| forget).await
}

/// [`restart_folders`] for the running folders `which` picks, read under the
/// config lock. `forget` is given the folders restarted, the ones `which`
/// picked that no remove is tearing down.
pub(crate) async fn restart_folders_in<T, F>(
    engine: &SyncEngine,
    manager: &WatcherManager,
    folders: &Arc<RwLock<Folders>>,
    which: impl Fn(&str) -> bool,
    forget: impl FnOnce(&[String]) -> F,
) -> Result<T, crate::db::DbError>
where
    F: std::future::Future<Output = Result<T, crate::db::DbError>>,
{
    let _config = folders.read().await;
    let halted: Vec<(String, Option<crate::sync::Halt>)> = engine
        .folder_ids()
        .into_iter()
        .filter(|id| which(id))
        .filter_map(|id| {
            let prior = engine.begin_removal(&id);
            (prior != Some(crate::sync::Halt::Removing)).then_some((id, prior))
        })
        .collect();
    for (id, _) in &halted {
        await_folder_quiet(engine, id).await;
    }
    let ids: Vec<String> = halted.iter().map(|(id, _)| id.clone()).collect();
    let forgotten = forget(&ids).await;
    for (id, prior) in &halted {
        if forgotten.is_ok() {
            engine.hold_uploads_until_reconciled(id);
        }
        engine.gates().restore_halt(id, *prior);
    }
    let out = forgotten?;
    engine.emit_queue_stats().await;
    for (id, prior) in &halted {
        if prior.is_none() {
            manager.spawn_prime(engine, id);
        }
    }
    Ok(out)
}

/// Start the task that resets the folders the relay emptied, and install it
/// as the engine's ([`SyncEngine::request_reset`]). Requests that arrive
/// while a reset runs are taken together by the next one.
pub(crate) fn spawn_folder_resets(
    engine: &SyncEngine,
    manager: &Arc<WatcherManager>,
    folders: &Arc<RwLock<Folders>>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<FolderReset>();
    engine.set_reset_sink(tx);
    let engine = engine.clone();
    let manager = Arc::clone(manager);
    let folders = Arc::clone(folders);
    tokio::spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut wanted = BTreeMap::from([(first.folder_id, first.generation)]);
            while let Ok(more) = rx.try_recv() {
                wanted.insert(more.folder_id, more.generation);
            }
            reset_folders(&engine, &manager, &folders, wanted).await;
        }
    });
}

/// Reset each folder in `wanted` to the relay's generation of it with
/// [`restart_folders_in`]: rows forgotten, rules kept as a restore edit, and
/// every file uploaded again. A folder already at its generation is skipped; a
/// failure is logged and retried on the next request.
async fn reset_folders(
    engine: &SyncEngine,
    manager: &WatcherManager,
    folders: &Arc<RwLock<Folders>>,
    mut wanted: BTreeMap<String, i64>,
) {
    match engine.db().folder_generations().await {
        Ok(held) => wanted.retain(|id, generation| held.get(id) != Some(generation)),
        Err(e) => {
            tracing::warn!(error = %e, "could not read the folder generations; the folders are not reset this time");
            return;
        }
    }
    if wanted.is_empty() {
        return;
    }
    let reset = restart_folders_in(
        engine,
        manager,
        folders,
        |id| wanted.contains_key(id),
        |ids| {
            let resets: Vec<(String, i64)> = ids
                .iter()
                .filter_map(|id| wanted.get(id).map(|&generation| (id.clone(), generation)))
                .collect();
            let reset = resets.clone();
            async move {
                engine
                    .settings()
                    .hand_over(
                        engine
                            .db()
                            .reset_folders(resets, crate::settings::restore_edit),
                    )
                    .await
                    .map(|()| reset)
            }
        },
    )
    .await;
    match reset {
        Ok(reset) => {
            for (folder, generation) in &reset {
                tracing::info!(
                    folder,
                    generation,
                    "folder reset: the relay emptied it, so it is walked again and every file is uploaded"
                );
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "folder reset failed; the next manifest or poll asks again");
        }
    }
}

/// Why `PATCH /api/folders/{id}` failed, each with its contract status:
/// `404` for an id the config does not hold, `500` when the daemon could not
/// persist the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateFolderError {
    NotFound(String),
    Internal(String),
}

/// `PATCH /api/folders/{id}`: set the folder's description, the only field
/// the route changes (id and path are immutable). Returns whether it changed.
pub async fn update_folder(
    folders: &Arc<RwLock<Folders>>,
    file: &FoldersFile,
    id: &str,
    description: &str,
) -> Result<bool, UpdateFolderError> {
    let mut cfg = folders.write().await;
    let changed = cfg
        .set_description(id, description.trim())
        .ok_or_else(|| UpdateFolderError::NotFound(format!("folder not found: {id}")))?;
    if changed {
        file.save(&cfg)
            .map_err(|e| UpdateFolderError::Internal(e.to_string()))?;
    }
    Ok(changed)
}

/// `POST /api/folders/{id}/pause`: raise the [`crate::sync::Halt::Paused`]
/// halt, then stop the watcher. Does not wait for running work. Fails, with
/// the halt rolled back, on an unknown folder or one being removed.
pub fn pause_folder(engine: &SyncEngine, manager: &WatcherManager, id: &str) -> Result<(), String> {
    if engine.halt_reason(id) == Some(crate::sync::Halt::Removing) {
        return Err(format!("cannot pause a folder being removed: {id}"));
    }
    engine.set_paused(id, true);
    if !manager.pause_folder(id) {
        engine.set_paused(id, false);
        return Err(format!("cannot pause unknown folder: {id}"));
    }
    Ok(())
}

/// `POST /api/folders/{id}/resume`: re-arm a paused folder and catch up in
/// the background ([`WatcherManager::spawn_prime`]). Returns once the watcher
/// is armed; fails on an unknown folder.
pub async fn resume_folder(
    engine: &SyncEngine,
    manager: &WatcherManager,
    id: &str,
) -> Result<(), String> {
    // Cleared before the prime, whose pause gate would otherwise skip it.
    engine.set_paused(id, false);
    if !manager.resume_folder(engine, id).await {
        return Err(format!("cannot resume unknown folder: {id}"));
    }
    // Apply an ignore edit made while paused before the prime, whose rescan cannot.
    let snapshot = engine.settings().snapshot();
    retune_folder(engine, &snapshot, id).await;
    manager.spawn_prime(engine, id);
    Ok(())
}

/// `POST /api/folders/{id}/sync`: queue a rescan and reconcile as the folder's
/// prime ([`WatcherManager::spawn_prime`]) and return. A folder being removed
/// counts as not found.
pub fn trigger_sync(
    engine: &SyncEngine,
    manager: &WatcherManager,
    id: &str,
) -> Result<(), TriggerSyncError> {
    if engine.root_of(id).is_none() {
        return Err(TriggerSyncError::NotFound(id.to_owned()));
    }
    match engine.halt_reason(id) {
        Some(crate::sync::Halt::Paused) => return Err(TriggerSyncError::Paused(id.to_owned())),
        Some(crate::sync::Halt::Removing) => {
            return Err(TriggerSyncError::NotFound(id.to_owned()));
        }
        None => {}
    }
    manager.spawn_prime(engine, id);
    Ok(())
}

/// Why `POST /api/folders/{id}/sync` refused: the handler maps `NotFound` to
/// 500 and `Paused` to 409.
#[derive(Debug, thiserror::Error)]
pub enum TriggerSyncError {
    #[error("folder not found: {0}")]
    NotFound(String),
    #[error("folder is paused: {0}")]
    Paused(String),
}

/// Reconcile one folder and wait for it. A no-op offline; `Err` on an unknown
/// folder or a failed pass.
pub(crate) async fn reconcile_now(engine: &SyncEngine, id: &str) -> Result<(), String> {
    if engine.root_of(id).is_none() {
        return Err(format!("folder not found: {id}"));
    }
    match engine.reconcile_folder(id).await {
        // Convergence is the poll loop's concern; this reports only whether the pass ran.
        Some(Err(e)) => Err(e.to_string()),
        Some(Ok(_)) | None => Ok(()),
    }
}

/// The folders affected by a set of changed settings scopes: the `user` scope
/// touches every folder, a `folder:<id>` scope just that configured folder.
/// Deduplicated, order-stable.
async fn affected_folders(
    folders: &Arc<RwLock<Folders>>,
    changed_scopes: &[String],
) -> Vec<String> {
    let cfg = folders.read().await;
    let all: Vec<String> = cfg.sync_folders().keys().cloned().collect();
    if changed_scopes.iter().any(|s| s == USER_SCOPE) {
        return all;
    }
    let mut out = Vec::new();
    for scope in changed_scopes {
        if let Some(id) = folder_id_of(scope)
            && all.iter().any(|f| f == id)
            && !out.iter().any(|f| f == id)
        {
            out.push(id.to_owned());
        }
    }
    out
}

/// Bring one folder into line with `snapshot`: replace its ignorer, then
/// untrack newly ignored rows and re-track newly unignored ones. The ledger
/// half takes a [`WorkClaim`](crate::sync::WorkClaim) and is skipped for a
/// halted folder ([`resume_folder`] re-runs it).
async fn retune_folder(engine: &SyncEngine, snapshot: &SettingsSnapshot, folder_id: &str) {
    engine.set_ignorer(folder_id.to_owned(), effective_ignorer(snapshot, folder_id));
    let Some(_claim) = engine.claim_work(folder_id) else {
        tracing::debug!(folder = %folder_id, "folder is halted; deferring the ignore re-tune's ledger half");
        return;
    };
    engine.cleanup_ignored(folder_id).await;
    // Before the caller's `handle_overflow`: the scan's unchanged-file fast
    // path never lifts an `ignored` status on its own.
    engine
        .retrack_unignored(folder_id, None, RetrackCause::PatternRemoved)
        .await;
}

/// The local half of a re-tune: [`retune_folder`] per affected folder, with
/// no relay I/O, so it is safe on the IPC path. Returns the affected folder ids.
async fn apply_local_retune(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    changed_scopes: &[String],
) -> Vec<String> {
    let affected = affected_folders(folders, changed_scopes).await;
    let snapshot = engine.settings().snapshot();
    for fid in &affected {
        retune_folder(engine, &snapshot, fid).await;
    }
    affected
}

/// The full re-tune: the local half plus a rescan and reconcile per affected
/// folder. Touches the relay, so it is for background callers only.
pub(crate) async fn retune_after_settings_change(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    changed_scopes: &[String],
) {
    // The retune and the rescans it asks for are one piece of work.
    let _work = engine.begin_work();
    let affected = apply_local_retune(engine, folders, changed_scopes).await;
    engine.settings().note_remote_change();
    for fid in &affected {
        watch::handle_overflow(engine, fid).await;
    }
}

/// Finish an IPC ignore edit in the background: rescan and reconcile the
/// affected folders, then push the edit to the relay, re-tuning again if the
/// push's rebase changed this device's rules. Offline, the push waits for a poll.
fn spawn_rescan_and_push(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    affected: Vec<String>,
    scope: String,
) {
    let engine = engine.clone();
    let folders = folders.clone();
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        for fid in &affected {
            watch::handle_overflow(&engine, fid).await;
        }
        if let Some(relay) = engine.relay()
            && engine.settings().sync_scope(&relay, &scope).await
        {
            retune_after_settings_change(&engine, &folders, &[scope]).await;
        }
    });
}

/// Why `PUT /api/config/ignore` refused: `BadRequest` (contract 400) for an
/// unknown folder or a refused line, `Internal` (500) when the edit could not
/// be recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplaceIgnoreError {
    BadRequest(String),
    Internal(String),
}

/// `PUT /api/config/ignore`: make the request's lines the global list, or a
/// folder's whole rules when it names one. Validates every line, records one
/// durable edit, re-tunes the affected folders at once, and rescans and pushes
/// in the background. Saving what the scope already holds changes nothing.
pub async fn replace_ignore(
    engine: &SyncEngine,
    folders: &Arc<RwLock<Folders>>,
    request: &IgnoreListRequest,
) -> Result<(), ReplaceIgnoreError> {
    let refused = |r: Rejection| match r {
        Rejection::BadRequest(m) | Rejection::Conflict(m) => ReplaceIgnoreError::BadRequest(m),
    };
    let scope = if let Some(id) = request.folder_scope() {
        if folders.read().await.folder(id).is_none() {
            return Err(ReplaceIgnoreError::BadRequest(format!(
                "folder not found: {id}"
            )));
        }
        let Some(mode) = request.mode else {
            return Err(ReplaceIgnoreError::BadRequest(
                "a folder's rules need their mode".to_owned(),
            ));
        };
        let rules =
            validate::validate_rules(mode, &request.include, &request.patterns).map_err(refused)?;
        let scope = folder_scope(id);
        if engine.settings().rules_of(&scope) == rules {
            return Ok(());
        }
        engine
            .settings()
            .replace_rules(&scope, &rules)
            .await
            .map_err(|e| ReplaceIgnoreError::Internal(e.to_string()))?;
        scope
    } else {
        let patterns = validate::validate_global(request.mode, &request.include, &request.patterns)
            .map_err(refused)?;
        if engine.settings().patterns_of(USER_SCOPE) == patterns {
            return Ok(());
        }
        engine
            .settings()
            .replace_patterns(USER_SCOPE, &patterns)
            .await
            .map_err(|e| ReplaceIgnoreError::Internal(e.to_string()))?;
        USER_SCOPE.to_owned()
    };
    let affected = apply_local_retune(engine, folders, std::slice::from_ref(&scope)).await;
    spawn_rescan_and_push(engine, folders, affected, scope);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use syncden_ipc_contract::files::FileStatus;
    use syncden_ipc_contract::folders::FolderMode;

    use super::*;
    use crate::scan::ignore::NO_RULES;

    /// An engine over one real folder root, with the DB in its own temp dir.
    async fn engine_with_root(folder_id: &str, root: &Path) -> SyncEngine {
        let dir = root.join(".state");
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::open(&dir.join("syncden.db")).await.unwrap();
        let settings = crate::settings::SettingsStore::load(db.clone()).await;
        let mut roots = HashMap::new();
        roots.insert(folder_id.to_owned(), root.to_path_buf());
        let (engine, _wake_rx) = SyncEngine::new(
            db,
            None,
            roots,
            HashMap::new(),
            Arc::new(crate::metrics::SyncCounters::new()),
            None,
            None,
            settings,
        );
        engine
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "syncden-retune-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    async fn status_of(engine: &SyncEngine, path: &str) -> Option<FileStatus> {
        engine
            .db()
            .list_in_folder("f".to_owned())
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.relative_path == path)
            .map(|r| r.status)
    }

    /// Make `path` a tracked-then-ignored row, the state an ignore add leaves.
    async fn track_then_ignore(engine: &SyncEngine, path: &str) {
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                path.to_owned(),
                "h1".to_owned(),
                3,
                5,
                false,
                None,
            )
            .await
            .unwrap();
        engine
            .db()
            .mark_ignored("f".to_owned(), path.to_owned())
            .await
            .unwrap();
    }

    /// Rules for the `roms` folder of these tests.
    fn roms_rules(mode: FolderMode, include: &[&str], ignore: &[&str]) -> FolderRules {
        let lines = |l: &[&str]| l.iter().map(|&s| s.to_owned()).collect();
        FolderRules {
            mode,
            include: lines(include),
            ignore: lines(ignore),
        }
    }

    /// Add a `roms` folder under `root` in "Sync only" `*.sav` except
    /// `*.nds`, its config kept in `config_dir`; answers the add's result, the
    /// engine and the config.
    async fn add_roms_folder(
        root: &Path,
        config_dir: &Path,
    ) -> (Result<(), AddFolderError>, SyncEngine, Arc<RwLock<Folders>>) {
        let rules = roms_rules(FolderMode::Only, &["*.sav"], &["*.nds"]);
        add_roms_folder_over(root, config_dir, &NO_RULES, &rules, false).await
    }

    /// Add a `roms` folder under `root` whose scope already holds `held` (the
    /// rules another device set), with `rules` joined to them or, with
    /// `replace`, replacing them; its config kept in `config_dir`.
    async fn add_roms_folder_over(
        root: &Path,
        config_dir: &Path,
        held: &FolderRules,
        rules: &FolderRules,
        replace: bool,
    ) -> (Result<(), AddFolderError>, SyncEngine, Arc<RwLock<Folders>>) {
        let (file, loaded) = FoldersFile::open(config_dir);
        let folders = Arc::new(RwLock::new(loaded));
        let roms = root.join("roms");
        std::fs::create_dir_all(&roms).unwrap();
        let engine = engine_with_root("f", &root.join("f")).await;
        if held != &NO_RULES {
            engine
                .settings()
                .replace_rules(&folder_scope("roms"), held)
                .await
                .unwrap();
        }
        let manager = watch::start_watchers(&engine, None, crate::WatchMode::Live);
        let relay_state = Arc::new(RelayState::new());
        let request = AddFolderRequest {
            id: "roms".to_owned(),
            path: roms.to_string_lossy().into_owned(),
            description: String::new(),
            ignore: rules.ignore.clone(),
            mode: rules.mode,
            include: rules.include.clone(),
            replace,
        };
        let added = add_folder(&engine, &manager, &folders, &file, &relay_state, &request).await;
        (added, engine, folders)
    }

    /// The add form's rules, edited from the ones another device set, become
    /// the folder's whole rules: nothing of what it held stays.
    #[tokio::test]
    async fn a_replacing_add_replaces_the_rules_the_folder_held() {
        let root = temp_root("replacing-add");
        let held = roms_rules(FolderMode::Except, &["old.sav"], &["*", "!*.sav"]);
        let edited = roms_rules(FolderMode::Only, &["*.sav"], &[]);

        let (added, engine, _folders) =
            add_roms_folder_over(&root, &root.join("config"), &held, &edited, true).await;

        assert_eq!(added, Ok(()));
        assert_eq!(engine.settings().snapshot().folder("roms"), &edited);
        std::fs::remove_dir_all(&root).ok();
    }

    /// An edit saved in "Sync everything except" keeps the include list the
    /// form showed, so switching back to "Sync only" finds it.
    #[tokio::test]
    async fn a_replacing_add_keeps_the_include_list_in_except_mode() {
        let root = temp_root("replacing-except");
        let held = roms_rules(FolderMode::Only, &["*.sav"], &[]);
        let edited = roms_rules(FolderMode::Except, &["*.sav"], &["*.log"]);

        let (added, engine, _folders) =
            add_roms_folder_over(&root, &root.join("config"), &held, &edited, true).await;

        assert_eq!(added, Ok(()));
        assert_eq!(engine.settings().snapshot().folder("roms"), &edited);
        std::fs::remove_dir_all(&root).ok();
    }

    /// Without `replace`, the add form's lines still join what the folder held.
    #[tokio::test]
    async fn a_joining_add_keeps_the_rules_the_folder_held() {
        let root = temp_root("joining-add");
        let held = roms_rules(FolderMode::Except, &[], &["*.log"]);
        let added_lines = roms_rules(FolderMode::Except, &[], &["*.tmp"]);

        let (added, engine, _folders) =
            add_roms_folder_over(&root, &root.join("config"), &held, &added_lines, false).await;

        assert_eq!(added, Ok(()));
        assert_eq!(
            engine.settings().snapshot().folder("roms"),
            &roms_rules(FolderMode::Except, &[], &["*.log", "*.tmp"])
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// A replacing add is capped by its own rules only: what it replaces does
    /// not count toward the folder's limit.
    #[tokio::test]
    async fn a_replacing_add_is_capped_by_its_own_rules_only() {
        let root = temp_root("replacing-cap");
        let many =
            |prefix: &str| -> Vec<String> { (0..300).map(|i| format!("{prefix}{i}")).collect() };
        let held = FolderRules {
            ignore: many("held-"),
            ..FolderRules::default()
        };
        let edited = FolderRules {
            ignore: many("edited-"),
            ..FolderRules::default()
        };

        let (added, engine, _folders) =
            add_roms_folder_over(&root, &root.join("config"), &held, &edited, true).await;

        assert_eq!(added, Ok(()));
        assert_eq!(engine.settings().snapshot().folder("roms"), &edited);
        std::fs::remove_dir_all(&root).ok();
    }

    /// A replacing add refused before its config was written leaves the
    /// rules the folder held as they were.
    #[tokio::test]
    async fn a_refused_replacing_add_leaves_the_rules_the_folder_held() {
        let root = temp_root("refused-replacing-add");
        let config_dir = root.join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(config_dir.join("sync-folders.yaml"), b"{ not: [ yaml").unwrap();
        let held = roms_rules(FolderMode::Except, &[], &["*.log"]);
        let edited = roms_rules(FolderMode::Only, &["*.sav"], &[]);

        let (refused, engine, folders) =
            add_roms_folder_over(&root, &config_dir, &held, &edited, true).await;

        assert!(
            matches!(refused, Err(AddFolderError::Internal(_))),
            "{refused:?}"
        );
        assert_eq!(engine.settings().snapshot().folder("roms"), &held);
        assert!(folders.read().await.folder("roms").is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    /// A config the daemon refuses to write refuses the add after its patterns
    /// were recorded: nothing reached the file, so the patterns go with it, and
    /// the folder added again later starts from the patterns its new add
    /// carries, not from this one's.
    #[tokio::test]
    async fn an_add_refused_before_its_config_was_written_leaves_no_pattern() {
        let root = temp_root("refused-add");
        let config_dir = root.join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(config_dir.join("sync-folders.yaml"), b"{ not: [ yaml").unwrap();

        let (refused, engine, folders) = add_roms_folder(&root, &config_dir).await;

        assert!(
            matches!(refused, Err(AddFolderError::Internal(_))),
            "{refused:?}"
        );
        assert_eq!(
            engine.settings().snapshot().folder("roms"),
            &crate::scan::ignore::NO_RULES
        );
        assert!(folders.read().await.folder("roms").is_none());

        std::fs::remove_dir_all(&root).ok();
    }

    /// A save that failed while writing may have left the folder in the file,
    /// and a restart would bring it back: its patterns stay recorded, so that
    /// folder never walks without them.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_add_whose_config_write_failed_keeps_its_patterns() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("unsaved-add");
        let config_dir = root.join("config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let (failed, engine, folders) = add_roms_folder(&root, &config_dir).await;

        std::fs::set_permissions(&config_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(failed, Err(AddFolderError::Internal(_))),
            "{failed:?}"
        );
        assert_eq!(
            engine.settings().snapshot().folder("roms"),
            &FolderRules {
                mode: syncden_ipc_contract::folders::FolderMode::Only,
                include: vec!["*.sav".to_owned()],
                ignore: vec!["*.nds".to_owned()],
            }
        );
        assert!(folders.read().await.folder("roms").is_none());

        std::fs::remove_dir_all(&root).ok();
    }

    /// The selection rule: an un-ignore lifts only the rows no remaining pattern
    /// matches. `kept.log` is still covered by `*.log`, so it stays `ignored`
    /// however present it is; `notes.txt` is free and comes back.
    #[tokio::test]
    async fn restore_unignored_leaves_a_row_a_remaining_pattern_still_matches() {
        let root = temp_root("still-matched");
        std::fs::write(root.join("kept.log"), b"log").unwrap();
        std::fs::write(root.join("notes.txt"), b"abc").unwrap();
        let engine = engine_with_root("f", &root).await;
        track_then_ignore(&engine, "kept.log").await;
        track_then_ignore(&engine, "notes.txt").await;
        // The retuned ignorer: `notes.txt` was removed from the set, `*.log` stays.
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["*.log"]),
        );

        engine
            .retrack_unignored("f", None, RetrackCause::PatternRemoved)
            .await;

        assert_eq!(
            status_of(&engine, "kept.log").await,
            Some(FileStatus::Ignored),
            "a row a remaining pattern matches stays ignored"
        );
        // `pending`, not `synced`: these rows never confirmed a relay version.
        assert_eq!(
            status_of(&engine, "notes.txt").await,
            Some(FileStatus::Pending),
            "the freed row is re-tracked"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// Of two freed rows, the one whose file the user removed while it was
    /// ignored is dropped (nothing left to tombstone), and the one still on
    /// disk is restored.
    #[tokio::test]
    async fn restore_unignored_drops_the_row_of_a_file_removed_while_ignored() {
        let root = temp_root("removed-while-ignored");
        std::fs::write(root.join("here.txt"), b"abc").unwrap();
        let engine = engine_with_root("f", &root).await;
        track_then_ignore(&engine, "here.txt").await;
        track_then_ignore(&engine, "gone.txt").await; // never written to disk
        engine.set_ignorer("f".to_owned(), crate::scan::ignore::Ignorer::new(&[]));

        engine
            .retrack_unignored("f", None, RetrackCause::PatternRemoved)
            .await;

        assert_eq!(
            status_of(&engine, "here.txt").await,
            Some(FileStatus::Pending),
            "the row whose file is still there is re-tracked"
        );
        assert_eq!(
            status_of(&engine, "gone.txt").await,
            None,
            "the row of the removed file is dropped, not restored to a tombstonable status"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    /// A `!` line added after `*` brings back the rows it now includes, and
    /// only those.
    #[tokio::test]
    async fn adding_a_negation_restores_ignored_rows() {
        let root = temp_root("negation-added");
        std::fs::write(root.join("slot.sav"), b"save").unwrap();
        std::fs::write(root.join("rom.nds"), b"rom").unwrap();
        let engine = engine_with_root("f", &root).await;
        track_then_ignore(&engine, "slot.sav").await;
        track_then_ignore(&engine, "rom.nds").await;
        engine.set_ignorer(
            "f".to_owned(),
            crate::scan::ignore::Ignorer::new(&["*", "!*.sav"]),
        );

        engine
            .retrack_unignored("f", None, RetrackCause::PatternRemoved)
            .await;

        assert_eq!(
            status_of(&engine, "slot.sav").await,
            Some(FileStatus::Pending)
        );
        assert_eq!(
            status_of(&engine, "rom.nds").await,
            Some(FileStatus::Ignored)
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// Dropping the `!` line skips the save again: its row is untracked, never
    /// tombstoned.
    #[tokio::test]
    async fn removing_a_negation_untracks_without_tombstoning() {
        let root = temp_root("negation-removed");
        std::fs::write(root.join("slot.sav"), b"save").unwrap();
        let engine = engine_with_root("f", &root).await;
        engine
            .db()
            .upsert_watched(
                "f".to_owned(),
                "slot.sav".to_owned(),
                "h1".to_owned(),
                4,
                5,
                false,
                None,
            )
            .await
            .unwrap();
        engine.set_ignorer("f".to_owned(), crate::scan::ignore::Ignorer::new(&["*"]));

        assert_eq!(engine.cleanup_ignored("f").await, 1);

        assert_eq!(
            status_of(&engine, "slot.sav").await,
            Some(FileStatus::Ignored)
        );
        assert!(root.join("slot.sav").exists());
        std::fs::remove_dir_all(&root).ok();
    }
}
