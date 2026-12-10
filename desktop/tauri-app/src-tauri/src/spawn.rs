//! Daemon discovery, spawn, and ensure-running. The GUI launches `syncdend`
//! on demand and the daemon outlives the GUI. Every timing constant and the
//! version handshake come from the contract's `client_policy`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hyper::Method;
use syncden_ipc_contract::client_policy::{
    DAEMON_STOP_DEADLINE, SPAWN_DEADLINE, SPAWN_INITIAL_PING_TIMEOUT, SPAWN_POLL_INTERVAL,
    SPAWN_POLL_PING_TIMEOUT, daemon_is_compatible,
};
use syncden_ipc_contract::routes;

use crate::ipc::IpcClient;

#[cfg(windows)]
const DAEMON_BINARY: &str = "syncdend.exe";
#[cfg(not(windows))]
const DAEMON_BINARY: &str = "syncdend";

const DAEMON_NOT_FOUND: &str = "syncdend binary not found next to current executable or in PATH";

/// Locates the `syncdend` binary: (1) next to the current executable, then
/// (2) on `PATH`. Only a runnable candidate counts: a non-executable file of
/// that name is skipped.
pub fn locate_daemon() -> Result<PathBuf, String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let path = std::env::var_os("PATH");
    locate_daemon_in(exe_dir.as_deref(), path.as_deref())
}

fn locate_daemon_in(exe_dir: Option<&Path>, path: Option<&OsStr>) -> Result<PathBuf, String> {
    exe_dir
        .into_iter()
        .map(Path::to_path_buf)
        .chain(path.into_iter().flat_map(std::env::split_paths))
        .map(|dir| dir.join(DAEMON_BINARY))
        .find(|candidate| is_runnable(candidate))
        .ok_or_else(|| DAEMON_NOT_FOUND.to_string())
}

/// A regular file with an execute bit (through symlinks).
#[cfg(unix)]
fn is_runnable(candidate: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(candidate).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Windows has no execute bit; the `.exe` name is the contract.
#[cfg(windows)]
fn is_runnable(candidate: &Path) -> bool {
    candidate.is_file()
}

/// Spawns the daemon detached (`syncdend --socket <path>`), stdio discarded,
/// surviving the GUI's exit. Returns the child so the caller can detect an
/// immediate exit while polling for readiness.
pub fn spawn_daemon(socket: &Path) -> Result<Child, String> {
    let bin = locate_daemon()?;
    tracing::info!("spawning {} --socket {}", bin.display(), socket.display());
    let mut cmd = Command::new(bin);
    cmd.arg("--socket")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut cmd);
    cmd.spawn().map_err(|e| format!("spawn syncdend: {e}"))
}

#[cfg(unix)]
fn detach(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // A new session, so Ctrl-C and a closing terminal never reach the daemon.
    // Not combined with `process_group(0)`: `setsid` from a group leader fails.
    // SAFETY: `setsid` is async-signal-safe and the closure allocates nothing.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(windows)]
fn detach(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
}

/// Ensures the daemon reachable on `socket` is this build's: a daemon of
/// another version is retired (`POST /api/shutdown`) and the bundled one
/// spawned, as when nothing answers. Polls until the spawned daemon answers
/// with a compatible version or the deadline passes; fails fast if it exits.
pub async fn ensure_daemon_running(socket: &Path, gui_version: &str) -> Result<IpcClient, String> {
    let client = IpcClient::new(socket.to_path_buf());

    if let Ok(running) = client.ping_version(SPAWN_INITIAL_PING_TIMEOUT).await {
        if daemon_is_compatible(Some(gui_version), &running) {
            return Ok(client);
        }
        tracing::info!(
            running = %running,
            ours = gui_version,
            "retiring a daemon of another version before spawning ours"
        );
        let _ = client
            .call_void_with(Method::POST, routes::SHUTDOWN, SPAWN_POLL_PING_TIMEOUT)
            .await;
        wait_until_down(&client, DAEMON_STOP_DEADLINE).await;
    }

    let mut child = spawn_daemon(socket)?;

    let deadline = Instant::now() + SPAWN_DEADLINE;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("syncdend exited during startup ({status})"));
        }
        // A stale instance still on the socket answers with the wrong version.
        if let Ok(running) = client.ping_version(SPAWN_POLL_PING_TIMEOUT).await
            && daemon_is_compatible(Some(gui_version), &running)
        {
            return Ok(client);
        }
        if Instant::now() >= deadline {
            // Kill and reap it, or it keeps the daemon's single-instance lock.
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "daemon spawn timed out (socket {} never answered with version {gui_version})",
                socket.display()
            ));
        }
        tokio::time::sleep(SPAWN_POLL_INTERVAL).await;
    }
}

/// Polls until the daemon stops answering (it has released the socket so a
/// fresh instance can bind it) or `deadline` elapses.
async fn wait_until_down(client: &IpcClient, deadline: Duration) {
    let until = Instant::now() + deadline;
    while Instant::now() < until {
        if client.ping_version(SPAWN_POLL_PING_TIMEOUT).await.is_err() {
            return;
        }
        tokio::time::sleep(SPAWN_POLL_INTERVAL).await;
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A fresh directory holding one `syncdend` with the given mode; removed
    /// on drop.
    struct CandidateDir(PathBuf);

    impl CandidateDir {
        fn new(tag: &str, mode: u32) -> Self {
            let dir =
                std::env::temp_dir().join(format!("syncden-spawn-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let bin = dir.join(DAEMON_BINARY);
            fs::write(&bin, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(mode)).unwrap();
            Self(dir)
        }

        fn candidate(&self) -> PathBuf {
            self.0.join(DAEMON_BINARY)
        }
    }

    impl Drop for CandidateDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_non_executable_candidate_beside_the_binary_is_skipped_for_path() {
        let beside = CandidateDir::new("beside-plain", 0o644);
        let on_path = CandidateDir::new("path-exec", 0o755);
        let path = std::env::join_paths([&beside.0, &on_path.0]).unwrap();

        let found = locate_daemon_in(Some(&beside.0), Some(&path)).unwrap();
        assert_eq!(found, on_path.candidate());
    }

    #[test]
    fn the_executable_beside_the_binary_wins_over_path() {
        let beside = CandidateDir::new("beside-exec", 0o755);
        let on_path = CandidateDir::new("path-exec-2", 0o755);
        let path = std::env::join_paths([&on_path.0]).unwrap();

        let found = locate_daemon_in(Some(&beside.0), Some(&path)).unwrap();
        assert_eq!(found, beside.candidate());
    }

    #[test]
    fn only_non_executable_candidates_is_not_found() {
        let beside = CandidateDir::new("only-plain", 0o644);
        let path = std::env::join_paths([&beside.0]).unwrap();

        let err = locate_daemon_in(Some(&beside.0), Some(&path)).unwrap_err();
        assert_eq!(err, DAEMON_NOT_FOUND);
    }
}
