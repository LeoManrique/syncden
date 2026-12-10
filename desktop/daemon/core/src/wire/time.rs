//! Hand-rolled RFC 3339 UTC timestamp formatters on [`jiff::Timestamp`]. A wire
//! timestamp ends in `Z`, has no fraction when the sub-second part is zero and
//! otherwise the fewest digits, and the epoch renders as the empty string.

use std::fmt::Write as _;

use jiff::Timestamp;

/// Format a timestamp as Go `time.RFC3339Nano`, UTC, with trailing fractional
/// zeros trimmed.
///
/// Returns the empty string for the Unix epoch (the daemon's sentinel
/// "no time" value), so an omit-when-empty field drops cleanly.
#[must_use]
pub fn rfc3339nano_utc(ts: Timestamp) -> String {
    if ts == Timestamp::UNIX_EPOCH {
        return String::new();
    }

    let mut out = format_seconds_utc(ts);

    let nanos = ts.subsec_nanosecond();
    if nanos != 0 {
        append_trimmed_fraction(&mut out, nanos);
    }

    out.push('Z');
    out
}

/// Format a timestamp at forced second precision (UTC `Z`, never a fraction).
///
/// Used for the relay/auth/versions timestamps (`/auth/login` `expires_at`,
/// `/keys` `created_at`, `versions.created_at`).
#[must_use]
pub fn rfc3339_second_utc(ts: Timestamp) -> String {
    if ts == Timestamp::UNIX_EPOCH {
        return String::new();
    }
    let mut out = format_seconds_utc(ts);
    out.push('Z');
    out
}

/// Build the `YYYY-MM-DDTHH:MM:SS` UTC date-time prefix (no zone suffix, no
/// fraction), formatted field by field rather than through jiff's `Display`.
fn format_seconds_utc(ts: Timestamp) -> String {
    let zoned = ts.to_zoned(jiff::tz::TimeZone::UTC);
    let mut out = String::with_capacity(20);
    let _ = write!(
        out,
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        zoned.year(),
        zoned.month(),
        zoned.day(),
        zoned.hour(),
        zoned.minute(),
        zoned.second(),
    );
    out
}

/// Append `.` + the minimal-digit fractional second for `nanos` (0..1e9),
/// trimming trailing zeros (e.g. `123_000_000` -> ".123", never ".123000000").
fn append_trimmed_fraction(out: &mut String, nanos: i32) {
    debug_assert!((0..1_000_000_000).contains(&nanos));
    let mut frac = format!("{nanos:09}");
    while frac.ends_with('0') {
        frac.pop();
    }
    out.push('.');
    out.push_str(&frac);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse `s` as `RFC3339Nano` and require it re-renders byte-identically.
    fn is_canonical_rfc3339nano(s: &str) -> bool {
        // jiff parses RFC 3339; re-render through our own formatter and compare.
        match s.parse::<Timestamp>() {
            Ok(ts) => rfc3339nano_utc(ts) == s,
            Err(_) => false,
        }
    }

    #[test]
    fn epoch_renders_empty() {
        assert_eq!(rfc3339nano_utc(Timestamp::UNIX_EPOCH), "");
        assert_eq!(rfc3339_second_utc(Timestamp::UNIX_EPOCH), "");
    }

    #[test]
    fn zero_nanos_omits_fraction() {
        // 1_700_000_000 seconds, 0 nanos -> no '.', trailing 'Z'.
        let ts = Timestamp::from_second(1_700_000_000).unwrap();
        let rendered = rfc3339nano_utc(ts);
        assert!(!rendered.contains('.'), "must omit fraction: {rendered}");
        assert!(rendered.ends_with('Z'), "must be UTC: {rendered}");
        // Second precision round-trips byte-identically.
        assert!(is_canonical_rfc3339nano(&rendered));
    }

    #[test]
    fn millis_render_trimmed_not_padded() {
        // 123 ms -> ".123", not ".123000000".
        let ts = Timestamp::new(1_700_000_000, 123_000_000).unwrap();
        let rendered = rfc3339nano_utc(ts);
        assert_eq!(rendered, "2023-11-14T22:13:20.123Z");
        assert!(!rendered.contains("123000000"));
        assert!(is_canonical_rfc3339nano(&rendered));
    }

    #[test]
    fn full_nanos_render_all_digits() {
        let ts = Timestamp::new(1_700_000_000, 123_456_789).unwrap();
        let rendered = rfc3339nano_utc(ts);
        assert_eq!(rendered, "2023-11-14T22:13:20.123456789Z");
        assert!(is_canonical_rfc3339nano(&rendered));
    }

    #[test]
    fn second_precision_never_has_fraction() {
        let ts = Timestamp::new(1_700_000_000, 123_456_789).unwrap();
        let rendered = rfc3339_second_utc(ts);
        assert!(!rendered.contains('.'), "{rendered}");
        assert!(rendered.ends_with('Z'));
    }
}
