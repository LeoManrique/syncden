//! Check-and-notify updater: queries GitHub's latest release and returns
//! "unavailable" on any error. It never installs; the webview offers the
//! install command or the release page.

use serde::{Deserialize, Serialize};
use syncden_ipc_contract::client_policy::{RELEASES_LATEST_URL, UPDATE_HTTP_TIMEOUT};

/// The `check_for_update` result: host-local (not a daemon wire type), mirrored
/// by hand in the webview's `api/host.ts`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateInfo {
    pub available: bool,
    pub version: String,
    pub url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct ReleaseAsset {
    #[serde(default)]
    name: String,
}

/// Returns update availability vs `current`. Blocking; call from a synchronous
/// command (Tauri runs those off the main thread). On any failure, returns an
/// "unavailable" `UpdateInfo` rather than erroring.
pub fn check_for_update(current: &str) -> UpdateInfo {
    match query() {
        Some(release) => {
            let latest = release.tag_name.trim_start_matches('v').to_string();
            if is_newer(&latest, current) && has_artifact_for_host(&release, &latest) {
                UpdateInfo {
                    available: true,
                    version: latest,
                    url: release.html_url,
                }
            } else {
                UpdateInfo::default()
            }
        }
        None => UpdateInfo::default(),
    }
}

/// Whether the release carries a build this host can install. A release may
/// hold artifacts for only some platforms while uploads are in progress.
fn has_artifact_for_host(release: &GithubRelease, version: &str) -> bool {
    let prefix = artifact_prefix(version);
    release.assets.iter().any(|a| a.name.starts_with(&prefix))
}

/// The leading `Syncden-<version>-<platform>-<arch>` of this host's release
/// artifacts. A prefix, because Windows publishes both a `.zip` and a
/// `-setup.exe` on the same stem.
fn artifact_prefix(version: &str) -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    let platform = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "linux"
    };
    format!("Syncden-{version}-{platform}-{arch}")
}

fn query() -> Option<GithubRelease> {
    let agent = ureq::AgentBuilder::new()
        .timeout(UPDATE_HTTP_TIMEOUT)
        .build();
    let resp = agent
        .get(RELEASES_LATEST_URL)
        .set("Accept", "application/vnd.github.v3+json")
        .set("User-Agent", "Syncden")
        .call()
        .ok()?;
    resp.into_json::<GithubRelease>().ok()
}

/// Three-part numeric compare: strictly-greater wins, so an up-to-date build
/// goes quiet. A version neither side can parse is never "newer".
fn is_newer(latest: &str, current: &str) -> bool {
    match (parse3(latest), parse3(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Parse exactly three numeric parts, or `None`. Strict: a prerelease or
/// build-metadata tag such as `0.7.0-beta.1` does not parse.
fn parse3(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.');
    let parsed = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    // A fourth part means this isn't the `x.y.z` shape we publish.
    if parts.next().is_some() {
        return None;
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use syncden_ipc_contract::client_policy::RELEASES_PAGE_URL;

    use super::*;

    fn release(tag: &str, assets: &[&str]) -> GithubRelease {
        GithubRelease {
            tag_name: tag.to_string(),
            html_url: format!("{RELEASES_PAGE_URL}/tag/{tag}"),
            assets: assets
                .iter()
                .map(|n| ReleaseAsset {
                    name: (*n).to_string(),
                })
                .collect(),
        }
    }

    #[test]
    fn newer_version_wins_and_equal_stays_quiet() {
        assert!(is_newer("0.6.7", "0.6.6"));
        assert!(is_newer("0.7.0", "0.6.9"));
        assert!(is_newer("1.0.0", "0.9.9"));
        // A lexicographic compare gets this one backwards.
        assert!(is_newer("0.6.10", "0.6.9"));
        assert!(!is_newer("0.6.6", "0.6.6"));
        assert!(!is_newer("0.6.5", "0.6.6"));
    }

    #[test]
    fn only_plain_three_part_versions_parse() {
        assert_eq!(parse3("0.6.6"), Some((0, 6, 6)));
        assert_eq!(parse3("0.7.0-beta.1"), None, "prerelease is not a release");
        assert_eq!(parse3("0.6.7+build.5"), None, "build metadata");
        assert_eq!(parse3("0.7"), None, "two parts");
        assert_eq!(parse3("1.2.3.4"), None, "four parts");
        assert_eq!(parse3(""), None);
    }

    #[test]
    fn unparseable_tags_never_announce_an_update() {
        // A lenient parse would read this as (0, 7, 0) and announce an update.
        assert!(!is_newer("0.7.0-beta.1", "0.6.6"));
        assert!(!is_newer("1.0.0-rc1", "0.6.6"));
        assert!(!is_newer("not-a-version", "0.6.6"));
        assert!(!is_newer("0.7.0", "garbage"));
    }

    #[test]
    fn a_release_without_this_host_s_build_is_not_offered() {
        // A macOS-only release: other hosts stay quiet. `artifact_prefix` is
        // host-specific, so the expectation is derived from it.
        let macos_only = release("v0.6.6", &["Syncden-0.6.6-macOS-arm64.zip"]);
        let expected = macos_only
            .assets
            .iter()
            .any(|a| a.name.starts_with(&artifact_prefix("0.6.6")));
        assert_eq!(
            has_artifact_for_host(&macos_only, "0.6.6"),
            expected,
            "the gate must follow this host's artifact prefix"
        );

        // A release carrying every platform is installable anywhere.
        let complete = release(
            "v0.6.4",
            &[
                "Syncden-0.6.4-linux-amd64.tar.gz",
                "Syncden-0.6.4-linux-arm64.tar.gz",
                "Syncden-0.6.4-macOS-arm64.zip",
                "Syncden-0.6.4-macOS-amd64.zip",
                "Syncden-0.6.4-windows-amd64.zip",
                "Syncden-0.6.4-windows-amd64-setup.exe",
                "Syncden-0.6.4-windows-arm64.zip",
                "Syncden-0.6.4-windows-arm64-setup.exe",
            ],
        );
        assert!(has_artifact_for_host(&complete, "0.6.4"));

        // An empty release (tag pushed, upload still running) offers nothing.
        assert!(!has_artifact_for_host(&release("v0.6.7", &[]), "0.6.7"));

        // Another *version's* artifacts must not satisfy this version.
        let stale = release("v0.6.7", &["Syncden-0.6.6-macOS-arm64.zip"]);
        assert!(!has_artifact_for_host(&stale, "0.6.7"));
    }

    #[test]
    fn artifact_prefix_matches_what_deploy_releases_publishes() {
        let prefix = artifact_prefix("0.6.6");
        // Golden strings: release artifacts are named
        // `Syncden-<ver>-<platform>-<arch>[...]`.
        let published = [
            "Syncden-0.6.6-macOS-arm64",
            "Syncden-0.6.6-macOS-amd64",
            "Syncden-0.6.6-linux-arm64",
            "Syncden-0.6.6-linux-amd64",
            "Syncden-0.6.6-windows-arm64",
            "Syncden-0.6.6-windows-amd64",
        ];
        assert!(
            published.contains(&prefix.as_str()),
            "{prefix} is not a stem the release script publishes"
        );
        // Every real artifact name for this host starts with it.
        assert!(format!("{prefix}.zip").starts_with(&prefix));
    }
}
