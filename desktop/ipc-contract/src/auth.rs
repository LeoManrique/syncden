//! Auth status + the interactive login (`/api/auth*`).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::Int64;

/// How long the daemon holds `POST /api/auth/login` open waiting for the
/// browser's OAuth callback before answering with a timeout error. The daemon
/// owns this bound; a client's deadline for the login route must be at least
/// this plus [`crate::client_policy::FLOW_GRACE`].
pub const LOGIN_FLOW_TIMEOUT: Duration = Duration::from_mins(5);

/// How long a sign-in waits on the relay once it holds Google's ID token. The
/// daemon owns this bound; a client's deadline for a sign-in route adds it.
pub const SIGN_IN_RELAY_TIMEOUT: Duration = Duration::from_secs(90);

/// `GET /api/auth` body, and the `auth` half of `LoginResponse`. Every field
/// is always present; unauthenticated is the all-zero value.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AuthStatusInfo {
    pub authenticated: bool,
    pub email: String,
    pub name: String,
    pub picture: String,
}

/// The device-cap detail of a refused login: the account already has `max`
/// devices registered.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DeviceLimitDetail {
    pub current: Int64,
    pub max: Int64,
}

/// The outcome of `POST /api/auth/login`. Exactly one of: `auth` (signed in),
/// `device_limit` (the relay refused this device; tokens rolled back), or
/// `cancelled` (`POST /api/auth/login/cancel` ended the attempt; nothing
/// changed). A daemon-side failure (timeout, browser callback error, relay
/// error) is the `{"error":...}` reply instead.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LoginResponse {
    pub auth: Option<AuthStatusInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_limit: Option<DeviceLimitDetail>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelled: bool,
}

/// `auth:login-started` payload: the authorization URL the daemon opened (or
/// tried to open) in the browser, for the "didn't open? use this link"
/// fallback. The daemon is now waiting on its loopback redirect.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LoginStartedInfo {
    pub auth_url: String,
}

/// `POST /api/auth/id-token/challenge` body: what a host needs to ask Google
/// for an ID token. `server_client_id` is the OAuth client the token must be
/// issued for (the audience the relay accepts), and `nonce` the single-use
/// relay nonce the token must carry.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IdTokenChallenge {
    pub server_client_id: String,
    pub nonce: String,
}

/// `POST /api/auth/id-token` request: the ID token Google issued for the
/// challenge, and the nonce it was asked to carry. Answered with a
/// `LoginResponse`, never `cancelled`.
#[typeshare]
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct IdTokenSignIn {
    pub id_token: String,
    pub nonce: String,
}

/// Prints the nonce, never the ID token: a stray debug log must not leak a
/// credential.
impl std::fmt::Debug for IdTokenSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdTokenSignIn")
            .field("nonce", &self.nonce)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_cap_login_renders_null_auth_and_the_limit() {
        let refused = LoginResponse {
            auth: None,
            device_limit: Some(DeviceLimitDetail { current: 3, max: 3 }),
            cancelled: false,
        };
        assert_eq!(
            serde_json::to_string(&refused).unwrap(),
            r#"{"auth":null,"device_limit":{"current":3,"max":3}}"#
        );
    }

    #[test]
    fn successful_login_omits_device_limit() {
        let ok = LoginResponse {
            auth: Some(AuthStatusInfo {
                authenticated: true,
                ..Default::default()
            }),
            device_limit: None,
            cancelled: false,
        };
        assert!(!serde_json::to_string(&ok).unwrap().contains("device_limit"));
    }

    /// A cancel is a typed outcome: `cancelled` appears only when true, and a
    /// client that never saw the field still decodes the old shapes.
    #[test]
    fn cancelled_login_renders_the_flag_only_when_set() {
        let cancelled = LoginResponse {
            auth: None,
            device_limit: None,
            cancelled: true,
        };
        assert_eq!(
            serde_json::to_string(&cancelled).unwrap(),
            r#"{"auth":null,"cancelled":true}"#
        );
        let old: LoginResponse = serde_json::from_str(r#"{"auth":null}"#).unwrap();
        assert!(!old.cancelled);
    }
}
