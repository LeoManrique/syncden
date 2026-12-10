//! The process-wide tracing subscriber: stderr plus a log file under the config
//! dir, and a panic hook that logs every panic. The host calls [`init`] once per
//! process, before the core first runs.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Once;

use syncden_ipc_contract::client_policy::{DAEMON_LOG_FILE, roll_log_at_boot};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// A layer the host adds beside the core's own (a platform log sink such as
/// Android's logcat). Boxed against the bare [`Registry`], so it goes first in
/// the stack.
pub type HostLayer = Box<dyn Layer<Registry> + Send + Sync>;

/// What [`init`] installed. Hold it for as long as the process logs: dropping
/// it flushes the file writer and ends file logging.
pub struct Logging {
    /// The non-blocking file writer's flush guard; `None` when logging to
    /// stderr alone.
    _guard: Option<WorkerGuard>,
    file: Option<PathBuf>,
}

impl Logging {
    /// The outcome of every fallback: no file, no guard.
    const STDERR_ONLY: Self = Self {
        _guard: None,
        file: None,
    };

    /// The log file that was opened, `None` when logging goes to stderr alone.
    #[must_use]
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }
}

/// Install the process-wide subscriber: stderr and, when possible, the log file
/// under the config dir, filtered by `RUST_LOG` (default `info`). Never fails:
/// it falls back to stderr alone and keeps a subscriber already installed.
#[must_use]
pub fn init(config_dir_override: Option<&Path>, host_layer: Option<HostLayer>) -> Logging {
    let Some((writer, guard, path)) = open_log_file(config_dir_override) else {
        install(host_layer, std::io::stderr);
        return Logging::STDERR_ONLY;
    };
    let installed = install(host_layer, {
        use tracing_subscriber::fmt::writer::MakeWriterExt as _;
        std::io::stderr.and(writer)
    });
    if !installed {
        // Nothing writes to the file that was opened, so it is not reported.
        return Logging::STDERR_ONLY;
    }
    Logging {
        _guard: Some(guard),
        file: Some(path),
    }
}

/// Open the log file for appending, rolling an oversized one aside first.
/// `None` when the config dir cannot be resolved or created, or the file
/// cannot be opened.
fn open_log_file(
    config_dir_override: Option<&Path>,
) -> Option<(
    tracing_appender::non_blocking::NonBlocking,
    WorkerGuard,
    PathBuf,
)> {
    let dir = crate::config::paths::resolve_config_dir(config_dir_override).ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(DAEMON_LOG_FILE);
    roll_log_at_boot(&path);
    // The builder reports a file that cannot be opened; `rolling::never` would
    // panic on it.
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::NEVER)
        .filename_prefix(DAEMON_LOG_FILE)
        .build(&dir)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    Some((writer, guard, path))
}

/// Install the subscriber writing to `writer`, and the panic hook, and say
/// whether the subscriber was installed. The hook goes in either way.
fn install<W>(host_layer: Option<HostLayer>, writer: W) -> bool
where
    W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
{
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let fmt = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(writer);
    let installed = tracing_subscriber::registry()
        .with(host_layer)
        .with(fmt)
        .with(filter)
        .try_init();
    if installed.is_err() {
        // Reaches the subscriber that is already there, which is the point.
        tracing::warn!("a tracing subscriber is already installed; keeping it");
    }
    log_panics();
    installed.is_ok()
}

/// Send every panic of the process to the log, then on to the hook installed
/// before. Installed once per process, however often [`init`] runs.
fn log_panics() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            log_panic(info);
            previous(info);
        }));
    });
}

/// One error event per panic, emitted on the panicking thread before it
/// unwinds, with a forced backtrace, the location and the payload.
fn log_panic(info: &PanicHookInfo<'_>) {
    let thread = std::thread::current();
    let backtrace = Backtrace::force_capture();
    tracing::error!(
        target: "panic",
        thread = thread.name().unwrap_or("<unnamed>"),
        location = info.location().map(tracing::field::display),
        payload = info.payload_as_str().unwrap_or("<not a string>"),
        backtrace = %backtrace,
        "a thread panicked",
    );
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A log sink the test reads back.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
        }
    }

    impl Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The hook is global, so the test installs it as `init` does (twice, as
    /// a second `init` would) and reads the event through a subscriber of its
    /// own thread, which is the panicking thread.
    #[test]
    #[expect(clippy::panic, reason = "the panic is what this test logs")]
    fn a_panic_is_logged_once_with_its_payload_and_location() {
        log_panics();
        log_panics();
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();

        let caught = tracing::subscriber::with_default(subscriber, || {
            std::panic::catch_unwind(|| panic!("marker for the panic hook"))
        });

        assert!(caught.is_err());
        let log = captured.text();
        assert_eq!(log.matches("a thread panicked").count(), 1, "{log}");
        assert!(
            log.contains(r#"payload="marker for the panic hook""#),
            "{log}"
        );
        // The panic is in this file, which `file!()` names with the
        // platform's separator, as the location does.
        assert!(log.contains(&format!("location={}:", file!())), "{log}");
    }
}
