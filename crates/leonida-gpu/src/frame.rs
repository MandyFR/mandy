//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

mod asked;
mod pacer;
mod steady;
pub(crate) use steady::{Gate, GateStats, take_gate};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// The flip event: the one the title waits for before each present.
const FLIP: u32 = 2;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
pub const SIXTIETH: Duration = Duration::from_micros(16_667);

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
    /// The events' own clocks while the pacer is `steady`, made at its first
    /// wait from this one's phase.
    steady: Option<steady::Timer>,
}

/// The clock, made here where nothing has yet.
fn made(clock: &mut Option<Clock>) -> &mut Clock {
    clock.get_or_insert_with(|| Clock {
        start: Instant::now(),
        interval: current_interval(),
        first: 0,
        steady: None,
    })
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's frame-rate cap as its settings last had it, in frames a
/// second (0: none seen, or no cap), and the interval the title last asked
/// for. Both are read and written only with the clock locked, so that a
/// change of one is never overwritten by what was computed before it.
static CAP: AtomicU32 = AtomicU32::new(0);
static ASKED_NS: AtomicU64 = AtomicU64::new(SIXTIETH.as_nanos() as u64);

/// The highest cap paced by. A larger one (a settings file edited by hand,
/// a corrupt block) would give an interval of nothing and no pacing at all.
pub const MAX_CAP: u32 = 240;

/// The interval to pace by: the cap's where there is one, else `asked`.
/// After a change of the cap in a run, the title goes on asking for the
/// interval it had.
fn paced(asked: Duration, cap: u32) -> Duration {
    match cap {
        0 => asked,
        fps => Duration::from_nanos(1_000_000_000 / u64::from(fps.min(MAX_CAP))),
    }
}

/// What the title asks for, followed while the pacer is `steady` ([`asked`]);
/// locked only with the clock locked.
static FOLLOWED: Mutex<asked::Asked> = Mutex::new(asked::Asked::new());

fn followed() -> std::sync::MutexGuard<'static, asked::Asked> {
    FOLLOWED.lock().unwrap_or_else(|e| e.into_inner())
}

/// `LEONIDA_FRAME_ASKED_INTERVAL`: on with `LEONIDA_FRAME_PACER=steady` unless
/// it says otherwise, and only for that pacer's clock.
fn follows_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| comes_with_steady("LEONIDA_FRAME_ASKED_INTERVAL"))
}

/// Whether `LEONIDA_FRAME_PACER=steady` is asked for, for the whole run.
pub(crate) fn steady_asked() -> bool {
    pacer::steady_asked()
}

/// The start's line of what comes with the steady pacer, where any of it is
/// on; `woken_late`: whether `LEONIDA_PHASES_WAKE_LATE` has its hooks.
pub fn say_steady(woken_late: bool) {
    let parts = [
        follows_asked(),
        crate::reflex::from_origin(),
        crate::reflex_cpu::enabled(),
        woken_late,
    ];
    if let Some(line) = steady_line(steady_asked(), parts) {
        tracing::info!("{line}");
    }
}

fn steady_line(steady: bool, parts: [bool; 4]) -> Option<String> {
    const NAMES: [&str; 4] = [
        "the title's own interval followed (LEONIDA_FRAME_ASKED_INTERVAL)",
        "Reflex's markers from the origin event (LEONIDA_REFLEX_MARKERS=origin)",
        "Reflex paused while the processor limits the frame rate (LEONIDA_REFLEX_CPU_BOUND)",
        "the recording threads woken once their batch is queued (LEONIDA_PHASES_WAKE_LATE)",
    ];
    let named = |on: bool| {
        let names: Vec<_> = NAMES.iter().zip(parts).filter(|p| p.1 == on).map(|p| *p.0).collect();
        if names.is_empty() { "none".to_owned() } else { names.join(", ") }
    };
    (steady || parts.contains(&true)).then(|| {
        format!(
            "frame pacer: LEONIDA_FRAME_PACER {} steady; on with it: {}; off: {}",
            if steady { "is" } else { "is not" },
            named(true),
            named(false),
        )
    })
}

/// Whether the switch `variable` is on: as it says, or, where it says nothing,
/// with `LEONIDA_FRAME_PACER=steady`.
pub fn comes_with_steady(variable: &str) -> bool {
    pacer::comes_along(variable)
}

/// Whether the steady pacer is the one that paces now: `frame_pacer` in F1 turns it off and on while the title runs, and
/// it holds nothing while frames are generated.
pub fn steady_now() -> bool {
    paces_steady(pacer::mode(), steady::generating())
}

fn paces_steady(mode: pacer::Mode, generating: bool) -> bool {
    mode == pacer::Mode::Steady && !generating
}

/// The interval to pace by; the caller holds the clock's lock.
fn current_interval() -> Duration {
    if pacer::mode() == pacer::Mode::Steady
        && follows_asked()
        && let Some(interval) = followed().interval()
    {
        return interval;
    }
    let asked = Duration::from_nanos(ASKED_NS.load(Ordering::Relaxed));
    paced(asked, CAP.load(Ordering::Relaxed))
}

/// The interval the clock holds the title's frames to now.
pub(crate) fn interval() -> Duration {
    let _clock = clock();
    current_interval()
}

/// Leonida: the frames a second the clock holds the title to now (its cap, else the interval it asked for).
pub(crate) fn paced_fps() -> f64 {
    let _clock = clock();
    1.0 / current_interval().as_secs_f64().max(1e-6)
}

/// The title's settings are about to be applied with this cap; `ours`: the one
/// our settings write, where they do.
pub fn set_cap(fps: u32, ours: Option<u32>) {
    let mut clock = clock();
    let changed = CAP.swap(fps, Ordering::Relaxed) != fps;
    followed().cap(ours, fps, changed, current());
    if !changed {
        return;
    }
    if let Some(c) = clock.as_mut() {
        let interval = current_interval();
        tracing::info!(?interval, "frame interval: the title's new cap");
        restart(c, interval);
    }
}

/// A new interval starts from now, after the last tick handed out.
fn restart(c: &mut Clock, interval: Duration) {
    c.first = LAST.iter().map(|t| t.load(Ordering::Relaxed)).max().unwrap_or(0);
    c.start = Instant::now();
    // (Asked for the same again, the steady pacer keeps its phase and what it
    // learnt.)
    if steady::whole_us(c.interval) != steady::whole_us(interval) {
        c.steady = None;
        steady::disarm();
    }
    c.interval = interval;
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = match length {
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    };
    tracing::info!(?interval, "frame interval: asked by the title");
    let mut clock = clock();
    ASKED_NS.store(interval.as_nanos() as u64, Ordering::Relaxed);
    followed().ask(length, current());
    let interval = current_interval();
    restart(made(&mut clock), interval);
    S_OK
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Turns the frame pacer (`pacer`) on or off while the title runs.
pub fn ask_pacer(on: bool) {
    pacer::ask(on);
    // (Its clock may go by another interval.)
    if let Some(c) = clock().as_mut() {
        let interval = current_interval();
        if interval != c.interval {
            restart(c, interval);
        }
    }
}

/// What the frame pacer does now, a line for the menu; empty while off.
pub fn pacer_status() -> String {
    pacer::status()
}

/// Until when a wait of the clock's (from `now`, `wait` long, `limit` at
/// most) goes on for a frame the pacer has `due` later: never past the time
/// the title gave the wait; none where the clock's own tick is no earlier.
fn held_until(now: Instant, wait: Duration, limit: Duration, due: Instant) -> Option<Instant> {
    let until = due.min(now.checked_add(limit)?);
    (until > now + wait).then_some(until)
}

#[cfg(test)]
thread_local! {
    /// For the tests on this thread: the frame begun last, as they say.
    pub(crate) static TEST_FRAME: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    #[cfg(test)]
    if let Some(frame) = TEST_FRAME.get() {
        return frame;
    }
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), how long until it, the interval,
/// and the clock's start and first tick it was counted from.
fn next_tick(kind: u32) -> (u64, Duration, Duration, Instant, u64) {
    let mut clock = clock();
    let c = made(&mut clock);
    c.steady = None;
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval;
    let interval_ns = interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval_ns + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval_ns;
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
        interval,
        c.start,
        c.first,
    )
}

/// `LEONIDA_FRAME_CAP_ABSOLUTE=1` (off by default): a blocking wait ends at
/// its tick's own time (the clock's start plus whole intervals), read again
/// just before sleeping, with at most [`SPIN_MAX`] of busy waiting at the
/// end; and a wait more than an interval late starts the clock's ticks
/// anew from it, so the next frame gets a whole interval instead of the
/// rest of one.
fn absolute() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_FRAME_CAP_ABSOLUTE").is_ok_and(|v| v.trim() == "1"))
}

/// The most a wait spins before its deadline; the rest is slept
/// (`std::thread::sleep`, a high-resolution waitable timer on Windows 10
/// 1803 and later).
const SPIN_MAX: Duration = Duration::from_micros(500);

/// The time of tick `tick` on a clock started at `start` on tick `first`.
fn tick_time(start: Instant, first: u64, tick: u64, interval: Duration) -> Option<Instant> {
    let n = u32::try_from(tick.checked_sub(first)?).ok()?;
    start.checked_add(interval.checked_mul(n)?)
}

/// Whether a blocking wait ending at once on `tick` (a tick that passed)
/// is more than an interval late: the tick after the last one a wait for
/// its kind ended on is behind it, so a whole tick was missed. Only for a
/// kind that has waited since the clock's ticks last started (`last` at or
/// after `first`): a kind not waited for since is no lateness of a frame.
fn late_beyond_interval(tick: u64, last: u64, first: u64) -> bool {
    last >= first && tick > last.saturating_add(1)
}

/// Waits until `deadline`: sleeps while more than [`SPIN_MAX`] is left
/// (each sleep ending [`SPIN_MAX`] before it), then spins the rest. Returns
/// the time it spun and when it ended. The clock and the sleep are passed
/// in, so that tests run without either.
fn wait_until(
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> (Duration, Instant) {
    loop {
        let t = now();
        let Some(left) = deadline.checked_duration_since(t) else {
            return (Duration::ZERO, t);
        };
        if left > SPIN_MAX {
            sleep(left - SPIN_MAX);
            continue;
        }
        let mut end = t;
        while end < deadline {
            std::hint::spin_loop();
            end = now();
        }
        return (end.saturating_duration_since(t), end);
    }
}

/// The pacing's counters for `LEONIDA_PHASE_STATS=1`: how late the blocking
/// waits that slept ended after their tick, how many were more than an
/// interval late, and the time spun; a line every five seconds.
struct PaceStats {
    since: Option<Instant>,
    /// Microseconds after the tick, one per wait that slept.
    late_us: Vec<u32>,
    beyond: u64,
    rephased: u64,
    spun: Duration,
}

static PACE_STATS: Mutex<PaceStats> = Mutex::new(PaceStats {
    since: None,
    late_us: Vec::new(),
    beyond: 0,
    rephased: 0,
    spun: Duration::ZERO,
});

/// The value at `share` (0..=1) of `values` by nearest rank, sorted in
/// place; 0 if none.
fn quantile(values: &mut [u32], share: f64) -> u32 {
    if values.is_empty() {
        return 0;
    }
    values.sort_unstable();
    let rank = (values.len() as f64 * share).ceil() as usize;
    values[rank.clamp(1, values.len()) - 1]
}

/// Notes one blocking wait (`late`: how late it ended after a tick it
/// slept to, if it did) and writes the line when five seconds have passed.
fn note_pace(late: Option<Duration>, beyond: bool, rephased: bool, spun: Duration, now: Instant) {
    let mut s = PACE_STATS.lock().unwrap_or_else(|e| e.into_inner());
    let since = *s.since.get_or_insert(now);
    if let Some(late) = late
        && s.late_us.len() < 100_000
    {
        s.late_us
            .push(u32::try_from(late.as_micros()).unwrap_or(u32::MAX));
    }
    s.beyond += u64::from(beyond);
    s.rephased += u64::from(rephased);
    s.spun += spun;
    let span = now.saturating_duration_since(since);
    if span < Duration::from_secs(5) {
        return;
    }
    let mut late_us = std::mem::take(&mut s.late_us);
    let n = late_us.len();
    let mean = late_us.iter().map(|&v| u64::from(v)).sum::<u64>() as f64 / n.max(1) as f64;
    let p99 = quantile(&mut late_us, 0.99);
    let most = late_us.last().copied().unwrap_or(0);
    tracing::info!(
        "frame pacing (LEONIDA_PHASE_STATS, absolute deadlines {}): over {:.1} s, {n} waits slept to their tick, ended after it          {mean:.0} us on average, {p99} us at p99, {most} us at most; {} waits more than an interval late ({} ticks started anew);          {:.2} ms spun ({:.0} us a wait that slept)",
        if absolute() { "on" } else { "off" },
        span.as_secs_f64(),
        s.beyond,
        s.rephased,
        s.spun.as_secs_f64() * 1e3,
        s.spun.as_secs_f64() * 1e6 / n.max(1) as f64,
    );
    *s = PaceStats {
        since: Some(now),
        late_us,
        beyond: 0,
        rephased: 0,
        spun: Duration::ZERO,
    };
    s.late_us.clear();
}

/// The clock's ticks start anew at `now` on `tick` (a wait more than an
/// interval late ends on it), unless they were started anew since `start`
/// and `first` were read.
fn rephase(start: Instant, first: u64, tick: u64, now: Instant) -> bool {
    let mut clock = clock();
    match clock.as_mut() {
        Some(c) if c.start == start && c.first == first && tick > first => {
            c.start = now;
            c.first = tick;
            true
        }
        _ => false,
    }
}

/// What a wait for an event came to: its answer, and for the diagnostics the
/// tick it ended on and the time slept.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code, reason = "traced and counted there"))]
struct Waited {
    hr: HRESULT,
    tick: u64,
    slept: Duration,
    /// Until the title has its answer (`LEONIDA_CARD_TIMES`).
    _timed: crate::framewaits::Timed,
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    leonida_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let limit = Duration::from_millis(u64::from(timeout_ms));
    let waited = if pacer::mode() == pacer::Mode::Steady {
        steady::wait(kind, limit)
    } else {
        ticked(kind, limit)
    };
    let hr = waited.hr;
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, waited.slept.as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // `LEONIDA_ANTILAG2=1` (AMD cards): the driver's call for the frame, made where the
        // frame begins, before anything of the frame is counted.
        crate::antilag::frame_begins();
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        leonida_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        // The streamed pool's elastic budget takes its step (small cards).
        crate::pager::frame_begins();
        // The fade variants whose base was first bound two frames ago are asked for.
        crate::pipeline::apart::frame_begins();
        // (Two lines of the log about one pair of programs.)
        crate::pairdrawn::frame_begins(frame);
        crate::shells::frame_begins(frame);
        crate::stall::start();
        // Reflex: the frame begins here; its submission is marked at its
        // first work (`crate::reflex::StartPending`).
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick = waited.tick,
        wait_us = waited.slept.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Waits for the event `kind` on the one clock, `limit` at most.
fn ticked(kind: u32, limit: Duration) -> Waited {
    let (mut tick, mut wait, interval, start, first) = next_tick(kind);
    let blocking = limit >= interval;
    let absolute = absolute();
    let stats = crate::phasestats::on();
    let previous = last(kind).load(Ordering::Relaxed);
    let mut beyond = false;
    let mut rephased = false;
    // A poll: its time is up before the clock's next tick can come.
    let timed = crate::framewaits::call(if limit < interval {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    if limit >= wait && tick > last(kind).load(Ordering::Relaxed) + 1 {
        tick -= 1;
        wait = Duration::ZERO;
        // More than an interval late: with absolute deadlines, the ticks
        // start anew from here (no short frame to catch the old phase up).
        if blocking && (absolute || stats) && late_beyond_interval(tick, previous, first) {
            beyond = true;
            if absolute {
                rephased = rephase(start, first, tick, Instant::now());
            }
        }
    }
    // The frame before a present, let go by the clock: the pacer may hold it
    // longer (`LEONIDA_FRAME_PACER`).
    let capped = wait.min(limit);
    let paced = kind == FLIP && blocking && wait <= limit && pacer::mode() == pacer::Mode::Even;
    let mut held = None;
    if paced {
        let now = Instant::now();
        held = pacer::arrive(now, interval).and_then(|due| held_until(now, wait, limit, due));
        if let Some(until) = held {
            wait = until.saturating_duration_since(now);
        }
    }
    crate::framewaits::slept(wait.min(limit).as_micros() as u64);
    crate::reflex_cpu::waited_for_tick(capped.as_micros() as u64);
    let mut late = None;
    let mut spun = Duration::ZERO;
    let hr = if wait > limit {
        // (A poll with no time to wait goes back at once: a sleep of none gives its turn away.)
        if !limit.is_zero() {
            std::thread::sleep(limit);
        }
        TIMEOUT
    } else if let Some(until) = held {
        (spun, _) = wait_until(until, Instant::now, std::thread::sleep);
        last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    } else {
        let deadline = (blocking && !wait.is_zero() && (absolute || stats))
            .then(|| tick_time(start, first, tick, interval))
            .flatten();
        match deadline {
            Some(deadline) if absolute => {
                let (s, end) = wait_until(deadline, Instant::now, std::thread::sleep);
                spun = s;
                late = Some(end.saturating_duration_since(deadline));
            }
            _ => {
                std::thread::sleep(wait);
                late = deadline.map(|d| Instant::now().saturating_duration_since(d));
            }
        }
        last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    };
    if paced {
        pacer::let_go(Instant::now());
    }
    if stats && blocking {
        note_pace(late, beyond, rephased, spun, Instant::now());
    }
    Waited {
        hr,
        tick,
        slept: wait.min(limit),
        _timed: timed,
    }
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by a test that turns the pacer off or goes by it.
    static PACER: Mutex<()> = Mutex::new(());

    #[test]
    fn the_steady_pacer_paces_nothing_while_frames_are_generated() {
        let _held = PACER.lock().unwrap_or_else(|e| e.into_inner());
        assert!(paces_steady(pacer::Mode::Steady, false));
        assert!(!paces_steady(pacer::Mode::Steady, true));
        for mode in [pacer::Mode::Even, pacer::Mode::Off] {
            assert!(!paces_steady(mode, false) && !paces_steady(mode, true));
        }
        // And what the switches ask is that: the pacer runs in a test as by default.
        assert_eq!(pacer::mode(), pacer::Mode::Steady);
        for generating in [false, true, false] {
            steady::GENERATING.set(Some(generating));
            assert_eq!(steady_now(), !generating);
        }
        steady::GENERATING.set(None);
    }

    #[test]
    fn the_cap_paces_in_place_of_a_stale_interval() {
        let sixtieth = SIXTIETH;
        assert_eq!(paced(sixtieth, 30), Duration::from_nanos(33_333_333));
        assert_eq!(paced(sixtieth, 40), Duration::from_millis(25));
        // No cap seen: the title's own.
        assert_eq!(paced(sixtieth, 0), sixtieth);
    }

    #[test]
    fn a_huge_cap_still_paces() {
        for cap in [MAX_CAP + 1, 1_000_000, u32::MAX] {
            assert_eq!(paced(SIXTIETH, cap), paced(SIXTIETH, MAX_CAP), "cap {cap}");
        }
        assert!(paced(SIXTIETH, u32::MAX) >= Duration::from_millis(4));
    }

    /// A clock for [`wait_until`]: each read moves it on by `step`, each
    /// sleep by its length plus `overshoot`; the sleeps are kept.
    fn fake(
        at: Instant,
        step: Duration,
        overshoot: Duration,
        deadline: Instant,
    ) -> (Duration, Instant, Vec<Duration>) {
        let t = std::cell::Cell::new(at);
        let mut slept = Vec::new();
        let (spun, end) = wait_until(
            deadline,
            || {
                let now = t.get();
                t.set(now + step);
                now
            },
            |d| {
                slept.push(d);
                t.set(t.get() + d + overshoot);
            },
        );
        (spun, end, slept)
    }

    #[test]
    fn a_wait_sleeps_to_the_spin_margin_then_spins_at_most_it() {
        let t0 = Instant::now();
        let us = Duration::from_micros;
        // 8 ms ahead, an exact sleep: one sleep to 0.5 ms before, then a spin.
        let (spun, end, slept) = fake(t0, us(1), Duration::ZERO, t0 + us(8000));
        assert_eq!(slept, [us(7500)]);
        assert!(spun <= SPIN_MAX + us(1), "{spun:?}");
        assert!(end >= t0 + us(8000) && end <= t0 + us(8001));
        // A sleep that ends 0.3 ms late: less spinning, never past it.
        let (spun, end, _) = fake(t0, us(1), us(300), t0 + us(8000));
        assert!(spun <= us(201), "{spun:?}");
        assert!(end <= t0 + us(8001));
        // A sleep that ends 2 ms late: no spin at all, the lateness is the sleep's.
        let (spun, end, _) = fake(t0, us(1), us(2000), t0 + us(8000));
        assert_eq!(spun, Duration::ZERO);
        assert_eq!(end, t0 + us(9501));
        // Less than the margin ahead: only a spin.
        let (spun, _, slept) = fake(t0, us(1), Duration::ZERO, t0 + us(300));
        assert!(slept.is_empty());
        assert!(spun <= us(301));
        // Already past: returns at once.
        let (spun, end, slept) = fake(t0 + us(50), us(1), Duration::ZERO, t0);
        assert_eq!((spun, end, slept.len()), (Duration::ZERO, t0 + us(50), 0));
    }

    #[test]
    fn an_early_wake_sleeps_again_instead_of_spinning_long() {
        let t0 = Instant::now();
        let us = Duration::from_micros;
        // The first sleep wakes 3 ms early (-3 ms "overshoot" is not
        // possible on a Cell of Instant, so sleep less by hand).
        let t = std::cell::Cell::new(t0);
        let mut sleeps = 0;
        let (spun, end) = wait_until(
            t0 + us(10_000),
            || {
                let now = t.get();
                t.set(now + us(1));
                now
            },
            |d| {
                sleeps += 1;
                let woke = if sleeps == 1 { d - us(3000) } else { d };
                t.set(t.get() + woke);
            },
        );
        assert_eq!(sleeps, 2);
        assert!(spun <= SPIN_MAX + us(1));
        assert!(end >= t0 + us(10_000));
    }

    #[test]
    fn a_held_frame_waits_past_the_tick_and_never_past_the_titles_time_out() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let limit = ms(100);
        // The tick has passed (a zero wait): held until due.
        assert_eq!(held_until(now, Duration::ZERO, limit, now + ms(8)), Some(now + ms(8)));
        // The clock's own tick comes later, or at the same time: its wait.
        assert_eq!(held_until(now, ms(10), limit, now + ms(8)), None);
        assert_eq!(held_until(now, ms(8), limit, now + ms(8)), None);
        // Due after the title's time-out: at the time-out.
        assert_eq!(held_until(now, ms(5), ms(20), now + ms(30)), Some(now + ms(20)));
        // Due already: nothing to hold.
        assert_eq!(held_until(now, Duration::ZERO, limit, now), None);
    }

    #[test]
    fn ticks_are_whole_intervals_from_the_start() {
        let t0 = Instant::now();
        let i = Duration::from_micros(16_667);
        assert_eq!(tick_time(t0, 10, 13, i), Some(t0 + i * 3));
        assert_eq!(tick_time(t0, 10, 10, i), Some(t0));
        // A tick before the clock's first has no time.
        assert_eq!(tick_time(t0, 10, 9, i), None);
        // Many ticks on: no drift, each its own multiple of the interval.
        for n in [1u64, 60, 3_600, 216_000] {
            assert_eq!(tick_time(t0, 0, n, i), Some(t0 + i * n as u32));
        }
    }

    #[test]
    fn only_a_missed_whole_tick_is_late_beyond_an_interval() {
        // Last ended on 5: ending on 6 now is less than an interval late.
        assert!(!late_beyond_interval(6, 5, 0));
        // On 7: tick 6 was missed.
        assert!(late_beyond_interval(7, 5, 0));
        // A kind that has not waited since the ticks started anew (its last
        // before the clock's first) is not a late frame.
        assert!(!late_beyond_interval(40, 5, 30));
        assert!(late_beyond_interval(40, 30, 30));
        assert!(!late_beyond_interval(u64::MAX, u64::MAX, 0));
    }

    #[test]
    fn the_start_s_line_names_what_comes_with_the_steady_pacer() {
        assert_eq!(steady_line(false, [false; 4]), None);
        let all = steady_line(true, [true; 4]).unwrap();
        assert!(all.starts_with("frame pacer: LEONIDA_FRAME_PACER is steady; on with it: the title's own"));
        assert!(all.ends_with("LEONIDA_PHASES_WAKE_LATE); off: none"), "{all}");
        let some = steady_line(true, [true, false, true, false]).unwrap();
        let (on, off) = some.split_once("; off: ").unwrap();
        assert!(on.contains("ASKED_INTERVAL") && on.contains("CPU_BOUND"));
        assert!(off.contains("MARKERS=origin") && off.contains("WAKE_LATE"));
        // One of them by hand is said without that mode too.
        assert!(steady_line(false, [false, false, true, false]).unwrap().contains("is not steady"));
    }

    #[test]
    fn the_quantile_is_by_nearest_rank() {
        assert_eq!(quantile(&mut [], 0.99), 0);
        assert_eq!(quantile(&mut [7], 0.99), 7);
        let mut v: Vec<u32> = (1..=100).rev().collect();
        assert_eq!(quantile(&mut v, 0.99), 99);
        assert_eq!(quantile(&mut v, 0.5), 50);
        assert_eq!(quantile(&mut v, 1.0), 100);
        let mut v: Vec<u32> = (1..=1000).collect();
        assert_eq!(quantile(&mut v, 0.99), 990);
    }

    #[test]
    fn the_clock_keeps_to_the_cap_and_to_the_title_without_one() {
        let interval = || clock().as_ref().map(|c| c.interval);
        let _held = PACER.lock().unwrap_or_else(|e| e.into_inner());
        // Without the steady pacer, whose clock follows what the title asks for ([`asked`]).
        pacer::ask(false);
        // A cap seen before the clock is made by a wait.
        set_cap(40, None);
        next_tick(ORIGIN);
        assert_eq!(interval(), Some(Duration::from_millis(25)));
        // The title asking for another interval does not undo it.
        set_interval(std::ptr::null_mut(), std::ptr::null_mut(), 33_333, 0, 0);
        assert_eq!(interval(), Some(Duration::from_millis(25)));
        // The cap taken away: the title's last interval again.
        set_cap(0, None);
        assert_eq!(interval(), Some(Duration::from_micros(33_333)));
        *clock() = None;
        pacer::ask(true);
    }
}
