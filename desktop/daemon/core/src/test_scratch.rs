//! Unique names for tests' scratch directories. A clock reading alone is not
//! unique: macOS reads it to the microsecond.

use std::sync::atomic::{AtomicU64, Ordering};

/// `<pid>-<clock>-<n>`: no other test of this process takes the same `n`,
/// and the clock keeps a later run whose process id repeats from finding an
/// earlier run's directory.
pub fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        crate::db::time::now_utc_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}
