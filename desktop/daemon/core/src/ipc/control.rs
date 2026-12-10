//! The ping, diagnostics and shutdown IPC handlers.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use syncden_ipc_contract::control::{DiagnosticsResponse, OkResponse, PingResponse};

use crate::ipc::AppState;
use crate::shutdown::Trigger;

/// `GET /api/ping` handler.
pub(crate) async fn ping(State(state): State<AppState>) -> Json<PingResponse> {
    Json(PingResponse {
        ok: true,
        version: state.version.to_owned(),
    })
}

/// `GET /api/diagnostics` handler: uptime, event bus counts, queue sizes, the
/// live relay status and the open log file.
pub(crate) async fn diagnostics(State(state): State<AppState>) -> Json<DiagnosticsResponse> {
    let uptime_seconds = i64::try_from(state.started_at.elapsed().as_secs()).unwrap_or(i64::MAX);
    let subscribers = i64::try_from(state.bus().subscriber_count()).unwrap_or(i64::MAX);
    let events_dropped = state.bus().total_dropped();
    let pending_uploads = match state.db() {
        Some(db) => db
            .status_counts()
            .await
            .map_or(0, |c| c.pending + c.pending_delete + c.uploading),
        None => 0,
    };
    let activity_rows = match state.db() {
        Some(db) => db.count_events().await.unwrap_or(0),
        None => 0,
    };
    // `needs_login` never yields `Connected`, so the overlay is not needed here.
    let relay_connected =
        state.relay_state().snapshot().status == crate::relay_state::RelayStatus::Connected;
    let log_file = state.log_file().map(|path| path.display().to_string());
    Json(DiagnosticsResponse {
        version: state.version.to_owned(),
        uptime_seconds,
        subscribers,
        events_dropped,
        pending_uploads,
        activity_rows,
        relay_connected,
        log_file,
    })
}

/// `POST /api/shutdown` handler. Returns `{"ok":true}` at once and requests the
/// shutdown 50 ms later, so the response flushes first.
pub async fn shutdown(State(state): State<AppState>) -> Json<OkResponse> {
    let shutdown = Arc::clone(state.shutdown());
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        shutdown.request(Trigger::Route);
    });
    Json(OkResponse::OK)
}
