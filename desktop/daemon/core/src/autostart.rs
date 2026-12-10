//! Launch-at-login for the daemon (`syncdend`): the preference lives in
//! [`crate::host_prefs`], and each OS gets one entry it reads at the next login
//! (a Windows Run value, a macOS `LaunchAgent` plist, an XDG autostart entry).
//! [`reconcile_on_boot`] re-points the entry at the current executable.

use std::path::Path;

use syncden_ipc_contract::autostart::AUTOSTART_DEFAULT;

use crate::host_prefs::{self, HostPrefs};

/// Read the effective autostart preference, or [`AUTOSTART_DEFAULT`] when it
/// was never configured or cannot be read. Writes nothing.
#[must_use]
pub fn is_enabled(config_dir: &Path) -> bool {
    match host_prefs::load(config_dir) {
        Ok(Some(prefs)) => prefs.autostart,
        Ok(None) => AUTOSTART_DEFAULT,
        Err(e) => {
            tracing::warn!(error = %e, "could not read host prefs; assuming the autostart default");
            AUTOSTART_DEFAULT
        }
    }
}

/// Set the autostart preference, then (de)register the OS entry to match.
/// Returns the OS-registration error, if any; the preference is saved first.
pub fn set_enabled(config_dir: &Path, enabled: bool) -> Result<(), String> {
    host_prefs::store(config_dir, &HostPrefs { autostart: enabled })
        .map_err(|e| format!("persist host prefs: {e}"))?;
    apply(enabled)
}

/// Reconcile the OS registration with the persisted preference at boot,
/// persisting the default on first boot. Every failure is logged, never fatal.
pub fn reconcile_on_boot(config_dir: &Path) {
    let enabled = match host_prefs::load(config_dir) {
        Ok(Some(prefs)) => prefs.autostart,
        Ok(None) => {
            // First boot: persist the default.
            if let Err(e) = host_prefs::store(config_dir, &HostPrefs::default()) {
                tracing::warn!(error = %e, "could not persist default autostart preference");
            }
            true
        }
        Err(e) => {
            // A read error leaves the OS entry untouched.
            tracing::warn!(error = %e, "could not read host prefs; skipping autostart reconcile");
            return;
        }
    };

    match apply(enabled) {
        Ok(()) => tracing::info!(enabled, "autostart reconciled with OS"),
        Err(e) => tracing::warn!(error = %e, enabled, "autostart reconcile failed; continuing"),
    }
}

/// Register or unregister the daemon's own executable, at its current path.
fn apply(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("resolve current exe: {e}"))?;
    if enabled {
        backend::register(&exe)
    } else {
        backend::unregister(&exe)
    }
}

#[cfg(target_os = "windows")]
mod backend {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// The per-user Run key that launches its values at login.
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    /// The Run value name.
    const RUN_VALUE: &str = "Syncden";
    /// The windowless launcher written next to `syncdend.exe`.
    const WRAPPER_NAME: &str = "syncdend-launch.vbs";

    /// Register the daemon to launch hidden at login through a VBS wrapper, so
    /// the console binary shows no window.
    pub fn register(exe: &Path) -> Result<(), String> {
        let wrapper = write_wrapper(exe)?;
        let value = format!("wscript.exe //B //Nologo \"{}\"", wrapper.display());
        run(Command::new("reg").args([
            "add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &value, "/f",
        ]))
    }

    /// Remove the Run value and the wrapper file. A missing value or file is a
    /// silent success.
    pub fn unregister(exe: &Path) -> Result<(), String> {
        // `reg delete` exits non-zero on a missing value, which is not an error.
        let _ = Command::new("reg")
            .args(["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
            .output()
            .map_err(|e| format!("reg delete: {e}"))?;
        if let Some(wrapper) = wrapper_path(exe) {
            match std::fs::remove_file(&wrapper) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("remove launch wrapper: {e}")),
            }
        }
        Ok(())
    }

    /// The wrapper path next to the exe, or `None` if the exe has no parent.
    fn wrapper_path(exe: &Path) -> Option<PathBuf> {
        exe.parent().map(|dir| dir.join(WRAPPER_NAME))
    }

    /// Write the windowless VBS wrapper next to the exe and return its path.
    fn write_wrapper(exe: &Path) -> Result<PathBuf, String> {
        let wrapper = wrapper_path(exe).ok_or("executable has no parent directory")?;
        // Window style 0 (hidden), no wait; the doubled quotes keep a path with spaces whole.
        let content = format!(
            "Set WshShell = CreateObject(\"WScript.Shell\")\r\n\
             WshShell.Run \"\"\"{}\"\"\", 0, False\r\n",
            exe.display()
        );
        std::fs::write(&wrapper, content).map_err(|e| format!("write launch wrapper: {e}"))?;
        Ok(wrapper)
    }

    /// Run a command, mapping a non-zero exit (or spawn failure) to an `Err`
    /// carrying stderr.
    fn run(cmd: &mut Command) -> Result<(), String> {
        let out = cmd.output().map_err(|e| format!("spawn {cmd:?}: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use std::path::{Path, PathBuf};

    /// The `LaunchAgent` label + plist basename.
    const LABEL: &str = "app.syncden.desktop";

    /// The `~/Library/LaunchAgents/<label>.plist` path.
    fn plist_path() -> Result<PathBuf, String> {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or("cannot resolve home directory")?;
        Ok(PathBuf::from(home)
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LABEL}.plist")))
    }

    /// Write (or overwrite) the `LaunchAgent` plist pointing at `exe`. launchd
    /// loads it at the next login; nothing is loaded now.
    pub fn register(exe: &Path) -> Result<(), String> {
        let path = plist_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create LaunchAgents dir: {e}"))?;
        }
        std::fs::write(&path, plist_contents(exe)).map_err(|e| format!("write launch agent: {e}"))
    }

    /// Remove the plist. A missing file is a silent success (idempotent).
    pub fn unregister(_exe: &Path) -> Result<(), String> {
        let path = plist_path()?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("remove launch agent: {e}")),
        }
    }

    /// The plist body. `KeepAlive` with `SuccessfulExit=false` restarts the
    /// daemon only after a non-zero exit, so a graceful stop stays down.
    fn plist_contents(exe: &Path) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\
             \t<string>{LABEL}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{exe}</string>\n\
             \t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             \t<key>KeepAlive</key>\n\
             \t<dict>\n\
             \t\t<key>SuccessfulExit</key>\n\
             \t\t<false/>\n\
             \t</dict>\n\
             \t<key>ProcessType</key>\n\
             \t<string>Background</string>\n\
             </dict>\n\
             </plist>\n",
            exe = xml_escape(&exe.to_string_lossy())
        )
    }

    /// Minimal XML text escaping for the exe path embedded in the plist.
    fn xml_escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}

#[cfg(target_os = "linux")]
mod backend {
    use std::path::{Path, PathBuf};

    /// The XDG autostart desktop-entry basename.
    const DESKTOP_NAME: &str = "syncden-daemon.desktop";

    /// The XDG autostart directory (`$XDG_CONFIG_HOME/autostart` or
    /// `~/.config/autostart`).
    fn autostart_dir() -> Result<PathBuf, String> {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            return Ok(PathBuf::from(xdg).join("autostart"));
        }
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .ok_or("cannot resolve home directory")?;
        Ok(PathBuf::from(home).join(".config").join("autostart"))
    }

    /// Write the XDG autostart entry launching the headless daemon at login.
    pub fn register(exe: &Path) -> Result<(), String> {
        let dir = autostart_dir()?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("create autostart dir: {e}"))?;
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Syncden\n\
             Comment=Start Syncden file sync at login\n\
             Exec={}\n\
             X-GNOME-Autostart-enabled=true\n\
             NoDisplay=true\n",
            exe.display()
        );
        std::fs::write(dir.join(DESKTOP_NAME), content)
            .map_err(|e| format!("write desktop entry: {e}"))
    }

    /// Remove the autostart entry. A missing file is a silent success.
    pub fn unregister(_exe: &Path) -> Result<(), String> {
        let path = autostart_dir()?.join(DESKTOP_NAME);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("remove desktop entry: {e}")),
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
mod backend {
    use std::path::Path;

    pub fn register(_exe: &Path) -> Result<(), String> {
        Err("autostart: unsupported platform".into())
    }

    pub fn unregister(_exe: &Path) -> Result<(), String> {
        Err("autostart: unsupported platform".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-autostart-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn is_enabled_defaults_on_when_unconfigured() {
        let dir = scratch_dir("default-on");
        assert!(is_enabled(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_enabled_reflects_stored_preference() {
        let dir = scratch_dir("stored");
        host_prefs::store(&dir, &HostPrefs { autostart: false }).unwrap();
        assert!(!is_enabled(&dir));
        host_prefs::store(&dir, &HostPrefs { autostart: true }).unwrap();
        assert!(is_enabled(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reconcile_seeds_default_preference_on_first_boot() {
        let dir = scratch_dir("first-boot");
        // No host-prefs.json yet.
        assert!(host_prefs::load(&dir).unwrap().is_none());
        reconcile_on_boot(&dir);
        // First boot persisted an explicit value.
        let prefs = host_prefs::load(&dir)
            .unwrap()
            .expect("seeded after reconcile");
        assert!(prefs.autostart);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
