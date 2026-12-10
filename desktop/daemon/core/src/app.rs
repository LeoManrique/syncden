//! Lifecycle and bootstrap. [`boot`] resolves the [`Config`] once and brings
//! the core up in a fixed order (config dir, single-instance lock, offline core,
//! sync engine) to a ready [`AppState`]; [`run`] then serves the IPC socket.
//! Steps that claim a process-wide resource run only for [`HostKind::Daemon`].
//! Offline-core steps log and continue, so the socket always comes up. Per
//! folder the watcher is armed before the walk, and the boot walk finishes
//! before the settings bootstrap, the initial reconcile and the re-register and
//! poll loops start. Spawned tasks end when their tokio runtime shuts down.

mod reconcile_scheduler;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::auth_provider::TokenProvider;
use crate::config::Config;
use crate::config::folders::{Folders, FoldersFile};
use crate::config::keystore;
use crate::db::{self, DbHandle};
use crate::error::BootstrapError;
use crate::ipc::{self, AppState};
// `os::set_mode` is only called inside `#[cfg(unix)]` blocks; on Windows the
// alias is unused (the project denies warnings).
#[cfg(unix)]
use crate::os;
use crate::os::single_instance::SingleInstance;
use crate::os::stop_signal::StopSignals;
use crate::relay::{self, RelayClient};
use crate::scan;
use crate::shutdown::{Shutdown, Trigger};
use crate::sync::{self, SyncEngine};
use crate::watch;
use crate::{HostKind, RunArgs};

use reconcile_scheduler::{run_reconcile, spawn_poll_loop};

/// The on-disk `SQLite` database file name under the config dir.
pub(crate) const DB_FILE: &str = "syncden.db";

/// Create the config dir if missing and, on Unix, make it owner-only (0700):
/// it holds the auth tokens, the vault key and the ledger.
fn create_config_dir(cfg: &Config) -> Result<(), BootstrapError> {
    let failed = |source| BootstrapError::CreateConfigDir {
        path: cfg.config_dir().to_path_buf(),
        source,
    };
    std::fs::create_dir_all(cfg.config_dir()).map_err(failed)?;
    #[cfg(unix)]
    os::set_mode(
        cfg.config_dir(),
        rustix::fs::Mode::from_bits_truncate(0o700),
    )
    .map_err(failed)?;
    Ok(())
}

/// Claim what a run owns before it reads any state: the open-file limit, the
/// config dir and the single-instance lock, which is returned.
fn claim_run_resources(cfg: &Config) -> Result<SingleInstance, BootstrapError> {
    // Step 1b: raise the open-file limit before anything opens a file or arms a watch.
    if cfg.host() == HostKind::Daemon {
        crate::os::open_files::raise_open_file_limit();
    }

    // Step 2: create the config dir (0700 on Unix) before any other use.
    create_config_dir(cfg)?;

    // Step 3: single-instance lock + pid file.
    SingleInstance::acquire(cfg)
}

/// A booted core: the engine runs, and [`AppState`] is ready for a router.
///
/// The single-instance claim lives here, so it ends with the run and not with
/// the process.
pub(crate) struct Booted {
    cfg: Config,
    state: AppState,
    /// The daemon's launch-at-login reconcile, still running on the blocking
    /// pool when boot returns (`None` inside an app).
    autostart: Option<tokio::task::JoinHandle<()>>,
    _instance: SingleInstance,
}

impl Booted {
    /// The state every IPC handler runs against.
    pub(crate) fn state(&self) -> &AppState {
        &self.state
    }

    /// Serve the IPC router on the local socket until graceful shutdown (`Ok`)
    /// or a listener failure (`Err`), then wait for the boot's autostart
    /// reconcile, which the shutdown signal cannot cancel.
    async fn serve(self) -> Result<(), crate::error::IpcError> {
        let shutdown = Arc::clone(self.state.shutdown());
        let served = ipc::serve(&self.cfg, self.state.clone(), shutdown).await;
        if let Some(autostart) = self.autostart {
            // A panic inside it is already logged by the panic hook.
            let _ = autostart.await;
        }
        served
    }
}

/// Run the daemon lifecycle to completion.
pub async fn run(args: RunArgs) -> anyhow::Result<()> {
    // Installed first, so a stop signal during boot is queued instead of ending the process.
    let signals = StopSignals::install()?;
    let booted = boot(args).await?;
    spawn_stop_signal_listener(signals, Arc::clone(booted.state().shutdown()));
    booted.serve().await?;
    tracing::info!("syncdend shut down cleanly");
    Ok(())
}

/// The run's first line: where its state lives, how clients reach it, and
/// what runs it. Only the daemon serves the IPC socket; an app embedding the
/// core calls its router in process.
fn log_start(cfg: &Config, is_daemon: bool) {
    let socket = if is_daemon {
        cfg.socket_path().display().to_string()
    } else {
        "none (in process)".to_owned()
    };
    tracing::info!(
        config_dir = %cfg.config_dir().display(),
        socket = %socket,
        version = cfg.version(),
        host = ?cfg.host(),
        "syncdend starting"
    );
}

/// Boot the core up to a live engine and a ready [`AppState`].
pub(crate) async fn boot(args: RunArgs) -> Result<Booted, BootstrapError> {
    // Step 1: resolve the config once; the environment is read, never mutated.
    let cfg = Config::resolve(&args)?;
    let log_file = args.log_file;
    let is_daemon = cfg.host() == HostKind::Daemon;
    log_start(&cfg, is_daemon);

    // Steps 1b to 3.
    let instance = claim_run_resources(&cfg)?;

    // From here on every step logs and continues, so the socket server always comes up.
    let (cfg, folders_file) = load_folders_seam(cfg, &args.folder_roots);

    let autostart = is_daemon.then(|| reconcile_autostart_seam(cfg.config_dir()));

    let db = open_db_seam(cfg.config_dir()).await;
    prune_dropped_folders_seam(db.as_ref(), &folders_file, cfg.folders()).await;
    // Loaded from the local mirror so the boot walk prunes with the last-synced patterns.
    let settings = match db.as_ref() {
        Some(db) => Some(crate::settings::SettingsStore::load(db.clone()).await),
        None => None,
    };

    // Created before anything that publishes, even with no engine.
    let bus = Arc::new(crate::events::EventBus::new());
    if let Some(db) = db.as_ref() {
        db.publish_queue_changes_to(Arc::clone(&bus));
    }
    // Subscribed before the token provider exists: the bus has no replay.
    let auth_events =
        bus.subscribe_internal(&[syncden_ipc_contract::events::EventKind::AuthChanged]);
    let relay_events =
        bus.subscribe_internal(&[syncden_ipc_contract::events::EventKind::RelayStatusChanged]);

    let device_id = configured_device_id(&cfg);

    // The one relay-JWT source and the only writer of `auth.json`, shared by every relay caller.
    let token_provider = Arc::new(TokenProvider::load(
        cfg.config_dir(),
        cfg.relay_url().to_owned(),
        device_id.clone(),
        Arc::clone(cfg.auth()),
        Some(bus.clone()),
    ));
    adopt_renewed_accounts(&token_provider, db.clone());

    // The poll loop waits on this handle: the poll is the one relay call that needs the device row.
    let boot_registration = register_on_boot_seam(&cfg, token_provider.clone());

    let counters = Arc::new(crate::metrics::SyncCounters::new());

    // Created even with no engine, so the relay and login routes always have them.
    let relay_state = Arc::new(crate::relay_state::RelayState::new());
    let netmon = crate::netmon::NetworkMonitor::spawn(
        cfg.relay_url(),
        cfg.reachability_file().map(std::path::Path::to_path_buf),
    );

    // The authoritative folder config, shared by the IPC routes and the engine's re-tunes.
    let folders_handle = Arc::new(RwLock::new(cfg.folders().cloned().unwrap_or_default()));

    let engine_manager = start_sync_engine_seam(
        &cfg,
        db.as_ref(),
        counters.clone(),
        &bus,
        &relay_state,
        token_provider.clone(),
        settings.as_ref(),
        &folders_handle,
        &netmon,
        boot_registration,
    )
    .await;

    // Step 4: shared shutdown signal + application state.
    let shutdown = Arc::new(Shutdown::new());

    let (engine, watcher_manager) = match engine_manager {
        Some((engine, manager)) => (Some(engine), Some(manager)),
        None => (None, None),
    };

    spawn_metrics_listener(
        &cfg,
        db.clone(),
        counters.clone(),
        watcher_manager.clone(),
        &shutdown,
    );

    spawn_token_keepalive(engine.clone(), &shutdown);

    let relay_url = cfg.relay_url().to_owned();

    let state = AppState::new(
        cfg.version(),
        shutdown.clone(),
        db,
        folders_handle,
        counters,
        engine,
        watcher_manager,
        folders_file,
        bus,
        relay_url,
        device_id,
        cfg.device_name(),
        relay_state,
        netmon.subscribe(),
        log_file,
        Arc::clone(cfg.auth()),
        token_provider,
    );

    ipc::relay::spawn_status_publisher(state.clone(), shutdown.clone(), auth_events);
    ipc::sync_activity::spawn_activity_publisher(state.clone(), shutdown.clone(), relay_events);

    // `config:changed` for ignore patterns another device edited.
    ipc::folders::spawn_remote_settings_publisher(state.clone(), shutdown.clone());

    Ok(Booted {
        cfg,
        state,
        autostart,
        _instance: instance,
    })
}

/// Load `sync-folders.yaml`, attach it to the [`Config`] and return the
/// [`FoldersFile`] every later write goes through. A missing file starts an
/// empty config with a new device id; a damaged one is left untouched, loads no
/// folder and refuses every write until it is repaired.
fn load_folders_seam(
    cfg: Config,
    folder_roots: &HashMap<String, PathBuf>,
) -> (Config, Arc<FoldersFile>) {
    let (file, mut folders) = FoldersFile::open(cfg.config_dir());

    if let Some(damage) = file.damage() {
        tracing::error!(
            path = %damage.path().display(),
            reason = %damage.reason().as_str(),
            error = %damage.error(),
            "sync-folders.yaml is damaged: keeping it EXACTLY as it is — no folders are synced, \
             no device id is minted and every configuration write is refused until the file is \
             repaired or removed and the daemon restarted"
        );
        return (cfg.with_folders(folders), Arc::new(file));
    }

    if file.is_fresh_install() {
        tracing::info!("no sync-folders.yaml yet; starting with an empty config (onboarding)");
    }

    let provisioned = folders.ensure_device_id();
    let relocated = relocate_folders(&mut folders, folder_roots);
    if (provisioned || relocated)
        && let Err(e) = file.save(&folders)
    {
        tracing::warn!(error = %e, "could not write sync-folders.yaml back; continuing");
    }

    tracing::info!(
        device_id = %folders.relay().device_id,
        folders = folders.sync_folders().len(),
        "loaded sync configuration"
    );
    (cfg.with_folders(folders), Arc::new(file))
}

/// Point each configured folder at the root the host resolved for this run
/// ([`RunArgs::folder_roots`]); returns whether a stored path changed. A root
/// that is not UTF-8 or that [`crate::folder_ops::relocation_refused`] refuses
/// is skipped and the folder keeps its stored path; the check repeats until
/// no root is refused.
fn relocate_folders(folders: &mut Folders, folder_roots: &HashMap<String, PathBuf>) -> bool {
    let mut roots: BTreeMap<&str, &str> = BTreeMap::new();
    for (id, root) in folder_roots {
        let Some(path) = root.to_str() else {
            tracing::warn!(folder = %id, path = %root.display(), "host-resolved folder root is not UTF-8; keeping the stored path");
            continue;
        };
        if folders.folder(id).is_none() {
            tracing::debug!(folder = %id, "host resolved a root for a folder not configured; ignored");
            continue;
        }
        roots.insert(id, path);
    }
    loop {
        let mut trial = folders.clone();
        for (id, path) in &roots {
            trial.relocate(id, path);
        }
        let refused: Vec<&str> = roots
            .iter()
            .filter_map(|(id, path)| {
                let reason = crate::folder_ops::relocation_refused(&trial, id, path)?;
                tracing::warn!(folder = %id, path = %path, reason = %reason, "host-resolved folder root refused; keeping the stored path");
                Some(*id)
            })
            .collect();
        if refused.is_empty() {
            break;
        }
        for id in refused {
            roots.remove(id);
        }
    }
    let mut changed = false;
    for (id, path) in roots {
        if folders.relocate(id, path) == Some(true) {
            tracing::info!(folder = %id, path = %path, "folder root moved to the host-resolved path");
            changed = true;
        }
    }
    changed
}

/// Reconcile the launch-at-login registration with the device-local preference
/// on the blocking pool; [`Booted::serve`] awaits it before the run ends.
fn reconcile_autostart_seam(config_dir: &std::path::Path) -> tokio::task::JoinHandle<()> {
    let config_dir = config_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        crate::autostart::reconcile_on_boot(&config_dir);
    })
}

/// Open the database with [`db::open`]; a failure logs and yields `None`.
async fn open_db_seam(config_dir: &std::path::Path) -> Option<DbHandle> {
    match db::open(&config_dir.join(DB_FILE)).await {
        Ok(handle) => Some(handle),
        Err(e) => {
            tracing::warn!(error = %e, "could not open database; continuing without it");
            None
        }
    }
}

/// Delete the rows of every folder the config no longer lists, before anything
/// reads them. Skipped when the config file is damaged; a failure is logged
/// and the rows are kept.
async fn prune_dropped_folders_seam(
    db: Option<&DbHandle>,
    file: &FoldersFile,
    folders: Option<&Folders>,
) {
    let (Some(db), Some(folders)) = (db, folders) else {
        return;
    };
    if file.damage().is_some() {
        return;
    }
    let keep = folders.sync_folders().keys().cloned().collect();
    match db.prune_folders_except(keep).await {
        Ok(pruned) => {
            for folder_id in pruned {
                tracing::info!(folder_id = %folder_id, "folder dropped from the config: pruned its ledger");
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not prune the ledger of folders dropped from the config; keeping it");
        }
    }
}

/// The boot folder pass: per folder, arm the watcher and then walk it
/// ([`watch::arm_and_scan_folders`]), then log the totals. Never aborts the boot.
async fn run_boot_folder_pass_seam(
    manager: &watch::WatcherManager,
    engine: &SyncEngine,
    folders: &Folders,
) {
    let report = watch::arm_and_scan_folders(manager, engine, folders).await;
    tracing::info!(
        folders = report.folders,
        scanned = report.scanned,
        hashed = report.hashed,
        reused = report.reused,
        new = report.new,
        modified = report.modified,
        moved = report.moved,
        deleted = report.deleted,
        superseded = report.superseded,
        errors = report.errors,
        held = report.held,
        "startup scan complete"
    );
}

/// This device's configured id, empty when no sync configuration loaded.
fn configured_device_id(cfg: &Config) -> String {
    cfg.folders()
        .map(|f| f.relay().device_id.clone())
        .unwrap_or_default()
}

/// Register this device with the relay on boot, in a background task that only
/// logs failures. Skipped when no sync configuration loaded or the device id is
/// empty; a configuration with no folders still registers. The returned
/// [`BootRegistration`] settles when the attempt is over.
fn register_on_boot_seam(cfg: &Config, provider: Arc<TokenProvider>) -> BootRegistration {
    // An early return drops the sender, which settles the handle at once.
    let (settled_tx, settled_rx) = tokio::sync::watch::channel(false);
    let handle = BootRegistration(settled_rx);
    let relay_url = cfg.relay_url();

    let Some(folders) = cfg.folders() else {
        tracing::warn!("no sync configuration loaded, skipping device registration");
        return handle;
    };
    let device_id = folders.relay().device_id.clone();
    if device_id.is_empty() {
        tracing::warn!("device id is empty, skipping device registration");
        return handle;
    }

    // The subscribe set: the relay tells this device only about these folders.
    let folder_ids: Vec<String> = folders.sync_folders().keys().cloned().collect();
    let relay_url = relay_url.to_owned();
    let device_name = cfg.device_name().to_owned();

    tokio::spawn(async move {
        register_boot_device(provider, relay_url, device_id, device_name, folder_ids).await;
        let _ = settled_tx.send(true);
    });
    handle
}

/// The boot registration attempt itself: build the client and POST
/// `/api/v1/devices`, logging every outcome. Kept separate so an early return
/// here cannot skip the [`BootRegistration`] signal.
async fn register_boot_device(
    provider: Arc<TokenProvider>,
    relay_url: String,
    device_id: String,
    device_name: String,
    folder_ids: Vec<String>,
) {
    let Some(client) = build_relay_client(provider, &relay_url, &device_id, &device_name).await
    else {
        return;
    };

    let folder_count = folder_ids.len();
    match relay::register_on_boot(&client, &device_id, folder_ids).await {
        Ok(resp) => tracing::info!(
            device_id = %device_id,
            relay_device_id = %resp.device_id,
            status = %resp.status,
            folders = folder_count,
            "device registered with relay"
        ),
        Err(e) => tracing::warn!(
            error = %e,
            device_id = %device_id,
            "device registration failed; continuing"
        ),
    }
}

/// How long [`spawn_poll_loop`] waits for the boot registration attempt before
/// polling anyway. Longer than the client's 12 s of retry delays, and well
/// below the time the status surface allows before it reports offline.
const BOOT_REGISTRATION_GRACE: std::time::Duration = std::time::Duration::from_secs(15);

/// A handle on the boot device-registration attempt. It gates the poll loop,
/// whose `GET /api/v1/sync/tasks` is answered 403 until the relay knows this
/// device. `true` or a closed channel both mean the attempt is over.
#[derive(Clone, Debug)]
struct BootRegistration(tokio::sync::watch::Receiver<bool>);

impl BootRegistration {
    /// Wait until the boot registration attempt has finished, successfully or
    /// not, or until `grace` elapses.
    async fn settled(&self, grace: std::time::Duration) {
        let mut rx = self.0.clone();
        // A dropped sender and a timeout both mean there is nothing left to wait for.
        let _ = tokio::time::timeout(grace, async {
            let _ = rx.wait_for(|settled| *settled).await;
        })
        .await;
    }
}

/// Spawn the Prometheus `/metrics` listener when `SYNCDEN_METRICS_ADDR` is set.
/// It serves until `shutdown` fires; a bind failure is logged and never fatal.
fn spawn_metrics_listener(
    cfg: &Config,
    db: Option<DbHandle>,
    counters: Arc<crate::metrics::SyncCounters>,
    watches: Option<Arc<watch::WatcherManager>>,
    shutdown: &Arc<Shutdown>,
) {
    let Some(addr) = cfg.metrics_addr() else {
        return;
    };
    let addr = addr.to_owned();
    let state = crate::metrics::MetricsState::new(db, counters, watches);
    let shutdown = shutdown.clone();
    tokio::spawn(async move {
        crate::metrics::serve(&addr, state, shutdown).await;
    });
}

/// Build a provider-backed [`RelayClient`] carrying `device_id` and
/// `device_name`. Built even when signed out; returns `None`, logged, only when
/// the client cannot be built.
async fn build_relay_client(
    provider: Arc<TokenProvider>,
    relay_url: &str,
    device_id: &str,
    device_name: &str,
) -> Option<RelayClient> {
    if !provider.authenticated().await {
        tracing::warn!(
            "auth.json missing or relay_jwt empty; attaching an empty Bearer (relay will 401)"
        );
    }
    match RelayClient::with_provider(
        relay_url.to_owned(),
        provider,
        device_id.to_owned(),
        device_name.to_owned(),
    ) {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %e, "could not build relay client; continuing");
            None
        }
    }
}

/// Record the account of each renewed session as the database's owner when
/// none is recorded yet ([`crate::db::account_owner::adopt`]). Does nothing
/// without a database.
fn adopt_renewed_accounts(provider: &TokenProvider, db: Option<DbHandle>) {
    let Some(db) = db else {
        return;
    };
    provider.on_renewed_account(Box::new(move |account_id| {
        let db = db.clone();
        tokio::spawn(async move {
            match db.adopt_account(account_id.clone()).await {
                Ok(true) => tracing::info!(
                    account_id,
                    "recorded the renewed session's account as the sync state's owner"
                ),
                Ok(false) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "could not record the renewed session's account");
                }
            }
        });
    }));
}

/// Spawn the 1-second token keepalive: each tick lets the current relay
/// client refresh its token proactively, so a stalled poll loop cannot let it
/// expire. Does nothing without an engine.
fn spawn_token_keepalive(engine: Option<SyncEngine>, shutdown: &Arc<Shutdown>) {
    let Some(engine) = engine else {
        return;
    };
    let shutdown = shutdown.clone();
    tokio::spawn(async move {
        let mut tick = crate::timer::every(std::time::Duration::from_secs(1));
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                _ = tick.tick() => {
                    if let Some(client) = engine.relay() {
                        client.keepalive().await;
                    }
                }
            }
        }
    });
}

/// Load the vault key when `relay.encryption_enabled` is set and `crypto.json`
/// holds a valid key. Otherwise `None`, logged, and folders run unencrypted.
fn load_encryption(cfg: &Config, folders: &Folders) -> Option<crate::crypto::VaultKey> {
    if !folders.relay().encryption_enabled {
        return None;
    }
    match keystore::load(cfg.config_dir()) {
        Ok(Some(key)) => {
            tracing::info!("encryption enabled: vault key loaded from crypto.json");
            Some(key)
        }
        Ok(None) => {
            tracing::warn!(
                "encryption_enabled is set but crypto.json has no vault key; folders run UNENCRYPTED"
            );
            None
        }
        Err(e) => {
            tracing::warn!(error = %e, "could not load crypto.json; folders run UNENCRYPTED");
            None
        }
    }
}

/// Start the sync engine, the watchers, the boot folder pass and the relay
/// tasks. Without a relay client the engine runs scan-only. Returns `None`
/// when there is no database, folder config or settings store.
#[expect(
    clippy::too_many_arguments,
    reason = "the boot seam threads every engine collaborator (cfg/db/counters/bus/relay_state/token_provider/settings/folders_handle/netmon/boot_registration) in one place"
)]
async fn start_sync_engine_seam(
    cfg: &Config,
    db: Option<&DbHandle>,
    counters: Arc<crate::metrics::SyncCounters>,
    bus: &Arc<crate::events::EventBus>,
    relay_state: &Arc<crate::relay_state::RelayState>,
    token_provider: Arc<TokenProvider>,
    settings: Option<&Arc<crate::settings::SettingsStore>>,
    folders_handle: &Arc<RwLock<Folders>>,
    netmon: &crate::netmon::NetworkMonitor,
    boot_registration: BootRegistration,
) -> Option<(SyncEngine, std::sync::Arc<watch::WatcherManager>)> {
    let (Some(db), Some(folders), Some(settings)) = (db, cfg.folders(), settings) else {
        tracing::info!("sync engine not started (no db, no folders, or no settings store)");
        return None;
    };

    let snapshot = settings.snapshot();
    let mut roots: HashMap<String, PathBuf> = HashMap::new();
    let mut ignorers: HashMap<String, scan::Ignorer> = HashMap::new();
    for (id, entry) in folders.sync_folders() {
        roots.insert(id.clone(), PathBuf::from(&entry.path));
        ignorers.insert(
            id.clone(),
            scan::Ignorer::effective(snapshot.user(), snapshot.folder(id)),
        );
    }

    let device_id = folders.relay().device_id.as_str();
    let relay_client = if device_id.is_empty() {
        tracing::info!("no device id yet; sync engine runs in scan-only mode");
        None
    } else {
        build_relay_client(
            token_provider,
            cfg.relay_url(),
            device_id,
            cfg.device_name(),
        )
        .await
    };
    let online = relay_client.is_some();

    let encryption = load_encryption(cfg, folders);

    let (engine, wake_rx) = SyncEngine::new(
        db.clone(),
        relay_client,
        roots,
        ignorers,
        counters,
        encryption,
        Some(bus.clone()),
        settings.clone(),
    );
    let engine = engine.with_relay_state(relay_state.clone());
    hold_unreconciled_folders(&engine, db, folders).await;

    tokio::spawn(sync::engine::run_upload_worker(engine.clone(), wake_rx));
    spawn_own_writes_cleanup(engine.clone());

    // No folder is armed yet: the boot folder pass below arms each one.
    let manager = watch::start_watchers(
        &engine,
        cfg.watch_fault_dir().map(std::path::Path::to_path_buf),
        cfg.watch_mode(),
    );
    crate::folder_ops::spawn_folder_resets(&engine, &manager, folders_handle);

    // Awaited before every relay-facing task below, which must not start before it.
    run_boot_folder_pass_seam(&manager, &engine, folders).await;

    // The relay tasks re-read the swappable client each tick, so a later login activates them.
    if online {
        crate::netmon::mark_connecting_or_offline(
            relay_state,
            netmon.current(),
            crate::db::time::nanos_to_wire(crate::db::time::now_utc_nanos()),
        );
    }
    // For the one-shot boot tasks only; the loops read `engine.folder_ids()` each tick.
    let folder_ids: Vec<String> = folders.sync_folders().keys().cloned().collect();
    spawn_bootstrap_settings(engine.clone(), folders_handle.clone(), folder_ids.clone());
    spawn_initial_reconcile(engine.clone(), folder_ids);
    spawn_reregister_loop(engine.clone());
    spawn_poll_loop(
        engine.clone(),
        folders_handle.clone(),
        cfg.poll_interval(),
        cfg.safety_net_interval(),
        relay_state.clone(),
        netmon.subscribe(),
        boot_registration,
    );

    Some((engine, manager))
}

/// Bootstrap the settings store: when online, pull the user scope and each
/// folder's scope and re-tune the folders that changed, then open the upload
/// gate. Offline, open the gate at once.
fn spawn_bootstrap_settings(
    engine: SyncEngine,
    folders: Arc<RwLock<Folders>>,
    folder_ids: Vec<String>,
) {
    tokio::spawn(async move {
        let Some(relay) = engine.relay() else {
            engine.settings().mark_ready();
            return;
        };
        let mut scopes = Vec::with_capacity(folder_ids.len() + 1);
        scopes.push(crate::settings::USER_SCOPE.to_owned());
        scopes.extend(
            folder_ids
                .iter()
                .map(|id| crate::settings::folder_scope(id)),
        );
        let changed = engine.settings().bootstrap_pull(&relay, &scopes).await;
        if !changed.is_empty() {
            crate::folder_ops::retune_after_settings_change(&engine, &folders, &changed).await;
        }
        engine.settings().mark_ready();
    });
}

/// How often the device re-registers, so a restarted relay re-learns it.
const REREGISTER_INTERVAL: std::time::Duration = std::time::Duration::from_mins(1);

/// Spawn the periodic re-registration loop: the first tick delivers pending
/// folder leaves, and each later tick announces the live folder set through
/// [`SyncEngine::announce_folders`]. A failure is retried on the next tick.
fn spawn_reregister_loop(engine: SyncEngine) {
    tokio::spawn(async move {
        let mut tick = crate::timer::every(REREGISTER_INTERVAL);
        tick.tick().await;
        engine.deliver_leaves().await;
        loop {
            tick.tick().await;
            match engine.announce_folders().await {
                Ok(()) => tracing::debug!("device re-registered with relay"),
                Err(e) => {
                    tracing::debug!(error = %e, "periodic re-registration failed; will retry next interval");
                }
            }
        }
    });
}

/// Spawn the own-write record's periodic cleanup, which keeps it bounded.
fn spawn_own_writes_cleanup(engine: SyncEngine) {
    tokio::spawn(async move {
        let mut tick = crate::timer::every(sync::CLEANUP_EVERY);
        loop {
            tick.tick().await;
            engine.own_writes().cleanup();
        }
    });
}

/// Hold the uploads of every folder that has not finished its first reconcile
/// ([`crate::db::reconciled_folders`]). Runs before the upload worker starts;
/// when the ledger cannot be read, every folder is held.
async fn hold_unreconciled_folders(engine: &SyncEngine, db: &DbHandle, folders: &Folders) {
    let reconciled = match db.reconciled_folders().await {
        Ok(reconciled) => reconciled,
        Err(e) => {
            tracing::warn!(error = %e, "could not read which folders are reconciled; holding every folder's uploads for its first reconcile");
            std::collections::HashSet::new()
        }
    };
    for (id, _) in folders.sync_folders() {
        if !reconciled.contains(id) {
            tracing::info!(folder = %id, "folder not reconciled yet; its uploads wait for its first reconcile");
            engine.hold_uploads_until_reconciled(id);
        }
    }
}

/// Run one reconcile per folder at startup, after the settings bootstrap.
/// Must be spawned after the boot folder pass: a reconcile reads the ledger,
/// never the disk.
fn spawn_initial_reconcile(engine: SyncEngine, folder_ids: Vec<String>) {
    // Taken before spawning, so the wait on the settings bootstrap counts as work.
    let work = engine.begin_work();
    tokio::spawn(async move {
        let _work = work;
        if engine.has_relay() {
            engine
                .settings()
                .wait_ready(crate::settings::BOOTSTRAP_GATE_TIMEOUT)
                .await;
        }
        for folder_id in folder_ids {
            // No debt is billed: the boot pass already covers every folder.
            let _ = run_reconcile(&engine, &folder_id).await;
        }
    });
}

/// Turn every stop signal into a [`Shutdown::request`] for the rest of the
/// process, so a repeated signal is logged instead of ending it.
fn spawn_stop_signal_listener(mut signals: StopSignals, shutdown: Arc<Shutdown>) {
    tokio::spawn(async move {
        loop {
            shutdown.request(Trigger::Signal(signals.recv().await));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handle releases the waiter when the registration attempt finishes.
    #[tokio::test(start_paused = true)]
    async fn boot_registration_settles_on_the_attempt_finishing() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let handle = BootRegistration(rx);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let _ = tx.send(true);
        });
        let started = tokio::time::Instant::now();
        handle.settled(BOOT_REGISTRATION_GRACE).await;
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(3));
    }

    /// A dropped sender (no attempt made) settles the handle at once.
    #[tokio::test(start_paused = true)]
    async fn boot_registration_settles_when_no_attempt_is_made() {
        let handle = {
            let (tx, rx) = tokio::sync::watch::channel(false);
            drop(tx);
            BootRegistration(rx)
        };
        let started = tokio::time::Instant::now();
        handle.settled(BOOT_REGISTRATION_GRACE).await;
        assert_eq!(started.elapsed(), std::time::Duration::ZERO);
    }

    /// An attempt that outlives the grace stops holding the waiter.
    #[tokio::test(start_paused = true)]
    async fn boot_registration_gives_up_after_the_grace() {
        let (tx, rx) = tokio::sync::watch::channel(false);
        let handle = BootRegistration(rx);
        let started = tokio::time::Instant::now();
        handle.settled(BOOT_REGISTRATION_GRACE).await;
        assert_eq!(started.elapsed(), BOOT_REGISTRATION_GRACE);
        drop(tx);
    }
}
