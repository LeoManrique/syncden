//! What the poll loop still owes: the bookkeeping behind every reconcile it
//! schedules. Pure state over `tokio::time`, no I/O, so the policy is tested
//! here on a paused clock.

use std::collections::HashMap;

use super::PassOutcome;

/// The minimum time between two forced full reconciles (the flap guard). A
/// recovery inside the window is deferred to its end ([`OwedPass`]), never dropped.
const FORCED_RECONCILE_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_mins(2);

/// A forced full reconcile a recovery earned but the flap guard has not let run yet.
#[derive(Debug, Clone, Copy)]
struct OwedPass {
    /// When the recovery that earned the pass happened.
    earned_at: tokio::time::Instant,
    /// When the flap window frees; the pass runs on the first successful poll at or after it.
    due_at: tokio::time::Instant,
}

/// A per-folder reconcile the poll loop owes because the last one did not converge.
#[derive(Debug, Clone, Copy)]
struct OwedFolder {
    /// How many reconciles of this folder have ended without converging.
    failures: u32,
    /// When the folder first fell behind.
    owed_since: tokio::time::Instant,
    /// The earliest the next reconcile may run, backed off on [`crate::retry::delay`].
    due_at: tokio::time::Instant,
}

/// Everything the poll loop still owes: the poll outage in flight, the full pass
/// the flap guard deferred, the per-folder passes that did not converge, and the
/// next safety-net sweep. In memory only; a restart reconciles every folder.
#[derive(Debug)]
pub(super) struct ReconcileDebt {
    /// The start of the current run of consecutive poll failures; `None` when
    /// no outage is in flight.
    poll_failing_since: Option<tokio::time::Instant>,
    /// When a forced full reconcile last ran, for any reason.
    last_forced: Option<tokio::time::Instant>,
    /// The full pass a recovery earned inside the flap window; at most one.
    owed: Option<OwedPass>,
    /// The folders whose last reconcile did not converge, keyed by folder id.
    /// Bounded by the configured folder count.
    folders: HashMap<String, OwedFolder>,
    /// How often the periodic safety net sweeps every folder
    /// (`SYNCDEN_SAFETY_NET_INTERVAL`); zero disables it.
    safety_net_interval: std::time::Duration,
    /// When the next safety-net sweep is due, re-armed by every full pass;
    /// `None` when the sweep is disabled.
    next_safety_net: Option<tokio::time::Instant>,
}

/// Why a poll reconciles every configured folder instead of the ones it named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FullPass {
    /// The relay reset the cursor, or a poll succeeded after a real failure.
    /// Starts a flap window.
    Forced,
    /// The periodic safety net, which bounds any unnoticed loss to one interval.
    SafetyNet,
}

impl ReconcileDebt {
    /// The boot state, with the safety-net timer armed one interval out.
    pub(super) fn new(safety_net_interval: std::time::Duration) -> Self {
        let mut debt = Self {
            poll_failing_since: None,
            last_forced: None,
            owed: None,
            folders: HashMap::new(),
            safety_net_interval,
            next_safety_net: None,
        };
        debt.arm_safety_net();
        debt
    }

    /// How often the periodic safety net sweeps (zero when disabled).
    pub(super) fn safety_net_interval(&self) -> std::time::Duration {
        self.safety_net_interval
    }

    /// Arm (or disarm) the next safety-net sweep: one interval out, plus a
    /// clock-seeded jitter of up to an eighth of one.
    fn arm_safety_net(&mut self) {
        let interval = self.safety_net_interval;
        if interval.is_zero() {
            self.next_safety_net = None;
            return;
        }
        let spread = interval.as_nanos() / 8;
        let jitter = if spread == 0 {
            std::time::Duration::ZERO
        } else {
            let noise = u128::from(crate::db::time::now_utc_nanos().unsigned_abs()) % spread;
            std::time::Duration::from_nanos(u64::try_from(noise).unwrap_or(0))
        };
        self.next_safety_net = Some(tokio::time::Instant::now() + interval + jitter);
    }

    /// Whether a periodic safety-net sweep is due. Asked only on a successful poll.
    pub(super) fn safety_net_due(&self, now: tokio::time::Instant) -> bool {
        self.next_safety_net.is_some_and(|due| now >= due)
    }

    /// A full pass is about to run: a forced one opens a flap window and
    /// discharges the owed pass, and either kind re-arms the safety net.
    pub(super) fn note_full_pass(&mut self, reason: FullPass) {
        if reason == FullPass::Forced {
            self.last_forced = Some(tokio::time::Instant::now());
            self.owed = None;
        }
        self.arm_safety_net();
    }

    /// Bill one reconcile the poll loop asked for against the debt.
    pub(super) fn bill(&mut self, folder_id: &str, outcome: PassOutcome) {
        match outcome {
            PassOutcome::Clean => self.discharge(folder_id),
            PassOutcome::Behind(reason) => self.owe(folder_id, reason),
            // Nothing was learned, so the debt is left as it was.
            PassOutcome::NotRun => {}
        }
    }

    /// The folder is still behind: owe it another reconcile, backed off.
    fn owe(&mut self, folder_id: &str, reason: &'static str) {
        let now = tokio::time::Instant::now();
        let owed = self
            .folders
            .entry(folder_id.to_owned())
            .or_insert(OwedFolder {
                failures: 0,
                owed_since: now,
                due_at: now,
            });
        owed.failures = owed.failures.saturating_add(1);
        let delay = crate::retry::delay(owed.failures);
        owed.due_at = now + delay;
        let failures = owed.failures;
        let retry_in_secs = delay.as_secs();
        if failures == 1 {
            tracing::warn!(
                folder = %folder_id,
                reason,
                retry_in_secs,
                "reconcile did not converge; the folder is behind and another pass is owed"
            );
        } else {
            // Repeats stay at debug; the metrics counter carries the growth.
            tracing::debug!(
                folder = %folder_id,
                reason,
                failures,
                retry_in_secs,
                "the owed reconcile did not converge either; backing off"
            );
        }
    }

    /// The folder converged: the debt, if any, is discharged.
    fn discharge(&mut self, folder_id: &str) {
        if let Some(owed) = self.folders.remove(folder_id) {
            tracing::info!(
                folder = %folder_id,
                failures = owed.failures,
                behind_secs = owed.owed_since.elapsed().as_secs(),
                "the owed reconcile converged; the folder is no longer behind"
            );
        }
    }

    /// Whether a reconcile of the folder failed to converge and is owed
    /// again, due or backing off.
    pub(super) fn owes(&self, folder_id: &str) -> bool {
        self.folders.contains_key(folder_id)
    }

    /// The owed folders whose backoff has elapsed, each logged as it is taken.
    /// Entries stay until the retry's outcome is billed.
    pub(super) fn take_due(&self, now: tokio::time::Instant) -> Vec<String> {
        let mut due: Vec<String> = Vec::new();
        for (folder_id, owed) in &self.folders {
            if owed.due_at > now {
                continue;
            }
            tracing::info!(
                folder = %folder_id,
                failures = owed.failures,
                behind_secs = owed.owed_since.elapsed().as_secs(),
                "retrying the reconcile this folder was owed"
            );
            due.push(folder_id.clone());
        }
        due
    }

    /// A real poll failed (not the offline short-circuit).
    pub(super) fn note_failure(&mut self) {
        if self.poll_failing_since.is_none() {
            self.poll_failing_since = Some(tokio::time::Instant::now());
        }
    }

    /// A real poll succeeded: returns whether it must run a forced full pass,
    /// because it ended an outage with the flap window clear or an owed pass is
    /// due. The caller then calls [`Self::note_full_pass`].
    pub(super) fn note_success(&mut self) -> bool {
        let now = tokio::time::Instant::now();
        if let Some(failing_since) = self.poll_failing_since.take() {
            let outage_secs = (now - failing_since).as_secs();
            let Some(due_at) = self.flap_window_ends(now) else {
                tracing::info!(
                    outage_secs,
                    "relay poll recovered after an outage; forcing a full reconcile of every folder"
                );
                return true;
            };
            // Inside the window: defer the pass to the window's end.
            if self.owed.is_none() {
                self.owed = Some(OwedPass {
                    earned_at: now,
                    due_at,
                });
                tracing::info!(
                    outage_secs,
                    due_in_secs = (due_at - now).as_secs(),
                    "relay poll recovered inside the flap guard; the full reconcile of every folder it earned is deferred until the guard frees"
                );
            } else {
                tracing::debug!(
                    outage_secs,
                    "relay poll recovered inside the flap guard; a full reconcile of every folder is already owed"
                );
            }
            return false;
        }
        // No outage ended: run an owed pass once its due instant has come.
        let Some(owed) = self.owed else {
            return false;
        };
        if now < owed.due_at {
            return false;
        }
        tracing::info!(
            deferred_secs = (now - owed.earned_at).as_secs(),
            "the flap guard has freed; running the full reconcile of every folder it deferred"
        );
        true
    }

    /// The instant the flap window frees, or `None` when a forced pass may run
    /// right now (none has ever run, or the last one is a full
    /// [`FORCED_RECONCILE_MIN_INTERVAL`] behind).
    fn flap_window_ends(&self, now: tokio::time::Instant) -> Option<tokio::time::Instant> {
        let due_at = self.last_forced? + FORCED_RECONCILE_MIN_INTERVAL;
        (due_at > now).then_some(due_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Enough virtual time to separate two events without touching the flap window.
    const A_MOMENT: std::time::Duration = std::time::Duration::from_secs(1);

    /// A debt with the periodic sweep disabled, so the tests measure the reconnect logic alone.
    fn belt_only() -> ReconcileDebt {
        ReconcileDebt::new(std::time::Duration::ZERO)
    }

    /// The first successful poll of a process is not a recovery and forces no pass.
    #[tokio::test(start_paused = true)]
    async fn boot_success_is_not_an_outage() {
        let mut gate = belt_only();
        assert!(!gate.note_success(), "a first poll ends no outage");
        assert!(gate.last_forced.is_none(), "and forces no pass");
    }

    /// A failure then a success, with a clear window, forces the pass at once.
    #[tokio::test(start_paused = true)]
    async fn a_recovery_with_a_clear_window_forces_the_pass_now() {
        let mut gate = belt_only();
        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(gate.note_success());
        gate.note_full_pass(FullPass::Forced);
        assert!(gate.owed.is_none(), "nothing is owed: the pass just ran");
    }

    /// Consecutive failures report one outage, timed from the first of them.
    #[tokio::test(start_paused = true)]
    async fn consecutive_failures_are_one_outage() {
        let mut gate = belt_only();
        gate.note_failure();
        let first = gate.poll_failing_since.expect("an outage is in flight");
        tokio::time::advance(A_MOMENT).await;
        gate.note_failure();
        assert_eq!(
            gate.poll_failing_since,
            Some(first),
            "a second failure does not restart the clock"
        );
    }

    /// A recovery inside the flap window is deferred, and it runs on the first
    /// successful poll at or after the window's end. It is never dropped, and
    /// it never runs early.
    #[tokio::test(start_paused = true)]
    async fn a_recovery_inside_the_window_is_deferred_and_runs_at_the_window_end() {
        let mut gate = belt_only();
        // A first outage takes its pass immediately, opening the window.
        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(gate.note_success());
        gate.note_full_pass(FullPass::Forced);

        // A second outage recovers well inside the window.
        tokio::time::advance(std::time::Duration::from_secs(10)).await;
        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(
            !gate.note_success(),
            "the window is not free yet, so the pass does not run now"
        );
        assert!(gate.owed.is_some(), "but it is owed");

        // Successful polls before the due instant keep it owed and quiet.
        tokio::time::advance(std::time::Duration::from_mins(1)).await;
        assert!(!gate.note_success(), "still inside the window");
        assert!(gate.owed.is_some());

        // The first success at or after the due instant runs it.
        tokio::time::advance(FORCED_RECONCILE_MIN_INTERVAL).await;
        assert!(
            gate.note_success(),
            "the owed pass runs when the guard frees"
        );
        gate.note_full_pass(FullPass::Forced);
        assert!(gate.owed.is_none(), "and is owed only once");
        assert!(
            !gate.note_success(),
            "a later quiet poll forces nothing more"
        );
    }

    /// Several flaps inside one window owe one pass, not one each.
    #[tokio::test(start_paused = true)]
    async fn flapping_inside_one_window_owes_a_single_pass() {
        let mut gate = belt_only();
        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(gate.note_success());
        gate.note_full_pass(FullPass::Forced);

        let owed_at = {
            for _ in 0..5 {
                tokio::time::advance(std::time::Duration::from_secs(5)).await;
                gate.note_failure();
                tokio::time::advance(A_MOMENT).await;
                assert!(!gate.note_success(), "each flap is inside the window");
            }
            gate.owed.expect("a pass is owed").due_at
        };
        assert_eq!(
            owed_at,
            gate.last_forced.expect("a pass has run") + FORCED_RECONCILE_MIN_INTERVAL,
            "the owed pass is due at the end of the window the first pass opened, \
             so the cost stays one pass per interval however often the link flaps"
        );
    }

    /// A pass forced by the relay's `reset` discharges an owed one: they are the
    /// same full pass.
    #[tokio::test(start_paused = true)]
    async fn a_reset_pass_discharges_the_owed_one() {
        let mut gate = belt_only();
        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(gate.note_success());
        gate.note_full_pass(FullPass::Forced);

        gate.note_failure();
        tokio::time::advance(A_MOMENT).await;
        assert!(!gate.note_success(), "deferred by the window");
        assert!(gate.owed.is_some());

        // The poll loop's reset branch calls `note_full_pass`, which discharges the deferral.
        gate.note_full_pass(FullPass::Forced);
        assert!(gate.owed.is_none());
        tokio::time::advance(FORCED_RECONCILE_MIN_INTERVAL).await;
        assert!(
            !gate.note_success(),
            "the reset's pass already covered every folder"
        );
    }

    /// A recovery on the same tick as the window's end runs now: it takes the
    /// immediate branch and is not deferred by a hair.
    #[tokio::test(start_paused = true)]
    async fn a_recovery_exactly_at_the_window_end_runs_now() {
        let mut gate = belt_only();
        gate.note_full_pass(FullPass::Forced);
        tokio::time::advance(FORCED_RECONCILE_MIN_INTERVAL).await;
        gate.note_failure();
        assert!(gate.note_success());
        assert!(gate.owed.is_none());
    }

    // --- the per-folder debt ---

    /// A folder that did not converge is owed a pass, not taken before its
    /// backoff elapses, and drops out once it converges.
    #[tokio::test(start_paused = true)]
    async fn a_folder_that_did_not_converge_is_owed_a_backed_off_pass() {
        let mut debt = belt_only();
        debt.bill("docs", PassOutcome::Behind("the reconcile failed"));
        let now = tokio::time::Instant::now();
        assert!(
            debt.take_due(now).is_empty(),
            "the retry waits out its backoff instead of hammering the relay once per poll"
        );

        // The ladder's first step is [2.5 s, 5 s]; 5 s is past all of it.
        tokio::time::advance(std::time::Duration::from_secs(5)).await;
        assert_eq!(
            debt.take_due(tokio::time::Instant::now()),
            vec!["docs".to_owned()]
        );

        debt.bill("docs", PassOutcome::Clean);
        assert!(
            debt.folders.is_empty(),
            "a converged folder owes nothing, whatever ran the pass"
        );
    }

    /// A repeat failure climbs the backoff ladder rather than re-arming the same wait.
    #[tokio::test(start_paused = true)]
    async fn a_repeated_non_convergence_backs_further_off() {
        let mut debt = belt_only();
        debt.bill("docs", PassOutcome::Behind("work left unapplied"));
        let first = debt.folders["docs"].due_at - tokio::time::Instant::now();

        tokio::time::advance(std::time::Duration::from_secs(5)).await;
        debt.bill("docs", PassOutcome::Behind("work left unapplied"));
        let second = debt.folders["docs"].due_at - tokio::time::Instant::now();
        assert_eq!(debt.folders["docs"].failures, 2);
        assert!(
            second > first,
            "{second:?} must be a longer wait than {first:?}"
        );
    }

    /// A pass that could not run tells the debt nothing: a paused folder must
    /// neither be read as converged nor be owed a pass for the pause.
    #[tokio::test(start_paused = true)]
    async fn a_pass_that_did_not_run_changes_nothing() {
        let mut debt = belt_only();
        debt.bill("docs", PassOutcome::NotRun);
        assert!(debt.folders.is_empty(), "no debt is invented");

        debt.bill("docs", PassOutcome::Behind("the reconcile failed"));
        let due_at = debt.folders["docs"].due_at;
        debt.bill("docs", PassOutcome::NotRun);
        assert_eq!(
            debt.folders["docs"].due_at, due_at,
            "and an existing debt is left exactly as it was"
        );
    }

    /// The debts are independent: one folder failing does not delay another's
    /// retry, and one converging does not discharge the other.
    #[tokio::test(start_paused = true)]
    async fn folder_debts_are_independent() {
        let mut debt = belt_only();
        debt.bill("docs", PassOutcome::Behind("the reconcile failed"));
        debt.bill("pics", PassOutcome::Behind("the reconcile failed"));
        tokio::time::advance(std::time::Duration::from_secs(5)).await;
        let mut due = debt.take_due(tokio::time::Instant::now());
        due.sort();
        assert_eq!(due, vec!["docs".to_owned(), "pics".to_owned()]);

        debt.bill("docs", PassOutcome::Clean);
        assert_eq!(debt.folders.len(), 1);
        assert!(debt.folders.contains_key("pics"));
    }

    // --- the periodic safety net ---

    /// The sweep is due one interval after the last full pass, and the jitter only delays it.
    #[tokio::test(start_paused = true)]
    async fn the_safety_net_is_due_one_interval_after_the_last_full_pass() {
        let interval = std::time::Duration::from_hours(1);
        let debt = ReconcileDebt::new(interval);
        assert!(
            !debt.safety_net_due(tokio::time::Instant::now()),
            "boot is a full pass, so the first sweep is a whole interval out"
        );
        let due = debt.next_safety_net.expect("armed at boot");
        let out = due - tokio::time::Instant::now();
        assert!(
            out >= interval && out <= interval + interval / 8,
            "the sweep is due in [interval, interval + interval/8], got {out:?}"
        );
    }

    /// A forced pass re-arms the sweep, so a folder is never swept twice inside one interval.
    #[tokio::test(start_paused = true)]
    async fn a_forced_pass_postpones_the_safety_net() {
        let interval = std::time::Duration::from_mins(1);
        let mut debt = ReconcileDebt::new(interval);
        tokio::time::advance(std::time::Duration::from_secs(59)).await;
        debt.note_full_pass(FullPass::Forced);
        tokio::time::advance(std::time::Duration::from_secs(30)).await;
        assert!(
            !debt.safety_net_due(tokio::time::Instant::now()),
            "the forced pass covered every folder, so the sweep waits a full interval from it"
        );
        tokio::time::advance(interval + interval / 8).await;
        assert!(debt.safety_net_due(tokio::time::Instant::now()));
    }

    /// The sweep re-arms itself and does not touch the flap window.
    #[tokio::test(start_paused = true)]
    async fn a_safety_net_pass_rearms_itself_and_leaves_the_belt_alone() {
        let interval = std::time::Duration::from_mins(1);
        let mut debt = ReconcileDebt::new(interval);
        tokio::time::advance(interval + interval / 8).await;
        assert!(debt.safety_net_due(tokio::time::Instant::now()));
        debt.note_full_pass(FullPass::SafetyNet);
        assert!(
            !debt.safety_net_due(tokio::time::Instant::now()),
            "the sweep re-arms one interval out"
        );
        assert!(
            debt.last_forced.is_none(),
            "and the flap window is untouched, so a reconnect right after it still forces its pass"
        );
        debt.note_failure();
        assert!(debt.note_success());
    }

    /// A zero interval disables the sweep, and no amount of time makes it due.
    #[tokio::test(start_paused = true)]
    async fn a_zero_interval_disables_the_safety_net() {
        let mut debt = ReconcileDebt::new(std::time::Duration::ZERO);
        assert!(debt.next_safety_net.is_none());
        tokio::time::advance(std::time::Duration::from_hours(24)).await;
        assert!(!debt.safety_net_due(tokio::time::Instant::now()));
        debt.note_full_pass(FullPass::Forced);
        assert!(debt.next_safety_net.is_none());
    }
}
