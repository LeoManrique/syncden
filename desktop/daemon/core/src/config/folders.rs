//! The `sync-folders.yaml` document: its types, device-id provisioning and the
//! write-back, which preserves user data and omits false or empty fields.
//! [`FoldersFile`] owns the one read and the atomic write; a file that is
//! present but unreadable is [`ConfigDamage`] and is never overwritten.

use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use syncden_ipc_contract::folders::ConfigDamageReason;

/// The name of the folder marker every sync root carries
/// (`crate::scan::marker`). Never synced; each device keeps its own.
pub const FOLDER_MARKER: &str = ".syncden-folder";

/// Git's lock files under any `.git` directory, nested repositories included.
/// No persistent git file ends in `.lock`, so excluding them loses nothing.
pub const GIT_LOCK_PATTERN: &str = "**/.git/**/*.lock";

/// The name a node takes for a moment while it is recased on a volume that
/// ignores a rename by case alone (`crate::sync::recase`).
pub const RECASE_TEMP_PATTERN: &str = ".syncden-recase.*";

/// The always-on ignore patterns, applied in both directions: the folder
/// marker, download and recase temp names, the OS trash directories and git's
/// lock files. A pattern without a slash matches the name at any depth.
pub const SYSTEM_IGNORE_PATTERNS: &[&str] = &[
    FOLDER_MARKER,
    ".syncden.*.tmp",
    RECASE_TEMP_PATTERN,
    ".Trashes",
    ".Trash",
    ".Trash-*",
    "$RECYCLE.BIN",
    GIT_LOCK_PATTERN,
];

/// The `sync-folders.yaml` document. The `sync_folders` map preserves
/// YAML order via [`IndexMap`]; the folder ID is the map key.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Folders {
    // Serialized under the YAML key `sync_folders`.
    #[serde(rename = "sync_folders", default)]
    entries: IndexMap<String, FolderEntry>,
    // Only device-local facts live here; user ignore patterns are in
    // `crate::settings`. Unknown keys are tolerated and dropped on write.
    #[serde(default)]
    relay: RelayBlock,
}

/// One entry under `sync_folders`. The folder ID is the map key, not a field.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FolderEntry {
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// The `relay:` block. An absent field reads as empty or false, and an empty
/// or false field is omitted on write.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RelayBlock {
    /// Tolerated but never written or read: `Config::resolve` resolves the relay URL.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_id: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub encryption_enabled: bool,
}

impl Folders {
    /// The ordered sync-folder map (folder ID -> entry).
    #[must_use]
    pub fn sync_folders(&self) -> &IndexMap<String, FolderEntry> {
        &self.entries
    }

    /// The relay block (the device-id source for registration).
    #[must_use]
    pub fn relay(&self) -> &RelayBlock {
        &self.relay
    }

    /// Provision a device ID if absent: the first 8 chars of a fresh `UUIDv4`.
    /// Returns `true` if one was generated. A present ID is never replaced.
    pub fn ensure_device_id(&mut self) -> bool {
        if !self.relay.device_id.is_empty() {
            return false;
        }
        let id = uuid::Uuid::new_v4().to_string();
        // First 8 chars of the canonical hyphenated form.
        self.relay.device_id = id.chars().take(8).collect();
        true
    }

    // Live config mutations, driven over IPC.

    /// The entry for `id`, if configured (the re-arm path reads its path).
    #[must_use]
    pub fn folder(&self, id: &str) -> Option<&FolderEntry> {
        self.entries.get(id)
    }

    /// Add a folder, or update the path and description of an existing one.
    pub fn add_folder(&mut self, id: &str, path: &str, description: &str) {
        let entry = self.entries.entry(id.to_owned()).or_default();
        path.clone_into(&mut entry.path);
        description.clone_into(&mut entry.description);
    }

    /// Remove a folder, preserving the order of the rest. Returns `true` if it
    /// existed.
    pub fn remove_folder(&mut self, id: &str) -> bool {
        self.entries.shift_remove(id).is_some()
    }

    /// Point a folder at the root its host resolved for this run
    /// ([`crate::RunArgs::folder_roots`]), applied at boot only. `None` for an
    /// unknown id; otherwise whether the path changed.
    pub fn relocate(&mut self, id: &str, path: &str) -> Option<bool> {
        let entry = self.entries.get_mut(id)?;
        if entry.path == path {
            return Some(false);
        }
        path.clone_into(&mut entry.path);
        Some(true)
    }

    /// Set a folder's description. `None` for an unknown id; otherwise whether
    /// the value changed.
    pub fn set_description(&mut self, id: &str, description: &str) -> Option<bool> {
        let entry = self.entries.get_mut(id)?;
        if entry.description == description {
            return Some(false);
        }
        description.clone_into(&mut entry.description);
        Some(true)
    }
}

/// Errors reading or writing `sync-folders.yaml`. Boot logs them and continues.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Reading `sync-folders.yaml` failed.
    #[error("read sync-folders.yaml: {0}")]
    ReadFile(#[source] std::io::Error),

    /// Deserializing the YAML failed.
    #[error("parse sync-folders.yaml: {0}")]
    Parse(#[from] serde_norway::Error),

    /// The file is present but holds nothing: an interrupted write, not a first boot.
    #[error("sync-folders.yaml is empty")]
    Empty,

    /// Serializing the YAML for write-back failed.
    #[error("serialize sync-folders.yaml: {0}")]
    Serialize(#[source] serde_norway::Error),

    /// Writing `sync-folders.yaml` back failed.
    #[error("write sync-folders.yaml: {0}")]
    WriteFile(#[source] std::io::Error),

    /// The write was refused because the boot load could not read the file
    /// ([`ConfigDamage`]). The message is the sentence the GUIs show.
    #[error("{0}")]
    Damaged(String),
}

impl ConfigError {
    /// Whether a failed [`FoldersFile::save`] certainly left the file as it
    /// was. A failed write may still have replaced it (a late fsync failure).
    #[must_use]
    pub fn left_the_file_unchanged(&self) -> bool {
        matches!(self, Self::Damaged(_) | Self::Serialize(_))
    }
}

/// The `sync-folders.yaml` file name under the config dir.
const FILE_NAME: &str = "sync-folders.yaml";

/// The mode `sync-folders.yaml` is written at: it holds no secret (the tokens
/// live in `auth.json` at `0600`), and the GUI reads it as the same user.
const FILE_MODE: u32 = 0o644;

/// A `sync-folders.yaml` that is present but could not be used: a parse
/// failure, an I/O or permission error, or a zero-length file. The daemon
/// never repairs, moves or replaces it, since it holds the device's identity.
#[derive(Debug, Clone)]
pub struct ConfigDamage {
    path: PathBuf,
    reason: ConfigDamageReason,
    error: String,
}

impl ConfigDamage {
    /// The file that could not be read.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Which kind of damage it is, in the IPC contract's vocabulary.
    #[must_use]
    pub fn reason(&self) -> ConfigDamageReason {
        self.reason
    }

    /// Why it could not be read (the [`ConfigError`] rendered).
    #[must_use]
    pub fn error(&self) -> &str {
        &self.error
    }

    /// The sentence every refused write carries and the GUIs show.
    #[must_use]
    pub fn refusal(&self) -> String {
        format!(
            "the folder configuration could not be read and will not be overwritten ({}); \
             repair or remove {} and restart the daemon",
            self.error,
            self.path.display()
        )
    }
}

/// The one reader and the one writer of `<config_dir>/sync-folders.yaml`.
/// [`FoldersFile::save`] refuses every write while the file is [`ConfigDamage`].
#[derive(Debug)]
pub struct FoldersFile {
    dir: PathBuf,
    path: PathBuf,
    state: State,
}

/// What [`FoldersFile::open`] found on disk.
#[derive(Debug)]
enum State {
    /// The file was read and parsed.
    Loaded,
    /// There is no file: a first boot. The device id is provisioned and the
    /// file created.
    FreshInstall,
    /// The file is there and unusable. Writes are refused.
    Damaged(ConfigDamage),
}

impl FoldersFile {
    /// The boot load: read `<config_dir>/sync-folders.yaml` and return the
    /// handle plus its folders (empty on a fresh install and on damage).
    /// `NotFound` is a fresh install; every other failure is damage.
    #[must_use]
    pub fn open(config_dir: &Path) -> (Self, Folders) {
        let path = config_dir.join(FILE_NAME);
        let (state, folders) = match read(&path) {
            Ok(folders) => (State::Loaded, folders),
            Err(ConfigError::ReadFile(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                (State::FreshInstall, Folders::default())
            }
            Err(e) => (
                State::Damaged(ConfigDamage {
                    path: path.clone(),
                    reason: reason_of(&e),
                    error: e.to_string(),
                }),
                Folders::default(),
            ),
        };
        (
            Self {
                dir: config_dir.to_path_buf(),
                path,
                state,
            },
            folders,
        )
    }

    /// The config dir this file lives in (the daemon's state directory).
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The damage the boot load found, if any: `Some` means no write will be
    /// accepted and the IPC config surface reports it.
    #[must_use]
    pub fn damage(&self) -> Option<&ConfigDamage> {
        match &self.state {
            State::Damaged(d) => Some(d),
            State::Loaded | State::FreshInstall => None,
        }
    }

    /// Whether there was no file at all, the one case that provisions a device
    /// id and creates it.
    #[must_use]
    pub fn is_fresh_install(&self) -> bool {
        matches!(self.state, State::FreshInstall)
    }

    /// Serialize and write the whole [`Folders`] back, durably and atomically
    /// (`crate::os::atomic_write`), creating the config dir if missing.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Damaged`] when the file is damaged; otherwise serializing or writing failed.
    pub fn save(&self, folders: &Folders) -> Result<(), ConfigError> {
        if let Some(damage) = self.damage() {
            return Err(ConfigError::Damaged(damage.refusal()));
        }
        let yaml = serde_norway::to_string(folders).map_err(ConfigError::Serialize)?;

        // Create-if-missing only: never chmod/downgrade an existing dir.
        if !self.dir.exists() {
            std::fs::create_dir_all(&self.dir).map_err(ConfigError::WriteFile)?;
        }

        crate::os::atomic_write::write_atomic(&self.path, yaml.as_bytes(), FILE_MODE)
            .map_err(ConfigError::WriteFile)
    }
}

/// Which kind of damage a failed read is, in the contract's vocabulary. The
/// write-side variants cannot reach here (nothing was written).
fn reason_of(error: &ConfigError) -> ConfigDamageReason {
    match error {
        ConfigError::Empty => ConfigDamageReason::Empty,
        ConfigError::Parse(_) => ConfigDamageReason::Unparseable,
        ConfigError::ReadFile(_)
        | ConfigError::Serialize(_)
        | ConfigError::WriteFile(_)
        | ConfigError::Damaged(_) => ConfigDamageReason::Unreadable,
    }
}

/// Read and deserialize one `sync-folders.yaml`. A blank file is
/// [`ConfigError::Empty`], checked before parsing.
fn read(path: &Path) -> Result<Folders, ConfigError> {
    let raw = std::fs::read_to_string(path).map_err(ConfigError::ReadFile)?;
    if raw.trim().is_empty() {
        return Err(ConfigError::Empty);
    }
    Ok(serde_norway::from_str(&raw)?)
}

/// `skip_serializing_if` helper: omit a `false` bool.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A config as an external writer authors it.
    const HARNESS_YAML: &str = "sync_folders:\n  \"main\":\n    path: \"/tmp/sync-main\"\n    description: \"blackbox e2e\"\nrelay:\n  device_id: \"abc123def456\"\n";

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-folders-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn set_description_touches_only_the_description() {
        let mut f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        assert_eq!(f.set_description("ghost", "x"), None, "unknown id");
        assert_eq!(
            f.set_description("main", "blackbox e2e"),
            Some(false),
            "the same value is not a change"
        );
        assert_eq!(f.set_description("main", "renamed"), Some(true));
        let entry = f.folder("main").unwrap();
        assert_eq!(entry.description, "renamed");
        assert_eq!(entry.path, "/tmp/sync-main", "the path is untouched");
        assert!(f.folder("renamed").is_none(), "the id is untouched");
    }

    #[test]
    fn relocate_touches_only_the_path() {
        let mut f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        assert_eq!(f.relocate("ghost", "/x"), None, "unknown id");
        assert_eq!(
            f.relocate("main", "/tmp/sync-main"),
            Some(false),
            "the same path is not a change"
        );
        assert_eq!(f.relocate("main", "/var/moved"), Some(true));
        let entry = f.folder("main").unwrap();
        assert_eq!(entry.path, "/var/moved");
        assert_eq!(
            entry.description, "blackbox e2e",
            "the description is untouched"
        );
    }

    #[test]
    fn deserializes_harness_shape() {
        let f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        assert_eq!(f.entries.len(), 1);
        let entry = f.entries.get("main").unwrap();
        assert_eq!(entry.path, "/tmp/sync-main");
        assert_eq!(entry.description, "blackbox e2e");
        assert_eq!(f.relay.device_id, "abc123def456");
        assert!(!f.relay.encryption_enabled, "absent bool reads as false");
        assert!(f.relay.url.is_empty(), "no url key authored");
    }

    #[test]
    fn absent_relay_block_defaults_clean() {
        let f: Folders = serde_norway::from_str("sync_folders: {}\n").unwrap();
        assert!(f.relay.device_id.is_empty());
    }

    #[test]
    fn stale_relay_enabled_key_is_tolerated_and_dropped() {
        // An unknown `relay.enabled` key parses and a round-trip drops it.
        let old = "sync_folders: {}\nrelay:\n  device_id: abc123\n  enabled: true\n";
        let f: Folders = serde_norway::from_str(old).unwrap();
        assert_eq!(f.relay.device_id, "abc123");
        let yaml = serde_norway::to_string(&f).unwrap();
        assert!(!yaml.contains("enabled"), "retired key dropped on write");
    }

    #[test]
    fn stale_ignore_keys_in_old_yml_are_tolerated_and_dropped() {
        // Unknown `global_ignore` and per-folder `ignore` keys parse and are
        // dropped on a round-trip.
        let old = "sync_folders:\n  main:\n    path: /tmp/sync-main\n    ignore:\n      - \"*.o\"\nglobal_ignore:\n  - \"*.log\"\n";
        let f: Folders = serde_norway::from_str(old).unwrap();
        assert_eq!(f.entries.get("main").unwrap().path, "/tmp/sync-main");
        let yaml = serde_norway::to_string(&f).unwrap();
        assert!(
            !yaml.contains("global_ignore"),
            "retired key dropped on write"
        );
        assert!(!yaml.contains("*.log"));
        assert!(!yaml.contains("*.o"));
    }

    #[test]
    fn device_id_provision_when_empty_and_idempotent_when_present() {
        let mut f = Folders::default();
        assert!(f.relay.device_id.is_empty());
        let dirty = f.ensure_device_id();
        assert!(dirty);
        assert_eq!(f.relay.device_id.len(), 8);
        let id = f.relay.device_id.clone();
        // Never regenerate when present.
        assert!(!f.ensure_device_id());
        assert_eq!(f.relay.device_id, id);
    }

    #[test]
    fn device_id_present_is_used_verbatim() {
        let mut f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        assert!(!f.ensure_device_id());
        assert_eq!(f.relay.device_id, "abc123def456");
    }

    #[test]
    fn round_trip_preserves_user_fields_and_omits_false_bools() {
        let f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        let yaml = serde_norway::to_string(&f).unwrap();
        // User data preserved.
        assert!(yaml.contains("main"));
        assert!(yaml.contains("/tmp/sync-main"));
        assert!(yaml.contains("device_id"));
        assert!(yaml.contains("abc123def456"));
        // A false bool is omitted.
        assert!(!yaml.contains("encryption_enabled"));
        // url omitted (never authored).
        assert!(!yaml.contains("url:"));
        // Re-parse round-trips.
        let reparsed: Folders = serde_norway::from_str(&yaml).unwrap();
        assert_eq!(reparsed.relay.device_id, "abc123def456");
    }

    #[test]
    fn save_then_load_round_trips_on_disk() {
        let dir = scratch_dir("save-load");
        let mut f: Folders = serde_norway::from_str(HARNESS_YAML).unwrap();
        f.ensure_device_id(); // no-op (present)
        let (file, _) = FoldersFile::open(&dir);
        assert!(file.is_fresh_install(), "nothing written yet");
        file.save(&f).unwrap();

        let (reopened, loaded) = FoldersFile::open(&dir);
        assert!(reopened.damage().is_none());
        assert!(!reopened.is_fresh_install());
        assert_eq!(loaded.relay.device_id, "abc123def456");
        assert_eq!(loaded.entries.get("main").unwrap().path, "/tmp/sync-main");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_writes_file_mode_0644() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch_dir("mode");
        let (file, _) = FoldersFile::open(&dir);
        file.save(&Folders::default()).unwrap();
        let meta = std::fs::metadata(dir.join(FILE_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o644);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_leaves_no_temp_and_overwrites_one_a_crash_left() {
        let dir = scratch_dir("temp");
        let tmp = dir.join("sync-folders.yaml.tmp");
        // What a crash between the temp write and the rename leaves behind.
        std::fs::write(&tmp, b"half a document").unwrap();
        let (file, _) = FoldersFile::open(&dir);
        file.save(&serde_norway::from_str(HARNESS_YAML).unwrap())
            .unwrap();
        assert!(!tmp.exists(), "the temp is renamed away, never left behind");
        let (_, loaded) = FoldersFile::open(&dir);
        assert_eq!(loaded.relay.device_id, "abc123def456");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stale_temp_is_never_read_as_the_config() {
        // The loader names the file it wants, so a `.tmp` beside an absent
        // config is still a fresh install (never a half-written folder set).
        let dir = scratch_dir("stale-temp-read");
        std::fs::write(dir.join("sync-folders.yaml.tmp"), HARNESS_YAML).unwrap();
        let (file, folders) = FoldersFile::open(&dir);
        assert!(file.is_fresh_install());
        assert!(folders.sync_folders().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_file_at_all_is_a_fresh_install() {
        let dir = scratch_dir("fresh");
        let (file, folders) = FoldersFile::open(&dir);
        assert!(file.is_fresh_install());
        assert!(file.damage().is_none(), "an absent file is not damage");
        assert!(folders.sync_folders().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_truncated_file_is_damage_and_is_never_overwritten() {
        let dir = scratch_dir("truncated");
        let path = dir.join(FILE_NAME);
        // The first 12 bytes of the config: a bare scalar, not a map.
        std::fs::write(&path, &HARNESS_YAML.as_bytes()[..12]).unwrap();

        let (file, folders) = FoldersFile::open(&dir);
        let damage = file.damage().expect("a truncated file is damage");
        assert_eq!(damage.path(), path);
        assert!(damage.error().contains("parse sync-folders.yaml"));
        assert!(
            folders.sync_folders().is_empty() && folders.relay().device_id.is_empty(),
            "no folders and NO device id: nothing is invented over damage"
        );

        let err = file.save(&Folders::default()).unwrap_err();
        assert!(matches!(err, ConfigError::Damaged(_)), "{err:?}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            &HARNESS_YAML.as_bytes()[..12],
            "the surviving bytes are byte-identical after a refused write"
        );
        assert!(
            !dir.join("sync-folders.yaml.tmp").exists(),
            "a refused write writes nothing at all"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_file_is_damage_not_a_fresh_install() {
        // A fresh install has no file, so a zero-length one is an interrupted write.
        let dir = scratch_dir("empty");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, b"").unwrap();
        let (file, _) = FoldersFile::open(&dir);
        let damage = file.damage().expect("an empty file is damage");
        assert!(damage.error().contains("empty"), "{}", damage.error());
        assert!(!file.is_fresh_install());
        assert!(file.save(&Folders::default()).is_err());
        assert_eq!(std::fs::read(&path).unwrap().len(), 0, "left as it is");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serde_norway_reads_an_empty_document_as_a_default_struct() {
        // An empty document deserializes, so `read` needs its own blank check.
        let folders: Folders = serde_norway::from_str("").unwrap();
        assert!(folders.sync_folders().is_empty());
        assert!(folders.relay().device_id.is_empty());
    }

    #[test]
    fn a_refusal_names_the_file_and_the_reason() {
        let dir = scratch_dir("refusal");
        std::fs::write(dir.join(FILE_NAME), b"[not, a, mapping]").unwrap();
        let (file, _) = FoldersFile::open(&dir);
        let message = file.save(&Folders::default()).unwrap_err().to_string();
        assert!(message.contains("sync-folders.yaml"), "{message}");
        assert!(message.contains("will not be overwritten"), "{message}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_file_is_an_error_not_a_panic() {
        let dir = scratch_dir("missing");
        let err = read(&dir.join(FILE_NAME)).unwrap_err();
        assert!(matches!(err, ConfigError::ReadFile(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
