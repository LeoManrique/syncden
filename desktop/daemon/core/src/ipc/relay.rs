//! The relay status route, `GET /api/relay`, with its `relay:status-changed`
//! publisher, and `GET /api/account/devices`, every device on the account read
//! fresh from the relay. The wire status is `needs_login` whenever signed out,
//! over the observed [`RelayStatus`].

use std::cmp::Reverse;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use jiff::Timestamp;
use syncden_ipc_contract::events::EventKind;
use syncden_ipc_contract::relay::{
    AccountDevice, AccountDevicesResponse, RelayErrorInfo, RelayStatusInfo, relay_status,
};

use crate::ipc::response::ApiError;
use crate::ipc::{AppState, non_empty};
use crate::relay::RelayClient;
use crate::relay::wire::AccountDeviceInfo;
use crate::relay_state::RelayStatus;
use crate::token_store;

/// `GET /api/relay`: the assembled relay status. Never rejects.
pub(crate) async fn get_relay(State(state): State<AppState>) -> Json<RelayStatusInfo> {
    Json(assemble_status(&state))
}

/// Publish `relay:status-changed` carrying the full assembled status payload,
/// which clients apply wholesale.
fn publish_status(state: &AppState) {
    let payload = assemble_status(state);
    state.bus().publish(EventKind::RelayStatusChanged, payload);
}

/// Spawn the relay status publisher: every [`crate::relay_state::RelayState`]
/// transition and every `auth:changed` becomes a `relay:status-changed` push of
/// the current state. On a sign-in the relay ended it also uninstalls the relay
/// client. Runs until the [`Shutdown`](crate::shutdown::Shutdown) signal fires.
pub(crate) fn spawn_status_publisher(
    state: AppState,
    shutdown: std::sync::Arc<crate::shutdown::Shutdown>,
    mut auth: crate::events::Subscription,
) {
    tokio::spawn(async move {
        let mut rx = state.relay_state().subscribe();
        // Every `auth:changed` is paired here with a `relay:status-changed`.
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                changed = rx.changed() => {
                    if changed.is_err() {
                        return; // The holder is gone: the process is shutting down.
                    }
                    publish_status(&state);
                }
                event = auth.recv() => {
                    match event {
                        Some(event) if event.kind == EventKind::AuthChanged => {
                            if crate::ipc::auth::uninstall_signed_out_relay(&state) {
                                crate::ipc::auth::report_relay_signed_out(&state);
                            }
                            publish_status(&state);
                        }
                        Some(_) => {}
                        None => return, // The bus is gone: the process is shutting down.
                    }
                }
            }
        }
    });
}

/// Assemble the current [`RelayStatusInfo`] from the token store, the relay URL
/// and device id, and the connection-state holder. Shared by `GET` and the
/// publisher.
fn assemble_status(state: &AppState) -> RelayStatusInfo {
    let tokens = state.token_provider().stored();
    let authenticated = tokens
        .as_ref()
        .is_some_and(token_store::StoredTokens::authenticated);
    let (user_email, user_name) = tokens.map(|t| (t.email, t.name)).unwrap_or_default();

    let snap = state.relay_state().snapshot();
    let status = wire_status(authenticated, snap.status);

    // The offline and error details follow the effective status, never the observed one.
    let (offline_reason, offline_since, error) = match status.as_str() {
        relay_status::OFFLINE => (
            snap.offline_reason.map(|r| r.as_wire().to_owned()),
            snap.offline_since,
            None,
        ),
        relay_status::ERROR => (None, None, snap.error.map(project_error)),
        _ => (None, None, None),
    };

    RelayStatusInfo {
        status,
        device_id: state.device_id().to_owned(),
        relay_url: state.relay_url().to_owned(),
        last_sync: snap.last_sync,
        offline_reason,
        offline_since,
        error,
        peer_count: snap.peer_count,
        authenticated,
        max_file_size: snap.upload_limit.map(|limit| limit.max_file_size),
        upgrade_raises_max_file_size: snap.upload_limit.is_some_and(|limit| limit.upgrade_raises),
        user_email: non_empty(user_email),
        user_name: non_empty(user_name),
    }
}

/// The effective wire status, read live, exactly as `GET /api/relay` reports it.
pub(crate) fn effective_status(state: &AppState) -> String {
    assemble_status(state).status
}

/// Project the holder's structured error into the wire shape.
fn project_error(info: crate::relay_state::RelayErrorInfo) -> RelayErrorInfo {
    RelayErrorInfo {
        code: info.code.to_owned(),
        message: info.message,
        detail: info.detail,
    }
}

/// `GET /api/account/devices`: every device on the account, this one first
/// and marked. A relay failure is a 502, so a client keeps the list it has.
pub(crate) async fn account_devices(
    State(state): State<AppState>,
) -> Result<Json<AccountDevicesResponse>, ApiError> {
    let this_device_id = state.device_id().to_owned();
    let devices = authed_client(&state)?
        .list_devices()
        .await
        .map_err(|e| ApiError::bad_gateway(format!("relay list devices: {e}")))?;
    Ok(Json(AccountDevicesResponse {
        devices: account_device_list(devices, &this_device_id),
        this_device_id,
    }))
}

/// The relay's device list in display order: this device first,
/// then the others from the most recently seen, each with its folders sorted.
/// A `last_seen` that does not parse sorts last; ties keep the relay's order.
fn account_device_list(
    devices: Vec<AccountDeviceInfo>,
    this_device_id: &str,
) -> Vec<AccountDevice> {
    let mut listed: Vec<AccountDevice> = devices
        .into_iter()
        .map(|d| account_device(d, this_device_id))
        .collect();
    listed.sort_by_cached_key(|d| {
        (
            !d.this_device,
            Reverse(d.last_seen.parse::<Timestamp>().ok()),
        )
    });
    listed
}

/// One relay device on the wire, its empty strings projected to absent.
fn account_device(device: AccountDeviceInfo, this_device_id: &str) -> AccountDevice {
    let mut folder_ids = device.folders;
    folder_ids.sort_unstable();
    AccountDevice {
        this_device: device.device_id == this_device_id,
        device_id: device.device_id,
        hostname: non_empty(device.hostname),
        os: non_empty(device.os),
        arch: non_empty(device.arch),
        online: device.online,
        last_seen: device.last_seen,
        folder_ids,
    }
}

/// A relay client for the account routes, on the daemon's one
/// [`TokenProvider`](crate::auth_provider::TokenProvider).
pub(crate) fn authed_client(state: &AppState) -> Result<RelayClient, ApiError> {
    RelayClient::with_provider(
        state.relay_url().to_owned(),
        Arc::clone(state.token_provider()),
        state.device_id().to_owned(),
        state.device_name().to_owned(),
    )
    .map_err(|e| ApiError::internal(format!("build relay client: {e}")))
}

/// The wire `status`: `needs_login` when unauthenticated, whatever was observed;
/// otherwise the observed status's wire string.
fn wire_status(authenticated: bool, observed: RelayStatus) -> String {
    if authenticated {
        observed.as_wire().to_owned()
    } else {
        relay_status::NEEDS_LOGIN.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_login_pin_overrides_observed_status_when_unauthenticated() {
        assert_eq!(wire_status(false, RelayStatus::Connected), "needs_login");
        assert_eq!(wire_status(false, RelayStatus::Disconnected), "needs_login");
        assert_eq!(wire_status(false, RelayStatus::Error), "needs_login");
    }

    #[test]
    fn authenticated_reports_the_observed_status() {
        assert_eq!(wire_status(true, RelayStatus::Connected), "connected");
        assert_eq!(wire_status(true, RelayStatus::Connecting), "connecting");
        assert_eq!(wire_status(true, RelayStatus::Disconnected), "disconnected");
        assert_eq!(wire_status(true, RelayStatus::Offline), "offline");
        assert_eq!(wire_status(true, RelayStatus::Error), "error");
    }

    #[test]
    fn unauthenticated_offline_is_pinned_to_needs_login() {
        // The needs_login overlay suppresses the offline/error detail: a
        // logged-out user is `needs_login`, not `offline`.
        assert_eq!(wire_status(false, RelayStatus::Offline), "needs_login");
    }

    fn dev(id: &str, folders: &[&str], online: bool) -> AccountDeviceInfo {
        AccountDeviceInfo {
            device_id: id.to_string(),
            hostname: format!("{id}-host"),
            os: "macos".to_string(),
            arch: "arm64".to_string(),
            online,
            last_seen: "2026-06-15T00:00:00Z".to_string(),
            folders: folders.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    /// A device seen at `last_seen`, with `folders`.
    fn seen(id: &str, last_seen: &str, folders: &[&str]) -> AccountDeviceInfo {
        AccountDeviceInfo {
            last_seen: last_seen.to_string(),
            ..dev(id, folders, true)
        }
    }

    /// The device ids of `devices`, in order.
    fn ids(devices: &[AccountDevice]) -> Vec<&str> {
        devices.iter().map(|d| d.device_id.as_str()).collect()
    }

    #[test]
    fn a_device_with_no_folders_is_listed() {
        let devices = account_device_list(
            vec![dev("mac", &["alpha"], true), dev("phone", &[], false)],
            "mac",
        );
        assert_eq!(ids(&devices), ["mac", "phone"]);
        assert!(devices[1].folder_ids.is_empty());
        assert!(!devices[1].online);
    }

    #[test]
    fn only_this_device_is_marked() {
        let devices = account_device_list(
            vec![dev("mac", &["alpha"], true), dev("pc", &["alpha"], true)],
            "pc",
        );
        let marked: Vec<&str> = devices
            .iter()
            .filter(|d| d.this_device)
            .map(|d| d.device_id.as_str())
            .collect();
        assert_eq!(marked, ["pc"]);
    }

    #[test]
    fn this_device_comes_first_even_when_seen_last() {
        let devices = account_device_list(
            vec![
                seen("pc", "2026-10-01T10:00:00Z", &[]),
                seen("mac", "2026-10-01T09:00:00Z", &[]),
            ],
            "mac",
        );
        assert_eq!(ids(&devices), ["mac", "pc"]);
    }

    #[test]
    fn other_devices_run_from_the_most_recently_seen() {
        let devices = account_device_list(
            vec![
                seen("old", "2026-09-01T00:00:00Z", &[]),
                seen("new", "2026-10-01T00:00:00.5+02:00", &[]),
                seen("mid", "2026-09-15T00:00:00Z", &[]),
            ],
            "mac",
        );
        assert_eq!(ids(&devices), ["new", "mid", "old"]);
    }

    #[test]
    fn a_last_seen_that_does_not_parse_sorts_last() {
        let devices = account_device_list(
            vec![
                seen("garbled", "yesterday", &[]),
                seen("old", "2026-09-01T00:00:00Z", &[]),
            ],
            "mac",
        );
        assert_eq!(ids(&devices), ["old", "garbled"]);
        assert_eq!(devices[1].last_seen, "yesterday");
    }

    #[test]
    fn a_devices_folders_are_sorted() {
        let devices =
            account_device_list(vec![dev("mac", &["gamma", "alpha", "beta"], true)], "mac");
        assert_eq!(devices[0].folder_ids, ["alpha", "beta", "gamma"]);
    }

    #[test]
    fn empty_identity_fields_are_absent() {
        let mut device = dev("bare", &[], true);
        device.hostname = String::new();
        device.os = String::new();
        device.arch = String::new();
        let devices = account_device_list(vec![device], "mac");
        assert_eq!(devices[0].hostname, None);
        assert_eq!(devices[0].os, None);
        assert_eq!(devices[0].arch, None);
    }

    #[test]
    fn identity_fields_flow_through() {
        let devices = account_device_list(vec![dev("mac", &[], true)], "mac");
        assert_eq!(devices[0].hostname.as_deref(), Some("mac-host"));
        assert_eq!(devices[0].os.as_deref(), Some("macos"));
        assert_eq!(devices[0].arch.as_deref(), Some("arm64"));
    }
}
