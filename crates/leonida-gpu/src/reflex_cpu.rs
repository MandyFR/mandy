//! `LEONIDA_REFLEX_CPU_BOUND=1` (off by default): NVIDIA Reflex's low latency
//! mode paused while the processor, not the card, limits the frame rate.
//!
//! With the mode on, the driver doses its sleep before each game tick
//! ([`crate::reflex::tick_begin`]) by how far the card is behind. When the
//! title's own threads are the limit the card waits for every frame, the sleep
//! has nothing to win, and the driver still holds the frame: in the sleep, or
//! inside the swap chain's present when the sleep is left out. Here the
//! driver's own reports of each frame (`NvAPI_D3D_GetLatency`, the times the
//! card ran the frame's work against the time from frame to frame) tell such
//! stretches apart, and while one lasts the mode is given to the driver off
//! (markers still on, so the reports go on) and the ticks go without the
//! sleep. The mode comes back at the first frame that shows a busy card or a
//! present that blocks.
//!
//! Hysteresis: a stretch begins after [`CALM_FRAMES`] frames in a row with
//! the card below [`BUSY_PERCENT`]`[0]` busy and presents below
//! [`PRESENT_US`]`[0]`; it ends at a present at or above the second value, or
//! once the card was at or above it for [`BUSY_FRAMES`] in a row. The card's
//! share is the mean of its last [`SHARE_FRAMES`] frames: with the processor
//! at its limit the frames' lengths jitter so much that the mean of four shows
//! a busy card every few seconds, and each of those ended a stretch. A
//! stretch the card ends within [`SHORT_STRETCH`] frames doubles the calm
//! frames the next one needs, up to [`CALM_MOST`], so a scene at the edge of
//! both limits does not switch back and forth; calm frames that outnumber busy
//! ones by [`EASE_FRAMES`] halve it again.
//!
//! Only through NVAPI: Streamline has no such reports, and frame generation
//! (Streamline's or Intel's) needs the sleep for its own pacing, so it ends a
//! stretch. Each new mode given to the driver ([`given`]) starts the reports
//! and the verdict anew. A line a minute says what was done.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// `NvAPI_D3D_GetLatency`'s number for `nvapi_QueryInterface`.
pub(crate) const GET_LATENCY: u32 = 0x1A58_7F9C;

/// `NV_LATENCY_RESULT_PARAMS_V1`'s frame report: the driver's times of one
/// frame, by the number its markers carried.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code, reason = "the driver's layout; only the frame number and the card's times are read")]
pub(crate) struct FrameReport {
    frame: u64,
    input_sample: u64,
    /// Each a start and an end.
    simulation: [u64; 2],
    submit: [u64; 2],
    present: [u64; 2],
    driver: [u64; 2],
    os_queue: [u64; 2],
    gpu_start: u64,
    gpu_end: u64,
    /// The card's time on the frame, without its idle gaps.
    gpu_active_us: u32,
    /// From the end of the frame before on the card to this one's.
    gpu_frame_us: u32,
    reserved: [u8; 120],
}

impl FrameReport {
    const ZERO: Self = Self {
        frame: 0,
        input_sample: 0,
        simulation: [0; 2],
        submit: [0; 2],
        present: [0; 2],
        driver: [0; 2],
        os_queue: [0; 2],
        gpu_start: 0,
        gpu_end: 0,
        gpu_active_us: 0,
        gpu_frame_us: 0,
        reserved: [0; 120],
    };
}

/// `NV_LATENCY_RESULT_PARAMS_V1`: the newest finished frame last.
#[repr(C)]
pub(crate) struct LatencyResults {
    version: u32,
    reports: [FrameReport; REPORTS],
    reserved: [u8; 32],
}

const REPORTS: usize = 64;

// The sizes and offsets of NVIDIA's `nvapi.h` structures.
const _: () = {
    assert!(size_of::<FrameReport>() == 240);
    assert!(std::mem::offset_of!(FrameReport, gpu_active_us) == 112);
    assert!(std::mem::offset_of!(LatencyResults, reports) == 8);
    assert!(size_of::<LatencyResults>() == 15_400);
};

pub(crate) type GetLatency = unsafe extern "C" fn(*mut c_void, *mut LatencyResults) -> i32;

/// The newest reports that have to be good, and how often they are read.
const WINDOW: usize = 4;
/// The frames the card's busy share is a mean of, as far back as good reports
/// go on.
const SHARE_FRAMES: usize = 16;
/// How many frame numbers the newest report may be behind the present.
const STALE: u64 = 32;
/// Calm frames a stretch needs at first, and at most after short ones. (More
/// than [`SHARE_FRAMES`]: one long frame with an idle card lowers every share
/// it is part of, and alone begins no stretch.)
const CALM_FRAMES: u32 = 32;
const CALM_MOST: u32 = 128;
const _: () = assert!(SHARE_FRAMES <= REPORTS && CALM_FRAMES as usize >= SHARE_FRAMES + 2 * WINDOW);
/// Frames in a row with a busy card that end a stretch: the fourth reading in
/// a row that shows it.
const BUSY_FRAMES: u32 = 3 * WINDOW as u32 + 1;
/// This many more calm frames than busy ones with the sleep halve the calm
/// frames the next stretch needs: a busy scene that is over does not hold back
/// the rest of the session.
const EASE_FRAMES: u32 = 128;
/// A stretch the card ends before this many frames was too short.
const SHORT_STRETCH: u32 = 240;
/// The card's busy share in percent and the mean present in microseconds:
/// below the first a stretch may begin, from the second on it ends.
const BUSY_PERCENT: [u64; 2] = [88, 96];
const PRESENT_US: [u64; 2] = [2_000, 5_000];
/// Between two lines of the log.
const LINE_EVERY: Duration = Duration::from_secs(60);

fn parse_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// `LEONIDA_REFLEX_CPU_BOUND`, read once.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = parse_enabled(std::env::var("LEONIDA_REFLEX_CPU_BOUND").ok().as_deref());
        if on {
            tracing::info!(
                "Reflex: low latency mode paused while the processor limits the frame rate (LEONIDA_REFLEX_CPU_BOUND=1)"
            );
        }
        on
    })
}

/// Why there is no busy share. The card counts as busy then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    /// Not read yet in this generation.
    Not,
    /// No `NvAPI_D3D_GetLatency`.
    NoFunction,
    /// Its status.
    Refused(i32),
    /// Reports from before the mode was given.
    Few,
    /// Out of order, or of a frame not presented yet.
    Disordered,
    /// A report without the card's times.
    Untimed,
    /// The newest report this many numbers behind the present.
    Stale(u64),
    /// No newer report than at the reading before.
    Frozen,
}

/// The card's busy share of its newest reports, up to [`SHARE_FRAMES`] of
/// them, and the newest report's frame number. The newest [`WINDOW`] have to
/// be good, those before count as far back as they are. `since`: the last
/// number from before the mode was given; `presented`: the frame being
/// presented.
fn gpu_busy(reports: &[FrameReport], since: u64, presented: u64) -> Result<(u64, u64), Unread> {
    let timed = |r: &FrameReport| r.gpu_start != 0 && r.gpu_end > r.gpu_start && r.gpu_active_us != 0 && r.gpu_frame_us != 0;
    let mut from = reports.len() - WINDOW;
    let newest = &reports[from..];
    if newest.iter().any(|r| r.frame <= since) {
        return Err(Unread::Few);
    }
    if newest.windows(2).any(|w| w[0].frame >= w[1].frame) || newest.iter().any(|r| r.frame > presented) {
        return Err(Unread::Disordered);
    }
    if !newest.iter().all(timed) {
        return Err(Unread::Untimed);
    }
    while from > 0 && reports.len() - from < SHARE_FRAMES {
        let before = &reports[from - 1];
        if before.frame <= since || before.frame >= reports[from].frame || !timed(before) {
            break;
        }
        from -= 1;
    }
    let counted = &reports[from..];
    let active: u64 = counted.iter().map(|r| u64::from(r.gpu_active_us)).sum();
    let frame: u64 = counted.iter().map(|r| u64::from(r.gpu_frame_us)).sum();
    let last = newest[WINDOW - 1].frame;
    fresh((active * 100 / frame).min(100), last, presented)
}

/// The reading while it is not too far behind the frame presented.
fn fresh(busy: u64, newest: u64, presented: u64) -> Result<(u64, u64), Unread> {
    let behind = presented.wrapping_sub(newest);
    if behind > STALE { Err(Unread::Stale(behind)) } else { Ok((busy, newest)) }
}

/// What keeps the sleep, or brings it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keeps {
    /// Frame generation paces the frames by the sleep.
    Held = 0,
    /// Nothing known of the card.
    Unread = 1,
    GpuBusy = 2,
    /// The presents block.
    Present = 3,
}

impl Keeps {
    /// Whether the card may be the limit (not only something else's need).
    const fn card(self) -> bool {
        !matches!(self, Self::Held)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Begins,
    Ends(Keeps),
}

/// The verdict with its hysteresis, frame by frame.
#[derive(Clone, Copy, Debug)]
struct Verdict {
    presents: [u64; WINDOW],
    at: usize,
    /// Calm frames in a row, and how many a stretch needs.
    calm: u32,
    need: u32,
    /// Frames in a row with the card at the upper [`BUSY_PERCENT`].
    busy: u32,
    /// How many more calm frames than busy ones the sleep had since `need`
    /// last changed ([`EASE_FRAMES`]).
    eased: u32,
    /// Frames of the stretch under way; `None`: the ticks sleep.
    stretch: Option<u32>,
}

impl Verdict {
    const fn new() -> Self {
        Self { presents: [0; WINDOW], at: 0, calm: 0, need: CALM_FRAMES, busy: 0, eased: 0, stretch: None }
    }

    fn present_us(&self) -> u64 {
        self.presents.iter().sum::<u64>() / WINDOW as u64
    }

    fn bound(&self) -> bool {
        self.stretch.is_some()
    }

    /// What speaks for the sleep at this frame, at the level of the state. In
    /// a stretch a busy card has to last ([`BUSY_FRAMES`]), a blocked present
    /// has not.
    fn keeps(&self, busy: Option<u64>, held: bool) -> Option<Keeps> {
        let level = usize::from(self.stretch.is_some());
        if held {
            return Some(Keeps::Held);
        }
        let Some(busy) = busy else { return Some(Keeps::Unread) };
        if busy >= BUSY_PERCENT[level] && (level == 0 || self.busy >= BUSY_FRAMES) {
            Some(Keeps::GpuBusy)
        } else if self.present_us() >= PRESENT_US[level] {
            Some(Keeps::Present)
        } else {
            None
        }
    }

    /// A frame with the sleep, and what spoke for it: `need` goes down again
    /// where calm frames are the rule.
    fn ease(&mut self, keeps: Option<Keeps>) {
        match keeps {
            None => self.eased += 1,
            Some(Keeps::GpuBusy) => self.eased = self.eased.saturating_sub(1),
            Some(_) => {}
        }
        if self.eased >= EASE_FRAMES {
            self.eased = 0;
            self.need = (self.need / 2).max(CALM_FRAMES);
        }
    }

    /// A frame presented in `present_us`, with the card's busy share
    /// (`None`: unknown). Whether a stretch began or ended with it.
    fn frame(&mut self, present_us: u64, busy: Option<u64>, held: bool) -> Option<Change> {
        self.presents[self.at] = present_us;
        self.at = (self.at + 1) % WINDOW;
        self.busy = if busy.is_some_and(|b| b >= BUSY_PERCENT[1]) { self.busy.saturating_add(1) } else { 0 };
        let keeps = self.keeps(busy, held);
        let Some(frames) = self.stretch else {
            self.calm = if keeps.is_none() { self.calm + 1 } else { 0 };
            self.ease(keeps);
            if self.calm < self.need {
                return None;
            }
            self.calm = 0;
            self.stretch = Some(0);
            return Some(Change::Begins);
        };
        let Some(why) = keeps else {
            let frames = frames.saturating_add(1);
            self.stretch = Some(frames);
            if frames >= SHORT_STRETCH {
                self.need = CALM_FRAMES;
            }
            return None;
        };
        if why.card() && frames < SHORT_STRETCH {
            self.need = (self.need * 2).min(CALM_MOST);
        }
        self.eased = 0;
        self.stretch = None;
        Some(Change::Ends(why))
    }

    /// The driver refused the pause: the ticks sleep, and the next try
    /// needs twice the calm frames.
    fn abort(&mut self) {
        self.stretch = None;
        self.calm = 0;
        self.need = (self.need * 2).min(CALM_MOST);
    }
}

/// Counted mode generations ([`given`]), the last frame number from before
/// the newest, and whether the driver has the mode paused now.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static SINCE: AtomicU64 = AtomicU64::new(0);
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Sleeps left out since the last line, the estimated microseconds they
/// would have taken, and a running mean of the sleeps taken (microseconds).
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static SAVED_US: AtomicU64 = AtomicU64::new(0);
static SLEEP_MEAN_US: AtomicU64 = AtomicU64::new(0);

/// A mode was given to the driver (on, off, or with another boost), with
/// `last` the last frame number given: the verdict starts anew, nothing is
/// paused.
pub(crate) fn given(last: u64) {
    SINCE.store(last, Relaxed);
    PAUSED.store(false, Relaxed);
    GENERATION.fetch_add(1, Relaxed);
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Relaxed)
}

/// Whether the tick about to run goes without the driver's sleep.
pub(crate) fn skips_sleep() -> bool {
    PAUSED.load(Relaxed)
}

/// A sleep before a tick took `us` microseconds (mode not paused).
pub(crate) fn slept(us: u64) {
    let mean = SLEEP_MEAN_US.load(Relaxed);
    SLEEP_MEAN_US.store(if mean == 0 { us } else { (mean * 7 + us) / 8 }, Relaxed);
}

/// A tick went without the sleep: counted at the mean sleep of before.
pub(crate) fn skipped() {
    SKIPPED.fetch_add(1, Relaxed);
    SAVED_US.fetch_add(SLEEP_MEAN_US.load(Relaxed), Relaxed);
}

struct Watch {
    generation: u64,
    since: u64,
    verdict: Verdict,
    reading: Result<(u64, u64), Unread>,
    /// The newest report's frame at the last usable reading.
    seen: u64,
    /// Frames until the reports are read again.
    next: usize,
    results: LatencyResults,
    /// Since the last line: frames judged CPU-bound, stretches begun, the
    /// frames that kept the sleep by [`Keeps`], usable readings and their
    /// busy shares' sum, all readings, refused pauses.
    bound_frames: u64,
    stretches: u64,
    kept: [u64; 4],
    usable: u64,
    busy_sum: u64,
    readings: u64,
    refused: u64,
    line_at: Option<Instant>,
}

impl Watch {
    const fn new() -> Self {
        Self {
            generation: 0,
            since: 0,
            verdict: Verdict::new(),
            reading: Err(Unread::Not),
            seen: 0,
            next: 0,
            results: LatencyResults { version: 0, reports: [FrameReport::ZERO; REPORTS], reserved: [0; 32] },
            bound_frames: 0,
            stretches: 0,
            kept: [0; 4],
            usable: 0,
            busy_sum: 0,
            readings: 0,
            refused: 0,
            line_at: None,
        }
    }

    fn restart(&mut self, generation: u64, since: u64) {
        self.generation = generation;
        self.since = since;
        self.verdict = Verdict::new();
        self.reading = Err(Unread::Not);
        self.seen = 0;
        self.next = 0;
    }

    /// Reads the reports through `read` every [`WINDOW`] frames.
    fn read(&mut self, presented: u64, read: impl FnOnce(&mut LatencyResults) -> Option<i32>) {
        let due = self.next == 0;
        self.next = if due { WINDOW - 1 } else { self.next - 1 };
        if !due {
            self.reading = self.reading.and_then(|(busy, newest)| fresh(busy, newest, presented));
            return;
        }
        self.results.reports.fill(FrameReport::ZERO);
        self.results.version = size_of::<LatencyResults>() as u32 | 1 << 16;
        self.readings += 1;
        self.reading = match read(&mut self.results) {
            None => Err(Unread::NoFunction),
            Some(0) => gpu_busy(&self.results.reports, self.since, presented),
            Some(status) => Err(Unread::Refused(status)),
        };
        let Ok((busy, newest)) = self.reading else { return };
        // A stretch begins only on reports that go on.
        if newest <= self.seen && !self.verdict.bound() {
            self.reading = Err(Unread::Frozen);
            return;
        }
        self.seen = self.seen.max(newest);
        self.usable += 1;
        self.busy_sum += busy;
    }

    /// One presented frame: whether a stretch began or ended.
    fn frame(&mut self, present_us: u64, held: bool) -> Option<Change> {
        let busy = self.reading.ok().map(|(busy, _)| busy);
        if let Some(why) = self.verdict.keeps(busy, held) {
            self.kept[why as usize] += 1;
        }
        let change = self.verdict.frame(present_us, busy, held);
        if change == Some(Change::Begins) {
            self.stretches += 1;
        }
        if self.verdict.bound() {
            self.bound_frames += 1;
        }
        change
    }

    /// The minute's line, if it is due at `now`.
    fn line(&mut self, now: Instant) {
        let Some(at) = self.line_at else {
            self.line_at = Some(now);
            return;
        };
        if now.duration_since(at) < LINE_EVERY {
            return;
        }
        self.line_at = Some(now);
        let skipped = SKIPPED.swap(0, Relaxed);
        let saved_us = SAVED_US.swap(0, Relaxed);
        let [held, unread, busy, present] = std::mem::take(&mut self.kept);
        let usable = std::mem::take(&mut self.usable);
        tracing::info!(
            "Reflex CPU-bound since the last line: {} frames judged CPU-bound in {} stretches, {} sleeps skipped (~{:.1} ms saved at the mean sleep of {:.2} ms); card {}% busy by the driver's reports ({} of {} readings usable); frames that kept the sleep: frame generation {}, no reading {}, a busy card {}, a blocked present {}; pauses refused {}; next stretch after {} calm frames",
            std::mem::take(&mut self.bound_frames),
            std::mem::take(&mut self.stretches),
            skipped,
            saved_us as f64 / 1e3,
            SLEEP_MEAN_US.load(Relaxed) as f64 / 1e3,
            std::mem::take(&mut self.busy_sum) / usable.max(1),
            usable,
            std::mem::take(&mut self.readings),
            held,
            unread,
            busy,
            present,
            std::mem::take(&mut self.refused),
            self.verdict.need,
        );
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch::new());

/// A frame numbered `frame` was presented through NVAPI's mode, its swap
/// chain call taking `present_us`; `held`: frame generation needs the
/// sleep. `read` asks the driver for its reports (`None`: no function).
/// Returns the pause the driver should have now with the generation it is
/// of, when that differs from what it has.
pub(crate) fn presented(
    frame: u64,
    present_us: u64,
    held: bool,
    read: impl FnOnce(&mut LatencyResults) -> Option<i32>,
) -> Option<(bool, u64)> {
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let generation = GENERATION.load(Relaxed);
    if watch.generation != generation {
        watch.restart(generation, SINCE.load(Relaxed));
    }
    watch.read(frame, read);
    if let Some(change) = watch.frame(present_us, held) {
        let reading = watch.reading;
        match change {
            Change::Begins => tracing::info!(
                ?reading,
                present_us = watch.verdict.present_us(),
                "Reflex: the processor limits the frame rate; low latency mode paused, ticks go without the driver's sleep"
            ),
            Change::Ends(why) => tracing::info!(
                ?why,
                ?reading,
                present_us = watch.verdict.present_us(),
                next = watch.verdict.need,
                "Reflex: low latency mode back, the driver's sleep before each tick again"
            ),
        }
    }
    watch.line(Instant::now());
    let want = watch.verdict.bound();
    (want != PAUSED.load(Relaxed)).then_some((want, generation))
}

/// The driver took (`ok`) or refused the pause `paused` of `generation`.
pub(crate) fn applied(paused: bool, generation: u64, ok: bool) {
    if GENERATION.load(Relaxed) != generation {
        return;
    }
    if ok {
        PAUSED.store(paused, Relaxed);
        return;
    }
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    watch.refused += 1;
    if paused {
        watch.verdict.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(frame: u64, active: u32, total: u32) -> FrameReport {
        FrameReport { frame, gpu_start: 10, gpu_end: 20, gpu_active_us: active, gpu_frame_us: total, ..FrameReport::ZERO }
    }

    fn reports(first: u64, active: u32, total: u32) -> Vec<FrameReport> {
        let mut all = vec![FrameReport::ZERO; REPORTS - WINDOW];
        all.extend((0..WINDOW as u64).map(|i| report(first + i, active, total)));
        all
    }

    #[test]
    fn reflex_cpu_bound_switch_is_off_unless_set() {
        assert!(!parse_enabled(None));
        assert!(!parse_enabled(Some("")));
        assert!(!parse_enabled(Some("0")));
        assert!(!parse_enabled(Some("off")));
        assert!(parse_enabled(Some("1")));
        assert!(parse_enabled(Some(" ON ")));
        assert!(parse_enabled(Some("true")));
    }

    #[test]
    fn reflex_cpu_bound_busy_share_from_the_drivers_reports() {
        assert_eq!(gpu_busy(&reports(11, 6_000, 10_000), 10, 16), Ok((60, 14)));
        // Never above 100.
        assert_eq!(gpu_busy(&reports(11, 12_000, 10_000), 10, 14), Ok((100, 14)));
        // Reports from before the mode was given.
        assert_eq!(gpu_busy(&reports(11, 6_000, 10_000), 11, 16), Err(Unread::Few));
        // A report of a frame not presented yet.
        assert_eq!(gpu_busy(&reports(11, 6_000, 10_000), 10, 13), Err(Unread::Disordered));
        let mut out_of_order = reports(11, 6_000, 10_000);
        out_of_order.swap(REPORTS - 1, REPORTS - 2);
        assert_eq!(gpu_busy(&out_of_order, 10, 16), Err(Unread::Disordered));
        assert_eq!(gpu_busy(&reports(11, 0, 10_000), 10, 16), Err(Unread::Untimed));
        assert_eq!(gpu_busy(&reports(11, 6_000, 10_000), 10, 14 + STALE + 1), Err(Unread::Stale(STALE + 1)));
    }

    #[test]
    fn reflex_cpu_bound_stretch_begins_after_calm_frames_and_ends_by_hysteresis() {
        let mut v = Verdict::new();
        for _ in 0..CALM_FRAMES - 1 {
            assert_eq!(v.frame(500, Some(70), false), None);
        }
        assert_eq!(v.frame(500, Some(70), false), Some(Change::Begins));
        // Between the two thresholds the stretch goes on.
        assert_eq!(v.frame(500, Some(BUSY_PERCENT[1] - 1), false), None);
        assert_eq!(v.frame(PRESENT_US[1] - 1, Some(90), false), None);
        assert!(v.bound());
        // A card that is busy for a few frames only does not end it.
        for _ in 0..BUSY_FRAMES - 1 {
            assert_eq!(v.frame(500, Some(BUSY_PERCENT[1]), false), None);
        }
        assert_eq!(v.frame(500, Some(BUSY_PERCENT[1] - 1), false), None);
        for _ in 0..BUSY_FRAMES - 1 {
            assert_eq!(v.frame(500, Some(BUSY_PERCENT[1]), false), None);
        }
        assert_eq!(v.frame(500, Some(BUSY_PERCENT[1]), false), Some(Change::Ends(Keeps::GpuBusy)));
        // Short: the next stretch needs twice the calm frames.
        assert_eq!(v.need, CALM_FRAMES * 2);
        // Between the thresholds no stretch begins.
        for _ in 0..CALM_FRAMES * 4 {
            assert_eq!(v.frame(500, Some(BUSY_PERCENT[0]), false), None);
        }
    }

    #[test]
    fn reflex_cpu_bound_share_is_a_mean_of_sixteen_frames_as_far_as_they_are_good() {
        // Fifteen frames with the card half busy, and one long wait for it.
        let mut all: Vec<FrameReport> = (1..=REPORTS as u64).map(|n| report(n, 5_000, 10_000)).collect();
        all[REPORTS - 1] = report(REPORTS as u64, 10_000, 10_000);
        let newest = REPORTS as u64;
        assert_eq!(gpu_busy(&all, 0, newest), Ok((53, newest)));
        // Only those since the mode was given.
        assert_eq!(gpu_busy(&all, newest - WINDOW as u64, newest), Ok((62, newest)));
        // Not past one without its times, nor one out of order.
        all[REPORTS - 6].gpu_active_us = 0;
        assert_eq!(gpu_busy(&all, 0, newest), Ok((60, newest)));
        all[REPORTS - 5].frame = newest;
        assert_eq!(gpu_busy(&all, 0, newest), Ok((62, newest)));
    }

    #[test]
    fn reflex_cpu_bound_calm_frames_ease_the_backoff() {
        let mut v = Verdict::new();
        v.need = CALM_MOST;
        // Calm for less than a stretch needs, then a busy frame, again and again.
        for _ in 0..3 {
            for _ in 0..CALM_FRAMES + 16 {
                assert_eq!(v.frame(500, Some(50), false), None);
            }
            assert_eq!(v.frame(500, Some(100), false), None);
        }
        assert_eq!(v.need, CALM_MOST / 2);
        // As many busy frames as calm ones ease nothing.
        let mut v = Verdict::new();
        v.need = CALM_MOST;
        for n in 0..CALM_MOST * 4 {
            v.frame(500, Some(if n % 2 == 0 { 50 } else { 100 }), false);
        }
        assert_eq!(v.need, CALM_MOST);
    }

    #[test]
    fn reflex_cpu_bound_unknown_card_or_frame_generation_keep_the_sleep() {
        let mut v = Verdict::new();
        for _ in 0..CALM_FRAMES * 2 {
            assert_eq!(v.frame(500, None, false), None);
            assert_eq!(v.frame(500, Some(10), true), None);
        }
        let mut v = Verdict::new();
        for _ in 0..CALM_FRAMES {
            v.frame(500, Some(10), false);
        }
        assert!(v.bound());
        assert_eq!(v.frame(500, Some(10), true), Some(Change::Ends(Keeps::Held)));
        // Frame generation says nothing of the card: no backoff.
        assert_eq!(v.need, CALM_FRAMES);
        for _ in 0..CALM_FRAMES {
            v.frame(500, Some(10), false);
        }
        assert_eq!(v.frame(500, None, false), Some(Change::Ends(Keeps::Unread)));
        assert_eq!(v.need, CALM_FRAMES * 2);
    }

    #[test]
    fn reflex_cpu_bound_blocked_presents_end_a_stretch_and_long_ones_reset_the_backoff() {
        let mut v = Verdict::new();
        v.need = CALM_MOST;
        for _ in 0..CALM_MOST {
            v.frame(1_000, Some(50), false);
        }
        assert!(v.bound());
        for _ in 0..SHORT_STRETCH {
            assert_eq!(v.frame(1_000, Some(50), false), None);
        }
        assert_eq!(v.need, CALM_FRAMES, "a long stretch resets the backoff");
        // The mean of the last presents crosses the upper threshold.
        let mut ended = None;
        for _ in 0..WINDOW {
            ended = ended.or(v.frame(PRESENT_US[1] * 2, Some(50), false));
        }
        assert_eq!(ended, Some(Change::Ends(Keeps::Present)));
        assert_eq!(v.need, CALM_FRAMES, "a long stretch costs the next nothing");
    }

    #[test]
    fn reflex_cpu_bound_backoff_is_bounded_and_a_refused_pause_backs_off() {
        let mut v = Verdict::new();
        for _ in 0..12 {
            v.need = (v.need * 2).min(CALM_MOST);
        }
        assert_eq!(v.need, CALM_MOST);
        let mut v = Verdict::new();
        for _ in 0..CALM_FRAMES {
            v.frame(500, Some(10), false);
        }
        v.abort();
        assert!(!v.bound());
        assert_eq!(v.need, CALM_FRAMES * 2);
    }

    /// The process-wide watch: a new generation starts the verdict anew, a
    /// frozen report begins nothing, and the pause asked for follows it.
    #[test]
    fn reflex_cpu_bound_watch_follows_generations_and_asks_for_the_pause() {
        given(100);
        let generation = generation();
        let mut frame = 100;
        let mut asked = None;
        for _ in 0..(CALM_FRAMES as usize + 2) * WINDOW {
            frame += 1;
            let reports = reports(frame - WINDOW as u64 + 1, 5_000, 10_000);
            let want = presented(frame, 300, false, |r| {
                r.reports.copy_from_slice(&reports);
                Some(0)
            });
            if want.is_some() {
                asked = want;
                break;
            }
        }
        assert_eq!(asked, Some((true, generation)));
        applied(true, generation, true);
        assert!(skips_sleep());
        // A pause of an older generation does nothing.
        given(frame);
        applied(true, generation, true);
        assert!(!skips_sleep());
        // A refused read keeps the sleep.
        for _ in 0..(CALM_FRAMES as usize) * WINDOW {
            frame += 1;
            assert_eq!(presented(frame, 300, false, |_| Some(-1)), None);
        }
        // Frozen reports begin nothing.
        let stuck = reports(frame + 1, 5_000, 10_000);
        let top = frame + WINDOW as u64;
        for _ in 0..(CALM_FRAMES as usize) * WINDOW {
            assert_eq!(
                presented(top, 300, false, |r| {
                    r.reports.copy_from_slice(&stuck);
                    Some(0)
                }),
                None
            );
        }
        given(top);
    }

    #[test]
    fn reflex_cpu_bound_skipped_sleeps_count_the_mean_sleep() {
        SLEEP_MEAN_US.store(0, Relaxed);
        slept(4_000);
        slept(4_000);
        assert_eq!(SLEEP_MEAN_US.load(Relaxed), 4_000);
        slept(12_000);
        assert_eq!(SLEEP_MEAN_US.load(Relaxed), 5_000);
        let (before_n, before_us) = (SKIPPED.load(Relaxed), SAVED_US.load(Relaxed));
        skipped();
        assert_eq!(SKIPPED.load(Relaxed) - before_n, 1);
        assert_eq!(SAVED_US.load(Relaxed) - before_us, 5_000);
    }
}
