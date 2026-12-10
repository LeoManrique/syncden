//! The `auth.json` token store: the one shape every read, sign-in, renewal and
//! sign-out goes through, written `0600` atomically and durably.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The `auth.json` file name under the config dir.
const FILE_NAME: &str = "auth.json";

/// The full persisted `auth.json` shape. Every field has a serde default, so a
/// partial file still deserializes, and every field is written even when empty.
/// A file without a `relay_refresh_token` is never renewed.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct StoredTokens {
    /// The relay session's refresh token. Rotated by every renewal, so the
    /// one stored is the only one the relay will honour next.
    #[serde(default)]
    pub relay_refresh_token: String,
    /// The relay JWT: the Bearer token attached to every authed relay call.
    #[serde(default)]
    pub relay_jwt: String,
    /// RFC3339 expiry of `relay_jwt` (drives the proactive refresh decision).
    #[serde(default)]
    pub relay_jwt_expires_at: String,
    /// The relay-side user id this token authenticates as.
    #[serde(default)]
    pub user_id: String,
    /// The account email.
    #[serde(default)]
    pub email: String,
    /// The display name.
    #[serde(default)]
    pub name: String,
    /// The avatar URL (may be empty).
    #[serde(default)]
    pub picture: String,
}

impl StoredTokens {
    /// True when the store represents an authenticated session: a non-empty
    /// relay JWT, which is what `GET /api/auth` projects.
    #[must_use]
    pub fn authenticated(&self) -> bool {
        !self.relay_jwt.is_empty()
    }
}

/// Prints the identity and which credentials are present, never their values:
/// a stray debug log must not leak a token.
impl std::fmt::Debug for StoredTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredTokens")
            .field("user_id", &self.user_id)
            .field("relay_jwt_expires_at", &self.relay_jwt_expires_at)
            .field("has_relay_jwt", &!self.relay_jwt.is_empty())
            .field(
                "has_relay_refresh_token",
                &!self.relay_refresh_token.is_empty(),
            )
            .finish_non_exhaustive()
    }
}

/// Typed errors at the `auth.json` write boundary. The login handler maps these
/// to a 500 (`reject`); `clear` failures on logout likewise reject.
#[derive(Debug, thiserror::Error)]
pub enum TokenStoreError {
    /// Reading the existing `auth.json` failed (used by `load`).
    #[error("read auth.json: {0}")]
    ReadFile(#[source] std::io::Error),

    /// Writing (or fsync/rename of) `auth.json` failed.
    #[error("write auth.json: {0}")]
    WriteFile(#[source] std::io::Error),

    /// Removing `auth.json` failed for a reason other than "not found".
    #[error("remove auth.json: {0}")]
    RemoveFile(#[source] std::io::Error),

    /// (De)serializing the token JSON failed.
    #[error("serialize auth.json: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// The `auth.json` path under `config_dir`.
fn path_of(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE_NAME)
}

/// Load the current `auth.json`. Returns `Ok(None)` when the file does not exist
/// (never logged in), so the caller treats absence as unauthenticated.
pub fn load(config_dir: &Path) -> Result<Option<StoredTokens>, TokenStoreError> {
    let path = path_of(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(raw) => Ok(Some(serde_json::from_str(&raw)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(TokenStoreError::ReadFile(e)),
    }
}

/// Persist `tokens` to `<config_dir>/auth.json`, mode `0600`, durably and
/// atomically ([`crate::os::atomic_write`]).
pub fn store(config_dir: &Path, tokens: &StoredTokens) -> Result<(), TokenStoreError> {
    let data = serde_json::to_vec_pretty(tokens)?;
    // `0600`: the file holds the relay JWT and the session's refresh token.
    crate::os::atomic_write::write_atomic(&path_of(config_dir), &data, 0o600)
        .map_err(TokenStoreError::WriteFile)
}

/// Remove `<config_dir>/auth.json`. A missing file is a success.
pub fn clear(config_dir: &Path) -> Result<(), TokenStoreError> {
    let path = path_of(config_dir);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(TokenStoreError::RemoveFile(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-tokstore-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn sample() -> StoredTokens {
        StoredTokens {
            relay_refresh_token: "srt_abc".to_owned(),
            relay_jwt: "eyJ.relay.jwt".to_owned(),
            relay_jwt_expires_at: "2026-06-06T12:00:00Z".to_owned(),
            user_id: "user-1".to_owned(),
            email: "a@example.com".to_owned(),
            name: "Peer A".to_owned(),
            picture: "https://x/y.png".to_owned(),
        }
    }

    #[test]
    fn load_absent_is_none_not_error() {
        let dir = scratch_dir("absent");
        assert!(load(&dir).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_then_load_round_trips_all_fields() {
        let dir = scratch_dir("roundtrip");
        let t = sample();
        store(&dir, &t).unwrap();
        let got = load(&dir).unwrap().expect("present after store");
        assert_eq!(got.relay_jwt, t.relay_jwt);
        assert_eq!(got.relay_refresh_token, t.relay_refresh_token);
        assert_eq!(got.relay_jwt_expires_at, t.relay_jwt_expires_at);
        assert_eq!(got.user_id, t.user_id);
        assert_eq!(got.email, t.email);
        assert_eq!(got.name, t.name);
        assert_eq!(got.picture, t.picture);
        assert!(got.authenticated());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_is_atomic_no_tmp_left_behind() {
        let dir = scratch_dir("atomic");
        store(&dir, &sample()).unwrap();
        assert!(dir.join("auth.json").exists());
        assert!(
            !dir.join("auth.json.tmp").exists(),
            "the temp file must be renamed away, not left behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn store_writes_mode_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch_dir("perms");
        store(&dir, &sample()).unwrap();
        let mode = std::fs::metadata(dir.join("auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "auth.json must be owner-only rw");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_removes_the_file() {
        let dir = scratch_dir("clear");
        store(&dir, &sample()).unwrap();
        assert!(dir.join("auth.json").exists());
        clear(&dir).unwrap();
        assert!(!dir.join("auth.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_when_absent_is_a_silent_success() {
        let dir = scratch_dir("clear-absent");
        // No file written: clearing must not error.
        clear(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_is_superset_tolerant() {
        // A file carrying a future/unknown field still deserializes.
        let dir = scratch_dir("superset");
        std::fs::write(
            dir.join("auth.json"),
            r#"{"relay_jwt":"tok","future_field":123,"name":"N"}"#,
        )
        .unwrap();
        let got = load(&dir).unwrap().unwrap();
        assert_eq!(got.relay_jwt, "tok");
        assert_eq!(got.name, "N");
        assert!(got.user_id.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_prints_no_secret() {
        let printed = format!("{:?}", sample());
        assert!(
            printed.contains("user-1"),
            "the identity is printed: {printed}"
        );
        assert!(
            !printed.contains("srt_abc"),
            "no relay refresh token: {printed}"
        );
        assert!(
            !printed.contains("eyJ.relay.jwt"),
            "no relay JWT: {printed}"
        );
    }

    #[test]
    fn empty_store_is_not_authenticated() {
        assert!(!StoredTokens::default().authenticated());
    }
}
