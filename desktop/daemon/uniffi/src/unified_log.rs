//! The core's log in Apple's unified log, beside the `syncdend.log` file.
//!
//! Every line goes out under the subsystem [`SUBSYSTEM`] and the category
//! [`CATEGORY`], at the log type of its tracing level, and the core's
//! `RUST_LOG` filter applies to it as it does to the file.

use std::io;

use oslog::OsLog;
use syncden_core::logging::HostLayer;
use tracing::{Level, Metadata};
use tracing_subscriber::fmt::MakeWriter;

use crate::host_log;
use crate::log_entries::{self, ENTRY_MAX_BYTES};

/// The subsystem of every core line, the app's bundle id: filter on
/// `subsystem:app.syncden` in Console.app.
const SUBSYSTEM: &str = "app.syncden";

/// The category that tells the core's lines from the app's own.
const CATEGORY: &str = "core";

/// The layer that writes each event to the unified log.
pub(crate) fn layer() -> HostLayer {
    host_log::layer(UnifiedLog(OsLog::new(SUBSYSTEM, CATEGORY)))
}

/// The log type of a tracing level. Console hides `Info` and `Debug` entries
/// unless asked and the log store does not keep them, so an info line goes
/// out as `Default`, and each level below it one type lower.
fn log_type(level: Level) -> oslog::Level {
    match level {
        Level::ERROR => oslog::Level::Fault,
        Level::WARN => oslog::Level::Error,
        Level::INFO => oslog::Level::Default,
        Level::DEBUG => oslog::Level::Info,
        _ => oslog::Level::Debug,
    }
}

/// The unified log as the fmt layer's writer: one [`EntryWriter`] per event.
struct UnifiedLog(OsLog);

impl<'a> MakeWriter<'a> for UnifiedLog {
    type Writer = EntryWriter<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        EntryWriter::new(&self.0, Level::INFO)
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
        EntryWriter::new(&self.0, *meta.level())
    }
}

/// One event's formatted line, kept until the writer drops and then sent: the
/// fmt layer may write a line in pieces, and the unified log takes whole
/// entries.
struct EntryWriter<'a> {
    log: &'a OsLog,
    level: Level,
    line: Vec<u8>,
}

impl<'a> EntryWriter<'a> {
    fn new(log: &'a OsLog, level: Level) -> Self {
        Self {
            log,
            level,
            line: Vec::new(),
        }
    }
}

impl io::Write for EntryWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.line.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for EntryWriter<'_> {
    fn drop(&mut self) {
        let line = String::from_utf8_lossy(&self.line);
        for entry in log_entries::entries(line.trim_end_matches('\n'), ENTRY_MAX_BYTES) {
            self.log.with_level(log_type(self.level), entry);
        }
    }
}
