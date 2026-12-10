//! The daemon's one durable-retry schedule: an exponential backoff with jitter
//! that spaces failed uploads, failed downloads and owed folder reconciles.

/// The delay in nanoseconds before attempt `n` (1-based) may run: `5 s *
/// 2^min(n-1, 30)`, capped at 5 min, jittered into `[d/2, d]`. The jitter is
/// clock-seeded, not random.
pub(crate) fn delay_nanos(n: i64) -> i64 {
    const BASE_SECS: i64 = 5;
    const CAP_SECS: i64 = 300;
    const NANOS_PER_SEC: i64 = 1_000_000_000;
    // shift is clamped to [0, 30], so the conversion is always in range.
    let shift = u32::try_from((n.max(1) - 1).clamp(0, 30)).unwrap_or(0);
    let secs = BASE_SECS.saturating_mul(1_i64.checked_shl(shift).unwrap_or(i64::MAX));
    let secs = secs.min(CAP_SECS);
    let d = secs.saturating_mul(NANOS_PER_SEC);
    // Jitter into [d/2, d]: d/2 + (clock-noise mod d/2).
    let half = d / 2;
    if half == 0 {
        return d;
    }
    let noise =
        i64::try_from(crate::db::time::now_utc_nanos().unsigned_abs() % half.unsigned_abs())
            .unwrap_or(0);
    half + noise
}

/// [`delay_nanos`] as a [`std::time::Duration`], for the in-memory schedules
/// that hold an `Instant` rather than a ledger column.
pub(crate) fn delay(n: u32) -> std::time::Duration {
    std::time::Duration::from_nanos(delay_nanos(i64::from(n)).unsigned_abs())
}

#[cfg(test)]
mod tests {
    use super::{delay, delay_nanos};

    const SEC: i64 = 1_000_000_000;

    #[test]
    fn the_first_attempt_waits_between_half_the_base_and_the_base() {
        let d = delay_nanos(1);
        assert!((5 * SEC / 2..=5 * SEC).contains(&d), "{d} out of range");
    }

    #[test]
    fn the_ladder_doubles_until_it_reaches_the_cap() {
        // Each step's window is [d/2, d], so comparing floors is the stable
        // assertion: attempt n's floor is twice attempt n-1's.
        for n in 1..6 {
            let floor = 5 * SEC * (1 << (n - 1)) / 2;
            let ceiling = 5 * SEC * (1 << (n - 1));
            let d = delay_nanos(n);
            assert!((floor..=ceiling).contains(&d), "attempt {n}: {d}");
        }
    }

    #[test]
    fn the_ladder_is_capped_at_five_minutes() {
        for n in [7, 12, 30, 31, 1000, i64::MAX] {
            let d = delay_nanos(n);
            assert!((150 * SEC..=300 * SEC).contains(&d), "attempt {n}: {d}");
        }
    }

    #[test]
    fn a_zero_or_negative_attempt_is_read_as_the_first() {
        for n in [0, -1, i64::MIN] {
            let d = delay_nanos(n);
            assert!((5 * SEC / 2..=5 * SEC).contains(&d), "attempt {n}: {d}");
        }
    }

    #[test]
    fn the_duration_form_matches_the_nanos_form() {
        let d = delay(3);
        assert!(d >= std::time::Duration::from_secs(10) && d <= std::time::Duration::from_secs(20));
    }
}
