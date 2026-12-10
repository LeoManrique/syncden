//! Launch-at-login routes (`GET`/`PATCH /api/autostart`) over the daemon-owned
//! preference and OS registration ([`crate::autostart`]).

use axum::Json;
use axum::extract::State;
use syncden_ipc_contract::autostart::{AutostartInfo, AutostartUpdateRequest};

use crate::autostart;
use crate::ipc::AppState;
use crate::ipc::response::ApiError;

/// `GET /api/autostart`: the current preference, on by default. Never fails.
pub(crate) async fn get_autostart(State(state): State<AppState>) -> Json<AutostartInfo> {
    Json(AutostartInfo {
        enabled: autostart::is_enabled(state.config_dir()),
    })
}

/// `PATCH /api/autostart`: set the preference and the OS entry, returning the
/// fresh state. A 500 when the OS registration fails.
pub(crate) async fn patch_autostart(
    State(state): State<AppState>,
    Json(req): Json<AutostartUpdateRequest>,
) -> Result<Json<AutostartInfo>, ApiError> {
    autostart::set_enabled(state.config_dir(), req.enabled)
        .map_err(|e| ApiError::internal(format!("set autostart: {e}")))?;
    Ok(Json(AutostartInfo {
        enabled: autostart::is_enabled(state.config_dir()),
    }))
}
