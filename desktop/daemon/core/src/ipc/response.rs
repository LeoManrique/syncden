//! The shared IPC error reply: a rejecting handler returns
//! `Result<Json<T>, ApiError>`, rendered as the contract's `{"error":"<message>"}`
//! body with the chosen status code.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use syncden_ipc_contract::control::ErrorResponse;

/// A typed IPC error: the HTTP status and a human-readable message, built
/// through the status-named constructors.
#[derive(Debug)]
pub(crate) struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    /// The base constructor behind every status-named helper.
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    /// `500 Internal Server Error`: a daemon-side failure or a dependency not
    /// ready yet.
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    /// `400 Bad Request`: a validation failure or a rejected mutation.
    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    /// `404 Not Found`: a malformed path or an unknown folder action.
    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    /// `409 Conflict`: the request collides with configured state.
    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    /// `405 Method Not Allowed`: a known route reached with the wrong method.
    pub(crate) fn method_not_allowed() -> Self {
        Self::new(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
    }

    /// `502 Bad Gateway`: a request proxied to the relay failed.
    pub(crate) fn bad_gateway(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorResponse {
                error: self.message,
            }),
        )
            .into_response()
    }
}
