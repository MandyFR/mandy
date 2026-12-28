//! When the engine's frames begin and its pictures may be shown (`docs/PC_RENDER.md`, "Pace").
//!
//! The engine tells its device how long a frame is to be and then waits for events: the beginning of the next frame, which it only looks at and
//! goes on without, and the turn of the screen's picture, for which it does wait before each present. That holds it to its rate. Here one clock
//! stands for all of them. It ticks once in the length of a frame, counted from its start, so that being late once does not add up; and an event
//! happens once a tick, so no two waits for the same one end on one tick.
//!
//! Frames that take longer than a tick are let go as they come, unevenly. If the player wants it (`frame_pacer`), one that is early waits longer then,
//! by the usual engine's rules ([`crate::classic`], `frame`).
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::classic::frame::steady::{self, Even};

/// What a wait of the engine's is for: that one counts its frames.
const FRAME: u32 = 0;
/// And the one before each present.
const TURN: usize = 2;
/// The engine begins its frame although the wait's time was up.
const BEGINS_ANYWAY: u32 = 2;
/// The shortest frame the engine asks for.
const SIXTIETH: Duration = Duration::from_micros(16_667);
/// Windows wakes a thread somewhat late: the end of a wait is not slept.
const AWAKE: Duration = Duration::from_micros(1500);
/// While more than this is left of a wait, it is looked every so often whether the player is back ([`super::idle`]).
const LONG: Duration = Duration::from_millis(40);
const LOOK: Duration = Duration::from_millis(8);

/// How long a frame is when the engine asks for `asked` and is to make at most `cap` of them a second: what the limit in its settings says, if that
/// is known. What it asks for does not follow that limit: it is whole refreshes of a screen of 60, and the engine asks before it takes over new
/// settings, so for the limit it had before (30 stayed 30 when the player chose 60, and 30 after "unlimited" was not held). For anything else, a
/// film say, it never asked for another length in the logs of 1,488 starts.
fn length(asked: Duration, cap: Option<u32>) -> Duration {
    cap.filter(|&c| c > 0).map_or(asked, |c| Duration::from_secs(1) / c)
}

/// How long a frame is by our clock now, in nanoseconds.
static EVERY: AtomicU64 = AtomicU64::new(SIXTIETH.as_nanos() as u64);

pub(super) fn every() -> Duration {
    Duration::from_nanos(EVERY.load(Relaxed))
}

struct Clock {
    asked: Duration,
    /// The length of a frame now, since when, and the tick that was then.
    every: Duration,
    /// How far its ticks are apart: that, or 1/32 less while the driver's sleep keeps the limit ([`super::reflex::keeps_limit`]).
    ticks: Duration,
    since: Instant,
    first: u64,
    /// The tick the last wait for each event ended on.
    last: [u64; 3],
}

impl Clock {
    /// Frames are `every` long from `now` on; `sooner`: somebody else sees to that, and the clock only holds what comes much too early.
    fn set(&mut self, every: Duration, sooner: bool, now: Instant) {
        self.ticks = if sooner { every - every / 32 } else { every };
        EVERY.store(every.as_nanos() as u64, Relaxed);
        // (Ticks only count up.)
        let first = self.last.into_iter().max().unwrap_or(0);
        (self.every, self.since, self.first) = (every, now, first);
    }

    /// The tick a wait for `event` that begins `now` and lasts `limit` at the most is to end on, and how long that takes. (Longer than `limit`: its
    /// time is up first.)
    fn next(&self, event: usize, limit: Duration, now: Instant) -> (u64, Duration) {
        let (gone, every) = (now.saturating_duration_since(self.since).as_nanos(), self.ticks.as_nanos().max(1));
        let last = self.last[event];
        let tick = (self.first + (gone / every) as u64 + 1).max(last + 1);
        let left = Duration::from_nanos((u128::from(tick - self.first) * every).saturating_sub(gone) as u64);
        // What has happened since the last wait for it ended is not waited for again: a frame that took longer than a tick goes on at once. (Not
        // for a wait that only looks.)
        if limit >= left && tick > last + 1 { (tick - 1, Duration::ZERO) } else { (tick, left) }
    }
}

/// The player wants frames at even intervals where they come slower than the limit.
pub(crate) fn keep_even(on: bool) {
    steady::ask(on);
}

/// What comes of it now, for the menu.
pub(crate) fn even_line() -> String {
    steady::status()
}

/// Whether frames are held for that: not where somebody else sees to their times.
fn evens() -> bool {
    if !steady::on() {
        return false;
    }
    let others = super::generate::makes() || super::refresh::sees_to_it() || super::idle::rests();
    if others {
        steady::stands_aside();
    }
    !others
}

/// See the module.
pub(super) struct Pace {
    clock: Mutex<Clock>,
    /// What holds early frames, while it does.
    even: Mutex<Option<Even>>,
    /// The most frames a second there are to be.
    cap: fn() -> Option<u32>,
    /// Is told that a frame begins, with the length it should have, and says its number.
    begins: fn(Duration) -> u64,
    /// Waits that ended with their event, of them at once, and with their time; microseconds slept.
    counts: [AtomicU64; 4],
}

impl Pace {
    pub(super) fn new(cap: fn() -> Option<u32>, begins: fn(Duration) -> u64) -> Pace {
        let clock = Clock { asked: SIXTIETH, every: SIXTIETH, ticks: SIXTIETH, since: Instant::now(), first: 0, last: [0; 3] };
        Pace { clock: Mutex::new(clock), even: Mutex::default(), cap, begins, counts: Default::default() }
    }

    fn clock(&self) -> std::sync::MutexGuard<'_, Clock> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The engine wants frames of so many microseconds (0: as it likes).
    pub(super) fn set(&self, microseconds: u32) {
        let asked = if microseconds == 0 { SIXTIETH } else { Duration::from_micros(microseconds.into()) };
        let every = length(asked, (self.cap)());
        {
            let mut c = self.clock();
            c.asked = asked;
            c.set(every, super::reflex::keeps_limit(), Instant::now());
        }
        tracing::info!("PC renderer: the engine wants a frame every {microseconds} microseconds; it gets one every {every:?}");
    }

    /// Waits for an event, `milliseconds` at the most. Whether it came, and the number of the frame that begins with it.
    pub(super) fn wait(&self, event: u32, milliseconds: u32, how: u32) -> (bool, Option<u64>) {
        let place = (event as usize).min(2);
        let limit = Duration::from_millis(milliseconds.into());
        let (tick, left, every) = {
            let mut c = self.clock();
            let now = Instant::now();
            // (The player may have changed it.)
            let every = length(c.asked, (self.cap)());
            let sooner = super::reflex::keeps_limit();
            if every != c.every || sooner != (c.ticks != c.every) {
                c.set(every, sooner, now);
            }
            let (tick, left) = c.next(place, limit, now);
            (tick, left, every)
        };
        let came = left <= limit;
        // (A present's turn that comes, waited for longer than a tick.)
        let holds = place == TURN && came && limit >= every;
        let mut even = holds.then(|| self.even.lock().unwrap_or_else(PoisonError::into_inner));
        let hold = even.as_deref_mut().map_or(Duration::ZERO, |even| {
            if evens() {
                return even.get_or_insert_default().arrived(Instant::now(), every);
            }
            *even = None;
            Duration::ZERO
        });
        let slept = left.max(hold).min(limit);
        if holds && !slept.is_zero() && steady::on() {
            super::reflex::submit_ends();
        }
        sleep(slept);
        if let Some(even) = even.as_deref_mut().and_then(Option::as_mut) {
            even.released(Instant::now());
        }
        drop(even);
        if came {
            let mut c = self.clock();
            c.last[place] = c.last[place].max(tick);
        }
        let [with, at_once, without, time] = &self.counts;
        if came { with } else { without }.fetch_add(1, Relaxed);
        at_once.fetch_add((came && left.is_zero()).into(), Relaxed);
        time.fetch_add(slept.as_micros() as u64, Relaxed);
        let begins = event == FRAME && (came || how & BEGINS_ANYWAY != 0);
        (came, begins.then(|| (self.begins)(every)))
    }

    pub(super) fn line(&self) -> String {
        let (asked, every) = {
            let c = self.clock();
            (c.asked, c.every)
        };
        let [with, at_once, without, time] = self.counts.each_ref().map(|c| c.load(Relaxed));
        format!("pace: a frame every {every:?} (the engine asks for {asked:?}); {with} waits for an event, {at_once} of them over at once, {without} that only looked; slept {} ms in all", time / 1000)
    }
}

fn sleep(time: Duration) {
    if time.is_zero() {
        return;
    }
    let until = Instant::now() + time;
    // (A long wait is one while nobody plays, or for a film: whoever touches something then is not kept waiting.)
    while until.saturating_duration_since(Instant::now()) > LONG {
        std::thread::sleep(LOOK);
        if super::idle::stirs() {
            return;
        }
    }
    let time = until.saturating_duration_since(Instant::now());
    if let Some(most) = time.checked_sub(AWAKE) {
        std::thread::sleep(most);
    }
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_frame_is_as_long_as_the_engine_and_the_player_want() {
        let of = |us, cap| length(Duration::from_micros(us), cap).as_micros();
        assert_eq!([None, Some(0), Some(60), Some(240), Some(40), Some(30)].map(|cap| of(16_667, cap)), [16_667, 16_667, 16_666, 4_166, 25_000, 33_333]);
        // Shorter than its shortest is no shorter than the player's.
        assert_eq!((of(8_333, None), of(8_333, Some(60))), (8_333, 16_666));
        // It asks for what the limit before says: 30 and then 60, 40 or none; 20 and then 30; none and then 30.
        assert_eq!([None, Some(60), Some(40), Some(1000), Some(20)].map(|cap| of(33_333, cap)), [33_333, 16_666, 25_000, 1_000, 50_000]);
        assert_eq!((of(50_000, Some(30)), of(16_667, Some(30))), (33_333, 33_333));
    }

    #[test]
    fn an_event_happens_once_a_tick_and_lateness_does_not_add_up() {
        let start = Instant::now();
        let mut c = Clock { asked: SIXTIETH, every: 10 * MS, ticks: 10 * MS, since: start, first: 0, last: [0; 3] };
        let ever = 1000 * MS;
        assert_eq!(c.next(2, ever, start + 3 * MS), (1, 7 * MS));
        c.last[2] = 1;
        // Woken a little early: the next one is a tick later all the same. Another event has its own.
        assert_eq!(c.next(2, ever, start + 9 * MS), (2, 11 * MS));
        assert_eq!(c.next(0, ever, start + 9 * MS), (1, MS));
        // A little late: the wait is shorter by that.
        assert_eq!(c.next(2, ever, start + 12 * MS), (2, 8 * MS));
        // Late by more than a tick: over at once, on the tick that passed; and then in step again.
        assert_eq!(c.next(2, ever, start + 34 * MS), (3, Duration::ZERO));
        c.last[2] = 3;
        assert_eq!(c.next(2, ever, start + 34 * MS), (4, 6 * MS));
        // One that only looks finds nothing unless the tick is that near.
        assert_eq!(c.next(0, Duration::ZERO, start + 34 * MS), (4, 6 * MS));
        // Frames of another length count on from the last tick.
        c.set(20 * MS, false, start + 50 * MS);
        assert_eq!(c.next(2, ever, start + 55 * MS), (4, 15 * MS));
        assert_eq!(c.next(0, ever, start + 55 * MS), (3, Duration::ZERO));
        // The driver's sleep keeps the limit: its ticks come 1/32 sooner, the length a frame should have stays, and back again none is far off.
        c.set(32 * MS, true, start + 100 * MS);
        assert_eq!((c.every, c.ticks), (32 * MS, 31 * MS));
        assert_eq!(c.next(2, ever, start + 101 * MS), (4, 30 * MS));
        c.last[2] = 40;
        c.set(32 * MS, false, start + 1200 * MS);
        assert_eq!(c.next(2, ever, start + 1201 * MS), (41, 31 * MS));
    }

    /// Frames that are ready after 18 and 34 ms in turn, with one of 16 allowed: held, they are shown every 26 or so, and hardly any later in all.
    #[test]
    fn early_frames_are_held_to_even_intervals() {
        let start = Instant::now();
        let mut even = Even::default();
        let (mut now, mut shown) = (start, Vec::new());
        for n in 0..600u32 {
            // (The next frame is made while this one waits: half of it is.)
            let ready = now + if n % 2 == 0 { 18 * MS } else { 34 * MS };
            let held = even.arrived(ready, Duration::from_micros(16_667));
            let made_meanwhile = held / 2;
            now = ready + held;
            even.released(now);
            shown.push(now);
            now -= made_meanwhile;
        }
        let gaps: Vec<_> = shown.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        let uneven = |gaps: &[f64]| gaps.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (gaps.len() - 1) as f64;
        let (first, last) = (uneven(&gaps[..25]), uneven(&gaps[400..]));
        assert!(first > 12.0 && last < first / 2.0, "{first} {last}");
    }

    #[test]
    fn a_frame_is_counted_where_it_begins() {
        static BEGAN: AtomicU64 = AtomicU64::new(0);
        let p = Pace::new(|| Some(200), |every| {
            assert_eq!(every, 5 * MS);
            BEGAN.fetch_add(1, Relaxed) + 1
        });
        p.set(16_667);
        // The engine's loop: it looks whether its frame may begin and begins it, and waits for the turn of the picture.
        let began = Instant::now();
        for n in 1..=10 {
            assert_eq!(p.wait(FRAME, 0, BEGINS_ANYWAY).1, Some(n));
            assert_eq!(p.wait(2, u32::MAX, 0), (true, None));
        }
        let took = began.elapsed();
        assert!(took >= 49 * MS && took < 90 * MS, "{took:?}");
        // One that only looks, and does not begin it.
        assert_eq!(p.wait(FRAME, 0, 0), (false, None));
        assert_eq!(BEGAN.load(Relaxed), 10);
        // And one that waits for it.
        assert_eq!(p.wait(FRAME, u32::MAX, 0), (true, Some(11)));
    }
}
