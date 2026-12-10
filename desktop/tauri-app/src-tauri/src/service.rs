//! The daemon service lifecycle the host owns: ensure `syncdend` is running and
//! is this build's, hold its client, publish the phase the UI gates on, and run
//! the SSE forwarder once for the process lifetime. The launch attempt and
//! every Retry go through the same [`attempt`], serialized so two attempts
//! never spawn two daemons.

use tauri::{AppHandle, Manager};

use crate::state::{AppState, DaemonPhase};
use crate::{ipc, spawn};

/// Spawns the launch attempt from `setup`; the phase settles when it returns.
pub fn start(app: &tauri::App) {
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        attempt(&handle).await;
    });
}

/// One service attempt: `Starting`, then `Ready` (client stored, forwarder
/// running) or `Unavailable { detail }`. Returns the phase reached. An attempt
/// issued while another runs waits for it, then verifies again.
pub async fn attempt(handle: &AppHandle) -> DaemonPhase {
    let state = handle.state::<AppState>();
    let _one_at_a_time = state.attempt_lock().lock().await;

    state.set_phase(DaemonPhase::Starting);
    let socket = state.socket_path().clone();
    match spawn::ensure_daemon_running(&socket, state.version()).await {
        Ok(client) => {
            state.set_client(client.clone()).await;
            tracing::info!("connected to syncdend at {}", socket.display());
            state.set_phase(DaemonPhase::Ready);
            if state.claim_forwarder() {
                let app = handle.clone();
                let gui_version = state.version().to_owned();
                tauri::async_runtime::spawn(async move {
                    ipc::events::run_forwarder(app, client, gui_version).await;
                });
            }
            DaemonPhase::Ready
        }
        Err(detail) => {
            tracing::warn!("daemon not reachable: {detail}");
            // The phase and the stored client always agree.
            state.clear_client().await;
            let phase = DaemonPhase::Unavailable { detail };
            state.set_phase(phase.clone());
            phase
        }
    }
}
