//! HTTP/1.1 client over the daemon's local IPC endpoint: a Unix domain socket
//! on Unix (via `hyperlocal`), a named pipe on Windows (via `win_pipe` below).
//! Requests use the contract's `REQUEST_TIMEOUT` unless the caller passes a
//! deadline, the SSE stream has only an idle timer, and every body read is
//! capped at the contract's `IPC_MAX_BODY_BYTES`.

use std::convert::Infallible;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body, Incoming};
use hyper::header::{ACCEPT, CONTENT_TYPE};
use hyper::{Method, Request, StatusCode};
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
#[cfg(unix)]
use hyperlocal::{UnixConnector, Uri as UnixUri};
use serde::Serialize;
use serde::de::DeserializeOwned;
use syncden_ipc_contract::client_policy::{IPC_MAX_BODY_BYTES, REQUEST_TIMEOUT, SSE_IDLE_TIMEOUT};
use syncden_ipc_contract::control::PingResponse;
use syncden_ipc_contract::routes;

#[cfg(windows)]
use self::win_pipe::NamedPipeConnector;

#[cfg(unix)]
type Connector = UnixConnector;
#[cfg(windows)]
type Connector = NamedPipeConnector;

/// Errors from the local IPC transport. `Api` (`ipc: <status> <body>`) is any
/// non-2xx response.
#[derive(Debug)]
pub enum IpcError {
    /// Transport failure (socket not present, connection refused, read error).
    Transport(String),
    /// The request exceeded its timeout.
    Timeout,
    /// The daemon replied with a non-2xx status.
    Api { status: u16, body: String },
    /// Request could not be built or the response could not be decoded.
    Codec(String),
    /// The reply ran past the contract's `IPC_MAX_BODY_BYTES` and was refused
    /// whole rather than read in part.
    TooLarge,
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "ipc transport: {e}"),
            Self::Timeout => write!(f, "ipc: request timed out"),
            Self::Api { status, body } => write!(f, "ipc: {status} {body}"),
            Self::Codec(e) => write!(f, "ipc codec: {e}"),
            Self::TooLarge => write!(f, "ipc: response too large"),
        }
    }
}

impl std::error::Error for IpcError {}

impl From<Infallible> for IpcError {
    fn from(never: Infallible) -> Self {
        match never {}
    }
}

impl From<hyper_util::client::legacy::Error> for IpcError {
    fn from(e: hyper_util::client::legacy::Error) -> Self {
        Self::Transport(e.to_string())
    }
}

impl From<hyper::Error> for IpcError {
    fn from(e: hyper::Error) -> Self {
        Self::Transport(e.to_string())
    }
}

impl From<hyper::http::Error> for IpcError {
    fn from(e: hyper::http::Error) -> Self {
        Self::Codec(e.to_string())
    }
}

impl From<serde_json::Error> for IpcError {
    fn from(e: serde_json::Error) -> Self {
        Self::Codec(e.to_string())
    }
}

/// A cheap-to-clone client bound to one daemon socket; clones share the
/// connection pool. On Windows the socket path is resolved to the daemon's
/// named pipe once, at construction.
#[derive(Clone)]
pub struct IpcClient {
    http: Client<Connector, Full<Bytes>>,
    #[cfg(unix)]
    socket: PathBuf,
}

impl IpcClient {
    /// Builds a client that dials `socket` for every request.
    #[cfg_attr(
        windows,
        allow(
            clippy::needless_pass_by_value,
            reason = "Unix keeps the owned path; Windows only derives the pipe name from it"
        )
    )]
    pub fn new(socket: PathBuf) -> Self {
        #[cfg(unix)]
        let connector = UnixConnector;
        #[cfg(windows)]
        let connector = NamedPipeConnector::new(&socket);
        let http = Client::builder(TokioExecutor::new()).build(connector);
        Self {
            http,
            #[cfg(unix)]
            socket,
        }
    }

    #[cfg_attr(
        windows,
        allow(
            clippy::unused_self,
            reason = "the Windows connector dials its stored pipe name, so only the Unix URI reads `self`"
        )
    )]
    fn uri(&self, path: &str) -> hyper::Uri {
        #[cfg(unix)]
        {
            UnixUri::new(&self.socket, path).into()
        }
        #[cfg(windows)]
        {
            win_pipe::pipe_uri(path)
        }
    }

    /// Core request primitive: a `body` is sent as `application/json`. Returns
    /// the raw response bytes, or [`IpcError::Api`] for a non-2xx status.
    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Bytes>,
        timeout: Duration,
    ) -> Result<Bytes, IpcError> {
        let has_body = body.is_some();
        let mut builder = Request::builder().method(method).uri(self.uri(path));
        if has_body {
            builder = builder.header(CONTENT_TYPE, "application/json");
        }
        let req = builder.body(Full::new(body.unwrap_or_default()))?;

        let resp = tokio::time::timeout(timeout, self.http.request(req))
            .await
            .map_err(|_| IpcError::Timeout)??;

        let status = resp.status();
        let bytes = collect_bounded(resp.into_body()).await?;
        if !status.is_success() {
            return Err(IpcError::Api {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        Ok(bytes)
    }

    fn decode<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, IpcError> {
        Ok(serde_json::from_slice(bytes)?)
    }

    /// GET `path`, decode the JSON response into `T` (default deadline).
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, IpcError> {
        let bytes = self.send(Method::GET, path, None, REQUEST_TIMEOUT).await?;
        Self::decode(&bytes)
    }

    /// POST `path` with no request body and decode the JSON response within
    /// `deadline`.
    pub async fn post_decode<T: DeserializeOwned>(
        &self,
        path: &str,
        deadline: Duration,
    ) -> Result<T, IpcError> {
        let bytes = self.send(Method::POST, path, None, deadline).await?;
        Self::decode(&bytes)
    }

    /// `method path` with a JSON body, no response decode (default deadline).
    pub async fn send_void<B: Serialize>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> Result<(), IpcError> {
        self.send(method, path, Some(serialize(body)?), REQUEST_TIMEOUT)
            .await
            .map(|_| ())
    }

    /// `method path` with no request body, no response decode (default deadline).
    pub async fn call_void(&self, method: Method, path: &str) -> Result<(), IpcError> {
        self.call_void_with(method, path, REQUEST_TIMEOUT).await
    }

    /// [`Self::call_void`] with a caller-supplied deadline (the spawn path's
    /// short-bounded retire of a stale daemon).
    pub async fn call_void_with(
        &self,
        method: Method,
        path: &str,
        deadline: Duration,
    ) -> Result<(), IpcError> {
        self.send(method, path, None, deadline).await.map(|_| ())
    }

    /// Liveness probe with a caller-supplied short timeout; returns the
    /// daemon's reported build version for the spawn-time handshake.
    pub async fn ping_version(&self, timeout: Duration) -> Result<String, IpcError> {
        let bytes = self.send(Method::GET, routes::PING, None, timeout).await?;
        Self::decode::<PingResponse>(&bytes).map(|p| p.version)
    }

    /// Opens the long-lived SSE stream, sending `Last-Event-ID` when `last_id`
    /// is non-zero. No total deadline: `SSE_IDLE_TIMEOUT` bounds the wait for
    /// the response head. Returns the streaming body on HTTP 200.
    pub async fn open_event_stream(&self, last_id: u64) -> Result<Incoming, IpcError> {
        let mut builder = Request::builder()
            .method(Method::GET)
            .uri(self.uri(routes::EVENTS))
            .header(ACCEPT, "text/event-stream");
        if last_id > 0 {
            builder = builder.header("Last-Event-ID", last_id.to_string());
        }
        let req = builder.body(Full::new(Bytes::new()))?;
        let resp = tokio::time::timeout(SSE_IDLE_TIMEOUT, self.http.request(req))
            .await
            .map_err(|_| {
                IpcError::Transport(format!(
                    "no response head for {}s (SSE_IDLE_TIMEOUT)",
                    SSE_IDLE_TIMEOUT.as_secs()
                ))
            })??;
        if resp.status() != StatusCode::OK {
            let status = resp.status().as_u16();
            let bytes = collect_bounded(resp.into_body()).await?;
            return Err(IpcError::Api {
                status,
                body: String::from_utf8_lossy(&bytes).into_owned(),
            });
        }
        Ok(resp.into_body())
    }
}

fn serialize<B: Serialize>(body: &B) -> Result<Bytes, IpcError> {
    Ok(Bytes::from(serde_json::to_vec(body)?))
}

/// Reads a body to its end, or fails with [`IpcError::TooLarge`] the moment it
/// would pass the contract's `IPC_MAX_BODY_BYTES`. Never a truncated read:
/// the caller gets all of it or an error.
async fn collect_bounded<B>(mut body: B) -> Result<Bytes, IpcError>
where
    B: Body<Data = Bytes> + Unpin,
    IpcError: From<B::Error>,
{
    let cap = usize::try_from(IPC_MAX_BODY_BYTES).unwrap_or(usize::MAX);
    // A declared length past the cap is refused before a byte is read.
    if body
        .size_hint()
        .upper()
        .is_some_and(|upper| upper > IPC_MAX_BODY_BYTES)
    {
        return Err(IpcError::TooLarge);
    }
    let expected = usize::try_from(body.size_hint().lower()).unwrap_or(0);
    let mut out = Vec::with_capacity(expected.min(cap));
    while let Some(frame) = body.frame().await {
        let frame = frame?;
        if let Some(chunk) = frame.data_ref() {
            if out.len() + chunk.len() > cap {
                return Err(IpcError::TooLarge);
            }
            out.extend_from_slice(chunk);
        }
    }
    Ok(Bytes::from(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_body_within_the_cap_is_read_whole() {
        let body = Full::new(Bytes::from_static(b"{\"ok\":true}"));
        let bytes = collect_bounded(body).await.expect("a small body");
        assert_eq!(bytes, Bytes::from_static(b"{\"ok\":true}"));
    }

    #[tokio::test]
    async fn a_body_past_the_cap_is_refused_not_truncated() {
        let cap = usize::try_from(IPC_MAX_BODY_BYTES).expect("the cap fits a usize");
        let body = Full::new(Bytes::from(vec![b'x'; cap + 1]));
        assert!(matches!(
            collect_bounded(body).await,
            Err(IpcError::TooLarge)
        ));
    }
}

/// The Windows analogue of `hyperlocal::UnixConnector`: a hyper-util legacy
/// `Client` connector that opens the daemon's named pipe per pooled
/// connection.
#[cfg(windows)]
mod win_pipe {
    use std::future::Future;
    use std::path::Path;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll};
    use std::time::Duration;

    use hyper::Uri;
    use hyper::rt::{Read, ReadBufCursor, Write};
    use hyper_util::client::legacy::connect::{Connected, Connection};
    use hyper_util::rt::TokioIo;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
    use tower_service::Service;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

    /// The request URI for the daemon's pipe. Only the path is meaningful:
    /// the connector dials its stored pipe name and never reads the URI.
    pub fn pipe_uri(path: &str) -> Uri {
        format!("http://pipe{path}")
            .parse()
            .expect("pipe uri is valid by construction")
    }

    /// Connector bound to one pipe name, derived once from the socket path
    /// the client was built with (`paths::pipe_name_for`).
    #[derive(Clone)]
    pub struct NamedPipeConnector {
        pipe_name: Arc<str>,
    }

    impl NamedPipeConnector {
        pub fn new(socket: &Path) -> Self {
            Self {
                pipe_name: crate::paths::pipe_name_for(socket).into(),
            }
        }
    }

    impl Service<Uri> for NamedPipeConnector {
        type Response = PipeStream;
        type Error = std::io::Error;
        type Future = Pin<Box<dyn Future<Output = Result<PipeStream, std::io::Error>> + Send>>;

        fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, _dst: Uri) -> Self::Future {
            let name = Arc::clone(&self.pipe_name);
            Box::pin(async move {
                // ERROR_PIPE_BUSY means every pipe instance is taken: retry.
                loop {
                    match ClientOptions::new().open(name.as_ref()) {
                        Ok(client) => return Ok(PipeStream(TokioIo::new(client))),
                        Err(e)
                            if e.raw_os_error().and_then(|c| u32::try_from(c).ok())
                                == Some(ERROR_PIPE_BUSY) =>
                        {
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        Err(e) => return Err(e),
                    }
                }
            })
        }
    }

    /// `NamedPipeClient` adapted for hyper. The newtype carries the
    /// `Connection` impl the legacy client pool requires, which the orphan
    /// rule forbids on `TokioIo` directly.
    pub struct PipeStream(TokioIo<NamedPipeClient>);

    impl Connection for PipeStream {
        fn connected(&self) -> Connected {
            Connected::new()
        }
    }

    impl Read for PipeStream {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: ReadBufCursor<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
        }
    }

    impl Write for PipeStream {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_flush(cx)
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
        }

        fn is_write_vectored(&self) -> bool {
            self.0.is_write_vectored()
        }

        fn poll_write_vectored(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            bufs: &[std::io::IoSlice<'_>],
        ) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.get_mut().0).poll_write_vectored(cx, bufs)
        }
    }
}
