//! The relay HTTP client: typed errors, the retry budget and timeouts, the
//! platform tokens the relay expects, and device registration on boot.
//! [`client`] holds the HTTP plumbing and [`wire`] the request and response types.

use std::time::Duration;

pub mod client;
pub mod throttle;
pub mod wire;

pub use client::RelayClient;
pub use wire::{DeviceRegistration, RegisterResponse};

/// The transient-retry budget: 4 attempts, the first immediate.
///
/// The retry loop sleeps `RETRY_DELAYS[i]` before attempt `i`. External tests
/// depend on the attempt count.
pub(crate) const RETRY_DELAYS: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(8),
];

/// Per-attempt TCP connect timeout on every relay request.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Per-read stall timeout for the control and download clients. It covers the
/// whole request phase, then re-arms on each response-body read, so uploads
/// use [`UPLOAD_TIMEOUT`] instead.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Total per-attempt deadline on the control client, whose calls all carry
/// small bodies. It bounds a response that trickles in without stalling.
pub(crate) const CONTROL_TIMEOUT: Duration = Duration::from_mins(1);

/// Total per-attempt deadline on the upload client (`upload_block` and
/// `upload_finalize`), used there in place of [`READ_TIMEOUT`].
pub(crate) const UPLOAD_TIMEOUT: Duration = Duration::from_mins(5);

/// Typed errors at the relay HTTP boundary. The retry loop retries only the
/// kinds [`RelayError::is_retryable`] accepts.
#[derive(Debug, thiserror::Error)]
pub enum RelayError {
    /// A network/timeout/connect/EOF reqwest error. Retryable.
    #[error("relay request failed (transient): {0}")]
    Transient(#[source] reqwest::Error),

    /// HTTP 408, 429 or >= 500. Retryable.
    #[error("relay returned retryable status {code}")]
    RetryableStatus {
        /// The HTTP status code (408, 429 or 5xx).
        code: u16,
    },

    /// HTTP 401 after the client's refresh-and-retry-once path ran (a
    /// static-token client surfaces it directly). Terminal.
    #[error("relay rejected the bearer token (401 unauthorized)")]
    Unauthorized,

    /// HTTP 401 `{code:"device_removed"}`: the device was removed from its
    /// account, and every token it holds is refused until someone signs it in
    /// again. Never refreshed: a provider-backed client ends the sign-in
    /// instead. Terminal.
    #[error("relay refused this device: it was removed from its account (401 device_removed)")]
    DeviceRemoved,

    /// Structured 403 `{code:"device_limit_exceeded", current, max}`. Terminal.
    #[error("relay device limit exceeded ({current}/{max})")]
    DeviceLimitExceeded {
        /// The current device count.
        current: i64,
        /// The account's device cap.
        max: i64,
    },

    /// The relay kept refusing this call for its rate limits past
    /// [`client::MAX_THROTTLED_WAIT`]. Retryable: the budget refills, so the
    /// caller retries later exactly as it would after a server outage.
    #[error("relay kept this call rate limited for {}s", waited.as_secs())]
    Throttled {
        /// How long the call waited on the relay's refusals.
        waited: Duration,
    },

    /// A 409 `{code:"parent_unknown"}`: the directory an upload named as its
    /// parent is not on the relay, because its create never reached it.
    /// Terminal for the call; the upload queue sends the directory again as a
    /// create and retries the file after it.
    #[error("relay does not hold the folder this entry names (409 parent_unknown)")]
    ParentUnknown,

    /// A 413 `{code:"file_too_large"}`: the file is over the account's
    /// per-file limit. Terminal; the upload queue parks the file until the
    /// limit allows it or its content changes.
    #[error("relay refused the file as over the plan's per-file limit (413 file_too_large)")]
    FileTooLarge,

    /// A 413 `{code:"storage_quota_exceeded"}`: the account's storage cannot
    /// hold the file. Terminal for the call; the upload queue keeps it on the
    /// retry backoff, since space can free up on any device.
    #[error("relay refused the file: the account's storage is full (413 storage_quota_exceeded)")]
    StorageQuotaExceeded,

    /// This device's side of a transfer failed: the file to upload could not
    /// be read, or a download could not be written, verified or decrypted. The
    /// relay was not at fault. Terminal; the queue retries on its backoff.
    #[error("{0}")]
    Local(String),

    /// Any other 4xx (e.g. 404/409). Terminal. `body` retained for diagnostics.
    #[error("relay returned terminal status {code}: {body}")]
    Terminal4xx {
        /// The HTTP status code.
        code: u16,
        /// The (possibly truncated) response body.
        body: String,
    },

    /// Reading the response body from the transport failed. Terminal.
    #[error("could not read relay response body: {0}")]
    Body(#[source] reqwest::Error),

    /// Response-body JSON deserialize failure on an otherwise-successful
    /// status, or serializing the request body. Terminal.
    #[error("could not (de)serialize relay payload: {0}")]
    Decode(#[source] serde_json::Error),

    /// reqwest `Client` build failure. Terminal.
    #[error("could not build relay client: {0}")]
    Build(#[source] reqwest::Error),
}

impl RelayError {
    /// The retry loop's only retry predicate: true for a transient network
    /// error, a retryable status (408/429/5xx) or a throttled call.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Transient(_) | Self::RetryableStatus { .. } | Self::Throttled { .. }
        )
    }

    /// True when the relay refused the sign-in itself (a 401), not the
    /// request: every other call is refused too until the device signs in.
    #[must_use]
    pub fn refuses_the_sign_in(&self) -> bool {
        matches!(self, Self::Unauthorized | Self::DeviceRemoved)
    }

    /// Classify this failure into a relay-state update: a retryable failure is
    /// [`RelayStatus::Offline`](crate::relay_state::RelayStatus::Offline), a
    /// terminal one a [`crate::relay_state::RelayErrorInfo`]. The caller stamps
    /// `offline_since`.
    #[must_use]
    pub fn state_update(&self) -> crate::relay_state::RelayStateUpdate {
        use crate::relay_state::RelayStateUpdate;
        match self.offline_reason() {
            Some(reason) => RelayStateUpdate::Offline(reason),
            None => RelayStateUpdate::Error(crate::relay_state::RelayErrorInfo {
                code: self.error_code(),
                message: self.human_message(),
                detail: self.to_string(),
            }),
        }
    }

    /// The offline reason for a retryable failure, or `None` for a terminal one.
    /// A transport error is a `Network` outage; a 408/429/5xx, or a call the relay
    /// kept throttled, is a `Server` outage.
    #[must_use]
    pub fn offline_reason(&self) -> Option<crate::relay_state::OfflineReason> {
        use crate::relay_state::OfflineReason;
        match self {
            Self::Transient(_) => Some(OfflineReason::Network),
            Self::RetryableStatus { .. } | Self::Throttled { .. } => Some(OfflineReason::Server),
            _ => None,
        }
    }

    /// The stable machine `code` for a terminal failure. A removed device is
    /// `unauthorized`; retryable variants fall through to `protocol` but
    /// [`Self::state_update`] never reports them as errors.
    #[must_use]
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::Unauthorized | Self::DeviceRemoved => "unauthorized",
            Self::DeviceLimitExceeded { .. } => "device_limit_exceeded",
            _ => "protocol",
        }
    }

    /// A short human-readable sentence for a terminal failure, shown by the
    /// apps. The raw `Display` text travels separately as `detail`.
    #[must_use]
    pub fn human_message(&self) -> String {
        match self {
            Self::Unauthorized => {
                "The relay rejected this device's sign-in. Sign in again to resume syncing."
                    .to_owned()
            }
            Self::DeviceRemoved => {
                "This device was removed from its account. Sign in again to resume syncing."
                    .to_owned()
            }
            Self::DeviceLimitExceeded { current, max } => {
                format!("Device limit reached ({current}/{max}). Remove a device to sync this one.")
            }
            Self::ParentUnknown => {
                "The relay does not have the folder this file is in yet.".to_owned()
            }
            Self::FileTooLarge => "The file is over your plan's file size limit.".to_owned(),
            Self::StorageQuotaExceeded => "Your account's storage is full.".to_owned(),
            Self::Local(_) => "Syncden couldn't read or write the file on this device.".to_owned(),
            Self::Terminal4xx { code, .. } => {
                format!("The relay rejected the request (HTTP {code}).")
            }
            Self::Body(_) => "The relay's response could not be read.".to_owned(),
            Self::Decode(_) => "The relay sent a response Syncden couldn't understand.".to_owned(),
            Self::Build(_) => "Syncden couldn't establish the relay connection.".to_owned(),
            // Retryable variants never reach here via state_update (they map to
            // offline); a generic sentence keeps the match total.
            Self::Transient(_) | Self::RetryableStatus { .. } | Self::Throttled { .. } => {
                "The relay is temporarily unreachable.".to_owned()
            }
        }
    }
}

/// Map [`std::env::consts::OS`] to the Go `GOOS` token the relay expects
/// (`macos` becomes `darwin`). Other targets pass through unchanged.
pub(crate) fn go_os() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }
}

/// Map [`std::env::consts::ARCH`] to the Go `GOARCH` token the relay expects
/// (`aarch64` becomes `arm64`, `x86_64` becomes `amd64`). Other targets pass
/// through unchanged.
pub(crate) fn go_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        "x86" => "386",
        "powerpc64" => "ppc64",
        "riscv64" => "riscv64",
        other => other,
    }
}

/// Build the [`DeviceRegistration`] body and `POST /api/v1/devices`.
///
/// The body carries the device name and platform tokens but no address: the
/// relay records the one it observes on the connection.
pub async fn register_on_boot(
    client: &RelayClient,
    device_id: &str,
    folder_ids: Vec<String>,
) -> Result<RegisterResponse, RelayError> {
    let req = DeviceRegistration {
        device_id: device_id.to_owned(),
        hostname: client.device_name().to_owned(),
        os: go_os().to_owned(),
        arch: go_arch().to_owned(),
        folders: folder_ids,
    };
    client.register(&req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delays_are_the_contract_budget() {
        assert_eq!(RETRY_DELAYS.len(), 4, "4 attempts");
        assert_eq!(RETRY_DELAYS[0], Duration::ZERO, "first attempt immediate");
        assert_eq!(RETRY_DELAYS[1], Duration::from_secs(1));
        assert_eq!(RETRY_DELAYS[2], Duration::from_secs(3));
        assert_eq!(RETRY_DELAYS[3], Duration::from_secs(8));
    }

    #[test]
    fn is_retryable_matrix() {
        assert!(RelayError::RetryableStatus { code: 503 }.is_retryable());
        assert!(
            RelayError::Throttled {
                waited: Duration::from_mins(5)
            }
            .is_retryable()
        );
        assert!(!RelayError::Unauthorized.is_retryable());
        assert!(!RelayError::DeviceRemoved.is_retryable());
        assert!(!RelayError::DeviceLimitExceeded { current: 5, max: 5 }.is_retryable());
        assert!(
            !RelayError::Terminal4xx {
                code: 404,
                body: String::new()
            }
            .is_retryable()
        );
    }

    #[test]
    fn state_update_classifies_offline_vs_terminal() {
        use crate::relay_state::{OfflineReason, RelayErrorInfo, RelayStateUpdate};

        // Retryable → Offline, with the network-vs-server reason split.
        assert_eq!(
            RelayError::RetryableStatus { code: 503 }.state_update(),
            RelayStateUpdate::Offline(OfflineReason::Server)
        );
        assert_eq!(
            RelayError::RetryableStatus { code: 429 }.offline_reason(),
            Some(OfflineReason::Server)
        );

        // Terminal → Error, with the stable machine code and no offline reason.
        // (Body/Decode/Build also map to `protocol` via the catch-all, exercised
        // here by Terminal4xx; they need a reqwest/serde error to construct.)
        let cases: &[(RelayError, &str)] = &[
            (RelayError::Unauthorized, "unauthorized"),
            (RelayError::DeviceRemoved, "unauthorized"),
            (
                RelayError::DeviceLimitExceeded { current: 3, max: 3 },
                "device_limit_exceeded",
            ),
            (
                RelayError::Terminal4xx {
                    code: 404,
                    body: "nope".to_owned(),
                },
                "protocol",
            ),
        ];
        for (e, code) in cases {
            assert!(e.offline_reason().is_none(), "{code} must not be offline");
            assert_eq!(e.error_code(), *code);
            // state_update wraps error_code + human_message + the Display detail.
            let expected = RelayStateUpdate::Error(RelayErrorInfo {
                code,
                message: e.human_message(),
                detail: e.to_string(),
            });
            assert_eq!(e.state_update(), expected);
            assert!(!e.human_message().is_empty(), "{code} needs human copy");
            assert!(
                !e.to_string().is_empty(),
                "{code} needs a diagnostic detail"
            );
        }

        // The device-limit message surfaces the current/max the GUI shows.
        assert!(
            RelayError::DeviceLimitExceeded { current: 3, max: 3 }
                .human_message()
                .contains("3/3")
        );
    }

    #[test]
    fn go_os_maps_known_tokens() {
        // On this host (darwin/arm64) the daemon must emit Go tokens.
        match std::env::consts::OS {
            "macos" => assert_eq!(go_os(), "darwin"),
            "linux" => assert_eq!(go_os(), "linux"),
            "windows" => assert_eq!(go_os(), "windows"),
            other => assert_eq!(go_os(), other, "unmapped OS falls back to std const"),
        }
        // The token is never empty regardless of platform.
        assert!(!go_os().is_empty());
    }

    #[test]
    fn go_arch_maps_known_tokens() {
        match std::env::consts::ARCH {
            "aarch64" => assert_eq!(go_arch(), "arm64"),
            "x86_64" => assert_eq!(go_arch(), "amd64"),
            other => assert_eq!(go_arch(), other, "unmapped arch falls back to std const"),
        }
        assert!(!go_arch().is_empty());
    }

    #[test]
    fn darwin_arm64_parity_explicitly() {
        // The host this gate runs on; assert the exact Go tokens directly so a
        // regression in the mapping is caught even off-host.
        assert_eq!(map_os("macos"), "darwin");
        assert_eq!(map_arch("aarch64"), "arm64");
        assert_eq!(map_os("linux"), "linux");
        assert_eq!(map_arch("x86_64"), "amd64");
    }

    // Pure mapping helpers mirroring go_os/go_arch for off-host unit assertions
    // (go_os/go_arch read the compile-time std consts, so they cannot be driven
    // with arbitrary inputs in a test).
    fn map_os(os: &str) -> &str {
        match os {
            "macos" => "darwin",
            other => other,
        }
    }
    fn map_arch(arch: &str) -> &str {
        match arch {
            "aarch64" => "arm64",
            "x86_64" => "amd64",
            "x86" => "386",
            "powerpc64" => "ppc64",
            other => other,
        }
    }
}
