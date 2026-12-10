//! The core's periodic timers.

use std::time::Duration;

use tokio::time::{Interval, MissedTickBehavior};

/// A timer whose first tick completes at once and whose later ticks come one
/// `period` apart, counted from the last tick taken.
///
/// Missed ticks (a frozen process, or work that outlasted the period) fire
/// once, late, and the next one comes a full period after it, rather than
/// Tokio's default burst of every missed tick.
pub(crate) fn every(period: Duration) -> Interval {
    let mut tick = tokio::time::interval(period);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tick
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    const PERIOD: Duration = Duration::from_secs(5);

    #[tokio::test(start_paused = true)]
    async fn the_first_tick_is_immediate() {
        let start = Instant::now();
        every(PERIOD).tick().await;
        assert_eq!(start.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_long_stall_gives_one_late_tick_then_the_usual_period() {
        let mut tick = every(PERIOD);
        tick.tick().await;
        tokio::time::advance(PERIOD * 20).await;

        let resumed = Instant::now();
        tick.tick().await;
        assert_eq!(
            resumed.elapsed(),
            Duration::ZERO,
            "the missed tick fires at once"
        );

        let late = Instant::now();
        tick.tick().await;
        assert_eq!(late.elapsed(), PERIOD, "the next tick waits a full period");
    }
}
