//! What the card did when, list by list and kind by kind, on the processor's clock: for a picture of one frame with the processor's threads and the
//! card's queues under each other. `LEONIDA_NATIVE_TIMELINE=<seconds>[,<seconds>]`: so long after the first frame so many frames are written down
//! ([`FRAMES`]), once for each. `LEONIDA_NATIVE_TIMELINE_TO=<folder>`: there (else the folder the program runs in), as `timeline-<seconds>.tsv`.
//! `LEONIDA_NATIVE_TIMELINE_LONG=<milliseconds>` (without the other): each frame longer than that is written down with the [`BEFORE`] before it, as
//! `timeline-long-<number>.tsv`, no more than [`LONGS`] of them and none within [`APART`] of the one before.
//! Only with `LEONIDA_NATIVE_RENDER_TIMES=1`, whose timestamps these are. What the processor's threads did is the system's own to tell (its trace of
//! switches between threads has the same clock).
//!
//! Every line is one thing, its times in ticks of `QueryPerformanceCounter`:
//! `clock <ticks of a second>`, `frame <end>`, `long <end> <milliseconds>`, `card <0 graphics, 1 compute> <from> <to> <what>`, `sent <queue of the engine's> <from> <to> <lists>`.
use std::collections::VecDeque;
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

use super::queues::Queue;

const FRAMES: u32 = 24;
/// So many later the card is through with them.
const LATER: u32 = 12;
/// Frames kept from before a long one.
const BEFORE: usize = 8;
const LONGS: u32 = 40;
const APART: Duration = Duration::from_secs(3);

/// Something is written down now.
static TAKES: AtomicBool = AtomicBool::new(false);
static TAKEN: Mutex<Taken> = Mutex::new(Taken { first: None, next: 0, frames: 0, clocks: [Ticks::NONE; 2], spans: Vec::new(), lines: String::new(), past: Past::NONE });

struct Taken {
    /// When the first frame was over.
    first: Option<Instant>,
    /// Which of [`wanted`] comes next, or is under way.
    next: usize,
    /// Frames since that began.
    frames: u32,
    clocks: [Ticks; 2],
    spans: Vec<Span>,
    lines: String,
    past: Past,
}

/// A queue, a kind, and the card's ticks it began and ended with.
type Span = (usize, u64, u64, u64);

/// The frames before this one, for [`long`].
struct Past {
    frames: VecDeque<(Vec<Span>, String)>,
    /// When the last was over, in the processor's ticks (0: none was).
    over: i64,
    rate: i64,
    /// Frames still to come before a long one is written down (0: there is none).
    left: u32,
    written: u32,
    last: Option<Instant>,
}

impl Past {
    const NONE: Past = Past { frames: VecDeque::new(), over: 0, rate: 0, left: 0, written: 0, last: None };

    /// A frame was over `now`: how long it was where that is longer than `than` milliseconds and is to be written down.
    fn long(&mut self, now: i64, than: f64) -> Option<f64> {
        let was = std::mem::replace(&mut self.over, now);
        let took = (now - was) as f64 * 1000.0 / self.rate.max(1) as f64;
        let wanted = was != 0 && took > than && self.left == 0 && self.written < LONGS && self.last.is_none_or(|at| at.elapsed() >= APART);
        wanted.then_some(took)
    }

    /// Keeps what was of one frame, and forgets the oldest unless a long one waits to be written down.
    fn keep(&mut self, spans: Vec<Span>, lines: String) {
        self.frames.push_back((spans, lines));
        while self.left == 0 && self.frames.len() > BEFORE {
            self.frames.pop_front();
        }
    }
}

/// A queue's clock beside the processor's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Ticks {
    card: u64,
    processor: u64,
    /// Ticks of the processor's for one of the card's.
    each: f64,
}

impl Ticks {
    const NONE: Ticks = Ticks { card: 0, processor: 0, each: 0.0 };

    fn of(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE, second: i64) -> windows::core::Result<Ticks> {
        let (mut card, mut processor) = (0, 0);
        // SAFETY: plain queries of a queue that lives for them; both places are this function's own.
        unsafe {
            let queue = Queue::of_kind(device, kind)?;
            let rate = queue.GetTimestampFrequency()?;
            queue.GetClockCalibration(&mut card, &mut processor)?;
            Ok(Ticks { card, processor, each: second as f64 / rate.max(1) as f64 })
        }
    }

    /// The graphics queues' and the compute queues'.
    fn both(device: &ID3D12Device, second: i64) -> Result<[Ticks; 2], String> {
        let of = |kind| Ticks::of(device, kind, second).map_err(|why| why.to_string());
        Ok([of(D3D12_COMMAND_LIST_TYPE_DIRECT)?, of(D3D12_COMMAND_LIST_TYPE_COMPUTE)?])
    }

    /// The processor's time of a timestamp. (Most are of before the two were held beside each other, or of soon after.)
    fn processors(&self, card: u64) -> i64 {
        self.processor as i64 + ((card as i64).wrapping_sub(self.card as i64) as f64 * self.each) as i64
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The seconds the variable names, in order.
fn seconds(said: &str) -> Vec<u64> {
    let mut all: Vec<u64> = said.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn wanted() -> &'static [u64] {
    static WANTED: OnceLock<Vec<u64>> = OnceLock::new();
    WANTED.get_or_init(|| std::env::var("LEONIDA_NATIVE_TIMELINE").map(|said| seconds(&said)).unwrap_or_default())
}

/// How many milliseconds make a frame a long one, where such are wanted.
fn long() -> Option<f64> {
    static LONG: OnceLock<Option<f64>> = OnceLock::new();
    *LONG.get_or_init(|| std::env::var("LEONIDA_NATIVE_TIMELINE_LONG").ok().and_then(|said| said.trim().parse().ok()).filter(|ms: &f64| *ms > 0.0 && wanted().is_empty()))
}

pub(super) fn now() -> i64 {
    let mut now = 0;
    // SAFETY: writes the number it is given the place of.
    unsafe { QueryPerformanceCounter(&mut now) };
    now
}

/// Whether what begins now is wanted: when it began, for [`sent`].
#[inline]
pub(super) fn began() -> Option<i64> {
    TAKES.load(Relaxed).then(now)
}

/// The engine's queue `which` was given so many lists in one call.
pub(super) fn sent(which: usize, began: Option<i64>, lists: usize) {
    if let Some(began) = began {
        let now = now();
        let _ = writeln!(lock(&TAKEN).lines, "sent\t{which}\t{began}\t{now}\t{lists}");
    }
}

/// The card is through with a list: what it was, and the timestamps (one more than that).
#[inline]
pub(super) fn landed(queue: usize, kinds: &[u64], at: &[u64]) {
    if TAKES.load(Relaxed) {
        lock(&TAKEN).spans.extend(kinds.iter().enumerate().map(|(i, &kind)| (queue, kind, at[i], at[i + 1])));
    }
}

/// A frame is over. `name`: what a kind is.
pub(super) fn frame(device: impl FnOnce() -> Option<ID3D12Device>, name: impl Fn(u64) -> String) {
    if let Some(than) = long() {
        return after_long(device, name, than);
    }
    if wanted().is_empty() {
        return;
    }
    let mut t = lock(&TAKEN);
    let Some(&second) = wanted().get(t.next) else { return };
    let since = t.first.get_or_insert_with(Instant::now).elapsed();
    if !TAKES.load(Relaxed) {
        if since >= Duration::from_secs(second) {
            t.begin(device(), second);
        }
        return;
    }
    let _ = writeln!(t.lines, "frame\t{}", now());
    t.frames += 1;
    if t.frames >= FRAMES + LATER {
        TAKES.store(false, Relaxed);
        t.next += 1;
        let text = t.text(name);
        drop(t);
        write(&format!("timeline-{second}.tsv"), text);
    }
}

fn write(name: &str, text: String) {
    let to = std::env::var_os("LEONIDA_NATIVE_TIMELINE_TO").map(PathBuf::from).unwrap_or_default().join(name);
    match std::fs::write(&to, text) {
        Ok(()) => tracing::info!("PC renderer: what the card did when is in {}", to.display()),
        Err(why) => tracing::warn!(%why, "PC renderer: what the card did when could not be written to {}", to.display()),
    }
}

/// A frame is over, and the long ones are wanted.
fn after_long(device: impl FnOnce() -> Option<ID3D12Device>, name: impl Fn(u64) -> String, than: f64) {
    let now = now();
    let mut t = lock(&TAKEN);
    let t = &mut *t;
    if t.past.rate == 0 {
        // SAFETY: writes the number it is given the place of.
        unsafe { QueryPerformanceFrequency(&mut t.past.rate) };
        TAKES.store(true, Relaxed);
    }
    let _ = writeln!(t.lines, "frame\t{now}");
    if let Some(took) = t.past.long(now, than) {
        let rate = t.past.rate;
        match device().ok_or_else(|| "there is no device".to_string()).and_then(|d| Ticks::both(&d, rate)) {
            Ok(clocks) => {
                let _ = writeln!(t.lines, "long\t{now}\t{took:.2}");
                (t.clocks, t.past.left, t.past.last) = (clocks, LATER + 1, Some(Instant::now()));
            }
            Err(why) => {
                tracing::warn!(why, "PC renderer: the card's clock cannot be held beside the processor's, no timeline of long frames");
                t.past.written = LONGS;
            }
        }
    }
    let (spans, lines) = (std::mem::take(&mut t.spans), std::mem::take(&mut t.lines));
    t.past.keep(spans, lines);
    if t.past.left > 0 {
        t.past.left -= 1;
        if t.past.left == 0 {
            t.past.written += 1;
            t.lines = format!("clock\t{}\n", t.past.rate);
            for (spans, lines) in t.past.frames.drain(..) {
                t.spans.extend(spans);
                t.lines.push_str(&lines);
            }
            let text = t.text(name);
            write(&format!("timeline-long-{}.tsv", t.past.written), text);
        }
    }
}

impl Taken {
    fn begin(&mut self, device: Option<ID3D12Device>, second: u64) {
        let mut rate = 1;
        // SAFETY: writes the number it is given the place of.
        unsafe { QueryPerformanceFrequency(&mut rate) };
        let clocks = device.ok_or_else(|| "there is no device".to_string()).and_then(|device| Ticks::both(&device, rate));
        match clocks {
            Ok(clocks) => {
                (self.clocks, self.frames) = (clocks, 0);
                self.spans.clear();
                self.lines = format!("clock\t{rate}\n");
                TAKES.store(true, Relaxed);
            }
            Err(why) => {
                tracing::warn!(why, "PC renderer: the card's clock cannot be held beside the processor's, no timeline after {second} s");
                self.next += 1;
            }
        }
    }

    fn text(&mut self, name: impl Fn(u64) -> String) -> String {
        let mut text = std::mem::take(&mut self.lines);
        for (queue, kind, from, to) in self.spans.drain(..) {
            // (Two timestamps of one list with nothing between them have the same time.)
            if to > from {
                let of = self.clocks[queue.min(1)];
                let _ = writeln!(text, "card\t{queue}\t{}\t{}\t{}", of.processors(from), of.processors(to), name(kind).replace(['\t', '\n'], " "));
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seconds_come_in_order_and_what_is_no_number_is_left_out() {
        assert_eq!(seconds("180, 120,x,120"), [120, 180]);
        assert_eq!(seconds(""), [0u64; 0]);
    }

    #[test]
    fn a_timestamp_has_its_time_on_the_processors_clock_before_and_after_the_two_were_compared() {
        // The card's clock has 1 GHz, the processor's 10 MHz.
        let t = Ticks { card: 5_000_000_000, processor: 70_000_000, each: 0.01 };
        assert_eq!(t.processors(5_000_000_000), 70_000_000);
        assert_eq!(t.processors(5_001_000_000), 70_010_000);
        assert_eq!(t.processors(4_999_000_000), 69_990_000);
    }

    #[test]
    fn a_frame_is_long_only_past_the_measure_and_the_first_has_no_length() {
        let mut p = Past { rate: 1000, ..Past::NONE };
        assert_eq!(p.long(5_000, 16.0), None);
        assert_eq!(p.long(5_016, 16.0), None);
        assert_eq!(p.long(5_036, 16.0), Some(20.0));
        p.left = 3;
        assert_eq!(p.long(5_086, 16.0), None, "one waits to be written down");
        (p.left, p.last) = (0, Some(Instant::now()));
        assert_eq!(p.long(5_136, 16.0), None, "so soon after the one before");
        (p.last, p.written) = (None, LONGS);
        assert_eq!(p.long(5_186, 16.0), None, "enough of them");
    }

    #[test]
    fn only_so_many_frames_are_kept_until_a_long_one_comes() {
        let mut p = Past::NONE;
        for i in 0..20 {
            p.keep(Vec::new(), i.to_string());
        }
        assert_eq!((p.frames.len(), p.frames[0].1.as_str()), (BEFORE, "12"));
        p.left = 2;
        p.keep(Vec::new(), "20".into());
        assert_eq!(p.frames.len(), BEFORE + 1);
    }

    #[test]
    fn a_stretch_is_written_with_its_name_and_an_empty_one_is_not() {
        let ticks = Ticks { card: 0, processor: 100, each: 1.0 };
        let mut t = Taken { first: None, next: 0, frames: 0, clocks: [ticks; 2], spans: vec![(1, 7, 10, 20), (0, 7, 20, 20)], lines: "clock\t10\n".into(), past: Past::NONE };
        assert_eq!(t.text(|kind| format!("a\tkind {kind}")), "clock\t10\ncard\t1\t110\t120\ta kind 7\n");
    }
}
