//! `LEONIDA_FRAME_PACER=steady`: the second pacer, to be compared with
//! [`super::pacer`]'s own on one build. Taken over as it is (whose it is:
//! `docs/credits.md`, GPL-3.0-or-later): the controller ([`control`]), and
//! what the frame clock does around it, which decides when a frame is let go
//! as much as the controller does. While it is on, every frame event is
//! waited for here instead of by [`super::ticked`]:
//!
//! - each event has a clock of its own ([`EventClock`]), and a blocking wait
//!   that missed its tick starts that clock anew: the next tick is a whole
//!   interval away, no short frame follows a late one;
//! - only a blocking flip wait that succeeds feeds the controller, which may
//!   hold it longer ([`Plan::hold`]), never past the title's own time-out.
//!   The flip's clock then goes on from the end of the hold;
//! - a cap change makes the clocks and the controller anew, frame generation
//!   only the controller;
//! - a wait ends by this thread's own high-resolution timer 0.6 ms before the
//!   deadline and a spin over the rest;
//! - where the host itself presents, the flip is let go that much before its
//!   deadline as a frame takes from there to its present, and the rest is
//!   waited for at the present ([`cadence`], `LEONIDA_PRESENT_GATE`);
//! - Reflex: the frame's submission ends before the wait
//!   ([`crate::reflex::submit_end_before_pace`]), so the driver does not take
//!   a hold for the title's work; and of a held wait only the clock's own part
//!   says that a cap limits the frame rate ([`Plan::cap_wait`]).

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use super::{FLIP, LAST, ORIGIN, TIMEOUT, Waited, last, pacer};
use crate::object::{HRESULT, S_OK};

mod cadence;
mod control;
pub(crate) use cadence::{Gate, GateStats, take_gate};

const EVENT_KINDS: usize = LAST.len();
/// The spin at the end of a wait without the timer.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);
/// The spin at the end of a wait with it.
const TIMER_MARGIN: Duration = Duration::from_micros(600);

/// An interval in whole microseconds, to the nearest: 16 667 for 60 a second.
pub(super) fn whole_us(interval: Duration) -> Duration {
    Duration::from_micros(((interval.as_nanos() + 500) / 1000) as u64)
}

#[derive(Clone, Copy)]
struct EventClock {
    start: Instant,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

/// The events' clocks for one interval, and the flip's controller.
pub(super) struct Timer {
    /// Of this timer alone: a wait that outlives it changes nothing.
    generation: u64,
    interval: Duration,
    /// The flips' ticks are 1/32 closer: the driver's sleep keeps the cap ([`crate::reflex::keeps_cap`]).
    sooner: bool,
    clocks: [EventClock; EVENT_KINDS],
    cadence: cadence::Cadence,
    /// A flip still waiting on a timer that is gone can finish without its
    /// release reaching the new controller.
    pacer: Option<Arc<Mutex<control::Pacer>>>,
}

impl Timer {
    /// Ticks from `start` on, `first` handed out by then.
    pub(super) fn new(start: Instant, interval: Duration, first: u64) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        Self {
            generation: MADE.fetch_add(1, Ordering::Relaxed),
            interval: whole_us(interval),
            sooner: false,
            clocks: [EventClock { start, first }; EVENT_KINDS],
            cadence: cadence::Cadence::default(),
            pacer: None,
        }
    }

    #[cfg(test)]
    fn interval_us(&self) -> u32 {
        self.interval.as_micros() as u32
    }

    /// How far the ticks of `kind` are apart. When that changes, its clock goes
    /// on from `now` and the last tick handed out: counted from its start, the
    /// next one would be far off.
    fn apart(&mut self, kind: u32, sooner: bool, last: u64, now: Instant) -> Duration {
        if kind != FLIP {
            return self.interval;
        }
        if self.sooner != sooner {
            self.sooner = sooner;
            self.clocks[FLIP as usize] = EventClock { start: now, first: last };
        }
        if sooner { whole_us(self.interval - self.interval / 32) } else { self.interval }
    }

    /// The controller of this wait, if it has one. Generation owns the
    /// pacing of its presents: the controller goes, on a poll too, without
    /// disturbing a wait in flight or a tick.
    fn flip_pacer(
        &mut self,
        kind: u32,
        plan: &Plan,
        generating: bool,
    ) -> Option<Arc<Mutex<control::Pacer>>> {
        if kind == FLIP && generating {
            self.pacer = None;
            return None;
        }
        if kind != FLIP || plan.poll || plan.hr != S_OK {
            return None;
        }
        Some(Arc::clone(self.pacer.get_or_insert_with(Default::default)))
    }
}

/// What one wait does.
#[derive(Clone, Copy, Debug)]
struct Plan {
    tick: u64,
    /// Its time-out is shorter than the interval.
    poll: bool,
    hr: HRESULT,
    /// Its end, from the clock's start; its length; the part of it that the
    /// controller added.
    target: Duration,
    planned: Duration,
    extra: Duration,
}

impl Plan {
    /// Asks the controller about this flip. It stays locked until the
    /// release is noted; another wait's is not waited for.
    fn sample<'a>(
        &mut self,
        pacer: Option<&'a Mutex<control::Pacer>>,
        now: Instant,
        interval_us: u32,
        limit: Duration,
    ) -> Option<MutexGuard<'a, control::Pacer>> {
        let mut pacer = pacer?.try_lock().ok()?;
        if let Some(hold) = pacer.arrived(now, interval_us) {
            self.hold(hold, limit);
        }
        Some(pacer)
    }

    /// The clock has already chosen the tick, the result and a new start.
    /// This only extends a wait that succeeds, up to the caller's own
    /// deadline. The target stays relative to the start from *before* a new
    /// one.
    fn hold(&mut self, requested: Duration, limit: Duration) {
        let extra = requested.min(limit).saturating_sub(self.planned);
        if let Some(target) = self.target.checked_add(extra) {
            self.target = target;
            self.planned += extra;
            self.extra += extra;
        }
    }

    /// The part of the wait that is the clock's own, of `blocked` in all that
    /// ended `late`. Of a wait made longer it is what went by before the
    /// clock's own deadline: the thread can have come to it late, and a late
    /// end is the hold's.
    fn cap_wait(&self, blocked: Duration, late: Duration) -> Duration {
        if self.extra.is_zero() {
            blocked
        } else {
            blocked.saturating_sub(late).saturating_sub(self.extra)
        }
    }

    /// Tells the diagnostics and Reflex of a wait that `blocked` so long.
    fn report_cap_wait(&self, blocked: Duration, late: Duration) {
        crate::framewaits::slept(blocked.as_micros() as u64);
        crate::reflex_cpu::waited_for_tick(self.cap_wait(blocked, late).as_micros() as u64);
    }
}

fn plan(
    elapsed: Duration,
    interval: Duration,
    first: u64,
    last: u64,
    limit: Duration,
) -> Option<Plan> {
    let period = interval.as_nanos().max(1);
    let after = last.checked_add(1)?;
    let next = first
        .checked_add(u64::try_from(elapsed.as_nanos() / period).ok()?)?
        .checked_add(1)?
        .max(after);
    let at = u128::from(next - first).checked_mul(period)?;
    let remaining = at.saturating_sub(elapsed.as_nanos());
    // A missed tick too requires enough time to reach the next one.
    let (tick, hr, planned) = if next > after && limit.as_nanos() >= remaining {
        (next - 1, S_OK, Duration::ZERO)
    } else if remaining > limit.as_nanos() {
        (next, TIMEOUT, limit)
    } else {
        (next, S_OK, Duration::from_nanos(u64::try_from(remaining).ok()?))
    };
    Some(Plan {
        tick,
        poll: limit < interval,
        hr,
        target: elapsed.checked_add(planned)?,
        planned,
        extra: Duration::ZERO,
    })
}

impl EventClock {
    /// A late frame returns at once, then the next tick is a full interval
    /// away.
    fn plan_with_rebase(
        &mut self,
        now: Instant,
        interval: Duration,
        last: u64,
        limit: Duration,
    ) -> Plan {
        let elapsed = now.saturating_duration_since(self.start);
        let Some(p) = plan(elapsed, interval, self.first, last, limit) else {
            return Plan {
                tick: last,
                poll: limit < interval,
                hr: TIMEOUT,
                target: elapsed,
                planned: Duration::ZERO,
                extra: Duration::ZERO,
            };
        };
        // Only a missed tick succeeds with no wait.
        if !p.poll && p.hr == S_OK && p.planned.is_zero() {
            self.start = now;
            self.first = p.tick;
        }
        p
    }

    /// Moves only this wait's new start to the end of its hold. A concurrent
    /// wait may have given the same event another one already.
    fn finish_hold(&mut self, plan: &Plan, arrival: Instant) {
        if !plan.extra.is_zero()
            && self.first == plan.tick
            && self.start == arrival
            && let Some(release) = arrival.checked_add(plan.extra)
        {
            self.start = release;
        }
    }
}

/// A cap change: no present waits for the flip before it.
pub(super) fn disarm() {
    cadence::GATE_ARMED.store(false, Ordering::Relaxed);
}

/// Whether the host itself presents, which is where a present waits. The
/// layer's own generators pace their pictures and the title's on a path of
/// their own (`crate::dlssfg::present`); Streamline's and Intel's generate at
/// the host's present.
fn direct(generating: bool) -> bool {
    crate::xefg::presents()
        || (crate::dlssfg::running().is_none()
            && (!generating || crate::dlssfg::streamline_count() != 0))
}

/// The wait has ended: its tick is taken, unless a cap change made another
/// timer meanwhile.
fn complete(
    timer: Option<&mut Timer>,
    index: usize,
    generation: u64,
    plan: &Plan,
    arrival: Instant,
) {
    let Some(timer) = timer.filter(|t| t.generation == generation) else {
        return;
    };
    timer.clocks[index].finish_hold(plan, arrival);
    LAST[index].fetch_max(plan.tick, Ordering::Relaxed);
}

/// Frames are generated: the flips are not this pacer's to hold.
pub(super) fn generating() -> bool {
    #[cfg(test)]
    if let Some(said) = GENERATING.get() {
        return said;
    }
    crate::dlssfg::generator_effective() || crate::xefg::presents()
}

#[cfg(test)]
thread_local! {
    /// What [`generating`] says to a test on its own thread, in place of the generators.
    pub(super) static GENERATING: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Waits for the event `kind`, `limit` at most.
pub(super) fn wait(kind: u32, limit: Duration) -> Waited {
    let index = (kind as usize).min(EVENT_KINDS - 1);
    let generating = kind == FLIP && generating();
    let gated = kind == FLIP && cadence::enabled() && direct(generating);
    let (start, interval_us, generation, mut plan, now, controller, reserve) = {
        let mut clock = super::clock();
        let now = Instant::now();
        let previous = last(kind).load(Ordering::Relaxed);
        let clock = super::made(&mut clock);
        let (start, interval, first) = (clock.start, clock.interval, clock.first);
        let timer = clock
            .steady
            .get_or_insert_with(|| Timer::new(start, interval, first));
        let interval = timer.apart(kind, crate::reflex::keeps_cap(), previous, now);
        // A poll belongs to neither stage. Leave the preceding blocking
        // flip's gate intact until the present consumes it.
        let reserve = if kind == FLIP && limit >= interval {
            disarm();
            timer
                .cadence
                .begin(now, interval, gated, crate::dlssfg::streamline_count())
                // While occluded keep the whole wait at the flip. Still
                // timestamp the first accepted entry to restart from it.
                .map(|reserve| {
                    if crate::host::last_present_accepted() { reserve } else { Duration::ZERO }
                })
        } else {
            None
        };
        let events = &mut timer.clocks[index];
        let start = events.start;
        let plan = if reserve.is_some() {
            events.plan_gated(now, interval, previous, limit)
        } else {
            events.plan_with_rebase(now, interval, previous, limit)
        };
        let controller = timer.flip_pacer(kind, &plan, generating);
        let interval_us = interval.as_micros().min(u128::from(u32::MAX)) as u32;
        (start, interval_us, timer.generation, plan, now, controller, reserve)
    };
    let sample = plan.sample(controller.as_deref(), now, interval_us, limit);
    if generating {
        pacer::steady_status(None);
    } else if let Some(sample) = &sample {
        pacer::steady_status(Some(sample.interval_us()));
    }
    let split = cadence::Split::new(start, &plan, reserve);
    let timed = crate::framewaits::call(if plan.poll {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    let (mut blocked, mut late) = (Duration::ZERO, Duration::ZERO);
    if !plan.planned.is_zero() {
        match start.checked_add(plan.target) {
            Some(deadline) => {
                if kind != ORIGIN && !plan.poll {
                    crate::reflex::submit_end_before_pace();
                }
                // Only the final deadline needs a spin tail. A zero reserve (e.g.
                // while occluded) leaves the entire precision wait at the flip.
                (blocked, late) = match &split {
                    Some(s) if s.release_at < deadline => {
                        wait_for_deadline(s.release_at, WaitMode::Coarse)
                    }
                    _ => wait_for_deadline(deadline, WaitMode::Precise),
                };
            }
            None => plan.hr = TIMEOUT,
        }
    }
    if plan.hr == S_OK {
        if split.is_none()
            && let Some(mut sample) = sample
        {
            sample.released(Instant::now());
        }
        let mut clock = super::clock();
        let mut timer = clock.as_mut().and_then(|c| c.steady.as_mut());
        complete(timer.as_deref_mut(), index, generation, &plan, now);
        if let Some(split) = split {
            // Credit only the adaptive portion left in the first wait.
            cadence::arm(timer, split.released(generation, &mut plan));
        }
    }
    plan.report_cap_wait(blocked, late);
    Waited {
        hr: plan.hr,
        tick: plan.tick,
        slept: blocked,
        _timed: timed,
    }
}

/// Splits a wait into the part slept and the tail spun.
fn sleep_spin_split(wait: Duration) -> (Duration, Duration) {
    let spin = wait.min(SPIN_MARGIN);
    (wait - spin, spin)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WaitMode {
    /// By the timer alone.
    Coarse,
    /// To the deadline, with a spin at the end.
    Precise,
}

/// Waits until `deadline` by `timer`, which is given the time to wake at and
/// says whether it did; by `sleep` for what is left where it did not. Returns
/// how long it blocked, and how late it ended.
fn wait_with_timer(
    deadline: Instant,
    mode: WaitMode,
    mut now: impl FnMut() -> Instant,
    sleep: impl FnOnce(Duration),
    timer: impl FnOnce(Instant) -> bool,
) -> (Duration, Duration) {
    let began = now();
    let precise = mode == WaitMode::Precise;
    let margin = if precise { TIMER_MARGIN } else { Duration::ZERO };
    if deadline.saturating_duration_since(began) > margin && !timer(deadline - margin) {
        // Never restart a relative sleep after a failed arm or wait.
        let remaining = deadline.saturating_duration_since(now());
        let coarse = if precise { sleep_spin_split(remaining).0 } else { remaining };
        if !coarse.is_zero() {
            sleep(coarse);
        }
    }
    let mut end = began;
    if end < deadline {
        end = now();
        while precise && end < deadline {
            std::hint::spin_loop();
            end = now();
        }
    }
    (
        end.saturating_duration_since(began),
        end.saturating_duration_since(deadline),
    )
}

fn wait_for_deadline(deadline: Instant, mode: WaitMode) -> (Duration, Duration) {
    wait_with_timer(deadline, mode, Instant::now, std::thread::sleep, sleep_until)
}

/// Relative due time in negative 100 ns units and a finite timeout in ms.
/// Never pass a zero (absolute) due time or INFINITE to the system.
fn timer_request(coarse: Duration) -> Option<(i64, u32)> {
    let ticks = i64::try_from(coarse.as_nanos().div_ceil(100)).ok()?;
    // A hang backstop only. Coalesced kernel ticks can outlast a short guard.
    let timeout = u32::try_from(coarse.as_millis()).ok()?.checked_add(50)?;
    (ticks != 0 && timeout != u32::MAX).then_some((-ticks, timeout))
}

thread_local! {
    /// This thread's timer: none asked for yet (`None`), refused (0) or its
    /// handle. A shared one could reset another thread's wait. Plain data,
    /// since the title's threads must leave without a destructor of ours: the
    /// handle of a thread that ends stays until the process does.
    static TIMER: Cell<Option<usize>> = const { Cell::new(None) };
}

fn thread_timer() -> usize {
    use windows_sys::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SYNCHRONIZATION_SYNCHRONIZE,
        TIMER_MODIFY_STATE,
    };
    if let Some(timer) = TIMER.get() {
        return timer;
    }
    // SAFETY: an unnamed timer with the default security, kept for good.
    let timer = unsafe {
        CreateWaitableTimerExW(
            std::ptr::null(),
            std::ptr::null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
        )
    } as usize;
    TIMER.set(Some(timer));
    timer
}

/// Sleeps until `wake` on this thread's timer; false where it could not.
fn sleep_until(wake: Instant) -> bool {
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObject};
    static SAID: Once = Once::new();
    let timer = thread_timer() as *mut std::ffi::c_void;
    // Creation or preemption can use up the entire coarse wait.
    let coarse = wake.saturating_duration_since(Instant::now());
    if !timer.is_null() && coarse.is_zero() {
        return true;
    }
    let result = match timer_request(coarse) {
        // SAFETY: this thread's own live timer; the time is copied by the
        // call; no callback, no period.
        Some((due, timeout)) if !timer.is_null() => unsafe {
            if SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0) == 0 {
                None
            } else {
                Some(WaitForSingleObject(timer, timeout))
            }
        },
        _ => None,
    };
    if result != Some(WAIT_OBJECT_0) {
        let timed_out = result == Some(WAIT_TIMEOUT);
        SAID.call_once(|| {
            tracing::warn!(timed_out, "frame pacer: no waitable timer here, using the usual sleep");
        });
    }
    result == Some(WAIT_OBJECT_0)
}

#[cfg(test)]
mod tests;
