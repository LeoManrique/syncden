//! Launch-at-login (`/api/autostart`). The daemon owns the preference and the
//! OS registration; the GUIs are one toggle over this route.

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

/// `GET`/`PATCH /api/autostart` body.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AutostartInfo {
    /// Whether the daemon launches at login on this device.
    pub enabled: bool,
}

/// `PATCH /api/autostart` body.
#[typeshare]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AutostartUpdateRequest {
    pub enabled: bool,
}

/// The daemon's default when it has never persisted a preference: on. Not a
/// client fallback: a client that cannot read the preference shows it as
/// unknown.
pub const AUTOSTART_DEFAULT: bool = true;
