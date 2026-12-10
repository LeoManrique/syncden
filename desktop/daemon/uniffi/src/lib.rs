//! The core as a shared library for a mobile app.
//!
//! A thin binding over [`syncden_core::embedded`]: the app starts a run, calls
//! the IPC routes as functions, receives the event stream through a callback,
//! and stops the run. Requests, replies and events are the IPC contract's own
//! JSON. The exported functions act on at most one run per process.

#![allow(
    unsafe_code,
    reason = "the UniFFI scaffolding is this library's C ABI, and `android_trust` exports a `no_mangle` JNI symbol"
)]

use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use syncden_core::RunArgs;
use syncden_core::embedded::{CallError, EmbeddedCore, StartError};
use syncden_core::logging::{self, Logging};

uniffi::setup_scaffolding!();

#[cfg(target_os = "android")]
mod android_trust;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod host_log;
#[cfg(any(target_os = "ios", test))]
mod log_entries;
#[cfg(target_os = "android")]
mod logcat;
#[cfg(target_os = "ios")]
mod unified_log;

/// What the app decides about a run. Everything else is the core's own
/// configuration, read from `config_dir`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct CoreConfig {
    /// The directory that holds the core's state (folder configuration,
    /// credentials, ledger, log): the app's private files directory.
    pub config_dir: String,
    /// The relay to sync through. `None` is the managed relay.
    #[uniffi(default = None)]
    pub relay_url: Option<String>,
    /// How often the core polls the relay for remote changes, in seconds.
    /// `None` is the core's default.
    #[uniffi(default = None)]
    pub poll_interval_secs: Option<u64>,
    /// What other devices call this one: the name it registers under and the
    /// label of its conflict copies. `None` is the machine's hostname, which
    /// on Android is "localhost" for every phone.
    #[uniffi(default = None)]
    pub device_name: Option<String>,
    /// Whether the core watches folders between the walks the app asks for.
    pub watch_mode: WatchMode,
    /// Where each folder's root is for this run, by folder id: the path the
    /// app resolved from the grant that reaches it. A folder left out keeps
    /// its stored path, so one whose grant is gone is held, never walked
    /// elsewhere. Empty where folder paths do not move (Android).
    #[uniffi(default)]
    pub folder_roots: HashMap<String, String>,
}

impl CoreConfig {
    fn into_run_args(self, log_file: Option<PathBuf>) -> RunArgs {
        RunArgs {
            relay_url: self.relay_url,
            poll_interval: self.poll_interval_secs.map(Duration::from_secs),
            device_name: self.device_name,
            watch_mode: self.watch_mode.into(),
            folder_roots: self
                .folder_roots
                .into_iter()
                .map(|(id, root)| (id, PathBuf::from(root)))
                .collect(),
            log_file,
            ..RunArgs::embedded(PathBuf::from(self.config_dir))
        }
    }
}

/// How the core watches folders inside an app. Either way the app decides
/// when a folder is walked (`POST /api/folders/{id}/sync`); the daemon's live
/// mode, with its periodic scans, is not offered to an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum WatchMode {
    /// A watcher is armed as an accelerator, and a folder whose watcher cannot
    /// arm reports `unarmed`. Android's mode (inotify).
    OnDemand,
    /// No watcher is armed, and every healthy folder reports `on_demand`.
    /// iOS's mode: its kqueue fallback takes one descriptor per file.
    Off,
}

impl From<WatchMode> for syncden_core::WatchMode {
    fn from(mode: WatchMode) -> Self {
        match mode {
            WatchMode::OnDemand => Self::OnDemand,
            WatchMode::Off => Self::Off,
        }
    }
}

/// A reply from an IPC route: what a desktop client reads from the socket.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct IpcResponse {
    /// The HTTP status code. Signed because that is the plain integer of the
    /// languages that read it (`Int` in Kotlin, where a `u16` is a `UShort`
    /// that does not compare with `200`).
    pub status: i32,
    /// The body: JSON for every route the contract declares.
    pub body: Vec<u8>,
}

/// Why a function of this library failed. The app receives the variant and
/// the message; a route's own failure is not one of these, it is an
/// [`IpcResponse`] with an error status.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum CoreError {
    /// [`start`] was called while a run is active.
    #[error("the core is already running")]
    AlreadyRunning,

    /// No run is active: none was started, or it stopped while the call was
    /// in flight.
    #[error("the core is not running")]
    NotRunning,

    /// The boot failed.
    #[error("the core could not start: {}", with_causes(.0))]
    StartFailed(#[source] StartError),

    /// The call is not one the router can answer: a malformed method or
    /// path, or the event stream route. A bug in the caller, never a state of
    /// the core.
    #[error(transparent)]
    CallRejected(CallError),

    /// The reply is larger than the contract lets a client read, so it was
    /// refused rather than handed over in part.
    #[error(transparent)]
    ReplyTooLarge(CallError),
}

impl From<CallError> for CoreError {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Stopped => Self::NotRunning,
            CallError::ReplyTooLarge => Self::ReplyTooLarge(error),
            rejected => Self::CallRejected(rejected),
        }
    }
}

/// An error and every cause under it, because the message is all that crosses
/// to the app.
fn with_causes(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        message.push_str(": ");
        message.push_str(&inner.to_string());
        cause = inner.source();
    }
    message
}

/// Why an [`EventSink`] did not take an event.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum EventSinkError {
    /// The app's implementation threw.
    #[error("the event sink failed: {0}")]
    Failed(String),
}

impl From<uniffi::UnexpectedUniFFICallbackError> for EventSinkError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed(error.reason)
    }
}

/// Where the app receives the event stream, implemented by the app.
#[uniffi::export(foreign)]
pub trait EventSink: Send + Sync {
    /// One event: the JSON envelope the desktop SSE stream carries (`id`,
    /// `type`, payload). The first event of a run is its `daemon:hello`.
    ///
    /// Called on a core thread. Hand the event over (a channel, a flow) and
    /// return: a slow sink loses events, and [`stop`] must never be called
    /// from inside it.
    ///
    /// # Errors
    ///
    /// Whatever the implementation throws. The core logs it and carries on
    /// with the next event.
    fn on_event(&self, json: String) -> Result<(), EventSinkError>;
}

/// The run of this process, if any.
struct Host {
    /// Held for the whole of a start or a stop, so the two never interleave.
    lifecycle: Mutex<()>,
    /// Held only to read or swap the run, so a call never waits on a boot.
    run: Mutex<Option<EmbeddedCore>>,
}

/// A poisoned lock still guards a consistent value here: both hold plain
/// data that is swapped whole.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Host {
    const fn new() -> Self {
        Self {
            lifecycle: Mutex::new(()),
            run: Mutex::new(None),
        }
    }

    fn start(
        &self,
        config: CoreConfig,
        log_file: Option<PathBuf>,
        sink: Arc<dyn EventSink>,
    ) -> Result<(), CoreError> {
        let _lifecycle = lock(&self.lifecycle);
        if lock(&self.run).is_some() {
            return Err(CoreError::AlreadyRunning);
        }
        let core =
            EmbeddedCore::start(config.into_run_args(log_file)).map_err(CoreError::StartFailed)?;
        // The run is published before its feed opens: an app that reacts to
        // the `daemon:hello` with a call must find the core running.
        let mut run = lock(&self.run);
        run.insert(core).forward_events(move |json| {
            if let Err(e) = sink.on_event(json) {
                tracing::warn!(error = %e, "the app's event sink refused an event");
            }
        });
        Ok(())
    }

    fn stop(&self) {
        let _lifecycle = lock(&self.lifecycle);
        let core = lock(&self.run).take();
        if let Some(core) = core {
            core.stop();
        }
    }

    fn is_running(&self) -> bool {
        lock(&self.run).is_some()
    }

    async fn ipc_call(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> Result<IpcResponse, CoreError> {
        // The guard is gone before the await: the reply future borrows nothing.
        let reply = lock(&self.run)
            .as_ref()
            .map(|core| core.call(method, path, body))
            .ok_or(CoreError::NotRunning)?;
        let reply = reply.await?;
        Ok(IpcResponse {
            status: i32::from(reply.status),
            body: reply.body,
        })
    }
}

static HOST: Host = Host::new();

/// The process-global logging, installed by the first [`start`] and kept until
/// the process ends, so the log file lives in the first start's config dir.
static LOGGING: OnceLock<Logging> = OnceLock::new();

/// Boot the core and return once it is ready for [`ipc_call`]. `sink`
/// receives the run's events, the `daemon:hello` first.
///
/// Blocks for the length of the boot, so call it off the main thread.
///
/// # Errors
///
/// [`CoreError::AlreadyRunning`], or [`CoreError::StartFailed`] with the
/// reason.
#[uniffi::export]
pub fn start(config: CoreConfig, sink: Arc<dyn EventSink>) -> Result<(), CoreError> {
    let logging = LOGGING.get_or_init(|| {
        // Where the core's log goes besides its file: logcat on Android, the
        // unified log on iOS.
        #[cfg(target_os = "android")]
        let host_layer = Some(logcat::layer());
        #[cfg(target_os = "ios")]
        let host_layer = Some(unified_log::layer());
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let host_layer = None;
        logging::init(
            Some(PathBuf::from(&config.config_dir).as_path()),
            host_layer,
        )
    });
    let log_file = logging.file().map(PathBuf::from);
    HOST.start(config, log_file, sink)
}

/// End the run; a no-op when none is active. When this returns the ledger is
/// closed and [`start`] may be called again.
///
/// Blocks for up to a few seconds, so call it off the main thread, and never
/// from inside [`EventSink::on_event`].
#[uniffi::export]
pub fn stop() {
    HOST.stop();
}

/// Whether a run is active.
#[uniffi::export]
#[must_use]
pub fn is_running() -> bool {
    HOST.is_running()
}

/// Call one IPC route: the request a desktop client would send over the
/// socket, answered by the same handler. `body` is the JSON request body,
/// empty for none.
///
/// # Errors
///
/// [`CoreError::NotRunning`], [`CoreError::CallRejected`] or
/// [`CoreError::ReplyTooLarge`].
#[uniffi::export]
pub async fn ipc_call(
    method: String,
    path: String,
    body: Vec<u8>,
) -> Result<IpcResponse, CoreError> {
    HOST.ipc_call(&method, &path, body).await
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::mpsc;

    use syncden_ipc_contract::routes;

    use super::*;

    /// A closed loopback port: every relay call fails at once, so the core
    /// runs offline.
    const UNREACHABLE_RELAY: &str = "http://127.0.0.1:9";

    fn temp_config_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "syncden-uniffi-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config_for(dir: &Path) -> CoreConfig {
        CoreConfig {
            config_dir: dir.to_string_lossy().into_owned(),
            relay_url: Some(UNREACHABLE_RELAY.to_owned()),
            poll_interval_secs: None,
            device_name: None,
            watch_mode: WatchMode::OnDemand,
            folder_roots: HashMap::new(),
        }
    }

    /// A sink that hands every event to the test.
    struct ChannelSink(Mutex<mpsc::Sender<String>>);

    impl EventSink for ChannelSink {
        fn on_event(&self, json: String) -> Result<(), EventSinkError> {
            let _ = lock(&self.0).send(json);
            Ok(())
        }
    }

    fn channel_sink() -> (Arc<dyn EventSink>, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        (Arc::new(ChannelSink(Mutex::new(tx))), rx)
    }

    /// Await a call the way an app does: on an executor that is not the
    /// core's.
    fn ping(host: &Host) -> Result<IpcResponse, CoreError> {
        let executor = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        executor.block_on(host.ipc_call("GET", routes::PING, Vec::new()))
    }

    #[test]
    fn a_run_answers_calls_and_opens_the_event_feed_with_the_hello() {
        let dir = temp_config_dir("run");
        let host = Host::new();
        let (sink, events) = channel_sink();
        host.start(config_for(&dir), None, sink).unwrap();
        assert!(host.is_running());

        assert_eq!(ping(&host).unwrap().status, 200);
        let hello = events.recv_timeout(Duration::from_secs(5)).unwrap();
        let hello: serde_json::Value = serde_json::from_str(&hello).unwrap();
        assert_eq!(hello["type"], "daemon:hello");

        host.stop();
    }

    #[test]
    fn a_second_start_is_refused_while_a_run_is_active() {
        let dir = temp_config_dir("twice");
        let host = Host::new();
        host.start(config_for(&dir), None, channel_sink().0)
            .unwrap();
        let second = host.start(config_for(&dir), None, channel_sink().0);
        assert!(matches!(second, Err(CoreError::AlreadyRunning)));
        host.stop();
    }

    #[test]
    fn a_call_with_no_run_is_refused() {
        let host = Host::new();
        assert!(matches!(ping(&host), Err(CoreError::NotRunning)));
        assert!(!host.is_running());
        host.stop();
    }

    /// What a periodic background job does: run, stop, and run again later in
    /// the same process.
    #[test]
    fn a_stopped_host_starts_again() {
        let dir = temp_config_dir("again");
        let host = Host::new();
        host.start(config_for(&dir), None, channel_sink().0)
            .unwrap();
        host.stop();
        assert!(matches!(ping(&host), Err(CoreError::NotRunning)));

        let (sink, events) = channel_sink();
        host.start(config_for(&dir), None, sink).unwrap();
        assert_eq!(ping(&host).unwrap().status, 200);
        assert!(events.recv_timeout(Duration::from_secs(5)).is_ok());
        host.stop();
    }

    #[test]
    fn a_rejected_call_is_told_apart_from_a_stopped_core() {
        let rejected = CoreError::from(CallError::StreamRoute);
        assert!(matches!(rejected, CoreError::CallRejected(_)));
        let stopped = CoreError::from(CallError::Stopped);
        assert!(matches!(stopped, CoreError::NotRunning));
    }

    #[test]
    fn a_reply_too_large_is_told_apart_from_a_rejected_call() {
        let too_large = CoreError::from(CallError::ReplyTooLarge);
        assert!(matches!(too_large, CoreError::ReplyTooLarge(_)));
    }

    #[test]
    fn a_start_failure_names_every_cause() {
        let error =
            CoreError::StartFailed(StartError::Runtime(std::io::Error::other("no threads")));
        assert_eq!(
            error.to_string(),
            "the core could not start: could not build the runtime: no threads"
        );
    }
}
