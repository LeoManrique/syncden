//! Per-platform path resolution. The GUI and the daemon compute identical
//! locations, so one config dir holds the socket, config, window state and
//! logs. The `SYNCDEN_CONFIG_DIR` override wins everywhere.

use std::path::PathBuf;

const CONFIG_DIR_OVERRIDE: &str = "SYNCDEN_CONFIG_DIR";

/// Returns the per-platform config directory that holds `daemon.sock`,
/// `sync-folders.yaml` and `window-state.yaml`.
///
/// - macOS:   `~/Library/Application Support/Syncden`
/// - Windows: `%APPDATA%\Syncden` (fallback `~\AppData\Roaming\Syncden`)
/// - Linux:   `$XDG_CONFIG_HOME/syncden` (fallback `~/.config/syncden`)
pub fn config_dir() -> Result<PathBuf, String> {
    if let Some(over) = std::env::var_os(CONFIG_DIR_OVERRIDE)
        && !over.is_empty()
    {
        return Ok(PathBuf::from(over));
    }

    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().ok_or("cannot resolve home directory")?;
        Ok(home.join("Library/Application Support").join("Syncden"))
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA")
            && !appdata.is_empty()
        {
            return Ok(PathBuf::from(appdata).join("Syncden"));
        }
        let home = dirs::home_dir().ok_or("cannot resolve home directory")?;
        Ok(home.join("AppData").join("Roaming").join("Syncden"))
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Ok(PathBuf::from(xdg).join("syncden"));
        }
        let home = dirs::home_dir().ok_or("cannot resolve home directory")?;
        Ok(home.join(".config").join("syncden"))
    }
}

/// Creates the config dir if needed (`0700` on Unix, as the daemon creates it)
/// and returns it. An existing dir is left as it is.
pub fn ensure_config_dir() -> Result<PathBuf, String> {
    let dir = config_dir()?;
    let created = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir_all(&dir)
        }
    };
    match created {
        Ok(()) => Ok(dir),
        Err(_) if dir.is_dir() => Ok(dir),
        Err(e) => Err(format!("create {}: {e}", dir.display())),
    }
}

/// The daemon's Unix domain socket: `<configdir>/daemon.sock`.
pub fn socket_path() -> Result<PathBuf, String> {
    Ok(config_dir()?.join("daemon.sock"))
}

/// Map a socket path to the daemon's Windows named-pipe name, identical to
/// `syncden_core::config::paths::derive_pipe_name`. A value already in pipe
/// form passes through verbatim; otherwise the first 4 SHA-256 bytes of the
/// normalized, lowercased path name the pipe.
#[cfg(windows)]
pub fn pipe_name_for(socket: &std::path::Path) -> String {
    use sha2::{Digest, Sha256};

    let raw = socket.to_string_lossy();
    let normalized = raw.replace('/', "\\").to_lowercase();
    if normalized.starts_with(r"\\.\pipe\") || normalized.starts_with(r"\\?\pipe\") {
        return raw.into_owned();
    }
    let digest = Sha256::digest(normalized.as_bytes());
    format!(r"\\.\pipe\syncden_{}", hex::encode(&digest[..4]))
}

/// The daemon's folder config file, opened by `open_config_file`.
pub fn sync_folders_path() -> Result<PathBuf, String> {
    Ok(config_dir()?.join("sync-folders.yaml"))
}

/// The GUI's persisted window geometry file.
pub fn window_state_path() -> Result<PathBuf, String> {
    Ok(config_dir()?.join("window-state.yaml"))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn pipe_name_for_is_byte_locked_to_the_daemon() {
        // The daemon's `derive_pipe_name` tests pin the same pair.
        assert_eq!(
            pipe_name_for(std::path::Path::new(
                r"C:\Users\x\AppData\Roaming\Syncden\daemon.sock"
            )),
            r"\\.\pipe\syncden_b6277e5c"
        );
    }

    #[test]
    fn pipe_name_for_passes_pipe_names_through_verbatim() {
        assert_eq!(
            pipe_name_for(std::path::Path::new(r"\\.\Pipe\Custom-Name")),
            r"\\.\Pipe\Custom-Name"
        );
    }
}
