//! The billing route, `GET /api/billing/me`: the relay's `/billing/me` for this
//! account, in the contract's shape.

use axum::Json;
use axum::extract::State;
use syncden_ipc_contract::billing::BillingMeResponse;

use crate::ipc::AppState;
use crate::ipc::relay::authed_client;
use crate::ipc::response::ApiError;

/// `GET /api/billing/me`: this account's plan and usage. A relay error is a 502.
pub(crate) async fn me(State(state): State<AppState>) -> Result<Json<BillingMeResponse>, ApiError> {
    let client = authed_client(&state)?;
    client
        .billing_me()
        .await
        .map(Json)
        .map_err(|e| ApiError::bad_gateway(format!("relay billing/me: {e}")))
}
