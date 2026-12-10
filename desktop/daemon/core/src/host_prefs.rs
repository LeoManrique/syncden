//! Device-local preferences that never sync (`host-prefs.json`), such as
//! autostart. A plain JSON file in the config dir, not a database row; a missing
//! file means "never configured".

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use syncden_ipc_contract::autostart::AUTOSTART_DEFAULT;

/// The `host-prefs.json` file name under the config dir.
const FILE_NAME: &str = "host-prefs.json";

/// The contract's seed policy ([`AUTOSTART_DEFAULT`]): the serde default for
/// [`HostPrefs::autostart`] and the value the first boot persists.
const fn default_autostart() -> bool {
    AUTOSTART_DEFAULT
}

/// The device-local preferences document. Every field has a serde default, so
/// a partial file still deserializes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostPrefs {
    /// Whether the daemon registers itself to launch at login on this device.
    #[serde(default = "default_autostart")]
    pub autostart: bool,
}

impl Default for HostPrefs {
    fn default() -> Self {
        Self {
            autostart: default_autostart(),
        }
    }
}

/// Typed errors at the `host-prefs.json` boundary. Callers log them and
/// continue.
#[derive(Debug, thiserror::Error)]
pub enum HostPrefsError {
    /// Reading the existing file failed for a reason other than "not found".
    #[error("read host-prefs.json: {0}")]
    ReadFile(#[source] std::io::Error),

    /// Writing (or fsync/rename of) the file failed.
    #[error("write host-prefs.json: {0}")]
    WriteFile(#[source] std::io::Error),

    /// (De)serializing the preferences JSON failed.
    #[error("serialize host-prefs.json: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// The `host-prefs.json` path under `config_dir`.
fn path_of(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE_NAME)
}

/// Load the current preferences. Returns `Ok(None)` when the file does not exist
/// (never configured), so the caller distinguishes first boot from an explicit
/// stored value.
pub fn load(config_dir: &Path) -> Result<Option<HostPrefs>, HostPrefsError> {
    let path = path_of(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(raw) => Ok(Some(serde_json::from_str(&raw)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(HostPrefsError::ReadFile(e)),
    }
}

/// Persist `prefs` to `<config_dir>/host-prefs.json` durably and atomically
/// ([`crate::os::atomic_write`]), like `auth.json` and `sync-folders.yaml`.
pub fn store(config_dir: &Path, prefs: &HostPrefs) -> Result<(), HostPrefsError> {
    let data = serde_json::to_vec_pretty(prefs)?;
    // `0644`, like `sync-folders.yaml`: a device-local preference, no secret.
    crate::os::atomic_write::write_atomic(&path_of(config_dir), &data, 0o644)
        .map_err(HostPrefsError::WriteFile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-hostprefs-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn load_absent_is_none_not_error() {
        let dir = scratch_dir("absent");
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_then_load_round_trips() {
        let dir = scratch_dir("roundtrip");
        store(&dir, &HostPrefs { autostart: false }).unwrap();
        let got = load(&dir).unwrap().expect("present after store");
        assert!(!got.autostart);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_is_atomic_no_tmp_left_behind() {
        let dir = scratch_dir("atomic");
        store(&dir, &HostPrefs::default()).unwrap();
        assert!(dir.join("host-prefs.json").exists());
        assert!(!dir.join("host-prefs.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_field_defaults_to_enabled() {
        // A present file with no `autostart` key deserializes as enabled.
        let dir = scratch_dir("partial");
        std::fs::write(dir.join("host-prefs.json"), "{}").unwrap();
        let got = load(&dir).unwrap().unwrap();
        assert!(got.autostart);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_is_autostart_enabled() {
        assert!(HostPrefs::default().autostart);
    }
}
