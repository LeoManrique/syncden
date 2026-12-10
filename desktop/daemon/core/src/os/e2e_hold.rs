//! Test hook: a marker file that holds one named daemon step while it exists.
//!
//! Inert unless the hook's `SYNCDEN_E2E_*` variable is set (read once per
//! process; an armed daemon logs one WARN). The marker's content names the
//! subject to hold (a state-file name, a folder id, a path), and empty content
//! holds every subject. Removing the marker releases the hold, each hold is
//! capped at `HOLD_CAP`, and each hold logs one WARN when it starts.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a held step waits for the marker to disappear before continuing.
const HOLD_CAP: Duration = Duration::from_mins(1);

/// How often a held step re-checks the marker.
const HOLD_POLL: Duration = Duration::from_millis(50);

/// One hold hook: the variable that arms it, the line each hold logs, and the
/// marker path (`None` when the variable is not set).
pub struct HoldSeam {
    /// The variable's name, carried into every line so the log names the hook.
    env: &'static str,
    /// The message a hold writes when it starts.
    held: &'static str,
    /// The marker path; `None` disables the hook.
    marker: Option<PathBuf>,
}

impl HoldSeam {
    /// Read `env` once, logging one WARN with `armed` when it is set.
    ///
    /// `held` is the message every hold writes. External tests depend on both
    /// messages.
    #[must_use]
    pub fn read(env: &'static str, armed: &'static str, held: &'static str) -> Self {
        let marker = std::env::var_os(env)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        if let Some(path) = marker.as_deref() {
            tracing::warn!(seam = env, marker = %path.display(), "{armed}");
        }
        Self { env, held, marker }
    }

    /// The marker, if it exists and its content wants `subject`. `None` means
    /// the hook is disarmed, the marker is gone, or it names another subject.
    fn wanted(&self, subject: &str) -> Option<&Path> {
        let marker = self.marker.as_deref()?;
        let content = std::fs::read_to_string(marker).ok()?;
        let wanted = content.trim();
        (wanted.is_empty() || wanted == subject).then_some(marker)
    }

    /// The WARN a hold writes at the instant it starts.
    fn announce(&self, subject: &str, marker: &Path) {
        tracing::warn!(
            seam = self.env,
            subject = %subject,
            marker = %marker.display(),
            "{}",
            self.held
        );
    }

    /// Block the current thread while the marker wants `subject`, for a
    /// synchronous step.
    pub fn hold_blocking(&self, subject: &str) {
        let Some(marker) = self.wanted(subject) else {
            return;
        };
        self.announce(subject, marker);
        let deadline = Instant::now() + HOLD_CAP;
        while marker.exists() && Instant::now() < deadline {
            std::thread::sleep(HOLD_POLL);
        }
    }

    /// Yield the current task while the marker wants `subject`, for a step on
    /// an async path.
    pub async fn hold(&self, subject: &str) {
        let Some(marker) = self.wanted(subject) else {
            return;
        };
        self.announce(subject, marker);
        let deadline = Instant::now() + HOLD_CAP;
        while marker.exists() && Instant::now() < deadline {
            tokio::time::sleep(HOLD_POLL).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hook pointed at `marker` without reading any environment variable, so
    /// the tests do not depend on process-wide state.
    fn seam(marker: Option<PathBuf>) -> HoldSeam {
        HoldSeam {
            env: "SYNCDEN_E2E_TEST_HOLD",
            held: "test seam: holding",
            marker,
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "syncden-e2e-hold-{name}-{}",
            crate::test_scratch::unique()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_disarmed_seam_never_holds() {
        assert!(seam(None).wanted("anything").is_none());
    }

    #[test]
    fn an_absent_marker_releases_the_hold() {
        let path = scratch("absent");
        assert!(seam(Some(path.clone())).wanted("anything").is_none());
    }

    #[test]
    fn an_empty_marker_holds_every_subject() {
        let path = scratch("empty");
        std::fs::write(&path, "").unwrap();
        let seam = seam(Some(path.clone()));
        assert!(seam.wanted("f01").is_some());
        assert!(seam.wanted("sync-folders.yaml").is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_named_marker_holds_only_that_subject() {
        let path = scratch("named");
        std::fs::write(&path, "f02\n").unwrap();
        let seam = seam(Some(path.clone()));
        assert!(seam.wanted("f02").is_some(), "the named subject is held");
        assert!(seam.wanted("f01").is_none(), "another subject is not");
        let _ = std::fs::remove_file(&path);
    }
}
