//! `LEONIDA_FRAME_PACER=1` (`frame_pacer` in settings.ini and F1 turn it off
//! and on, live): shows the title's frames at even intervals while they come
//! slower than its cap.
//!
//! The title waits for the flip event on its submit thread before each
//! present. Under its cap the frame clock ([`super`]) paces that wait. Above
//! it (a frame takes longer than a tick) the clock lets every frame go as it
//! arrives, and what the title's threads make unevenly is shown unevenly: 18
//! then 34 ms for the same 26 ms a frame. Here the early frame is held back
//! until about the time a frame takes on average has passed since the last
//! one.
//!
//! This makes no frame sooner. The mean frame rate stays or loses a little,
//! the intervals between presents get even (which is also what a frame-time
//! tool reads), and a held frame reaches the screen later by its hold.
//!
//! The target is a hair *under* the mean interval ([`UNDER`]). There an
//! early frame is held and the next, slower one is made in the meantime.
//! Above the mean the title's threads wait for the present: that costs
//! frames, and fills the queue before it with frames that get older. As the
//! interval shown is never under the target, its mean leads the target by
//! itself: up with a heavier scene, down by a little each frame with a
//! lighter one. The rest is what that rule cannot see:
//!
//! - nothing is held until [`LEARN`] frames say the title is under its cap
//!   *and* uneven ([`pace_of`]); even frames would only get older;
//! - one very slow frame counts as a quarter over the target, so it moves
//!   the target by less than a percent. The next frame is due a target after
//!   it: nothing to catch up;
//! - frames ready well before they are due, [`EASY`] in a row, bring the
//!   target down fast;
//! - where the held frames come slower than the title's own pace, that pace
//!   is looked at anew, and if the hold was the reason nothing is held for a
//!   while ([`Pacer::judge`]): with a submit thread that is itself what
//!   limits the title, each hold is time lost;
//! - a gap over [`GONE`] (a loading, a pause) or a new cap forgets it all.
//!
//! A hold ends at the last present plus the target, [`MOST_US`] at most, so the
//! pacer itself never makes a longer interval than that.
//!
//! `LEONIDA_FRAME_PACER=steady`, the default, has [`super::steady`] do it
//! instead, by other rules. The switch, the log's line and the menu's are here for both.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The target is never longer: slower frames than this are not held.
const MOST_US: u32 = 50_000;
/// After a gap this long nothing learnt before it holds.
const GONE: Duration = Duration::from_millis(250);
/// The frames looked at before the first hold.
const LEARN: usize = 32;
/// The target under the mean interval shown, in thousandths of it.
const UNDER: u32 = 15;
/// The frames the mean goes back over, about.
const MEAN_OF: f64 = 32.0;
/// The frames whose time of arrival says how soon one is usually ready.
const READY: usize = 16;
/// Ready early this many times in a row, the target falls fast: by
/// [`FALL`] millionths more each frame, up to [`MOST_FALL`].
const EASY: u32 = 12;
const FALL: u32 = 2_500;
const MOST_FALL: u32 = 30_000;
/// A frame is counted late (for the log) from this far behind its time.
const LATE_US: u32 = 1_000;
/// How many held frames are compared with the title's own pace at a time,
/// and from how much slower, in thousandths, that pace is looked at anew.
const JUDGED: u32 = 64;
const COSTS: u32 = 100;
/// Frames without a hold after one that cost frames, doubled each time up to
/// the most.
const OFF: u32 = 600;
const MOST_OFF: u32 = 9_600;

fn us(d: Duration) -> u32 {
    u32::try_from(d.as_micros()).unwrap_or(u32::MAX)
}

/// `v` and `thousandths` of it.
fn up(v: u32, thousandths: u32) -> u32 {
    (u64::from(v) * u64::from(1_000 + thousandths) / 1_000).min(u64::from(u32::MAX)) as u32
}

/// The last `N` values.
struct Last<const N: usize> {
    of: [u32; N],
    len: usize,
    next: usize,
}

impl<const N: usize> Last<N> {
    const fn new() -> Self {
        Self {
            of: [0; N],
            len: 0,
            next: 0,
        }
    }

    fn push(&mut self, v: u32) {
        self.of[self.next] = v;
        self.next = (self.next + 1) % N;
        self.len = (self.len + 1).min(N);
    }

    fn clear(&mut self) {
        (self.len, self.next) = (0, 0);
    }

    fn full(&self) -> bool {
        self.len == N
    }

    /// The value `part / whole` of the way up the sorted ones; 0 of none.
    fn at(&self, part: usize, whole: usize) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let mut sorted = self.of;
        let sorted = &mut sorted[..self.len];
        sorted.sort_unstable();
        sorted[(self.len - 1) * part / whole]
    }

    /// The mean, with none counted as more than `most`; 0 of none.
    fn mean(&self, most: u32) -> u32 {
        let sum: u64 = self.of[..self.len]
            .iter()
            .map(|&v| u64::from(v.min(most)))
            .sum();
        (sum / self.len.max(1) as u64) as u32
    }

    /// How many differ by more than `by` from the one before them in time.
    fn uneven(&self, by: u32) -> usize {
        let first = if self.full() { self.next } else { 0 };
        let at = |i: usize| self.of[(first + i) % N];
        (1..self.len)
            .filter(|&i| at(i).abs_diff(at(i - 1)) > by)
            .count()
    }
}

/// The title's own pace, the mean of the `gaps` its frames were shown apart
/// with none held, where a hold can help: not while its clock paces it (the
/// mean within 6 % of a tick of `tick_us`), not while the frames are too slow
/// to hold, nor while they are even (fewer than a quarter of them a tenth off
/// the one before).
fn pace_of(gaps: &Last<LEARN>, tick_us: u32) -> Option<u32> {
    // A very slow frame counts as one half over the slower usual ones.
    let slower = gaps.at(3, 4);
    let mean = gaps.mean(slower.saturating_add(slower / 2));
    let helps = gaps.full()
        && mean > up(tick_us, 60)
        && mean < MOST_US
        && gaps.uneven(mean / 10) >= LEARN / 4;
    helps.then_some(mean)
}

/// What a while of pacing did, for the log.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sums {
    pub frames: u32,
    /// Frames held, and how long from their arrival in all.
    pub held: u32,
    pub held_us: u64,
    pub late: u32,
    /// Times the title's own pace was looked at anew ([`Pacer::judge`]).
    looks: u32,
}

impl Sums {
    /// Between two lines.
    pub(super) const EVERY: Duration = Duration::from_secs(10);

    /// The line, the same for both modes (`mode`: as the variable names it).
    pub(super) fn say(self, over: Duration, target_us: u32, tick_us: u32, mode: &str) {
        tracing::info!(
            "frame pacer: over {:.1} s, {} frames, {} held for {:.1} ms on average, {} late; target {:.1} ms, tick {:.1} ms, {} looks at the title's own pace; mode {mode}",
            over.as_secs_f64(),
            self.frames,
            self.held,
            self.held_us as f64 / 1e3 / f64::from(self.held.max(1)),
            self.late,
            f64::from(target_us) / 1e3,
            f64::from(tick_us) / 1e3,
            self.looks,
        );
    }
}

struct Pacer {
    /// The time a frame is given, in microseconds; 0 while it only looks.
    target_us: u32,
    /// The mean interval shown that the target follows.
    mean_us: f64,
    tick_us: u32,
    /// When the last frame was let go, as meant ([`Pacer::released`]), and
    /// in fact.
    from: Option<Instant>,
    went: Option<Instant>,
    /// When the frame being held is due.
    due: Option<Instant>,
    /// Between the frames let go, while nothing is held.
    gaps: Last<LEARN>,
    /// From letting a frame go to the next one's arrival, while holding.
    ready: Last<READY>,
    /// Frames in a row ready early.
    easy: u32,
    /// The title's own pace as last seen without a hold, lowered with the
    /// mean; how long the last held frames took in all, and their number.
    pace_us: u32,
    took_us: u64,
    took: u32,
    /// The first [`JUDGED`] held frames have not gone by: they find the
    /// target and are not compared.
    fresh: bool,
    /// The pace before the look that costly holds asked for (0: none), the
    /// frames left without a hold, and how many the next stretch has.
    doubt_us: u32,
    off: u32,
    next_off: u32,
    sums: Sums,
}

impl Pacer {
    const fn new() -> Self {
        Self {
            target_us: 0,
            mean_us: 0.0,
            tick_us: 0,
            from: None,
            went: None,
            due: None,
            gaps: Last::new(),
            ready: Last::new(),
            easy: 0,
            pace_us: 0,
            took_us: 0,
            took: 0,
            fresh: true,
            doubt_us: 0,
            off: 0,
            next_off: OFF,
            sums: Sums {
                frames: 0,
                held: 0,
                held_us: 0,
                late: 0,
                looks: 0,
            },
        }
    }

    /// Forgets all but the clock's tick and what is counted for the log.
    fn forget(&mut self) {
        *self = Self {
            sums: self.sums,
            tick_us: self.tick_us,
            ..Self::new()
        };
    }

    /// Holds nothing and looks again.
    fn look(&mut self) {
        self.target_us = 0;
        self.gaps.clear();
    }

    /// A frame asks to be shown at `now`, the title's clock at a tick of
    /// `tick`: until when it is held, if it is.
    fn arrived(&mut self, now: Instant, tick: Duration) -> Option<Instant> {
        self.sums.frames += 1;
        self.due = None;
        if self.tick_us != us(tick) {
            self.tick_us = us(tick);
            self.forget();
        }
        let from = self.from?;
        let since = now.saturating_duration_since(from);
        if since > GONE {
            self.forget();
            return None;
        }
        if self.target_us == 0 {
            // A target found here holds from the next frame on.
            self.start();
            return None;
        }
        self.steer(us(since));
        let due = from + Duration::from_micros(u64::from(self.target_us));
        if self.target_us == 0 || due <= now {
            return None;
        }
        self.sums.held += 1;
        self.sums.held_us += u64::from(us(due - now));
        self.due = Some(due);
        Some(due)
    }

    /// Begins to hold, where the frames seen say it helps.
    fn start(&mut self) {
        self.off = self.off.saturating_sub(1);
        if self.off > 0 {
            return;
        }
        let Some(pace) = pace_of(&self.gaps, self.tick_us) else {
            return;
        };
        // The held frames were slower than the title's pace before. The same
        // pace again without a hold: the hold was the reason, not the scene.
        if std::mem::take(&mut self.doubt_us) > pace - pace / 32 {
            self.off = self.next_off;
            self.next_off = (self.next_off * 2).min(MOST_OFF);
            tracing::debug!(
                pace_us = pace,
                frames = self.off,
                "frame pacer: holding costs frames here, none held for a while"
            );
            return;
        }
        self.mean_us = f64::from(pace);
        self.target_us = self.target();
        (self.pace_us, self.took_us, self.took, self.fresh) = (pace, 0, 0, true);
        self.ready.clear();
        self.easy = 0;
        tracing::debug!(
            target_us = self.target_us,
            "frame pacer: the frames come unevenly, held from the next on"
        );
    }

    fn target(&self) -> u32 {
        ((self.mean_us * f64::from(1_000 - UNDER) / 1_000.0) as u32).min(MOST_US)
    }

    /// The target after a frame that was ready `since_us` after the last one
    /// went.
    fn steer(&mut self, since_us: u32) {
        let shown = since_us.clamp(self.target_us, self.target_us + self.target_us / 4);
        self.mean_us += (f64::from(shown) - self.mean_us) / MEAN_OF;
        let late = since_us > self.target_us + LATE_US;
        self.sums.late += u32::from(late);
        // A frame a quarter after its usual time was not waiting for the
        // present: the title's threads have little to spare.
        self.ready.push(since_us);
        let usual = self.ready.at(1, 4);
        let early = !late && since_us <= usual.saturating_add((usual / 4).max(2_500));
        self.easy = if early {
            self.easy.saturating_add(1)
        } else {
            0
        };
        if self.easy >= EASY {
            let fall = (self.easy - EASY + 1).saturating_mul(FALL).min(MOST_FALL);
            self.mean_us *= 1.0 - f64::from(fall) / 1e6;
        }
        self.pace_us = self.pace_us.min(up(self.mean_us as u32, COSTS));
        self.target_us = self.target();
        if self.target_us <= up(self.tick_us, 20) {
            tracing::debug!("frame pacer: the title is back at its cap, nothing held");
            self.look();
        }
    }

    /// Every [`JUDGED`] frames: whether they were shown at the title's own
    /// pace. Slower ones have the next [`LEARN`] go without a hold, to see
    /// that pace anew ([`Pacer::start`]).
    fn judge(&mut self, gap_us: u32) {
        self.took += 1;
        self.took_us += u64::from(gap_us.min(self.pace_us.saturating_add(self.pace_us / 2)));
        if self.took < JUDGED {
            return;
        }
        let mean = (self.took_us / u64::from(self.took)) as u32;
        (self.took_us, self.took) = (0, 0);
        if std::mem::take(&mut self.fresh) {
            return;
        }
        if mean > up(self.pace_us, COSTS) {
            self.sums.looks += 1;
            self.doubt_us = self.pace_us;
            self.look();
        } else {
            self.next_off = OFF;
        }
    }

    /// The frame was let go at `now`. The next one is counted from when it
    /// was due if that is under 2 ms ago (a timer's lateness must not add
    /// up), else from `now`: a late frame leaves nothing to catch up.
    fn released(&mut self, now: Instant) {
        if let Some(went) = self.went.replace(now) {
            let gap_us = us(now.saturating_duration_since(went));
            if self.target_us == 0 {
                self.gaps.push(gap_us);
            } else {
                self.judge(gap_us);
            }
        }
        self.from = Some(match self.due.take() {
            Some(due) if now >= due && now - due < Duration::from_millis(2) => due,
            _ => now,
        });
    }
}

/// Whose rules pace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Off,
    /// [`Pacer`]'s.
    Even,
    /// [`super::steady`]'s.
    Steady,
}

/// `LEONIDA_FRAME_PACER`'s value: the other for `steady` or nothing said, this
/// one for `1`, `on`, `true`, `yes`, else none.
fn parse(value: Option<&str>) -> Mode {
    let is = |word: &str| value.is_some_and(|v| v.trim().eq_ignore_ascii_case(word));
    if value.is_none_or(|v| v.trim().is_empty()) || is("steady") {
        Mode::Steady
    } else if ["1", "on", "true", "yes"].into_iter().any(is) {
        Mode::Even
    } else {
        Mode::Off
    }
}

/// What the variable asks for: unset, `steady`.
static ASKED: LazyLock<Mode> =
    LazyLock::new(|| parse(std::env::var("LEONIDA_FRAME_PACER").ok().as_deref()));

/// Whether `steady` is the mode of this run, as it is unless the variable names another: what comes with
/// that mode ([`comes_along`]) does not follow the menu's on and off.
pub(super) fn steady_asked() -> bool {
    *ASKED == Mode::Steady
}

/// Whether the switch `variable` is on: as it says, or, where it says
/// nothing, with the steady mode ([`steady_asked`]). Read anew at each call.
pub(super) fn comes_along(variable: &str) -> bool {
    comes(variable, std::env::var_os(variable).as_deref(), steady_asked())
}

fn comes(variable: &str, value: Option<&std::ffi::OsStr>, steady: bool) -> bool {
    match value {
        Some(v) if !v.to_string_lossy().trim().is_empty() => {
            leonida_core::switch::value_on(variable, value)
        }
        _ => steady,
    }
}

/// The variable's until the settings give theirs ([`ask`]).
static ON: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(*ASKED != Mode::Off));

/// Turns the pacer on or off, from the next frame on.
pub(super) fn ask(on: bool) {
    if ON.swap(on, Relaxed) != on {
        tracing::info!(mode = ?mode(), "frame pacer (LEONIDA_FRAME_PACER, frame_pacer)");
    }
}

/// What paces now. The settings and the menu only say on or off: on is the
/// variable's `steady` where it names that, else this one.
pub(super) fn mode() -> Mode {
    mode_of(ON.load(Relaxed), *ASKED)
}

fn mode_of(on: bool, asked: Mode) -> Mode {
    match (on, asked) {
        (false, _) => Mode::Off,
        (true, Mode::Steady) => Mode::Steady,
        (true, _) => Mode::Even,
    }
}

/// Generated frames are paced by what shows them, from the title's presents.
fn generating() -> bool {
    crate::dlssfg::armed() || crate::dlssfg::streamline_count() != 0 || crate::xefg::presents()
}

/// What the pacer does, for [`status`].
const LOOKING: u8 = 0;
const HOLDING: u8 = 1;
const COSTLY: u8 = 2;
const GENERATED: u8 = 3;
static STATE: AtomicU8 = AtomicU8::new(LOOKING);
static TARGET_US: AtomicU32 = AtomicU32::new(0);

struct Shared {
    pacer: Pacer,
    said: Option<Instant>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    pacer: Pacer::new(),
    said: None,
});

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The title's blocking flip wait begins at `now`: until when the frame is
/// held, if it is. [`let_go`] follows when the wait ends.
pub(super) fn arrive(now: Instant, tick: Duration) -> Option<Instant> {
    let mut s = shared();
    if generating() {
        s.pacer.forget();
        STATE.store(GENERATED, Relaxed);
        return None;
    }
    let due = s.pacer.arrived(now, tick);
    STATE.store(
        match (s.pacer.target_us, s.pacer.off) {
            (0, 0) => LOOKING,
            (0, _) => COSTLY,
            _ => HOLDING,
        },
        Relaxed,
    );
    TARGET_US.store(s.pacer.target_us, Relaxed);
    let since = now.saturating_duration_since(*s.said.get_or_insert(now));
    if since >= Sums::EVERY {
        let sums = std::mem::take(&mut s.pacer.sums);
        s.said = Some(now);
        sums.say(since, s.pacer.target_us, s.pacer.tick_us, "1");
    }
    due
}

/// What the steady mode does, for [`status`]: its interval in microseconds (0:
/// nothing held), or none while frame generation paces.
pub(super) fn steady_status(interval_us: Option<u32>) {
    STATE.store(
        match interval_us {
            None => GENERATED,
            Some(0) => LOOKING,
            Some(_) => HOLDING,
        },
        Relaxed,
    );
    TARGET_US.store(interval_us.unwrap_or(0), Relaxed);
}

/// The flip wait of the frame ended at `now`.
pub(super) fn let_go(now: Instant) {
    shared().pacer.released(now);
}

/// A line for the menu.
pub(super) fn status() -> String {
    use leonida_core::i18n::{format, text};
    if mode() == Mode::Off {
        return String::new();
    }
    match STATE.load(Relaxed) {
        HOLDING => format(
            "status.frame_pacer_holding",
            &[&format_args!("{:.1}", f64::from(TARGET_US.load(Relaxed)) / 1e3).to_string()],
        ),
        COSTLY => text("status.frame_pacer_costly").to_owned(),
        GENERATED => text("status.frame_pacer_generated").to_owned(),
        _ => text("status.frame_pacer_looking").to_owned(),
    }
}

#[cfg(test)]
mod tests;
