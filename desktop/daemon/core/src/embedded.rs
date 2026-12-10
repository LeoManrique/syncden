//! The core inside a host app's process, with no socket. [`EmbeddedCore`]
//! starts a run on its own tokio runtime, calls the IPC router as a function,
//! forwards the event stream, and stops the run; a process may start it again.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, header};
use syncden_ipc_contract::client_policy::IPC_MAX_BODY_BYTES;
use syncden_ipc_contract::routes;
use tokio_util::task::TaskTracker;
use tower::ServiceExt as _;

use crate::app::{self, Booted};
use crate::error::BootstrapError;
use crate::events::Subscription;
use crate::ipc;
use crate::shutdown::{Shutdown, Trigger};
use crate::{HostKind, RunArgs};

/// How long [`EmbeddedCore::stop`] lets the calls already in flight finish
/// before it ends the run under them.
const CALL_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// How long [`EmbeddedCore::stop`] waits for the blocking pool to drain; past
/// it, blocking work is left to finish on its own thread.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);

/// Why a run did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// [`RunArgs::host`] was not [`HostKind::Embedded`].
    #[error("an embedded core must be started with HostKind::Embedded")]
    NotEmbedded,

    /// The tokio runtime could not be built.
    #[error("could not build the runtime")]
    Runtime(#[source] std::io::Error),

    /// The boot failed.
    #[error(transparent)]
    Boot(#[from] BootstrapError),
}

/// Why a call through the router produced no reply.
#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// The method or the path is not a valid HTTP request line.
    #[error("invalid request: {0}")]
    InvalidRequest(String),

    /// The path is the event stream, whose reply never ends. Events reach an
    /// embedded host through [`EmbeddedCore::forward_events`].
    #[error("the event stream is not callable; subscribe to the event feed instead")]
    StreamRoute,

    /// The reply is larger than the contract lets a client read.
    #[error("the reply exceeds {IPC_MAX_BODY_BYTES} bytes")]
    ReplyTooLarge,

    /// The run stopped while the call was in flight.
    #[error("the core stopped before the call completed")]
    Stopped,
}

/// A reply from the router: what a socket client would have read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The HTTP status code.
    pub status: u16,
    /// The body: JSON for every route the contract declares.
    pub body: Vec<u8>,
}

/// One run of the core inside a host app.
pub struct EmbeddedCore {
    runtime: tokio::runtime::Runtime,
    router: Router,
    booted: Booted,
    /// The calls in flight, so [`Self::stop`] can let them finish.
    calls: TaskTracker,
}

impl EmbeddedCore {
    /// Boot the core and return once it is ready to be called. Blocks for the
    /// length of the boot, which includes the first walk of every folder.
    ///
    /// Call it from a plain thread, never from inside an async runtime.
    ///
    /// # Errors
    ///
    /// [`StartError`]: the arguments are a daemon's, the runtime cannot be
    /// built, or the boot failed (the config dir cannot be created).
    pub fn start(args: RunArgs) -> Result<Self, StartError> {
        if args.host != HostKind::Embedded {
            return Err(StartError::NotEmbedded);
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_name("syncden-core")
            .enable_all()
            .build()
            .map_err(StartError::Runtime)?;
        let booted = runtime.block_on(app::boot(args))?;
        let router = ipc::router(booted.state().clone());
        #[cfg(feature = "e2e-remote")]
        if let Some(arm) = crate::e2e_remote::Arm::from_env() {
            let state = booted.state();
            runtime.spawn(crate::e2e_remote::serve(
                arm,
                remote_info(state),
                remote_routes(state, &router),
                Arc::clone(state.shutdown()),
            ));
        }
        Ok(Self {
            runtime,
            router,
            booted,
            calls: TaskTracker::new(),
        })
    }

    /// Call one IPC route: the request a socket client would send, answered by
    /// the same handler. `body` is the JSON request body, empty for none.
    ///
    /// The work starts at once on the core's own runtime, so the returned
    /// future borrows nothing and may be awaited on any executor.
    ///
    /// # Errors
    ///
    /// [`CallError`]. A route's own failure is not one: it is a [`Reply`] with
    /// an error status, as it is on the socket.
    pub fn call(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> impl Future<Output = Result<Reply, CallError>> + Send + 'static + use<> {
        let reply = build_request(method, path, body).map(|request| {
            self.calls
                .spawn_on(answer(self.router.clone(), request), self.runtime.handle())
        });
        async move {
            // The task is cancelled only by the runtime shutting down.
            reply?.await.map_err(|_| CallError::Stopped)?
        }
    }

    /// Deliver the event stream to `sink`, one JSON envelope per call: first
    /// the `daemon:hello` of this subscription, then every event as the SSE
    /// stream would carry it. Delivery ends with the run.
    ///
    /// `sink` runs on a core runtime thread and must return promptly: a slow
    /// sink drops events, seen as a gap in the ids.
    pub fn forward_events(&self, mut sink: impl FnMut(String) + Send + 'static) {
        let state = self.booted.state();
        let mut subscription: Subscription = state.bus().subscribe();
        let hello = ipc::events::hello_frame(state.version(), subscription.head_id());
        let shutdown: Arc<Shutdown> = Arc::clone(state.shutdown());
        self.runtime.spawn(async move {
            sink(hello);
            loop {
                let event = tokio::select! {
                    biased;
                    () = shutdown.cancelled() => return,
                    event = subscription.recv() => event,
                };
                let Some(event) = event else { return };
                sink(ipc::events::event_json(&event));
            }
        });
    }

    /// End the run: request shutdown, let the calls in flight finish (up to
    /// `CALL_DRAIN_TIMEOUT`), then drop every task. When this returns no
    /// async task of the run is left and, unless blocking work outlived
    /// `STOP_TIMEOUT`, the database is closed; [`Self::start`] may be called
    /// again.
    ///
    /// Call it from a plain thread, never from inside an async runtime.
    pub fn stop(self) {
        let Self {
            runtime,
            router,
            booted,
            calls,
        } = self;
        booted.state().shutdown().request(Trigger::Host);
        calls.close();
        let drained = runtime.block_on(async {
            tokio::time::timeout(CALL_DRAIN_TIMEOUT, calls.wait())
                .await
                .is_ok()
        });
        if !drained {
            tracing::warn!(
                in_flight = calls.len(),
                "stopping with IPC calls still in flight; they are cancelled"
            );
        }
        // This value's own handles on the state go first, so the tasks hold
        // the last ones and the shutdown below releases everything.
        drop(router);
        drop(booted);
        runtime.shutdown_timeout(STOP_TIMEOUT);
        tracing::info!("syncden core stopped");
    }
}

/// What the e2e test hook reports about this run. Every path is canonicalized,
/// so all three compare in one form.
#[cfg(feature = "e2e-remote")]
fn remote_info(state: &ipc::AppState) -> crate::e2e_remote::Info {
    let resolved =
        |path: &std::path::Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    crate::e2e_remote::Info {
        home: std::env::var_os("HOME")
            .map(|home| resolved(std::path::Path::new(&home)))
            .unwrap_or_default(),
        config_dir: resolved(state.config_dir()),
        log_file: state.log_file().map(resolved),
    }
}

/// The core's routes the e2e test hook serves: the IPC router and `/metrics`.
#[cfg(feature = "e2e-remote")]
fn remote_routes(state: &ipc::AppState, router: &Router) -> Router {
    let metrics = crate::metrics::MetricsState::new(
        state.db().cloned(),
        Arc::clone(state.counters()),
        state.watcher_manager().cloned(),
    );
    router.clone().merge(crate::metrics::router(metrics))
}

#[cfg(all(test, feature = "e2e-remote"))]
impl EmbeddedCore {
    /// Serve `arm` on a loopback port of this run and return its address,
    /// as `start` serves the environment's arm.
    pub(crate) fn serve_remote_for_tests(
        &self,
        arm: crate::e2e_remote::Arm,
    ) -> std::io::Result<std::net::SocketAddr> {
        let state = self.booted.state();
        let mut info = remote_info(state);
        info.home = arm.home().to_path_buf();
        let listener = self
            .runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
        let addr = listener.local_addr()?;
        self.runtime.spawn(crate::e2e_remote::serve_on(
            listener,
            arm,
            info,
            remote_routes(state, &self.router),
            Arc::clone(state.shutdown()),
        ));
        Ok(addr)
    }
}

/// Run one request through the router and read the whole reply.
async fn answer(router: Router, request: Request<Body>) -> Result<Reply, CallError> {
    // A `Router`'s error type is `Infallible`.
    let Ok(response) = router.oneshot(request).await;
    let status = response.status().as_u16();
    let limit = usize::try_from(IPC_MAX_BODY_BYTES).unwrap_or(usize::MAX);
    match axum::body::to_bytes(response.into_body(), limit).await {
        Ok(bytes) => Ok(Reply {
            status,
            body: bytes.to_vec(),
        }),
        Err(_) => Err(CallError::ReplyTooLarge),
    }
}

/// Build the HTTP request a socket client would have sent.
fn build_request(method: &str, path: &str, body: Vec<u8>) -> Result<Request<Body>, CallError> {
    let route = path.split_once('?').map_or(path, |(route, _query)| route);
    if route == routes::EVENTS {
        return Err(CallError::StreamRoute);
    }
    let method = Method::from_bytes(method.as_bytes())
        .map_err(|e| CallError::InvalidRequest(format!("method {method:?}: {e}")))?;
    let mut request = Request::builder().method(method).uri(path);
    if !body.is_empty() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    request
        .body(Body::from(body))
        .map_err(|e| CallError::InvalidRequest(format!("path {path:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;

    use syncden_ipc_contract::control::PingResponse;
    use syncden_ipc_contract::folders::FolderWatchStatusesResponse;
    use syncden_ipc_contract::relay::RelayStatusInfo;

    use super::*;

    /// The ledger's write-ahead log. `SQLite` deletes it when the last
    /// connection to the database closes cleanly, so its absence after a run
    /// is the proof that the connection closed.
    fn wal_file() -> String {
        format!("{}-wal", crate::app::DB_FILE)
    }

    fn temp_config_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-embedded-{tag}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A closed loopback port: every relay call fails at once, so the engine
    /// runs offline.
    const UNREACHABLE_RELAY: &str = "http://127.0.0.1:9";

    fn start_in(config_dir: &Path) -> EmbeddedCore {
        let args = RunArgs {
            relay_url: Some(UNREACHABLE_RELAY.to_owned()),
            ..RunArgs::embedded(config_dir.to_path_buf())
        };
        EmbeddedCore::start(args).expect("the core boots")
    }

    /// Await a call the way a host does: on an executor that is not the
    /// core's.
    fn call(core: &EmbeddedCore, method: &str, path: &str) -> Reply {
        let host = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        host.block_on(core.call(method, path, Vec::new()))
            .expect("the call is answered")
    }

    fn relay_status(core: &EmbeddedCore) -> RelayStatusInfo {
        let reply = call(core, "GET", routes::RELAY);
        assert_eq!(reply.status, 200);
        serde_json::from_slice(&reply.body).unwrap()
    }

    #[test]
    fn a_route_is_answered_through_the_router_with_no_socket() {
        let dir = temp_config_dir("call");
        let core = start_in(&dir);
        let reply = call(&core, "GET", routes::PING);
        assert_eq!(reply.status, 200);
        let ping: PingResponse = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(ping.version, env!("CARGO_PKG_VERSION"));
        assert!(
            !dir.join("daemon.sock").exists(),
            "an embedded core binds no socket"
        );
        core.stop();
    }

    /// Two runs over one config dir would be two writers on one ledger, so the
    /// dir is claimed for the length of a run, whoever the embedder is.
    #[test]
    fn a_second_run_over_the_same_config_dir_is_refused() {
        let dir = temp_config_dir("claims");
        let core = start_in(&dir);
        let args = RunArgs {
            relay_url: Some(UNREACHABLE_RELAY.to_owned()),
            ..RunArgs::embedded(dir.clone())
        };
        let second = EmbeddedCore::start(args);
        assert!(matches!(
            second,
            Err(StartError::Boot(BootstrapError::AlreadyRunning { .. }))
        ));
        core.stop();
    }

    /// A handler cut half-way leaves its work half-applied, so a stop lets the
    /// calls already in flight answer.
    #[test]
    fn a_call_in_flight_at_stop_is_answered() {
        let dir = temp_config_dir("drain");
        let core = start_in(&dir);
        let in_flight = core.call("GET", routes::PING, Vec::new());
        core.stop();
        let host = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let reply = host.block_on(in_flight).expect("the call is answered");
        assert_eq!(reply.status, 200);
    }

    /// An app has no environment to set, so the relay comes in as an argument.
    #[test]
    fn the_relay_url_argument_is_the_one_the_core_uses() {
        let dir = temp_config_dir("relay-url");
        let core = start_in(&dir);
        assert_eq!(relay_status(&core).relay_url, UNREACHABLE_RELAY);
        core.stop();
    }

    /// The root the host resolved wins over the stored one and is written
    /// back. A root inside another folder's is refused, and a folder given no
    /// root keeps its stored path.
    #[test]
    fn a_host_resolved_root_replaces_the_stored_path() {
        let dir = temp_config_dir("folder-roots");
        let root = dir.join("vault-now");
        std::fs::create_dir_all(root.join("inside")).unwrap();
        std::fs::write(root.join("note.md"), "hello").unwrap();
        std::fs::write(
            dir.join("sync-folders.yaml"),
            "sync_folders:\n  notes:\n    path: /gone/vault-then\n  other:\n    path: /gone/other\n  nested:\n    path: /gone/nested\nrelay:\n  device_id: abcd1234\n",
        )
        .unwrap();
        let args = RunArgs {
            relay_url: Some(UNREACHABLE_RELAY.to_owned()),
            folder_roots: HashMap::from([
                ("notes".to_owned(), root.clone()),
                ("nested".to_owned(), root.join("inside")),
                ("unknown".to_owned(), dir.join("nowhere")),
            ]),
            ..RunArgs::embedded(dir.clone())
        };
        let core = EmbeddedCore::start(args).expect("the core boots");

        let reply = call(&core, "GET", routes::CONFIG);
        assert_eq!(reply.status, 200);
        let config: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
        let path_of = |id: &str| {
            config["folders"]
                .as_array()
                .unwrap()
                .iter()
                .find(|folder| folder["id"] == id)
                .map(|folder| folder["path"].as_str().unwrap().to_owned())
        };
        assert_eq!(path_of("notes").as_deref(), root.to_str());
        assert_eq!(
            path_of("nested").as_deref(),
            Some("/gone/nested"),
            "a root inside another folder's is refused"
        );
        assert_eq!(
            path_of("other").as_deref(),
            Some("/gone/other"),
            "a folder the host resolved no root for keeps its stored path"
        );
        assert_eq!(path_of("unknown"), None, "a root for no folder adds none");

        let reply = call(&core, "GET", routes::FOLDER_STATUSES);
        assert_eq!(reply.status, 200);
        let statuses: FolderWatchStatusesResponse = serde_json::from_slice(&reply.body).unwrap();
        let status_of = |id: &str| {
            statuses
                .statuses
                .iter()
                .find(|status| status.folder_id == id)
                .cloned()
                .unwrap()
        };
        assert_ne!(
            status_of("notes").status,
            "error",
            "the resolved root is walked"
        );
        assert_eq!(status_of("other").reason.as_deref(), Some("root missing"));
        assert_eq!(status_of("nested").reason.as_deref(), Some("root missing"));

        let reply = call(&core, "GET", &format!("{}?folder=notes", routes::STATS));
        assert_eq!(reply.status, 200);
        let stats: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(
            stats["stats"]["total_files"], 1,
            "the boot walk read the resolved root"
        );
        core.stop();

        let stored = std::fs::read_to_string(dir.join("sync-folders.yaml")).unwrap();
        assert!(stored.contains(root.to_str().unwrap()), "{stored}");
        assert!(!stored.contains("vault-then"), "{stored}");
    }

    #[test]
    fn a_daemon_kind_start_is_refused() {
        let dir = temp_config_dir("daemon-kind");
        let result = EmbeddedCore::start(RunArgs::daemon(Some(dir), None));
        assert!(matches!(result, Err(StartError::NotEmbedded)));
    }

    #[test]
    fn the_event_stream_is_refused_as_a_call() {
        let request = build_request("GET", routes::EVENTS, Vec::new());
        assert!(matches!(request, Err(CallError::StreamRoute)));
        let with_query = build_request("GET", &format!("{}?x=1", routes::EVENTS), Vec::new());
        assert!(matches!(with_query, Err(CallError::StreamRoute)));
    }

    #[test]
    fn the_event_feed_opens_with_the_hello() {
        let dir = temp_config_dir("hello");
        let core = start_in(&dir);
        let (tx, rx) = mpsc::channel();
        core.forward_events(move |json| {
            let _ = tx.send(json);
        });
        let hello = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(hello.contains(r#""type":"daemon:hello""#), "{hello}");
        core.stop();
    }

    /// A stop ends the run, so a second run in the same process is a clean
    /// boot over the same state.
    #[test]
    fn a_stopped_core_leaves_nothing_behind_and_starts_again() {
        let dir = temp_config_dir("restart");
        let first = start_in(&dir);
        let first_device_id = relay_status(&first).device_id;
        assert!(!first_device_id.is_empty());
        // Every long-lived task holds the engine, and the engine holds the bus.
        let bus = Arc::downgrade(first.booted.state().bus());
        assert!(dir.join(wal_file()).exists(), "the ledger is open");

        first.stop();

        assert!(
            bus.upgrade().is_none(),
            "a task of the stopped run is still alive"
        );
        assert!(
            !dir.join(wal_file()).exists(),
            "the database connection is still open"
        );

        let second = start_in(&dir);
        assert_eq!(
            relay_status(&second).device_id,
            first_device_id,
            "the second run reads the first run's state"
        );
        second.stop();
    }
}
