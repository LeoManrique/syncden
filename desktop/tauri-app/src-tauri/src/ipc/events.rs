//! SSE event forwarder: reads the daemon's `GET /api/events` stream and
//! re-emits each event onto the Tauri event bus under its contract name
//! (`EventKind::as_str`), as an [`EventFrame`] that keeps the record's bus id
//! beside the payload. Reconnects on the contract's jittered, bounded ladder
//! (`reconnect_delay`) and drops a stream silent for `SSE_IDLE_TIMEOUT`.
//!
//! Each stream opens with a `daemon:hello` that carries the bus head: the
//! forwarder checks the daemon version, seeds its id baseline ([`IdRun`]) and
//! requests a coalesced `stream:resync` so the stores re-pull their snapshots.
//! That emit is not ordered against the events around it.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Body, Frame};
use syncden_ipc_contract::client_policy::{
    SSE_IDLE_TIMEOUT, SSE_STABLE_AFTER, STREAM_RESYNC_WINDOW, daemon_is_compatible, reconnect_delay,
};
use syncden_ipc_contract::events::{DaemonHello, Event, EventKind};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;
use tokio::time::Instant;

use super::client::{IpcClient, IpcError};
use crate::state::AppState;

/// The synthetic, host-emitted event name the stores subscribe to for "re-pull
/// your baseline". Not a daemon event.
pub const STREAM_RESYNC: &str = "stream:resync";

/// Runs for the app lifetime: opens one SSE connection, forwards events, and
/// reconnects after the contract's jittered, bounded backoff on any
/// disconnect/error.
pub async fn run_forwarder(app: AppHandle, client: IpcClient, gui_version: String) {
    let resync = Arc::new(Notify::new());
    let emitter = app.clone();
    tauri::async_runtime::spawn(resync_pump(Arc::clone(&resync), move || {
        if let Err(e) = emitter.emit(STREAM_RESYNC, ()) {
            tracing::warn!("emit {STREAM_RESYNC}: {e}");
        }
    }));
    let mut forwarder = Forwarder {
        app,
        gui_version,
        ids: IdRun::default(),
        live: false,
        backoff: ReconnectBackoff::default(),
        resync,
    };
    loop {
        let ended = forwarder.stream_once(&client).await.err();
        let delay = forwarder.backoff.stream_ended();
        // Logged once per loss, not once per reconnect attempt while the
        // daemon is down; a clean end (the daemon shut down) counts too.
        if forwarder.live {
            forwarder.live = false;
            let reason = ended.map(|e| format!(": {e}")).unwrap_or_default();
            tracing::warn!(
                "event stream ended{reason}; reconnecting in {:.1}s",
                delay.as_secs_f64()
            );
        }
        tokio::time::sleep(delay).await;
    }
}

/// The reconnect ladder's position: attempts since the last stable stream,
/// and when the current stream came live (its hello), if it did.
#[derive(Default)]
struct ReconnectBackoff {
    attempt: u32,
    live_since: Option<Instant>,
}

impl ReconnectBackoff {
    /// The hello arrived: the stream is live from now.
    fn mark_live(&mut self) {
        self.live_since = Some(Instant::now());
    }

    /// The stream ended: the delay before the next attempt, then one rung
    /// up. A stream that stayed live for `SSE_STABLE_AFTER` first puts the
    /// ladder back at its foot; a shorter one does not, so a daemon that
    /// greets and closes in a loop is backed off like one that is down.
    fn stream_ended(&mut self) -> Duration {
        if self
            .live_since
            .take()
            .is_some_and(|since| since.elapsed() >= SSE_STABLE_AFTER)
        {
            self.attempt = 0;
        }
        let delay = reconnect_delay(self.attempt, jitter_fraction());
        self.attempt = self.attempt.saturating_add(1);
        delay
    }
}

/// A uniform-enough `[0, 1)` sample for the jitter: the clock's sub-second
/// nanos mixed with the process id. Not suitable for anything but spreading.
fn jitter_fraction() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(500_000_000, |since| since.subsec_nanos());
    let mixed = nanos ^ std::process::id().wrapping_mul(2_654_435_761);
    f64::from(mixed % 1_000_000_000) / 1e9
}

/// The one emitter of `stream:resync`, fed by [`Forwarder::request_resync`]:
/// a request lands at once, and requests inside the `STREAM_RESYNC_WINDOW`
/// that follows collapse into one trailing emit when it closes.
async fn resync_pump(requests: Arc<Notify>, mut emit: impl FnMut()) {
    loop {
        requests.notified().await;
        emit();
        tokio::time::sleep(STREAM_RESYNC_WINDOW).await;
    }
}

/// The stream's id baseline: the last-seen bus id, and whether it is one to
/// check gaps against (0 is a valid head, hence the flag). Once seeded, every
/// jump past `last_id + 1` is a dropped event. The last id is also the
/// `Last-Event-ID` the next open sends.
#[derive(Default, Clone, Copy)]
struct IdRun {
    last_id: u64,
    seeded: bool,
}

impl IdRun {
    /// A hello decoded: the head this subscriber attached at.
    fn seed(&mut self, head_id: u64) {
        self.last_id = head_id;
        self.seeded = true;
    }

    /// A stream opened: no baseline until its hello (or its first event).
    fn reset(&mut self) {
        self.seeded = false;
    }

    /// An id-bearing event arrived; `true` when it jumped past the baseline.
    fn observe(&mut self, id: u64) -> bool {
        let gap = self.seeded && id > self.last_id.saturating_add(1);
        self.last_id = id;
        self.seeded = true;
        gap
    }

    /// The last id seen, hello heads included (0 = none yet).
    fn last_id(self) -> u64 {
        self.last_id
    }
}

/// The per-app forwarding state. `live` is whether a stream opened (its
/// response head arrived) since the last one ended, so each loss is logged
/// once.
struct Forwarder {
    app: AppHandle,
    gui_version: String,
    ids: IdRun,
    live: bool,
    backoff: ReconnectBackoff,
    /// The [`resync_pump`]'s inbox.
    resync: Arc<Notify>,
}

impl Forwarder {
    /// Streams one SSE connection until it errors or the body ends.
    async fn stream_once(&mut self, client: &IpcClient) -> Result<(), IpcError> {
        self.ids.reset();
        let mut body = client.open_event_stream(self.ids.last_id()).await?;
        self.live = true;

        // Bytes received but not yet split into complete lines.
        let mut pending: Vec<u8> = Vec::new();
        // Accumulated `data:` payload for the record currently being parsed.
        let mut data_buf: Vec<u8> = Vec::new();
        let mut cur_id: Option<u64> = None;

        while let Some(frame) = next_frame(&mut body).await? {
            let Some(chunk) = frame.data_ref() else {
                continue;
            };
            pending.extend_from_slice(chunk);

            while let Some(nl) = pending.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = pending.drain(..=nl).collect();
                line.pop(); // drop '\n'
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                self.process_line(&line, &mut data_buf, &mut cur_id);
            }
        }
        Ok(())
    }

    /// Handles one SSE line: `data:` appends, `id:` sets the record id, a blank
    /// line dispatches, `:` lines are comments, and `event:`/`retry:` are
    /// ignored.
    fn process_line(&mut self, line: &[u8], data_buf: &mut Vec<u8>, cur_id: &mut Option<u64>) {
        if line.is_empty() {
            self.dispatch(data_buf, cur_id);
            return;
        }
        if line[0] == b':' {
            return; // comment
        }
        if let Some(rest) = line.strip_prefix(b"data:") {
            data_buf.extend_from_slice(rest.trim_ascii());
            return;
        }
        if let Some(rest) = line.strip_prefix(b"id:")
            && let Ok(text) = std::str::from_utf8(rest.trim_ascii())
            && let Ok(n) = text.parse::<u64>()
        {
            *cur_id = Some(n);
        }
        // event:, retry:, and any other field are not used.
    }

    /// Dispatches one complete SSE record: JSON-decode the data buffer into the
    /// contract envelope and emit it. An empty buffer is discarded; a malformed
    /// record is dropped silently (best-effort delivery).
    fn dispatch(&mut self, data_buf: &mut Vec<u8>, cur_id: &mut Option<u64>) {
        if data_buf.is_empty() {
            *cur_id = None;
            return;
        }
        match serde_json::from_slice::<Event>(data_buf) {
            Ok(ev) if ev.kind == EventKind::DaemonHello => self.on_hello(&ev),
            Ok(ev) => {
                // A jump past the baseline means the daemon dropped events.
                if cur_id.is_some_and(|id| self.ids.observe(id)) {
                    self.request_resync();
                }
                let frame = EventFrame {
                    id: *cur_id,
                    payload: ev.payload,
                };
                if let Err(e) = self.app.emit(ev.kind.as_str(), frame) {
                    tracing::warn!("emit {}: {e}", ev.kind.as_str());
                }
            }
            Err(e) => tracing::warn!("drop malformed event: {e}"),
        }
        data_buf.clear();
        *cur_id = None;
    }

    /// The stream-opening handshake: verify the daemon build, seed the id
    /// baseline from the bus head it carries, then request a resync.
    fn on_hello(&mut self, ev: &Event) {
        self.backoff.mark_live();
        match serde_json::from_value::<DaemonHello>(ev.payload.clone()) {
            Ok(hello) => {
                self.ids.seed(hello.head_id);
                if daemon_is_compatible(Some(&self.gui_version), &hello.version) {
                    tracing::info!(daemon = %hello.version, "event stream live");
                } else {
                    tracing::warn!(
                        daemon = %hello.version,
                        gui = %self.gui_version,
                        "event stream from a daemon of another version; relaunch to respawn"
                    );
                    self.emit_version_mismatch(&hello.version);
                }
            }
            Err(e) => tracing::warn!("malformed daemon:hello payload: {e}"),
        }
        self.request_resync();
    }

    /// Ask for the synthetic `stream:resync` host event (no payload) so the
    /// webview stores re-pull their snapshots; the [`resync_pump`] emits it,
    /// coalesced.
    fn request_resync(&self) {
        self.resync.notify_one();
    }

    /// Latch and emit the synthetic `daemon:version-mismatch` host event: the
    /// daemon was swapped underneath this running app.
    fn emit_version_mismatch(&self, daemon: &str) {
        let payload = VersionMismatch {
            daemon: daemon.to_owned(),
            gui: self.gui_version.clone(),
        };
        // Latched for a webview that subscribes later (`get_version_mismatch`).
        self.app
            .state::<AppState>()
            .set_version_mismatch(payload.clone());
        if let Err(e) = self.app.emit(DAEMON_VERSION_MISMATCH, payload) {
            tracing::warn!("emit {DAEMON_VERSION_MISMATCH}: {e}");
        }
    }
}

/// The stream's next frame, `None` at a clean end, or a transport error when
/// nothing arrives for `SSE_IDLE_TIMEOUT` (the daemon's keep-alive comes more
/// often), so `run_forwarder` reconnects.
async fn next_frame<B>(body: &mut B) -> Result<Option<Frame<Bytes>>, IpcError>
where
    B: Body<Data = Bytes> + Unpin,
    IpcError: From<B::Error>,
{
    match tokio::time::timeout(SSE_IDLE_TIMEOUT, body.frame()).await {
        Ok(Some(frame)) => Ok(Some(frame?)),
        Ok(None) => Ok(None),
        Err(_elapsed) => Err(IpcError::Transport(format!(
            "no frame for {}s (SSE_IDLE_TIMEOUT)",
            SSE_IDLE_TIMEOUT.as_secs()
        ))),
    }
}

/// A daemon event as the host re-emits it: the payload plus the bus id of its
/// SSE record, so a store can order it against a snapshot's `head_id`. The
/// host's own events carry their payload bare.
#[derive(Debug, Clone, serde::Serialize)]
struct EventFrame {
    id: Option<u64>,
    payload: serde_json::Value,
}

/// Host event: the running daemon's version differs from this build's.
pub const DAEMON_VERSION_MISMATCH: &str = "daemon:version-mismatch";

/// Payload of [`DAEMON_VERSION_MISMATCH`] (`host.ts` `VersionMismatch`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct VersionMismatch {
    pub daemon: String,
    pub gui: String,
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::{Context, Poll};

    use http_body_util::Full;
    use syncden_ipc_contract::client_policy::reconnect_ceiling;

    use super::*;

    #[test]
    fn a_seeded_run_reads_every_jump_as_a_gap_and_a_fresh_head_is_no_exception() {
        let mut ids = IdRun::default();
        // A fresh daemon's hello: head 0, its first event is 1.
        ids.seed(0);
        assert!(!ids.observe(1), "head + 1 is the gapless case");
        assert!(!ids.observe(2));
        assert!(ids.observe(4), "3 was dropped");
        assert_eq!(ids.last_id(), 4);
        // A reconnect to a daemon that published meanwhile: no first-event
        // exemption, the head carries the baseline.
        ids.reset();
        ids.seed(41);
        assert!(!ids.observe(42));
        // A drop in the instant between the attach and the first frame is a
        // gap too.
        ids.reset();
        ids.seed(41);
        assert!(ids.observe(43));
        // A daemon restart reseeds downward and detection carries on.
        ids.reset();
        ids.seed(0);
        assert!(!ids.observe(1));
        assert!(ids.observe(3));
    }

    #[test]
    fn an_unseeded_run_takes_its_first_event_as_the_baseline() {
        let mut ids = IdRun::default();
        assert!(!ids.observe(7), "no baseline, nothing to jump past");
        assert!(ids.observe(9), "seeded by 7, 8 was dropped");
        // A stream that ended keeps its last id for `Last-Event-ID` but is no
        // baseline for the next one.
        ids.reset();
        assert_eq!(ids.last_id(), 9);
        assert!(!ids.observe(2), "a restarted daemon's ids are not a gap");
        assert!(ids.observe(4));
    }

    #[tokio::test(start_paused = true)]
    async fn the_backoff_climbs_the_ladder_and_only_a_stable_stream_resets_it() {
        let mut backoff = ReconnectBackoff::default();
        for attempt in 0..6u32 {
            let delay = backoff.stream_ended();
            let ceiling = reconnect_ceiling(attempt);
            assert!(
                delay >= ceiling / 2 && delay <= ceiling,
                "{attempt}: {delay:?} outside [{:?}, {ceiling:?}]",
                ceiling / 2
            );
        }
        // A daemon that greets and closes at once leaves the ladder where it is.
        backoff.mark_live();
        assert!(backoff.stream_ended() >= reconnect_ceiling(6) / 2);
        // A stream that stayed live for the stable span puts it back at the foot.
        backoff.mark_live();
        tokio::time::advance(SSE_STABLE_AFTER).await;
        assert!(backoff.stream_ended() <= reconnect_ceiling(0));
        // And a bare connect (no hello) never does.
        assert!(backoff.stream_ended() > reconnect_ceiling(0));
    }

    /// Lets the spawned pump run and the paused clock reach `after`.
    async fn settle(after: Duration) {
        tokio::time::sleep(after + Duration::from_millis(1)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn resync_requests_inside_the_window_collapse_into_one_trailing_emit() {
        let requests = Arc::new(Notify::new());
        let emitted = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&emitted);
        tokio::spawn(resync_pump(Arc::clone(&requests), move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        settle(Duration::ZERO).await;

        for _ in 0..5 {
            requests.notify_one();
        }
        settle(Duration::ZERO).await;
        assert_eq!(emitted.load(Ordering::SeqCst), 1, "the leading edge");
        settle(STREAM_RESYNC_WINDOW / 2).await;
        assert_eq!(emitted.load(Ordering::SeqCst), 1, "inside the window");
        settle(STREAM_RESYNC_WINDOW).await;
        assert_eq!(
            emitted.load(Ordering::SeqCst),
            2,
            "one trailing emit for the four absorbed"
        );
        settle(STREAM_RESYNC_WINDOW * 2).await;
        assert_eq!(
            emitted.load(Ordering::SeqCst),
            2,
            "nothing pending, nothing emitted"
        );

        requests.notify_one();
        settle(Duration::ZERO).await;
        assert_eq!(
            emitted.load(Ordering::SeqCst),
            3,
            "a later request lands at once"
        );
    }

    /// A daemon that stopped writing without closing: the body never yields.
    struct Silent;

    impl Body for Silent {
        type Data = Bytes;
        type Error = hyper::Error;

        fn poll_frame(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
            Poll::Pending
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_silent_stream_is_dropped_after_the_idle_timeout() {
        let started = tokio::time::Instant::now();
        let err = next_frame(&mut Silent)
            .await
            .expect_err("the idle timer fires");
        let waited = started.elapsed();
        assert!(
            waited >= SSE_IDLE_TIMEOUT && waited < SSE_IDLE_TIMEOUT * 2,
            "{waited:?}"
        );
        assert!(err.to_string().contains("SSE_IDLE_TIMEOUT"), "{err}");
    }

    #[tokio::test]
    async fn frames_pass_through_and_the_end_is_clean() {
        let mut body = Full::new(Bytes::from_static(b": ok\n\n"));
        let frame = next_frame(&mut body)
            .await
            .expect("no error")
            .expect("one frame");
        assert_eq!(frame.data_ref().map(Bytes::as_ref), Some(&b": ok\n\n"[..]));
        assert!(next_frame(&mut body).await.expect("no error").is_none());
    }

    /// The webview's `EventFrame` reads exactly these two keys.
    #[test]
    fn a_forwarded_event_keeps_its_bus_id_beside_the_payload() {
        let frame = EventFrame {
            id: Some(42),
            payload: serde_json::json!({ "folder_id": "f" }),
        };
        assert_eq!(
            serde_json::to_value(frame).expect("serializes"),
            serde_json::json!({ "id": 42, "payload": { "folder_id": "f" } })
        );
    }
}
