//! Reads the 32-byte vault key for encrypted folders from `crypto.json`
//! (`{"vault_key": "<standard base64>", ...}`; other fields are ignored). The
//! key is used for per-block content crypto (`crate::crypto`); on any error the
//! boot logs it and runs unencrypted.

use std::path::Path;

use base64::Engine as _;
use serde::Deserialize;

use crate::crypto::VaultKey;

/// The deserialized `crypto.json`. Only `vault_key` is read.
#[derive(Debug, Default, Deserialize)]
struct KeyStoreFile {
    /// The base64-encoded 32-byte vault key (empty/absent ⇒ no encryption).
    #[serde(default)]
    vault_key: String,
}

/// Errors reading `crypto.json`. Boot logs every variant and runs unencrypted.
#[derive(Debug, thiserror::Error)]
pub enum KeyStoreError {
    /// Reading `crypto.json` failed for a reason other than its absence.
    #[error("read crypto.json: {0}")]
    ReadFile(#[source] std::io::Error),

    /// Deserializing the JSON failed.
    #[error("parse crypto.json: {0}")]
    Parse(#[from] serde_json::Error),

    /// The `vault_key` field was not valid standard base64.
    #[error("decode crypto.json vault_key base64: {0}")]
    Decode(#[source] base64::DecodeError),

    /// The decoded key was not a valid vault key (wrong length).
    #[error("crypto.json {0}")]
    Key(#[from] crate::crypto::CryptoError),
}

/// The `crypto.json` file name under the config dir.
const FILE_NAME: &str = "crypto.json";

/// Load `<config_dir>/crypto.json` and return the vault key if one is present.
///
/// `Ok(None)` means no encryption: the file is absent or its `vault_key` is empty.
///
/// # Errors
/// [`KeyStoreError`] on an unreadable file, bad JSON or base64, or a wrong-length key.
pub fn load(config_dir: &Path) -> Result<Option<VaultKey>, KeyStoreError> {
    let path = config_dir.join(FILE_NAME);
    let raw = match std::fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(KeyStoreError::ReadFile(e)),
    };
    let ks: KeyStoreFile = serde_json::from_str(&raw)?;
    if ks.vault_key.is_empty() {
        return Ok(None);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&ks.vault_key)
        .map_err(KeyStoreError::Decode)?;
    Ok(Some(VaultKey::from_bytes(&bytes)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-keystore-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// Standard base64 of the 32 bytes 0..32.
    fn key_b64() -> String {
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        base64::engine::general_purpose::STANDARD.encode(raw)
    }

    #[test]
    fn absent_file_is_none_not_error() {
        let dir = scratch_dir("absent");
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_vault_key_is_none() {
        let dir = scratch_dir("empty");
        std::fs::write(dir.join(FILE_NAME), r#"{"vault_key":""}"#).unwrap();
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_vault_key_field_is_none() {
        let dir = scratch_dir("missing-field");
        std::fs::write(dir.join(FILE_NAME), r#"{"device_public_key":"AAAA"}"#).unwrap();
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn harness_shape_loads_a_32_byte_key() {
        let dir = scratch_dir("ok");
        let json = format!(r#"{{"vault_key":"{}"}}"#, key_b64());
        std::fs::write(dir.join(FILE_NAME), json).unwrap();
        let key = load(&dir).unwrap();
        assert!(key.is_some(), "a 32-byte base64 key loads");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn superset_extra_fields_are_ignored() {
        let dir = scratch_dir("superset");
        let json = format!(
            r#"{{"vault_key":"{}","device_private_key":"AAAA","device_public_key":"BBBB"}}"#,
            key_b64()
        );
        std::fs::write(dir.join(FILE_NAME), json).unwrap();
        assert!(load(&dir).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_length_key_is_a_key_error() {
        let dir = scratch_dir("shortkey");
        // Base64 of 16 bytes: decodes fine but is not a 32-byte vault key.
        let short = base64::engine::general_purpose::STANDARD.encode([0_u8; 16]);
        std::fs::write(dir.join(FILE_NAME), format!(r#"{{"vault_key":"{short}"}}"#)).unwrap();
        assert!(matches!(load(&dir), Err(KeyStoreError::Key(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_base64_vault_key_is_a_decode_error() {
        let dir = scratch_dir("badb64");
        std::fs::write(dir.join(FILE_NAME), r#"{"vault_key":"not!base64!!"}"#).unwrap();
        assert!(matches!(load(&dir), Err(KeyStoreError::Decode(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
