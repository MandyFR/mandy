//! How many threads (or processes) prepare pipelines while the PC's memory changes under them
//! (`LEONIDA_PIPELINE_RECOVERY`, on; `0`: the number chosen at the start for the memory installed, as before).
//!
//! Each compile of the driver holds 400 to 600 MB, and our translation beside it more. How many run at once was
//! decided once, by the memory the PC has: with another program open, or once the title has taken its own, a PC of
//! 16 GB could run out of it in the middle, and the process ended. Here the threads stay as many as the PC's memory
//! installed allows, and how many of them may begin another pipeline goes by what is free ([`Gate`]):
//!
//! - at the start one for each [`PHYS_PER_WORKER`] free, two at least ([`fit_to_free_ram`]); one more for every 2 s in
//!   which there was room for it, all of them again at once when a lot of memory came back ([`Admission`]);
//! - two with under 2 GiB of memory or commit free, one under 1 GiB, until 3 GiB are free again ([`BulkLimit`]).
//!
//! What is being made is never stopped, and the first thread always goes on: the same pipelines are made, by fewer
//! threads for a while. Where that first thread is not there, none is held back ([`Pool`]). In play nothing of this
//! holds a pipeline back (`super::make`, `in_game_worker_cap`).
// Adapted: see docs/credits.md.

use std::time::{Duration, Instant};

use super::headroom;

/// Free physical memory each admitted worker is sized for ([`fit_to_free_ram`]): a translation and the driver's
/// compile, with the title loading alongside (8 workers on a 32 GiB PC still ran it out of memory elsewhere).
const PHYS_PER_WORKER: u64 = 3 << 29;
const CRITICAL_BYTES: u64 = 1 << 30;
pub(super) const COMMIT_LOW_BYTES: u64 = 2 << 30;
const RESUME_BYTES: u64 = 3 << 30;
const THROTTLED_WORKERS: usize = 2;

/// `count` workers fitted to `avail` bytes of free memory: one per [`PHYS_PER_WORKER`] at most, never under
/// [`THROTTLED_WORKERS`] (nor over the count given); as given when it is not known.
fn fit_to_free_ram(count: usize, avail: Option<u64>) -> usize {
    let Some(avail) = avail else {
        return count;
    };
    count.min(usize::try_from(avail / PHYS_PER_WORKER).unwrap_or(usize::MAX).max(THROTTLED_WORKERS))
}

/// `LEONIDA_PIPELINE_RECOVERY`: only `0` turns it off (and its other spellings).
pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_PIPELINE_RECOVERY"))
}

/// Why the number of admitted workers changed, as the log says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cause {
    Fitted,
    TrimFinished,
    SustainedHeadroom,
    LowHeadroom,
}

impl Cause {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Fitted => "fitted at the start",
            Self::TrimFinished => "memory came back",
            Self::SustainedHeadroom => "memory stayed free",
            Self::LowHeadroom => "memory is short",
        }
    }
}

/// The memory a pool starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fit {
    avail_phys: Option<u64>,
    generation: u64,
}

impl Fit {
    pub(super) fn now() -> Fit {
        let sample = headroom::sample(headroom::MAX_AGE);
        Fit {
            avail_phys: sample.map(|(_, phys, _)| phys),
            generation: sample.map_or_else(headroom::generation, |(.., generation)| generation),
        }
    }
}

/// How many of the pool's threads may take work: fitted to free memory at the start and again as it changes. The
/// rest wait.
struct Admission {
    /// The fit at the start of this loading, which a shortage falls back to.
    baseline: usize,
    slots: usize,
    /// The threads started.
    ceiling: usize,
    /// The [`headroom`] generation `slots` were last fitted in.
    generation: u64,
    /// A loading began: fit `baseline` to its first sample.
    rested: bool,
    /// First and most recent qualifying samples for the next slot.
    healthy: Option<(Instant, Instant)>,
}

impl Admission {
    const INTERVAL: Duration = Duration::from_secs(2);
    /// Waiting workers look again every 100 ms ([`LOOK`]). Don't count a queue lull or a long stall between two
    /// good samples as memory that stayed free.
    const MAX_GAP: Duration = Duration::from_millis(500);

    fn new(fit: Fit, ceiling: usize) -> Self {
        let slots = fit_to_free_ram(ceiling, fit.avail_phys);
        Self { baseline: slots, slots, ceiling, generation: fit.generation, rested: false, healthy: None }
    }

    /// Returns what an increase is due to, of `slots` or of the [`BulkLimit`] updated with the same sample.
    fn observe(&mut self, sample: Option<headroom::Sample>, now: Instant) -> Cause {
        let Some((commit, phys, generation)) = sample else {
            self.healthy = None;
            return Cause::SustainedHeadroom;
        };
        let bytes = commit.min(phys);
        let trimmed = std::mem::replace(&mut self.generation, generation) != generation;
        let rested = std::mem::take(&mut self.rested);
        // Whatever this loading starts with counts, also if it is less: nobody
        // works yet, so nothing is missing from this headroom.
        if rested {
            self.baseline = fit_to_free_ram(self.ceiling, Some(bytes));
            self.slots = self.baseline;
            self.healthy = None;
            return Cause::Fitted;
        }
        let cause = if trimmed { Cause::TrimFinished } else { Cause::SustainedHeadroom };
        // Drop earned additions in the pressure band. BulkLimit still cuts
        // the fitted pool to two or one immediately.
        if bytes < RESUME_BYTES {
            self.slots = self.baseline;
            self.healthy = None;
            return cause;
        }
        // A trim explains the memory at once. Only ever up: what the
        // admitted workers already use is missing from this headroom.
        if trimmed {
            self.slots = self.slots.max(fit_to_free_ram(self.ceiling, Some(bytes)));
            self.healthy = None;
            return cause;
        }
        if self.slots >= self.ceiling || bytes < (self.slots + 1) as u64 * PHYS_PER_WORKER {
            self.healthy = None;
            return cause;
        }
        let since = match self.healthy {
            Some((since, last)) if now.duration_since(last) <= Self::MAX_GAP => since,
            _ => now,
        };
        self.healthy = Some((since, now));
        if now.duration_since(since) >= Self::INTERVAL {
            self.slots += 1;
            self.healthy = None;
        }
        cause
    }
}

/// Two workers alone still exhausted physical memory elsewhere: with little left, new starts are limited without
/// stopping what is already being made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BulkLimit {
    Full,
    Low,
    Critical,
}

impl BulkLimit {
    fn update(self, headroom: Option<u64>) -> Self {
        match headroom {
            Some(n) if n < CRITICAL_BYTES || (self == Self::Critical && n < COMMIT_LOW_BYTES) => Self::Critical,
            Some(n) if n < COMMIT_LOW_BYTES || (self != Self::Full && n < RESUME_BYTES) => Self::Low,
            _ => Self::Full,
        }
    }

    fn slots(self, max_threads: usize) -> usize {
        let max = max_threads.max(1);
        match self {
            Self::Full => max,
            Self::Low => max.min(THROTTLED_WORKERS),
            Self::Critical => 1,
        }
    }
}

/// How often a worker the memory holds back looks again.
pub(super) const LOOK: Duration = Duration::from_millis(100);

/// The number of workers of a pool that changed, with what it is of and why, and the memory then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Change {
    pub(super) workers: usize,
    pub(super) of: usize,
    pub(super) cause: Cause,
    pub(super) commit_mb: Option<u64>,
    pub(super) phys_mb: Option<u64>,
}

/// The memory's say over one pool of workers.
pub(super) struct Gate {
    limit: BulkLimit,
    /// `None` where the number of workers was asked for (then only [`BulkLimit`] counts), or before they started.
    admission: Option<Admission>,
}

impl Gate {
    pub(super) const fn new() -> Gate {
        Gate { limit: BulkLimit::Full, admission: None }
    }

    /// `started` threads exist. `fit` is the memory they start with, or `None` if memory is not to decide how many
    /// of them are admitted. Returns how many are.
    pub(super) fn opened(&mut self, fit: Option<Fit>, started: usize) -> usize {
        self.admission = fit.filter(|_| started != 0).map(|fit| Admission::new(fit, started));
        self.admitted(started)
    }

    fn admitted(&self, workers: usize) -> usize {
        self.admission.as_ref().map_or(workers, |a| a.slots)
    }

    /// A loading ended. What it found free says nothing about the memory there is at the next one.
    pub(super) fn rest(&mut self) {
        self.limit = BulkLimit::Full;
        if let Some(admission) = &mut self.admission {
            admission.rested = true;
            admission.healthy = None;
        }
    }

    /// Fits the admitted workers to `sample`. Returns their new number and why, if it changed (only with an
    /// [`Admission`]).
    fn refit(&mut self, sample: Option<headroom::Sample>, now: Instant) -> Option<(usize, Cause)> {
        let headroom = sample.map(|(commit, phys, _)| commit.min(phys));
        let before = self.limit;
        self.limit = before.update(headroom);
        let admission = self.admission.as_mut()?;
        let was = before.slots(admission.slots);
        let raised = admission.observe(sample, now);
        let slots = self.limit.slots(admission.slots);
        (slots != was).then_some((slots, if slots < was { Cause::LowHeadroom } else { raised }))
    }

    /// Whether worker `worker` begins no other pipeline now, asked right before it takes one, and the number that
    /// may where it changed. Never the first worker: it always goes on.
    pub(super) fn holds(
        &mut self,
        worker: usize,
        sample: impl FnOnce() -> Option<headroom::Sample>,
        now: Instant,
    ) -> (bool, Option<Change>) {
        if worker == 0 {
            return (false, None);
        }
        let available = sample();
        let change = self.refit(available, now).map(|(workers, cause)| Change {
            workers,
            of: self.admission.as_ref().map_or(workers, |a| a.ceiling),
            cause,
            commit_mb: available.map(|s| s.0 >> 20),
            phys_mb: available.map(|s| s.1 >> 20),
        });
        (worker >= self.limit.slots(self.admitted(usize::MAX)), change)
    }
}

/// The memory's say over the title's workers ([`Gate`]), for as long as the first of them is there: the one that always
/// goes on. Without it the others could all wait, with pipelines queued that nobody makes.
pub(super) struct Pool {
    /// `None` until the workers are started, with `LEONIDA_PIPELINE_RECOVERY=0`, and without the first worker.
    gate: Option<Gate>,
    /// It left ([`Pool::first_leaves`]), maybe before the others were started.
    first_left: bool,
}

impl Pool {
    pub(super) const fn new() -> Pool {
        Pool { gate: None, first_left: false }
    }

    /// The workers are started, `started` of them, the first among them or not (`first`). `fit`: as [`Gate::opened`]'s.
    /// Returns how many may work at first; none is ever held back (`None`) where the first is not there.
    pub(super) fn opens(&mut self, fit: Option<Fit>, started: usize, first: bool) -> Option<usize> {
        if !first || self.first_left {
            self.gate = None;
            return None;
        }
        let mut gate = Gate::new();
        let working = gate.opened(fit, started);
        self.gate = Some(gate);
        Some(working)
    }

    /// The first worker left: the others are held back no more.
    pub(super) fn first_leaves(&mut self) {
        self.first_left = true;
        self.gate = None;
    }

    /// [`Gate::holds`]; never without the first worker.
    pub(super) fn holds(
        &mut self,
        worker: usize,
        sample: impl FnOnce() -> Option<headroom::Sample>,
        now: Instant,
    ) -> (bool, Option<Change>) {
        self.gate.as_mut().map_or((false, None), |gate| gate.holds(worker, sample, now))
    }

    /// [`Gate::rest`].
    pub(super) fn rest(&mut self) {
        if let Some(gate) = &mut self.gate {
            gate.rest();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn fit(bytes: u64) -> Fit {
        Fit { avail_phys: Some(bytes), generation: 0 }
    }

    /// An admission that starts with `slots` of `ceiling` workers.
    fn admission(slots: usize, ceiling: usize) -> Admission {
        Admission::new(fit(slots as u64 * PHYS_PER_WORKER), ceiling)
    }

    fn slots(gate: &Gate) -> usize {
        gate.admission.as_ref().unwrap().slots
    }

    /// Whether worker `worker` is held with `(commit, physical)` free.
    fn held(gate: &mut Gate, worker: usize, free: (u64, u64)) -> bool {
        gate.holds(worker, || Some((free.0, free.1, 0)), Instant::now()).0
    }

    #[test]
    fn worker_counts_fit_the_free_ram_at_the_start() {
        // Plenty free (or not known): as by CPU and installed RAM.
        assert_eq!(fit_to_free_ram(8, None), 8);
        assert_eq!(fit_to_free_ram(8, Some(20 * GIB)), 8);
        assert_eq!(fit_to_free_ram(16, Some(48 * GIB)), 16);
        assert_eq!(fit_to_free_ram(8, Some(12 * GIB)), 8);
        // Less: one worker per 1.5 GiB free.
        assert_eq!(fit_to_free_ram(8, Some(9 * GIB)), 6);
        assert_eq!(fit_to_free_ram(16, Some(16 * GIB)), 10);
        assert_eq!(fit_to_free_ram(8, Some(6 * GIB - 1)), 3);
        // Never under two, nor over what was given.
        assert_eq!(fit_to_free_ram(8, Some(GIB)), 2);
        assert_eq!(fit_to_free_ram(8, Some(0)), 2);
        assert_eq!(fit_to_free_ram(2, Some(0)), 2);
        assert_eq!(fit_to_free_ram(1, Some(0)), 1);
        for avail in [0, 382 << 20, 5 * GIB, 100 * GIB] {
            let mut gate = Gate::new();
            assert_eq!(gate.opened(Some(fit(avail)), 12), fit_to_free_ram(12, Some(avail)));
            assert_eq!(gate.admission.as_ref().unwrap().ceiling, 12, "every thread is there");
        }
    }

    #[test]
    fn a_count_asked_for_is_only_limited_by_a_shortage() {
        let mut gate = Gate::new();
        assert_eq!(gate.opened(None, 12), 12);
        assert!(gate.admission.is_none());
        assert!(!held(&mut gate, 11, (COMMIT_LOW_BYTES, COMMIT_LOW_BYTES)));
        assert!(held(&mut gate, 2, (GIB, GIB)));
        assert!(!held(&mut gate, 11, (RESUME_BYTES, RESUME_BYTES)));
    }

    #[test]
    fn a_finished_trim_readmits_the_pool_at_once() {
        // Seen elsewhere: the driver's 32 GB cache left 382 MB, and its trim
        // returned 11 GB 5.4 s later; the pool stayed at two workers.
        const COMMIT: u64 = 58161 << 20;
        let mut gate = Gate::new();
        assert_eq!(gate.opened(Some(fit(382 << 20)), 8), 2);
        let t0 = Instant::now();
        assert_eq!(gate.refit(Some((COMMIT, 382 << 20, 0)), t0), Some((1, Cause::LowHeadroom)));
        assert_eq!(gate.limit, BulkLimit::Critical);
        assert_eq!(gate.refit(Some((COMMIT, 400 << 20, 0)), t0 + Duration::from_secs(3)), None);

        let trimmed = t0 + Duration::from_millis(5400);
        let free = Some((COMMIT, 11348 << 20, 1));
        assert_eq!(gate.refit(free, trimmed), Some((7, Cause::TrimFinished)));
        for worker in 0..8 {
            assert_eq!(gate.holds(worker, || free, trimmed), (worker == 7, None));
        }
        // More free memory, announced or not, never passes the threads started.
        assert_eq!(gate.refit(Some((COMMIT, 30 * GIB, 2)), trimmed), Some((8, Cause::TrimFinished)));
        assert_eq!(gate.refit(Some((COMMIT, 60 * GIB, 3)), trimmed), None);
        assert_eq!(slots(&gate), 8);
    }

    #[test]
    fn a_trim_never_raises_the_pool_under_real_pressure_nor_lowers_it() {
        // Not enough came back: the throttle stays, on a 16 GB PC as well.
        let start = Instant::now();
        let mut gate = Gate::new();
        gate.opened(Some(fit(GIB)), 4);
        for (generation, free) in [(1, CRITICAL_BYTES - 1), (2, COMMIT_LOW_BYTES), (3, RESUME_BYTES - 1)] {
            gate.refit(Some((16 * GIB, free, generation)), start);
            assert!(gate.limit.slots(slots(&gate)) <= THROTTLED_WORKERS);
        }
        // Commit counts as much as RAM.
        gate.refit(Some((RESUME_BYTES - 1, 12 * GIB, 4)), start);
        assert_eq!(slots(&gate), 2);
        // Eight busy workers hold most of the RAM themselves. A trim that
        // ends then must not fit the pool to the rest.
        let mut full = admission(8, 8);
        assert_eq!(full.observe(Some((60 * GIB, 4 * GIB, 1)), start), Cause::TrimFinished);
        assert_eq!(full.slots, 8);
    }

    #[test]
    fn startup_recovery_requires_a_full_interval_for_each_slot() {
        let mut recovery = admission(3, 5);
        let start = Instant::now();
        let tick = Duration::from_millis(250);
        let free = |bytes| Some((bytes, bytes, 0));
        for i in 0..=8 {
            assert_eq!(recovery.observe(free(4 * PHYS_PER_WORKER), start + tick * i), Cause::SustainedHeadroom);
            assert_eq!(recovery.slots, if i < 8 { 3 } else { 4 });
        }
        // Concurrent admissions at the same instant cannot spend that
        // interval twice. A partial pool must stop at its actual size.
        for i in 8..=24 {
            recovery.observe(free(14 * GIB), start + tick * i);
            assert_eq!(recovery.slots, if i < 16 { 4 } else { 5 });
        }
        recovery.observe(free(RESUME_BYTES - 1), start + tick * 25);
        assert_eq!(recovery.slots, 3);
    }

    #[test]
    fn startup_recovery_restarts_after_shortfall_missing_sample_or_gap() {
        let start = Instant::now();
        let tick = Duration::from_millis(250);
        let needed = 5 * PHYS_PER_WORKER;
        let free = |bytes| Some((bytes, bytes, 0));
        for interruption in [free(needed - 1), None, free(CRITICAL_BYTES - 1)] {
            let mut recovery = admission(4, 8);
            for i in 0..8 {
                recovery.observe(free(needed), start + tick * i);
            }
            recovery.observe(interruption, start + tick * 8);
            for i in 9..17 {
                recovery.observe(free(needed), start + tick * i);
                assert_eq!(recovery.slots, 4);
            }
            recovery.observe(free(needed), start + tick * 20);
            assert_eq!(recovery.slots, 4);
        }
    }

    #[test]
    fn the_next_loading_is_fitted_to_its_own_memory() {
        let start = Instant::now();
        for (free, slots) in [(10 * GIB, 6), (4 * GIB, 2), (RESUME_BYTES - 1, 2), (40 * GIB, 8)] {
            let mut gate = Gate::new();
            gate.opened(Some(fit(3 * PHYS_PER_WORKER)), 8);
            gate.admission.as_mut().unwrap().slots = 5; // Two regained.
            gate.rest();
            // An unknown headroom is no fit. The next sample is.
            assert_eq!(gate.refit(None, start), None);
            let cause = if slots < 5 { Cause::LowHeadroom } else { Cause::Fitted };
            assert_eq!(gate.refit(Some((free, free, 0)), start), Some((slots, cause)));
            let admission = gate.admission.as_ref().unwrap();
            assert_eq!((admission.slots, admission.baseline), (slots, slots));
        }
    }

    #[test]
    fn a_later_loading_does_not_inherit_the_workers_of_the_start() {
        // A 16 GB PC: all four workers fit at the start. The title then uses
        // the RAM and leaves 2.5 GiB, above the throttle but for one worker.
        let start = Instant::now();
        let mut gate = Gate::new();
        assert_eq!(gate.opened(Some(fit(8 * GIB)), 4), 4);
        gate.rest();
        let free = 5 * GIB / 2;
        for worker in 0..4 {
            assert_eq!(held(&mut gate, worker, (20 * GIB, free)), worker >= THROTTLED_WORKERS);
        }
        assert_eq!(gate.limit, BulkLimit::Full);
        // Nor does the pool fall back to the old fit when memory moves.
        for bytes in [RESUME_BYTES, RESUME_BYTES - 1, GIB, RESUME_BYTES] {
            gate.refit(Some((20 * GIB, bytes, 0)), start);
            assert!(slots(&gate) <= THROTTLED_WORKERS);
        }
    }

    #[test]
    fn a_partial_or_failed_spawn_is_admitted_up_to_its_real_size() {
        let mut gate = Gate::new();
        gate.opened(Some(fit(20 * GIB)), 0);
        assert!(gate.admission.is_none());
        gate.opened(Some(fit(0)), 5);
        let start = Instant::now();
        assert_eq!(gate.refit(Some((60 * GIB, 60 * GIB, 1)), start), Some((5, Cause::TrimFinished)));
        assert_eq!(slots(&gate), 5);
    }

    #[test]
    fn the_first_worker_is_never_held_nor_asks_and_the_others_are_as_memory_falls() {
        let mut gate = Gate::new();
        gate.opened(Some(fit(3 * PHYS_PER_WORKER)), 8);
        let needed = 4 * PHYS_PER_WORKER;
        for sample in [(needed - 1, needed), (needed, needed - 1)] {
            assert!(held(&mut gate, 3, sample));
            assert!(gate.admission.as_ref().unwrap().healthy.is_none());
        }
        assert!(!held(&mut gate, 2, (needed, needed)));
        assert!(gate.admission.as_ref().unwrap().healthy.is_some());
        assert!(held(&mut gate, 2, (GIB, needed)));
        assert!(!held(&mut gate, 1, (GIB, needed)), "two go on");
        assert!(held(&mut gate, 1, (needed, GIB - 1)), "one goes on");
        assert_eq!(gate.holds(0, || panic!("the first worker must go on"), Instant::now()), (false, None));
        gate.rest();
        assert_eq!(gate.limit, BulkLimit::Full);
    }

    #[test]
    fn without_the_first_worker_none_of_the_others_is_ever_held() {
        let short = || Some((GIB - 1, GIB - 1, 0));
        let now = Instant::now();
        // It did not start, the others did: under 1 GiB free each goes on.
        let mut pool = Pool::new();
        assert_eq!(pool.opens(Some(fit(GIB)), 3, false), None);
        for worker in 1..4 {
            assert_eq!(pool.holds(worker, short, now), (false, None), "{worker}");
        }
        // There, it goes on alone.
        let mut pool = Pool::new();
        assert_eq!(pool.opens(Some(fit(GIB)), 4, true), Some(2));
        let held = |pool: &mut Pool| [0, 1, 2, 3].map(|worker| pool.holds(worker, short, now).0);
        assert_eq!(held(&mut pool), [false, true, true, true]);
        pool.rest();
        assert_eq!(held(&mut pool), [false, true, true, true]);
        // It leaves: the others make the rest.
        pool.first_leaves();
        assert_eq!(held(&mut pool), [false; 4]);
        // It left before all of them were started.
        let mut pool = Pool::new();
        pool.first_leaves();
        assert_eq!(pool.opens(Some(fit(GIB)), 4, true), None);
        assert_eq!(held(&mut pool), [false; 4]);
        // Not started yet: nothing is held either.
        assert_eq!(held(&mut Pool::new()), [false; 4]);
    }

    #[test]
    fn a_shortage_ends_only_with_three_gibibytes_free() {
        let mut limit = BulkLimit::Full;
        for (free, slots) in [
            (COMMIT_LOW_BYTES, 8),
            (COMMIT_LOW_BYTES - 1, 2),
            (COMMIT_LOW_BYTES, 2),
            (CRITICAL_BYTES - 1, 1),
            (CRITICAL_BYTES, 1),
            (COMMIT_LOW_BYTES - 1, 1),
            (COMMIT_LOW_BYTES, 2),
            (RESUME_BYTES - 1, 2),
            (RESUME_BYTES, 8),
        ] {
            limit = limit.update(Some(free));
            assert_eq!(limit.slots(8), slots, "{free}");
        }
        assert_eq!(BulkLimit::Critical.update(None), BulkLimit::Full);
        assert_eq!(BulkLimit::Critical.slots(0), 1);
    }
}
