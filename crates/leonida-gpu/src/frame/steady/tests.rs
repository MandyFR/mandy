use super::*;
use crate::frame::{Clock, SIXTIETH, restart};

const VBLANK: u32 = 1;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn us(n: u64) -> Duration {
    Duration::from_micros(n)
}

fn interval_of(fps: u64) -> Duration {
    whole_us(Duration::from_nanos(1_000_000_000 / fps))
}

/// Completes a flip at its planned end, without the clocks of the process.
fn flip(timer: &mut Timer, now: Instant, last: u64, limit: Duration) -> Plan {
    flip_with_generation(timer, now, last, limit, false)
}

fn flip_with_generation(
    timer: &mut Timer,
    now: Instant,
    last: u64,
    limit: Duration,
    generating: bool,
) -> Plan {
    let interval = timer.interval;
    let c = &mut timer.clocks[FLIP as usize];
    let start = c.start;
    let mut p = c.plan_with_rebase(now, interval, last, limit);
    let pacer = timer.flip_pacer(FLIP, &p, generating);
    let interval_us = timer.interval_us();
    if let Some(mut sample) = p.sample(pacer.as_deref(), now, interval_us, limit) {
        let release = start + p.target;
        assert_eq!(release, now + p.planned);
        assert!(release <= now + limit);
        sample.released(release);
    }
    timer.clocks[FLIP as usize].finish_hold(&p, now);
    p
}

#[test]
fn an_interval_is_the_nearest_microseconds() {
    for (fps, want) in [(30, 33_333), (40, 25_000), (60, 16_667), (120, 8_333), (240, 4_167)] {
        assert_eq!(interval_of(fps), us(want));
    }
    assert_eq!(whole_us(SIXTIETH), SIXTIETH);
}

#[test]
fn only_successful_blocking_flips_sample_the_pacer() {
    let mut timer = Timer::new(Instant::now(), ms(10), 0);
    for (kind, elapsed, last, limit) in [
        (ORIGIN, 1, 0, 10),
        (VBLANK, 19, 0, 10),
        (3, 19, 0, 10),  // shares the flip's clock
        (FLIP, 19, 0, 0), // a poll
        (FLIP, 19, 0, 1), // successful short poll
        (FLIP, 1, 2, 10), // blocking time-out
    ] {
        let p = plan(ms(elapsed), timer.interval, 0, last, ms(limit)).unwrap();
        assert!(timer.flip_pacer(kind, &p, false).is_none());
        assert!(timer.pacer.is_none());
    }
    for t in [1, 19] {
        let p = plan(ms(t), timer.interval, 0, 0, ms(10)).unwrap();
        assert!(timer.flip_pacer(FLIP, &p, false).is_some());
    }
}

/// Off drops the history even when a caller still owns the flip before.
#[test]
fn a_new_timer_starts_unheld_and_a_wait_in_flight_disturbs_nothing() {
    let mut now = Instant::now();
    let mut timer = Timer::new(now, SIXTIETH, 0);
    let mut last = 0;
    let mut frames = |timer: &mut Timer, count| {
        let mut wait = Duration::ZERO;
        for _ in 0..count {
            now += ms(31);
            let p = flip(timer, now, last, ms(50));
            last = p.tick;
            wait = p.planned;
            now += wait;
        }
        wait
    };
    assert_eq!(frames(&mut timer, 20), Duration::ZERO);
    assert_eq!(frames(&mut timer, 20), us(930));
    let old = timer.pacer.clone().unwrap();
    let mut old_sample = old.lock().unwrap();
    // A second caller cannot disturb the sample in flight, nor wait for its
    // lock. The clock still serves the event.
    assert_eq!(frames(&mut timer, 1), Duration::ZERO);
    let flips = timer.clocks[FLIP as usize];
    timer = Timer::new(flips.start, SIXTIETH, flips.first);
    assert_eq!(frames(&mut timer, 20), Duration::ZERO);
    assert!(!Arc::ptr_eq(&old, timer.pacer.as_ref().unwrap()));
    old_sample.released(timer.clocks[FLIP as usize].start);
    assert_eq!(frames(&mut timer, 20), us(930));
}

#[test]
fn generation_suspends_only_adaptive_holds_and_restarts_learning() {
    let mut now = Instant::now();
    let mut timer = Timer::new(now, SIXTIETH, 0);
    let mut last = 0;
    let mut step = |timer: &mut Timer, gap, generating| {
        now += ms(gap);
        let p = flip_with_generation(timer, now, last, ms(60), generating);
        last = p.tick;
        now += p.planned;
        p
    };
    for _ in 0..40 {
        step(&mut timer, 31, false);
    }
    assert!(!step(&mut timer, 31, false).extra.is_zero());
    let old = timer.pacer.clone().unwrap();
    assert_eq!(step(&mut timer, 31, true).planned, Duration::ZERO);
    assert!(timer.pacer.is_none());
    let native = step(&mut timer, 2, true);
    assert!(native.planned > Duration::ZERO && native.extra.is_zero());
    for _ in 0..30 {
        assert!(step(&mut timer, 20, false).extra.is_zero());
    }
    assert!(!Arc::ptr_eq(&old, timer.pacer.as_ref().unwrap()));
    for _ in 0..5 {
        step(&mut timer, 20, false);
    }
    assert_eq!(step(&mut timer, 20, false).extra, us(600));
}

/// A clock of the process's kind, with a steady timer.
fn clock_with(start: Instant, interval: Duration, first: u64) -> Clock {
    Clock {
        start,
        interval,
        first,
        steady: Some(Timer::new(start, interval, first)),
    }
}

#[test]
fn only_an_effective_cap_change_discards_the_flip_history() {
    let start = Instant::now();
    let mut clock = clock_with(start, SIXTIETH, 0);
    let mut now = start;
    let mut tick = 0;
    for _ in 0..40 {
        now += ms(31);
        let p = flip(clock.steady.as_mut().unwrap(), now, tick, SIXTIETH);
        tick = p.tick;
        now += p.planned;
    }
    let old = clock.steady.as_ref().unwrap().pacer.clone().unwrap();
    let mut pending = old.lock().unwrap();
    assert!(pending.arrived(now + SIXTIETH, 16_667).unwrap() > Duration::ZERO);
    // The same again, from the title or as the cap's exact length: kept, with
    // its clocks where they were.
    let phase = clock.steady.as_ref().unwrap().clocks[FLIP as usize];
    for same in [SIXTIETH, Duration::from_nanos(16_666_666)] {
        restart(&mut clock, same);
        let timer = clock.steady.as_ref().unwrap();
        assert!(Arc::ptr_eq(&old, timer.pacer.as_ref().unwrap()));
        let c = timer.clocks[FLIP as usize];
        assert_eq!((c.start, c.first), (phase.start, phase.first));
    }
    for cap in [us(33_333), SIXTIETH, ms(25)] {
        restart(&mut clock, cap);
        assert!(clock.steady.is_none(), "{cap:?}");
        clock.steady = Some(Timer::new(clock.start, clock.interval, clock.first));
    }
}

#[test]
fn in_flight_flip_cannot_publish_across_a_cap_restart() {
    // (The vblank's place of the process's last ticks: no other test's.)
    let index = VBLANK as usize;
    let start = Instant::now();
    let mut clock = clock_with(start, SIXTIETH, 0);
    let timer = clock.steady.as_mut().unwrap();
    let generation = timer.generation;
    let now = start + ms(91);
    let mut pending = timer.clocks[index].plan_with_rebase(now, SIXTIETH, 0, ms(20));
    pending.hold(ms(5), ms(20));
    assert_eq!(pending.tick, 5);
    restart(&mut clock, ms(10));
    assert!(clock.steady.is_none());
    let before = LAST[index].load(Ordering::Relaxed);
    complete(clock.steady.as_mut(), index, generation, &pending, now);
    let timer = clock
        .steady
        .get_or_insert_with(|| Timer::new(clock.start, clock.interval, before));
    let current = timer.generation;
    assert_ne!(current, generation);
    let arrival = timer.clocks[index].start + ms(1);
    let next = timer.clocks[index].plan_with_rebase(arrival, ms(10), before, ms(10));
    pending.tick = before + 5;
    complete(clock.steady.as_mut(), index, generation, &pending, now);
    assert_eq!(LAST[index].load(Ordering::Relaxed), before);
    complete(clock.steady.as_mut(), index, current, &next, arrival);
    assert_eq!(LAST[index].load(Ordering::Relaxed), before + 1);
}

#[test]
fn a_hold_respects_the_original_timeout_tick_and_rebase() {
    let start = Instant::now();
    let mut timer = Timer::new(start, ms(10), 0);
    let c = &mut timer.clocks[FLIP as usize];
    let now = start + ms(29);
    let mut p = c.plan_with_rebase(now, ms(10), 0, ms(12));
    assert_eq!(p.planned, Duration::ZERO);
    p.hold(ms(40), ms(12));
    assert_eq!((p.tick, p.hr, p.planned, start + p.target), (2, S_OK, ms(12), now + ms(12)));
    let release = now + p.planned;
    c.finish_hold(&p, now);
    assert_eq!((c.first, c.start), (2, release));
    let next = c.plan_with_rebase(release + ms(2), ms(10), p.tick, ms(10));
    assert_eq!((next.tick, next.planned, c.start + next.target), (3, ms(8), release + ms(10)));
    // A caller preempted between planning and sleeping has only three
    // milliseconds left, including the spin tail.
    let time = Cell::new(now + ms(9));
    let read = || {
        let t = time.get();
        time.set(t + us(1));
        t
    };
    let actual = wait_with_timer(start + p.target, WaitMode::Precise, read, |d| time.set(time.get() + d), |_| false);
    assert_eq!(actual, (ms(3), Duration::ZERO));
    let mut p = plan(ms(1), ms(10), 0, 0, ms(10)).unwrap();
    p.hold(ms(2), ms(10)); // never shorten the title's own wait
    assert_eq!((p.planned, p.target), (ms(9), ms(10)));
}

#[test]
fn a_hold_adds_to_the_part_of_the_wait_that_is_the_clocks() {
    // A fast producer reaches the blocking flip 3 ms before a tick. A longer
    // hold does not erase that part of the wait.
    let mut p = plan(us(5_333), us(8_333), 0, 0, us(30_000)).unwrap();
    p.hold(us(20_000), us(30_000));
    assert_eq!((p.planned, p.extra), (us(20_000), us(17_000)));
    for (blocked, late, native) in [(20_500, 500, 3_000), (19_400, 400, 2_000), (16_000, 0, 0)] {
        assert_eq!(p.cap_wait(us(blocked), us(late)), us(native));
    }
}

#[test]
fn a_hold_does_not_count_as_a_wait_for_the_cap() {
    let mut missed = plan(ms(29), ms(10), 0, 0, ms(12)).unwrap();
    assert_eq!((missed.hr, missed.planned), (S_OK, Duration::ZERO));
    missed.hold(ms(4), ms(12));
    assert_eq!(missed.planned, ms(4));
    assert_eq!(missed.cap_wait(ms(5), ms(1)), Duration::ZERO);
    let mut early = plan(ms(7), ms(10), 0, 0, ms(12)).unwrap();
    assert_eq!(early.cap_wait(ms(4), ms(1)), ms(4));
    early.hold(ms(8), ms(12));
    // One millisecond of preemption leaves two of the original three.
    assert_eq!(early.cap_wait(ms(8), ms(1)), ms(2));
}

#[test]
fn alternating_producer_times_converge_without_drift() {
    let start = Instant::now();
    let mut timer = Timer::new(start, SIXTIETH, 0);
    let (mut took, mut released, mut last) = (start, start, 0);
    let mut gaps = Vec::new();
    // The next frame is produced while submit processes this one. An
    // 18/36 ms producer averages 27 ms, with 12 ms of submit work.
    for i in 0..2_400 {
        took = released.max(took + ms([18, 36][i % 2]));
        let now = took + ms(12);
        let p = flip(&mut timer, now, last, ms(100));
        assert_eq!(p.hr, S_OK);
        last = p.tick;
        let next = now + p.planned;
        gaps.push((next - released).as_micros() as u32);
        released = next;
    }
    assert_eq!(&gaps[1..5], &[36_000, 18_000, 36_000, 18_000]);
    for window in gaps[300..].chunks_exact(300) {
        let mean = window.iter().sum::<u32>() / window.len() as u32;
        let mut steps: Vec<_> = window.windows(2).map(|w| w[0].abs_diff(w[1])).collect();
        steps.sort_unstable();
        let p95 = steps[steps.len() * 95 / 100];
        assert!((27_000..28_350).contains(&mean), "mean {mean} us");
        assert!(p95 < 4_000, "p95 {p95} us");
        let worst = *steps.last().unwrap();
        assert!(worst < 10_000, "worst step {worst} us");
    }
}

#[test]
fn relative_deadlines_are_bounded() {
    assert_eq!(timer_request(Duration::ZERO), None);
    for (ns, ticks) in [(1, -1), (99, -1), (100, -1), (101, -2), (999_999, -10_000)] {
        assert_eq!(timer_request(Duration::from_nanos(ns)), Some((ticks, 50)));
    }
    assert_eq!(timer_request(us(7_733)), Some((-77_330, 57)));
    assert_eq!(timer_request(ms(u64::from(u32::MAX) - 50)), None);
    assert_eq!(timer_request(Duration::MAX), None);
}

#[test]
fn coarse_release_sleeps_to_the_target_without_spinning_on_an_early_wake() {
    let start = Instant::now();
    let deadline = start + ms(4);
    let early = deadline - us(50);
    for available in [true, false] {
        // (Without a timer the time is read once more before the sleep.)
        let mut times = [start, start, early].into_iter().skip(usize::from(available));
        let sleep = |remaining| assert_eq!(remaining, deadline - start);
        let timer = |wake| {
            assert_eq!(wake, deadline);
            available
        };
        let actual = wait_with_timer(deadline, WaitMode::Coarse, || times.next().unwrap(), sleep, timer);
        assert_eq!(actual, (early - start, Duration::ZERO));
    }
}

#[test]
fn a_waitable_timer_uses_the_original_deadline_and_measures_overshoot() {
    let epoch = Instant::now();
    let deadline = epoch + us(8_333);
    for (jitter, late) in [(0, 0), (300, 0), (600, 0), (850, 250)] {
        let time = Cell::new(epoch);
        let now = || {
            let t = time.get();
            time.set(t + us(1));
            t
        };
        let precise = |wake: Instant| {
            assert_eq!(wake, deadline - TIMER_MARGIN);
            time.set(wake + us(jitter));
            true
        };
        let actual = wait_with_timer(deadline, WaitMode::Precise, now, |_| unreachable!(), precise);
        assert_eq!(actual, (us(8_333 + late), us(late)));
    }
}

#[test]
fn failed_or_unavailable_timer_only_sleeps_for_the_remaining_slack() {
    let epoch = Instant::now();
    let deadline = epoch + us(8_000);
    for (spent, fallback) in [(0, 6_500), (2_000, 4_500), (6_500, 0), (7_900, 0), (8_700, 0)] {
        let time = Cell::new(epoch);
        let now = || {
            let t = time.get();
            if t < deadline {
                time.set(t + us(1));
            }
            t
        };
        let failed = |_: Instant| {
            time.set(epoch + us(spent));
            false
        };
        let mut slept = None;
        let sleep = |d: Duration| {
            slept = Some(d);
            time.set(time.get() + d);
        };
        let actual = wait_with_timer(deadline, WaitMode::Precise, now, sleep, failed);
        assert_eq!(slept, (fallback != 0).then_some(us(fallback)));
        assert_eq!(actual, (us(spent.max(8_000)), us(spent.saturating_sub(8_000))));
    }
}

#[test]
fn short_or_expired_waits_never_open_or_arm_a_timer() {
    let epoch = Instant::now();
    for offset in [0, 1, 600, 900] {
        let mut t = epoch + us(offset);
        let now = || {
            let instant = t;
            t += us(1);
            instant
        };
        let actual =
            wait_with_timer(epoch + TIMER_MARGIN, WaitMode::Precise, now, |_| unreachable!(), |_| unreachable!());
        assert_eq!(
            actual,
            (TIMER_MARGIN.saturating_sub(us(offset)), us(offset).saturating_sub(TIMER_MARGIN))
        );
    }
}

#[test]
fn deadlines_survive_preemption_and_coarse_overshoot() {
    let epoch = Instant::now();
    for (limit, delay, blocked, hr) in [
        (16_000, 0, 8_000, S_OK),
        (16_000, 2_000, 6_000, S_OK),
        (16_000, 6_900, 1_100, S_OK),
        (16_000, 10_000, 0, S_OK),
        (3_000, 1_000, 2_000, TIMEOUT),
        (3_000, 9_000, 0, TIMEOUT),
        (8_000, 0, 8_000, S_OK),
    ] {
        let p = plan(us(8_000), us(16_000), 0, 0, us(limit)).unwrap();
        assert_eq!(p.hr, hr);
        let now = Cell::new(epoch + us(8_000 + delay));
        let read = || {
            let t = now.get();
            now.set(t + us(1));
            t
        };
        let sleep = |d| now.set(now.get() + d);
        let (actual, late) = wait_with_timer(epoch + p.target, WaitMode::Precise, read, sleep, |_| false);
        assert_eq!(actual, us(blocked));
        assert_eq!(late, us(delay).saturating_sub(p.planned));
    }
    let time = Cell::new(epoch);
    let sleep = |d| time.set(epoch + d + us(2_000));
    assert_eq!(
        wait_with_timer(epoch + us(8_000), WaitMode::Precise, || time.get(), sleep, |_| false),
        (us(8_500), us(500))
    );
}

/// The system's timer itself: never early, one to a thread, and the same one
/// again.
#[test]
fn timers_are_reused_but_never_shared_between_callers() {
    let first = thread_timer();
    assert_eq!(first, thread_timer());
    let other = std::thread::spawn(thread_timer).join().unwrap();
    assert!(first == 0 || first != other);
    for _ in 0..3 {
        let deadline = Instant::now() + ms(4);
        wait_for_deadline(deadline, WaitMode::Precise);
        assert!(Instant::now() >= deadline);
    }
}

#[test]
fn polls_time_outs_and_missed_ticks_answer_as_the_one_clock_does() {
    let check = |t, last, limit| {
        let p = plan(ms(t), ms(10), 0, last, ms(limit)).unwrap();
        (p.tick, p.hr, p.poll, p.planned)
    };
    assert_eq!(check(19, 0, 0), (2, TIMEOUT, true, ms(0)));
    assert_eq!(check(19, 0, 1), (1, S_OK, true, ms(0)));
    assert_eq!(check(12, 0, 5), (2, TIMEOUT, true, ms(5)));
    assert_eq!(check(97, 0, 10), (9, S_OK, false, ms(0)));
    assert_eq!(check(1, 2, 10), (3, TIMEOUT, false, ms(10)));
    assert_eq!(check(1, 2, 29), (3, S_OK, false, ms(29)));
    assert!(plan(ms(1), ms(1), u64::MAX, 0, ms(1)).is_none());
    assert!(plan(ms(1), ms(1), 0, u64::MAX, ms(1)).is_none());
}

#[test]
fn missed_blocking_wait_rebases_clock_without_short_catchup_frame() {
    let start = Instant::now();
    let interval = interval_of(30);
    let mut c = EventClock { start, first: 0 };
    let late = start + ms(77);
    let p = c.plan_with_rebase(late, interval, 0, interval);
    assert_eq!((p.tick, p.hr, p.planned), (2, S_OK, Duration::ZERO));
    assert_eq!((c.start, c.first), (late, 2));
    let p = c.plan_with_rebase(late + ms(10), interval, p.tick, interval);
    assert_eq!((p.tick, p.hr, p.planned), (3, S_OK, us(23_333)));
    assert_eq!(c.start + p.target, late + interval);
}

#[test]
fn below_cap_every_late_frame_still_returns_immediately() {
    let start = Instant::now();
    let interval = interval_of(30);
    let mut c = EventClock { start, first: 0 };
    for tick in 1..=100 {
        let now = start + ms(40 * tick);
        let p = c.plan_with_rebase(now, interval, tick - 1, interval);
        assert_eq!((p.tick, p.hr, p.planned), (tick, S_OK, Duration::ZERO));
        assert_eq!((c.start, c.first), (now, tick));
    }
}

#[test]
fn poll_and_timeout_never_rebase_clock() {
    let start = Instant::now();
    let mut c = EventClock { start, first: 5 };
    for (elapsed, last, limit, expected) in [
        (19, 5, 1, (6, S_OK, true, ms(0))),
        (19, 5, 0, (7, TIMEOUT, true, ms(0))),
        (1, 7, 10, (8, TIMEOUT, false, ms(10))),
    ] {
        let p = c.plan_with_rebase(start + ms(elapsed), ms(10), last, ms(limit));
        assert_eq!((p.tick, p.hr, p.poll, p.planned), expected);
        assert_eq!((c.start, c.first), (start, 5));
    }
}

#[test]
fn rebasing_flip_does_not_shift_origin_clock() {
    let start = Instant::now();
    let late = start + ms(20);
    let mut timer = Timer::new(start, SIXTIETH, 0);
    let flip = &mut timer.clocks[FLIP as usize];
    let p = flip.plan_with_rebase(late, SIXTIETH, 0, SIXTIETH);
    assert_eq!((p.tick, flip.start, flip.first), (1, late, 1));
    for kind in [ORIGIN, VBLANK] {
        let other = &mut timer.clocks[kind as usize];
        assert_eq!((other.start, other.first), (start, 0));
        let p = other.plan_with_rebase(late, SIXTIETH, 1, SIXTIETH);
        assert_eq!(other.start + p.target, start + SIXTIETH * 2);
    }
    assert_eq!(timer.clocks[FLIP as usize].start, late);
}

#[test]
fn caps_stay_on_the_original_phase() {
    for fps in [30, 40, 60, 120, 240] {
        let interval = interval_of(fps);
        for i in 0..500 {
            let last = 12 + u64::from(i);
            let p = plan(interval * i + us(300), interval, 12, last, interval).unwrap();
            assert_eq!((p.hr, p.target, p.tick), (S_OK, interval * (i + 1), last + 1));
        }
    }
}

#[test]
fn sleep_spin_split_keeps_zero_overhead_and_caps_spin_tail_at_1500us() {
    for (wait, sleep, spin) in [
        (0, 0, 0),
        (500, 0, 500),
        (1_500, 0, 1_500),
        (1_501, 1, 1_500),
        (16_667, 15_167, 1_500),
    ] {
        assert_eq!(sleep_spin_split(us(wait)), (us(sleep), us(spin)));
    }
}



mod series;

/// This module's clocks and controller, on a time of their own.
struct Ours {
    began: Instant,
    timer: Timer,
    last: [u64; EVENT_KINDS],
}

impl series::Waits for Ours {
    fn cap(&mut self, now: u64, us: u64) {
        let interval = Duration::from_micros(us);
        if self.timer.interval != interval {
            let first = self.last.into_iter().max().unwrap();
            self.timer = Timer::new(self.began + Duration::from_nanos(now), interval, first);
        }
    }

    fn wait(&mut self, kind: u32, now: u64, limit: u64, generating: bool, late: u64) -> series::Answer {
        let now = self.began + Duration::from_nanos(now);
        let limit = Duration::from_nanos(limit);
        let index = (kind as usize).min(EVENT_KINDS - 1);
        let interval = self.timer.interval;
        let mut plan =
            self.timer.clocks[index].plan_with_rebase(now, interval, self.last[index], limit);
        let pacer = self.timer.flip_pacer(kind, &plan, generating);
        let mut sample = plan.sample(pacer.as_deref(), now, self.timer.interval_us(), limit);
        let mut interval_us = 0;
        if plan.hr == S_OK {
            if let Some(sample) = &mut sample {
                sample.released(now + plan.planned + Duration::from_nanos(late));
                interval_us = sample.interval_us();
            }
            self.timer.clocks[index].finish_hold(&plan, now);
            self.last[index] = self.last[index].max(plan.tick);
        }
        series::Answer {
            tick: plan.tick,
            timed_out: plan.hr != S_OK,
            planned: plan.planned.as_nanos() as u64,
            extra: plan.extra.as_nanos() as u64,
            interval_us,
        }
    }
}

/// Every answer over the series is the one the code this was taken from
/// gives: the sum is that code's, run over the same file (`series.rs`). A
/// change of a rule or a constant here changes it.
#[test]
fn every_wait_is_answered_as_the_original_answers_it() {
    let began = Instant::now();
    let mut ours = Ours {
        began,
        timer: Timer::new(began, SIXTIETH, 0),
        last: [0; EVENT_KINDS],
    };
    let sum = series::Sum {
        held: 9_642,
        held_us: 132_735_821,
        digest: 0x3219_75af_be5c_4af5,
    };
    assert_eq!(series::run(&mut ours, 0x2545_f491_4f6c_dd1d, 60), sum);
}

/// While the driver's sleep keeps the cap the flips' ticks come 1/32 sooner, and
/// neither change of that leaves a flip far off. The other events keep theirs.
#[test]
fn flips_come_sooner_while_the_driver_keeps_the_cap() {
    let ms = Duration::from_millis(1);
    let (start, ever) = (Instant::now(), Duration::from_secs(1));
    let mut timer = Timer::new(start, 32 * ms, 0);
    let mut flip = |sooner, last, at| {
        let now = start + at;
        let apart = timer.apart(FLIP, sooner, last, now);
        assert_eq!(timer.apart(ORIGIN, sooner, last, now), 32 * ms);
        let p = timer.clocks[FLIP as usize].plan_with_rebase(now, apart, last, ever);
        (p.tick, p.planned)
    };
    assert_eq!(flip(false, 40, 1290 * ms), (41, 22 * ms));
    assert_eq!(flip(true, 41, 1312 * ms), (42, 31 * ms));
    assert_eq!(flip(true, 42, 1350 * ms), (43, 24 * ms));
    assert_eq!(flip(false, 43, 1374 * ms), (44, 32 * ms));
}
