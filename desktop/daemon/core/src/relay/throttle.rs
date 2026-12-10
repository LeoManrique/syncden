//! The pause a relay 429 puts on this device's calls.
//!
//! The relay rate-limits each account per tier, and a 429 names the tier and
//! when it refills. [`Throttle`] records that instant per tier; every call on
//! the tier waits it out before it is sent, outside its retry budget. The
//! clones of one [`super::RelayClient`] share one `Throttle`.

use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

/// One of the relay's per-user rate-limit tiers. The relay names the tier in
/// every rate-limit 429 (`tier`), with the same spelling as [`Self::from_wire`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Budget {
    /// The sign-in routes: the nonce and the session's sign-in, refresh and
    /// revoke (keyed by client address, not by user).
    Auth,
    /// Upload inits, and one token per batch request (announce, stage,
    /// finalize).
    Write,
    /// Block PUTs, single finalizes, downloads, manifest pages, polls, device
    /// routes.
    Read,
    /// The web dashboard's routes; the daemon never calls them.
    Dashboard,
    /// The elements of the batch routes (announce entries, staged files,
    /// finalized ids), charged per element on top of the request's one
    /// `write` token.
    BatchItems,
}

impl Budget {
    /// Every tier, in the order [`Throttle`] stores them.
    const ALL: [Self; 5] = [
        Self::Auth,
        Self::Write,
        Self::Read,
        Self::Dashboard,
        Self::BatchItems,
    ];

    /// The tiers a batch call spends: the request's `write` token and its
    /// elements' `batch_items` tokens. Either being paused holds the call.
    pub const BATCH: [Self; 2] = [Self::Write, Self::BatchItems];

    /// Parse the relay's tier name. An unknown name is `None`: a tier this
    /// build does not know cannot be paused, so its 429 is handled as an
    /// untyped one.
    #[must_use]
    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.wire_name() == name)
    }

    /// The relay's spelling of this tier.
    #[must_use]
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Auth => "auth",
            Self::Write => "write",
            Self::Read => "read",
            Self::Dashboard => "dashboard",
            Self::BatchItems => "batch_items",
        }
    }

    /// This tier's slot in [`Throttle`].
    fn index(self) -> usize {
        match self {
            Self::Auth => 0,
            Self::Write => 1,
            Self::Read => 2,
            Self::Dashboard => 3,
            Self::BatchItems => 4,
        }
    }
}

/// Per tier, the instant until which the relay refuses it. `None` or a past
/// instant is an open tier.
#[derive(Debug, Default)]
pub struct Throttle {
    resume_at: Mutex<[Option<Instant>; Budget::ALL.len()]>,
}

impl Throttle {
    /// Close `budget` for `wait` from now. A pause already running longer is
    /// kept: two refusals never shorten each other's wait.
    pub fn pause(&self, budget: Budget, wait: Duration) {
        let until = Instant::now() + wait;
        let mut resume_at = self.lock();
        let slot = &mut resume_at[budget.index()];
        if slot.is_none_or(|at| at < until) {
            *slot = Some(until);
        }
    }

    /// When `budget` opens again, or `None` if it is open now.
    #[must_use]
    pub fn paused_until(&self, budget: Budget) -> Option<Instant> {
        self.lock()[budget.index()].filter(|at| *at > Instant::now())
    }

    /// Wait until every one of `budgets` is open at once, including pauses set
    /// while waiting. Returns how long it waited.
    pub async fn wait_open(&self, budgets: &[Budget]) -> Duration {
        let start = Instant::now();
        while let Some(at) = budgets.iter().filter_map(|b| self.paused_until(*b)).max() {
            tokio::time::sleep_until(at).await;
        }
        start.elapsed()
    }

    /// Lock the state, ignoring poison: no code path leaves it half-written.
    fn lock(&self) -> std::sync::MutexGuard<'_, [Option<Instant>; Budget::ALL.len()]> {
        self.resume_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tier_round_trips_its_wire_name() {
        for budget in Budget::ALL {
            assert_eq!(Budget::from_wire(budget.wire_name()), Some(budget));
        }
    }

    #[test]
    fn an_unknown_tier_name_is_not_a_budget() {
        assert_eq!(Budget::from_wire("uploads"), None);
    }

    #[tokio::test(start_paused = true)]
    async fn an_untouched_tier_is_open() {
        let throttle = Throttle::default();
        assert_eq!(throttle.paused_until(Budget::Write), None);
        assert_eq!(throttle.wait_open(&[Budget::Write]).await, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_paused_tier_is_waited_out() {
        let throttle = Throttle::default();
        throttle.pause(Budget::Write, Duration::from_secs(2));
        assert_eq!(
            throttle.wait_open(&[Budget::Write]).await,
            Duration::from_secs(2)
        );
        assert_eq!(throttle.paused_until(Budget::Write), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_holds_only_its_own_tier() {
        let throttle = Throttle::default();
        throttle.pause(Budget::Write, Duration::from_secs(5));
        assert_eq!(throttle.wait_open(&[Budget::Read]).await, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_on_two_tiers_waits_for_the_later_of_their_pauses() {
        let throttle = Throttle::default();
        throttle.pause(Budget::Write, Duration::from_secs(1));
        throttle.pause(Budget::BatchItems, Duration::from_secs(4));
        assert_eq!(
            throttle.wait_open(&Budget::BATCH).await,
            Duration::from_secs(4)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_shorter_pause_never_shortens_a_longer_one() {
        let throttle = Throttle::default();
        throttle.pause(Budget::Write, Duration::from_secs(5));
        throttle.pause(Budget::Write, Duration::from_secs(1));
        assert_eq!(
            throttle.wait_open(&[Budget::Write]).await,
            Duration::from_secs(5)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_pause_set_during_the_wait_is_waited_out_too() {
        let throttle = std::sync::Arc::new(Throttle::default());
        throttle.pause(Budget::Write, Duration::from_secs(1));
        let extender = std::sync::Arc::clone(&throttle);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            extender.pause(Budget::Write, Duration::from_secs(2));
        });
        assert_eq!(
            throttle.wait_open(&[Budget::Write]).await,
            Duration::from_millis(2500)
        );
    }
}
