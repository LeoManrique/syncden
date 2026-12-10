//! The daemon's path resolver (config dir, socket, pipe name) and a parser for
//! Go-style duration strings. Reads the environment and never mutates it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::BootstrapError;

/// Single-instance advisory lock file name (the real mutual-exclusion
/// mechanism).
pub const LOCK_FILE: &str = "syncdend.lock";

/// Observability pid file name (bare decimal, no newline, 0600).
pub const PID_FILE: &str = "syncdend.pid";

/// Default socket file name placed under the config dir when `--socket` is
/// absent.
const SOCKET_FILE: &str = "daemon.sock";

/// Resolve the config + state directory, exactly once.
///
/// Precedence: a non-empty `override_dir` short-circuits everything; otherwise
/// a non-empty `SYNCDEN_CONFIG_DIR`; otherwise the platform-canonical location.
///
/// # Errors
///
/// The platform-canonical location needs the home directory and it cannot be
/// resolved.
pub fn resolve_config_dir(override_dir: Option<&Path>) -> Result<PathBuf, BootstrapError> {
    if let Some(dir) = override_dir
        && !dir.as_os_str().is_empty()
    {
        return Ok(dir.to_path_buf());
    }

    if let Ok(env) = std::env::var("SYNCDEN_CONFIG_DIR")
        && !env.is_empty()
    {
        return Ok(PathBuf::from(env));
    }

    platform_canonical()
}

/// The default socket path placed under the config directory.
#[must_use]
pub fn default_socket_path(config_dir: &Path) -> PathBuf {
    config_dir.join(SOCKET_FILE)
}

/// Windows named-pipe prefix for the local (own-host) pipe namespace.
#[cfg(windows)]
const PIPE_PREFIX: &str = r"\\.\pipe\";

/// Derive the Windows named-pipe name for a given `--socket` value. A value
/// already in a pipe namespace is returned unchanged; any other path becomes
/// `\\.\pipe\syncden_<hash8>`, from the SHA-256 of its lowercased,
/// `\`-normalized (not canonicalized) string. Every IPC client relies on this mapping.
#[cfg(windows)]
#[must_use]
pub fn derive_pipe_name(socket_path: &Path) -> String {
    use sha2::{Digest, Sha256};

    let raw = socket_path.to_string_lossy();
    let normalized = raw.replace('/', "\\").to_lowercase();
    if normalized.starts_with(r"\\.\pipe\") || normalized.starts_with(r"\\?\pipe\") {
        // Already a pipe name: return it with its original case.
        return raw.into_owned();
    }

    let digest = Sha256::digest(normalized.as_bytes());
    let hash8 = hex::encode(&digest[..4]); // 4 bytes = 8 hex chars
    format!("{PIPE_PREFIX}syncden_{hash8}")
}

/// The platform-canonical config directory.
fn platform_canonical() -> Result<PathBuf, BootstrapError> {
    let home = home_dir().ok_or(BootstrapError::HomeDir)?;

    let dir = if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("Syncden")
    } else if cfg!(target_os = "windows") {
        match std::env::var("APPDATA") {
            Ok(app_data) if !app_data.is_empty() => PathBuf::from(app_data).join("Syncden"),
            _ => home.join("AppData").join("Roaming").join("Syncden"),
        }
    } else {
        // Linux and others: lowercase `syncden`.
        match std::env::var("XDG_CONFIG_HOME") {
            Ok(xdg) if !xdg.is_empty() => PathBuf::from(xdg).join("syncden"),
            _ => home.join(".config").join("syncden"),
        }
    };

    Ok(dir)
}

/// Resolve the user's home directory without any unsafe code or extra crate:
/// `USERPROFILE` on Windows, `HOME` elsewhere.
fn home_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    } else {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

/// Parse a Go-style duration string (`ns`/`us`/`µs`/`ms`/`s`/`m`/`h`, optional
/// sign, compound like `1m30s`). Returns `None` on any invalid input so the
/// caller can keep its default. Negative durations are rejected.
#[must_use]
pub fn parse_go_duration(s: &str) -> Option<Duration> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }

    // "0" with no unit is the one valid unit-less Go duration.
    if s == "0" || s == "+0" || s == "-0" {
        return Some(Duration::ZERO);
    }

    let (negative, body) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if negative {
        // Go accepts negative durations, but they are meaningless as a poll
        // interval; reject so the caller keeps a sane default.
        return None;
    }
    if body.is_empty() {
        return None;
    }

    let mut total = Duration::ZERO;
    let mut chars = body.char_indices().peekable();

    while chars.peek().is_some() {
        // Parse the numeric part (integer or fractional).
        let num_start = chars.peek().map(|&(i, _)| i)?;
        let mut num_end = num_start;
        let mut saw_digit = false;
        let mut saw_dot = false;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_digit() {
                saw_digit = true;
                num_end = i + c.len_utf8();
                chars.next();
            } else if c == '.' && !saw_dot {
                saw_dot = true;
                num_end = i + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        if !saw_digit {
            return None;
        }
        let value: f64 = body.get(num_start..num_end)?.parse().ok()?;

        // Parse the unit (one or two chars; `µs`/`us`/`ms`/`ns` are two,
        // `s`/`m`/`h` are one).
        let unit_start = chars.peek().map(|&(i, _)| i)?;
        let mut unit_end = unit_start;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii_digit() || c == '.' {
                break;
            }
            unit_end = i + c.len_utf8();
            chars.next();
        }
        let unit = body.get(unit_start..unit_end)?;
        if unit.is_empty() {
            return None;
        }

        let unit_secs = match unit {
            "ns" => 1e-9,
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };

        let secs = value * unit_secs;
        if !secs.is_finite() || secs < 0.0 {
            return None;
        }
        total = total.checked_add(Duration::from_secs_f64(secs))?;
    }

    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_simple_units() {
        assert_eq!(parse_go_duration("1s"), Some(Duration::from_secs(1)));
        assert_eq!(parse_go_duration("500ms"), Some(Duration::from_millis(500)));
        assert_eq!(parse_go_duration("2h"), Some(Duration::from_hours(2)));
        assert_eq!(parse_go_duration("100ns"), Some(Duration::from_nanos(100)));
    }

    #[test]
    fn parses_compound() {
        assert_eq!(parse_go_duration("1m30s"), Some(Duration::from_secs(90)));
        assert_eq!(parse_go_duration("1h2m3s"), Some(Duration::from_secs(3723)));
    }

    #[test]
    fn parses_micros_both_spellings() {
        assert_eq!(parse_go_duration("5us"), Some(Duration::from_micros(5)));
        assert_eq!(parse_go_duration("5µs"), Some(Duration::from_micros(5)));
    }

    #[test]
    fn parses_zero_and_fractional() {
        assert_eq!(parse_go_duration("0"), Some(Duration::ZERO));
        assert_eq!(parse_go_duration("1.5s"), Some(Duration::from_millis(1500)));
    }

    #[test]
    fn rejects_invalid() {
        assert_eq!(parse_go_duration(""), None);
        assert_eq!(parse_go_duration("abc"), None);
        assert_eq!(parse_go_duration("10"), None); // no unit
        assert_eq!(parse_go_duration("10x"), None); // bad unit
        assert_eq!(parse_go_duration("-1s"), None); // negative rejected
    }

    #[test]
    fn default_socket_is_under_config_dir() {
        let dir = Path::new("/tmp/cfg");
        assert_eq!(
            default_socket_path(dir),
            PathBuf::from("/tmp/cfg/daemon.sock")
        );
    }

    #[cfg(windows)]
    #[test]
    fn derive_pipe_name_passes_through_verbatim() {
        // A pipe name passed as --socket is used unchanged.
        assert_eq!(
            derive_pipe_name(Path::new(r"\\.\pipe\syncden-bb-A-aabbccddeeff")),
            r"\\.\pipe\syncden-bb-A-aabbccddeeff"
        );
    }

    #[cfg(windows)]
    #[test]
    fn derive_pipe_name_is_stable_for_a_filesystem_path() {
        // Every IPC client derives the same pinned name from this path.
        let p = Path::new(r"C:\Users\x\AppData\Roaming\Syncden\daemon.sock");
        assert_eq!(derive_pipe_name(p), r"\\.\pipe\syncden_b6277e5c");
    }
}
