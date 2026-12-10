//! The core's log in logcat, beside the `syncdend.log` file.
//!
//! Every line goes out under the one tag [`TAG`], at the Android priority of
//! its tracing level, and the core's `RUST_LOG` filter applies to it as it
//! does to the file.

use syncden_core::logging::HostLayer;

use crate::host_log;

/// The logcat tag of every core line: `adb logcat -s syncden`.
const TAG: &str = "syncden";

/// The layer that writes each event to logcat.
pub(crate) fn layer() -> HostLayer {
    host_log::layer(paranoid_android::AndroidLogMakeWriter::new(TAG.to_owned()))
}
