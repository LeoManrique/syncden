//! The fmt layer every platform log sink shares: logcat on Android, the
//! unified log on iOS. Each formats a line the same way and hands it to its
//! own writer.

use syncden_core::logging::HostLayer;
use tracing_subscriber::field::RecordFields;
use tracing_subscriber::fmt::format::{DefaultFields, Format, Writer};
use tracing_subscriber::fmt::{FormatFields, MakeWriter};

/// The layer that formats each event for `writer`. The platform log stamps
/// its own time and shows the level (logcat's priority, the unified log's
/// type), so the line carries neither, and no colour codes.
pub(crate) fn layer<W>(writer: W) -> HostLayer
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    Box::new(
        tracing_subscriber::fmt::layer()
            .fmt_fields(HostFields::default())
            .event_format(Format::default().without_time().with_level(false))
            .with_ansi(false)
            .with_writer(writer),
    )
}

/// The default field format under a type of its own: fmt layers key a span's
/// formatted fields by this type, and two layers sharing `DefaultFields` would
/// write a later-recorded field twice.
#[derive(Default)]
struct HostFields(DefaultFields);

impl<'writer> FormatFields<'writer> for HostFields {
    fn format_fields<R: RecordFields>(
        &self,
        writer: Writer<'writer>,
        fields: R,
    ) -> std::fmt::Result {
        self.0.format_fields(writer, fields)
    }
}
