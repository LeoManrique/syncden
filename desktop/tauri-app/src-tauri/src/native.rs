//! Host-side native side effects: open a path or URL in the default handler,
//! reveal a file in the file manager, and report the host platform.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;
use syncden_ipc_contract::client_policy::{URL_ALLOWED_SCHEMES, URL_UNSAFE_CHARS};

/// The `get_environment` result: host-local (not a daemon wire type), mirrored
/// by hand in the webview's `api/host.ts`.
#[derive(Debug, Clone, Serialize)]
pub struct Environment {
    /// `darwin`, `windows` or `linux`.
    pub platform: String,
}

fn spawn(mut cmd: Command) -> Result<(), String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opens a path or URL in the OS default handler.
/// macOS `open <p>`; Windows `cmd /c start "" <p>`; Linux `xdg-open <p>`.
pub fn open(target: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        cmd.arg(target);
        spawn(cmd)
    }
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "start", "", target]);
        spawn(cmd)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = Command::new("xdg-open");
        cmd.arg(target);
        spawn(cmd)
    }
}

/// Why a URL may not be handed to the browser, or `None` when it may: the
/// contract's rule (`URL_ALLOWED_SCHEMES`, `URL_UNSAFE_CHARS`), the scheme
/// compared case-insensitively.
///
/// A security boundary: on Windows a URL reaches `cmd /c start`, whose parser
/// treats these characters as syntax. Paths go through [`open`] unchecked.
#[must_use]
pub fn url_refusal(url: &str) -> Option<String> {
    let scheme = url
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    if !scheme.is_some_and(|s| URL_ALLOWED_SCHEMES.contains(&s.as_str())) {
        return Some(format!("refusing to open non-http(s) URL: {url}"));
    }
    if url
        .chars()
        .any(|c| c.is_whitespace() || URL_UNSAFE_CHARS.contains(c))
    {
        return Some(format!(
            "refusing to open URL with unsafe characters: {url}"
        ));
    }
    None
}

/// Opens a web URL in the default browser, or refuses it ([`url_refusal`]).
pub fn open_url(url: &str) -> Result<(), String> {
    if let Some(refusal) = url_refusal(url) {
        return Err(refusal);
    }
    open(url)
}

/// A path as one quoted raw token for Explorer's own parser: `"<path>"`.
/// A path containing `"` (possible when it came from another OS) is refused.
/// Compiled on every host for its test, called by the Windows arms alone.
#[cfg(any(windows, test))]
pub fn explorer_path_token(path: &Path) -> Result<String, String> {
    let path = path.to_string_lossy();
    if path.contains('"') {
        return Err(format!("refusing to open a path with a quote: {path}"));
    }
    Ok(format!("\"{path}\""))
}

/// The one raw token Explorer wants to select a file: `/select,"<file>"`,
/// with no space after the comma. Pass it with `raw_arg`: any other quoting
/// makes Explorer open Documents instead.
#[cfg(any(windows, test))]
pub fn explorer_select_token(file: &Path) -> Result<String, String> {
    Ok(format!("/select,{}", explorer_path_token(file)?))
}

/// Opens a folder in the OS file manager: macOS `open <dir>`; Windows
/// `explorer "<dir>"` (not [`open`]'s `cmd /c start`, whose parser would
/// treat a folder named `R&D` as two commands); Linux `xdg-open <dir>`.
pub fn open_dir(dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;

        let mut cmd = Command::new("explorer");
        cmd.raw_arg(explorer_path_token(dir)?);
        // explorer returns non-zero exit codes on success; spawn ignores that.
        spawn(cmd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        open(&dir.to_string_lossy())
    }
}

/// Reveals a file in the OS file manager, selecting it where the OS can.
/// macOS `open -R <file>`; Windows `explorer /select,"<file>"`; Linux opens
/// `parent_dir` with `xdg-open`, without a selection.
pub fn reveal(file: &Path, parent_dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = parent_dir;
        let mut cmd = Command::new("open");
        cmd.arg("-R").arg(file);
        spawn(cmd)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;

        let _ = parent_dir;
        let mut cmd = Command::new("explorer");
        cmd.raw_arg(explorer_select_token(file)?);
        // explorer returns non-zero exit codes on success; spawn ignores that.
        spawn(cmd)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = file;
        let mut cmd = Command::new("xdg-open");
        cmd.arg(parent_dir);
        spawn(cmd)
    }
}

/// Host platform as `darwin`, `windows` or `linux`, the words the webview's
/// `platform === 'windows'` checks read.
pub fn environment() -> Environment {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    Environment {
        platform: platform.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_urls_pass_whatever_the_scheme_case() {
        for url in [
            "https://syncden.example/dashboard/devices",
            "http://localhost:8080/x",
            "HTTPS://Upper.example/",
        ] {
            assert_eq!(url_refusal(url), None, "{url}");
        }
    }

    #[test]
    fn other_schemes_and_shell_characters_are_refused_with_the_shared_wording() {
        for url in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://x",
            "nfs://host/share",
            "",
        ] {
            let refusal = url_refusal(url).unwrap_or_default();
            assert!(
                refusal.starts_with("refusing to open non-http(s) URL: "),
                "{url}: {refusal}"
            );
        }
        for url in [
            "https://x.example/a b",
            "https://x.example/?a=1&b=2",
            "https://x.example/%41",
            "https://x.example/\"",
        ] {
            let refusal = url_refusal(url).unwrap_or_default();
            assert!(
                refusal.starts_with("refusing to open URL with unsafe characters: "),
                "{url}: {refusal}"
            );
        }
    }

    #[test]
    fn explorer_token_is_one_argument_with_the_path_quoted() {
        let token = explorer_select_token(Path::new(r"C:\Users\leo\My Files\report.txt"))
            .expect("a plain path is accepted");
        assert_eq!(token, r#"/select,"C:\Users\leo\My Files\report.txt""#);
        assert!(
            !token.contains("/select, "),
            "no space may follow the comma"
        );
    }

    #[test]
    fn explorer_path_token_keeps_cmd_syntax_inside_the_quotes() {
        let token = explorer_path_token(Path::new(r"C:\Work\R&D %USERPROFILE%"))
            .expect("a plain path is accepted");
        assert_eq!(token, r#""C:\Work\R&D %USERPROFILE%""#);
    }

    #[test]
    fn explorer_token_refuses_a_path_that_would_close_its_quotes() {
        let refusal = explorer_select_token(Path::new(r#"C:\d\a"b.txt"#))
            .expect_err("a quote in the path is refused");
        assert!(refusal.starts_with("refusing to open a path with a quote: "));
    }
}
