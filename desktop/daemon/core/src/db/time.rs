//! Conversions between the DB's timestamp storage, the wire format and
//! [`std::time::SystemTime`]. Timestamps are stored as `i64` unix-nanoseconds,
//! with `0` (not `NULL`) meaning unset.

use std::time::{SystemTime, UNIX_EPOCH};

use jiff::Timestamp;

use crate::wire::time::rfc3339nano_utc;

/// Render an `i64` unix-nanos storage value as a canonical `RFC3339Nano`-UTC
/// wire string.
///
/// `0` (unset) and any out-of-range instant render to the empty string.
#[must_use]
pub fn nanos_to_wire(nanos: i64) -> String {
    if nanos == 0 {
        return String::new();
    }
    match Timestamp::from_nanosecond(i128::from(nanos)) {
        Ok(ts) => rfc3339nano_utc(ts),
        Err(_) => String::new(),
    }
}

/// Convert a file's [`SystemTime`] modification time to `i64` unix-nanos for
/// `last_modified` storage.
///
/// A time at or before the Unix epoch, or one that overflows `i64`, becomes `0`.
#[must_use]
pub fn system_time_to_nanos(t: SystemTime) -> i64 {
    let Ok(dur) = t.duration_since(UNIX_EPOCH) else {
        // Before the epoch: treat as unset.
        return 0;
    };
    i64::try_from(dur.as_nanos()).unwrap_or(0)
}

/// The current UTC wall-clock time as `i64` unix-nanos, for `created_at` /
/// `updated_at` and the pending-batch retry comparison.
///
/// Always UTC, never local. A clock at or before the epoch yields `0`.
#[must_use]
pub fn now_utc_nanos() -> i64 {
    system_time_to_nanos(SystemTime::now())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn zero_sentinel_renders_empty() {
        assert_eq!(nanos_to_wire(0), "");
    }

    #[test]
    fn nonzero_nanos_render_trimmed_rfc3339nano() {
        // 1_700_000_000 s + 123 ms, expressed in nanos.
        let nanos = 1_700_000_000_i64 * 1_000_000_000 + 123_000_000;
        assert_eq!(nanos_to_wire(nanos), "2023-11-14T22:13:20.123Z");
    }

    #[test]
    fn whole_second_omits_fraction() {
        let nanos = 1_700_000_000_i64 * 1_000_000_000;
        assert_eq!(nanos_to_wire(nanos), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn system_time_round_trips_through_nanos() {
        let t = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let nanos = system_time_to_nanos(t);
        assert_eq!(nanos, 1_700_000_000_i64 * 1_000_000_000);
    }

    #[test]
    fn before_epoch_collapses_to_sentinel() {
        let t = UNIX_EPOCH - Duration::from_secs(10);
        assert_eq!(system_time_to_nanos(t), 0);
    }

    #[test]
    fn now_is_after_a_recent_fixed_point() {
        // 2023-11-14 in nanos; "now" must be later.
        let fixed = 1_700_000_000_i64 * 1_000_000_000;
        assert!(now_utc_nanos() > fixed);
    }
}
