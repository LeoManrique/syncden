//! Test hook: a token-protected TCP listener for an embedded core, serving the
//! IPC router, `/metrics` and file commands under `/e2e` confined to `HOME`.
//! Compiled only with the `e2e-remote` feature, and inert unless
//! `SYNCDEN_E2E_LISTEN` and `SYNCDEN_E2E_TOKEN` are set.

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;

use crate::scan::hash::hash_file;
use crate::shutdown::Shutdown;

const LISTEN_ENV: &str = "SYNCDEN_E2E_LISTEN";
const TOKEN_ENV: &str = "SYNCDEN_E2E_TOKEN";

/// The largest file one request may write.
const MAX_FILE_BYTES: usize = 512 * 1024 * 1024;

/// Where the hook listens and what it reaches, read from the environment.
pub(crate) struct Arm {
    listen: String,
    token: String,
    home: PathBuf,
}

impl Arm {
    /// The hook the environment asks for: `None` without an address, and
    /// `None` with a warning when the token or `HOME` is missing.
    pub(crate) fn from_env() -> Option<Self> {
        let listen = std::env::var(LISTEN_ENV).ok().filter(|v| !v.is_empty())?;
        let Some(token) = std::env::var(TOKEN_ENV).ok().filter(|v| !v.is_empty()) else {
            tracing::warn!("{LISTEN_ENV} is set without {TOKEN_ENV}; the e2e arm stays off");
            return None;
        };
        let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) else {
            tracing::warn!("HOME is not set; the e2e arm stays off");
            return None;
        };
        // Canonical, as `/e2e/info` reports it, so client-built paths compare equal.
        let home = PathBuf::from(home);
        Some(Self {
            listen,
            token,
            home: fs::canonicalize(&home).unwrap_or(home),
        })
    }

    #[cfg(test)]
    pub(crate) fn home(&self) -> &Path {
        &self.home
    }
}

/// What `/e2e/info` reports: where folders may go and where the core keeps
/// its state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Info {
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub log_file: Option<PathBuf>,
}

/// Bind the hook's address and serve `core` (the core's own routes) and the
/// file commands until `shutdown` fires. A bind failure logs and returns.
pub(crate) async fn serve(arm: Arm, info: Info, core: Router, shutdown: Arc<Shutdown>) {
    let listener = match TcpListener::bind(&arm.listen).await {
        Ok(listener) => listener,
        Err(e) => {
            tracing::warn!(addr = %arm.listen, error = %e, "could not bind the e2e listener");
            return;
        }
    };
    tracing::info!(addr = %arm.listen, "e2e listener bound");
    serve_on(listener, arm, info, core, shutdown).await;
}

/// Serve the hook on a bound listener until `shutdown` fires.
pub(crate) async fn serve_on(
    listener: TcpListener,
    arm: Arm,
    info: Info,
    core: Router,
    shutdown: Arc<Shutdown>,
) {
    let app = router(arm, info, core);
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move { shutdown.cancelled().await })
        .await;
    if let Err(e) = result {
        tracing::warn!(error = %e, "e2e listener stopped with an error");
    }
}

struct Files {
    home: PathBuf,
    info: Info,
}

fn router(arm: Arm, info: Info, core: Router) -> Router {
    let files = Arc::new(Files {
        home: arm.home,
        info,
    });
    let token: Arc<str> = Arc::from(format!("Bearer {}", arm.token));
    Router::new()
        .route("/e2e/info", get(get_info))
        .route("/e2e/fs/file", get(read_file).put(write_file))
        .route("/e2e/fs/stat", get(stat))
        .route("/e2e/fs/list", get(list))
        .route("/e2e/fs/rename", post(rename))
        .route("/e2e/fs/remove", post(remove))
        .route("/e2e/fs/mkdir", post(mkdir))
        .route("/e2e/fs/mtime", post(set_mtime))
        .layer(DefaultBodyLimit::max(MAX_FILE_BYTES))
        .with_state(files)
        .merge(core)
        .layer(middleware::from_fn_with_state(token, require_token))
}

async fn require_token(State(expected): State<Arc<str>>, request: Request, next: Next) -> Response {
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if presented == Some(&*expected) {
        next.run(request).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

type Failure = (StatusCode, String);

#[derive(Deserialize)]
struct PathQuery {
    path: String,
    /// The mtime a written file gets, in nanoseconds since the Unix epoch.
    mtime_ns: Option<i64>,
    /// Whether a listing hashes each file.
    #[serde(default)]
    hash: bool,
}

#[derive(Deserialize)]
struct PathBody {
    path: String,
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct MtimeBody {
    path: String,
    mtime_ns: i64,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Stat {
    pub exists: bool,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ns: i64,
    /// The content's SHA-256 in hex, for a file.
    pub sha256: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The path below the listed directory, `/`-separated.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub sha256: Option<String>,
}

async fn get_info(State(files): State<Arc<Files>>) -> Json<Info> {
    Json(files.info.clone())
}

async fn read_file(
    State(files): State<Arc<Files>>,
    Query(query): Query<PathQuery>,
) -> Result<Response, Failure> {
    let path = files.inside(&query.path)?;
    let bytes = blocking(move || fs::read(path)).await?;
    Ok(Body::from(bytes).into_response())
}

async fn write_file(
    State(files): State<Arc<Files>>,
    Query(query): Query<PathQuery>,
    body: Bytes,
) -> Result<StatusCode, Failure> {
    let path = files.inside(&query.path)?;
    blocking(move || {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &body)?;
        query
            .mtime_ns
            .map_or(Ok(()), |mtime_ns| set_modified(&path, mtime_ns))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stat(
    State(files): State<Arc<Files>>,
    Query(query): Query<PathQuery>,
) -> Result<Json<Stat>, Failure> {
    let path = files.inside(&query.path)?;
    let stat = blocking(move || {
        let missing = Stat {
            exists: false,
            is_dir: false,
            size: 0,
            mtime_ns: 0,
            sha256: None,
        };
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if gone(&e) => return Ok(missing),
            Err(e) => return Err(e),
        };
        // A file removed between the two reads is as missing as one that
        // was never there.
        let sha256 = if meta.is_file() {
            match hash_file(&path) {
                Ok(sha256) => Some(sha256),
                Err(e) if gone(&e) => return Ok(missing),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        Ok(Stat {
            exists: true,
            is_dir: meta.is_dir(),
            size: meta.len(),
            mtime_ns: unix_nanos(meta.modified()?),
            sha256,
        })
    })
    .await?;
    Ok(Json(stat))
}

async fn list(
    State(files): State<Arc<Files>>,
    Query(query): Query<PathQuery>,
) -> Result<Json<Vec<Entry>>, Failure> {
    let path = files.inside(&query.path)?;
    let hash = query.hash;
    let entries = blocking(move || {
        let mut entries = Vec::new();
        walk(&path, &path, hash, &mut entries)?;
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    })
    .await?;
    Ok(Json(entries))
}

async fn rename(
    State(files): State<Arc<Files>>,
    Json(body): Json<RenameBody>,
) -> Result<StatusCode, Failure> {
    let from = files.inside(&body.from)?;
    let to = files.inside(&body.to)?;
    blocking(move || fs::rename(from, to)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove a file or a directory with everything in it; a path already gone
/// is no failure.
async fn remove(
    State(files): State<Arc<Files>>,
    Json(body): Json<PathBody>,
) -> Result<StatusCode, Failure> {
    let path = files.inside(&body.path)?;
    blocking(move || {
        let result = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path),
            Ok(_) => fs::remove_file(&path),
            Err(e) => Err(e),
        };
        match result {
            Err(e) if gone(&e) => Ok(()),
            other => other,
        }
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn mkdir(
    State(files): State<Arc<Files>>,
    Json(body): Json<PathBody>,
) -> Result<StatusCode, Failure> {
    let path = files.inside(&body.path)?;
    blocking(move || fs::create_dir_all(path)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_mtime(
    State(files): State<Arc<Files>>,
    Json(body): Json<MtimeBody>,
) -> Result<StatusCode, Failure> {
    let path = files.inside(&body.path)?;
    blocking(move || set_modified(&path, body.mtime_ns)).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Files {
    /// `raw` as a path the commands may touch: absolute, inside `HOME`, and
    /// with no `.` or `..` that could lead out of it.
    fn inside(&self, raw: &str) -> Result<PathBuf, Failure> {
        let path = Path::new(raw);
        let plain = path
            .components()
            .all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
        if path.is_absolute() && plain && path.starts_with(&self.home) && path != self.home {
            Ok(path.to_path_buf())
        } else {
            Err((
                StatusCode::BAD_REQUEST,
                format!("{raw:?} is not a path inside {}", self.home.display()),
            ))
        }
    }
}

/// Run blocking file work off the async threads, a missing path reading as
/// 404 and any other failure as 500.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, Failure> {
    let result = tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    result.map_err(|e| {
        let status = if gone(&e) {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        (status, e.to_string())
    })
}

/// List everything under `dir`. An entry that vanishes during the walk is left
/// out; only a missing `dir` at the top fails the listing.
fn walk(base: &Path, dir: &Path, hash: bool, entries: &mut Vec<Entry>) -> std::io::Result<()> {
    for item in fs::read_dir(dir)? {
        let path = item?.path();
        let entry = match describe(base, &path, hash) {
            Ok(entry) => entry,
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(e),
        };
        let is_dir = entry.is_dir;
        entries.push(entry);
        if is_dir {
            match walk(base, &path, hash, entries) {
                Err(e) if gone(&e) => {}
                result => result?,
            }
        }
    }
    Ok(())
}

fn describe(base: &Path, path: &Path, hash: bool) -> std::io::Result<Entry> {
    let meta = fs::symlink_metadata(path)?;
    let relative = path
        .strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let sha256 = if hash && meta.is_file() {
        Some(hash_file(path)?)
    } else {
        None
    };
    Ok(Entry {
        path: relative,
        is_dir: meta.is_dir(),
        size: meta.len(),
        sha256,
    })
}

fn gone(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
}

fn set_modified(path: &Path, mtime_ns: i64) -> std::io::Result<()> {
    let since_epoch = Duration::from_nanos(u64::try_from(mtime_ns).unwrap_or(0));
    File::open(path)?.set_modified(UNIX_EPOCH + since_epoch)
}

fn unix_nanos(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use syncden_ipc_contract::control::PingResponse;
    use syncden_ipc_contract::routes;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::RunArgs;
    use crate::embedded::EmbeddedCore;

    const TOKEN: &str = "test-token";

    /// An embedded core with its arm served on a loopback port, and the
    /// directory the arm treats as `HOME`.
    struct Remote {
        core: Option<EmbeddedCore>,
        base: String,
        home: PathBuf,
        client: reqwest::Client,
        host: tokio::runtime::Runtime,
    }

    impl Remote {
        fn start(tag: &str) -> Self {
            let scratch = std::env::temp_dir().join(format!(
                "syncden-e2e-remote-{tag}-{}",
                crate::test_scratch::unique()
            ));
            let config_dir = scratch.join("config");
            let home = scratch.join("home");
            fs::create_dir_all(&config_dir).unwrap();
            fs::create_dir_all(&home).unwrap();
            let args = RunArgs {
                relay_url: Some("http://127.0.0.1:9".to_owned()),
                ..RunArgs::embedded(config_dir.clone())
            };
            let core = EmbeddedCore::start(args).expect("the core boots");
            let arm = Arm {
                listen: String::new(),
                token: TOKEN.to_owned(),
                home: home.clone(),
            };
            let addr = core.serve_remote_for_tests(arm).expect("the arm binds");
            Self {
                core: Some(core),
                base: format!("http://{addr}"),
                home,
                client: crate::tls::http_client_builder().build().unwrap(),
                host: tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap(),
            }
        }

        fn path(&self, relative: &str) -> String {
            self.home.join(relative).to_string_lossy().into_owned()
        }

        fn send(&self, request: reqwest::RequestBuilder) -> reqwest::Response {
            self.host
                .block_on(request.bearer_auth(TOKEN).send())
                .expect("the arm answers")
        }

        fn url(&self, route: &str, query: &[(&str, &str)]) -> reqwest::Url {
            reqwest::Url::parse_with_params(&format!("{}{route}", self.base), query).unwrap()
        }

        fn get(&self, route: &str, query: &[(&str, &str)]) -> reqwest::Response {
            self.send(self.client.get(self.url(route, query)))
        }

        fn post(&self, route: &str, body: &serde_json::Value) -> reqwest::Response {
            self.send(self.client.post(format!("{}{route}", self.base)).json(body))
        }

        fn write(
            &self,
            relative: &str,
            content: &[u8],
            mtime_ns: Option<i64>,
        ) -> reqwest::Response {
            let path = self.path(relative);
            let mtime = mtime_ns.map(|ns| ns.to_string());
            let mut query = vec![("path", path.as_str())];
            if let Some(mtime) = &mtime {
                query.push(("mtime_ns", mtime));
            }
            self.send(
                self.client
                    .put(self.url("/e2e/fs/file", &query))
                    .body(content.to_vec()),
            )
        }

        fn stat(&self, relative: &str) -> Stat {
            let reply = self.get("/e2e/fs/stat", &[("path", &self.path(relative))]);
            assert_eq!(reply.status(), 200);
            self.host.block_on(reply.json()).unwrap()
        }

        fn bytes(&self, reply: reqwest::Response) -> Vec<u8> {
            self.host.block_on(reply.bytes()).unwrap().to_vec()
        }
    }

    impl Drop for Remote {
        fn drop(&mut self) {
            if let Some(core) = self.core.take() {
                core.stop();
            }
        }
    }

    #[test]
    fn a_request_without_the_token_is_refused() {
        let remote = Remote::start("token");
        let reply = remote
            .host
            .block_on(
                remote
                    .client
                    .get(format!("{}{}", remote.base, routes::PING))
                    .send(),
            )
            .unwrap();
        assert_eq!(reply.status(), 401);
    }

    #[test]
    fn the_ipc_router_answers_over_tcp() {
        let remote = Remote::start("ping");
        let reply = remote.get(routes::PING, &[]);
        assert_eq!(reply.status(), 200);
        let ping: PingResponse = remote.host.block_on(reply.json()).unwrap();
        assert_eq!(ping.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_core_metrics_answer_through_the_arm() {
        let remote = Remote::start("metrics");
        let reply = remote.get("/metrics", &[]);
        assert_eq!(reply.status(), 200);
        let exposition = String::from_utf8(remote.bytes(reply)).unwrap();
        assert!(exposition.contains("syncden_"), "{exposition}");
    }

    #[test]
    fn the_event_stream_opens_with_its_hello() {
        let remote = Remote::start("events");
        let mut reply = remote.get(routes::EVENTS, &[]);
        assert_eq!(reply.status(), 200);
        // The `: ok` preamble and the hello may arrive as separate chunks.
        let mut read = String::new();
        while !read.contains("daemon:hello") {
            let chunk = remote.host.block_on(reply.chunk()).unwrap();
            let chunk = chunk.expect("the stream stays open until its hello");
            read.push_str(&String::from_utf8_lossy(&chunk));
        }
        assert!(
            read.starts_with(": ok"),
            "the stream starts with its preamble"
        );
    }

    #[test]
    fn info_reports_home_and_the_config_dir() {
        let remote = Remote::start("info");
        let reply = remote.get("/e2e/info", &[]);
        assert_eq!(reply.status(), 200);
        let info: Info = remote.host.block_on(reply.json()).unwrap();
        assert_eq!(info.home, remote.home);
        assert!(info.config_dir.ends_with("config"));
    }

    #[test]
    fn a_written_file_reads_back_with_its_mtime_and_hash() {
        let remote = Remote::start("write");
        let mtime_ns = 1_700_000_000_123_456_000;
        assert_eq!(
            remote
                .write("vault/a/note.md", b"hello", Some(mtime_ns))
                .status(),
            204
        );

        let stat = remote.stat("vault/a/note.md");
        assert!(stat.exists && !stat.is_dir);
        assert_eq!(stat.size, 5);
        assert_eq!(stat.mtime_ns, mtime_ns);
        assert_eq!(
            stat.sha256.as_deref(),
            Some(hex::encode(Sha256::digest(b"hello")).as_str())
        );

        let reply = remote.get("/e2e/fs/file", &[("path", &remote.path("vault/a/note.md"))]);
        assert_eq!(remote.bytes(reply), b"hello");
    }

    #[test]
    fn a_file_larger_than_the_default_body_limit_is_written_whole() {
        let remote = Remote::start("large");
        let content = vec![7u8; 5 * 1024 * 1024];
        assert_eq!(remote.write("vault/big.bin", &content, None).status(), 204);
        assert_eq!(remote.stat("vault/big.bin").size, 5 * 1024 * 1024);
    }

    #[test]
    fn a_path_outside_home_is_refused() {
        let remote = Remote::start("outside");
        let escape = format!("{}/../escape.txt", remote.home.display());
        for path in ["/tmp/escape.txt", "relative.txt", escape.as_str()] {
            let reply = remote.send(
                remote
                    .client
                    .put(remote.url("/e2e/fs/file", &[("path", path)]))
                    .body("x"),
            );
            assert_eq!(reply.status(), 400, "{path} is refused");
        }
        let reply = remote.post(
            "/e2e/fs/remove",
            &serde_json::json!({ "path": remote.home }),
        );
        assert_eq!(reply.status(), 400, "home itself is not removable");
    }

    #[test]
    fn rename_list_and_remove_act_on_the_tree() {
        let remote = Remote::start("tree");
        remote.write("vault/one.md", b"1", None);
        remote.write("vault/sub/two.md", b"22", None);
        let reply = remote.post(
            "/e2e/fs/rename",
            &serde_json::json!({ "from": remote.path("vault/one.md"), "to": remote.path("vault/uno.md") }),
        );
        assert_eq!(reply.status(), 204);
        assert_eq!(
            remote
                .post(
                    "/e2e/fs/mkdir",
                    &serde_json::json!({ "path": remote.path("vault/empty") })
                )
                .status(),
            204
        );

        let reply = remote.get(
            "/e2e/fs/list",
            &[("path", &remote.path("vault")), ("hash", "true")],
        );
        assert_eq!(reply.status(), 200);
        let entries: Vec<Entry> = remote.host.block_on(reply.json()).unwrap();
        let paths: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["empty", "sub", "sub/two.md", "uno.md"]);
        assert!(entries[2].sha256.is_some() && entries[1].sha256.is_none());

        let reply = remote.post(
            "/e2e/fs/remove",
            &serde_json::json!({ "path": remote.path("vault/sub") }),
        );
        assert_eq!(reply.status(), 204);
        assert!(!remote.stat("vault/sub/two.md").exists);
        let again = remote.post(
            "/e2e/fs/remove",
            &serde_json::json!({ "path": remote.path("vault/sub") }),
        );
        assert_eq!(again.status(), 204, "a path already gone is no failure");
    }

    #[test]
    fn a_missing_file_reads_as_not_found() {
        let remote = Remote::start("missing");
        let reply = remote.get("/e2e/fs/file", &[("path", &remote.path("nothing.md"))]);
        assert_eq!(reply.status(), 404);
    }

    #[test]
    fn an_mtime_set_later_is_kept() {
        let remote = Remote::start("mtime");
        remote.write("vault/n.md", b"n", None);
        let mtime_ns = 1_600_000_000_000_000_000;
        let reply = remote.post(
            "/e2e/fs/mtime",
            &serde_json::json!({ "path": remote.path("vault/n.md"), "mtime_ns": mtime_ns }),
        );
        assert_eq!(reply.status(), 204);
        assert_eq!(remote.stat("vault/n.md").mtime_ns, mtime_ns);
    }
}
