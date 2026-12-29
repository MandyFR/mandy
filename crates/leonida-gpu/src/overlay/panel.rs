//! F3's second size: the panel in the F1 menu's look
//! (`leonida_menu::hud::paint_panel`), where the pill stands: the frame rate,
//! what holds it and how busy the processor and the card are, how long the
//! frames take and how even they come, the memories, and how the picture is
//! made (console, sizes, upscaler, frame generation, ray tracing). What else
//! the renderer counts is in the log (the frame line, `super::frametime`).
//!
//! Each present notes how long its frame took; twice a second one gathers the
//! numbers ([`frame`]) and hands them to a thread of its own that paints the
//! panel; the overlay lays it over the output (straight alpha), so a present
//! pays for gathering the numbers alone.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use leonida_menu::hud::{self, PanelData, Ram};

use super::perf::Size;
use super::{facts, pill};
use crate::console::Console;

/// How often the numbers change.
const EVERY: Duration = Duration::from_millis(500);

/// Frame times kept ([`hud::SPAN_MS`] at 250 frames a second).
const KEPT: usize = 2500;

/// Whether this run's picture preset is the PS5 Pro's
/// ([`super::ps5_pro_preset`]).
pub(super) static PS5_PRO: AtomicBool = AtomicBool::new(false);

/// The console this run's picture is of, as the F1 menu names it.
fn preset() -> &'static str {
    match crate::console::current() {
        Console::SeriesS => "Series S",
        Console::SeriesX if PS5_PRO.load(Ordering::Relaxed) => "PS5 Pro",
        Console::SeriesX => "Series X",
    }
}

/// The last frames' times, in ms.
#[derive(Default)]
struct Times {
    ms: Vec<f32>,
    /// Where the next one goes once [`KEPT`] are kept: the oldest one's place.
    next: usize,
}

impl Times {
    fn push(&mut self, ms: f32) {
        if self.ms.len() < KEPT {
            self.ms.push(ms);
        } else {
            self.ms[self.next] = ms;
            self.next = (self.next + 1) % KEPT;
        }
    }

    fn oldest_first(&self) -> Vec<f32> {
        [&self.ms[self.next..], &self.ms[..self.next]].concat()
    }
}

/// While the panel shows: when its numbers next change, the frames' times, the
/// processor's use and its painter.
struct Shown {
    next: Instant,
    last: Instant,
    times: Times,
    cpu: facts::Cpu,
    /// One more each time the panel shows: its painter shows only its own
    /// session's pictures.
    session: u64,
    to_paint: Sender<(PanelData, u32)>,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

/// Sessions of the panel so far.
static SESSIONS: AtomicU64 = AtomicU64::new(0);

/// One of the title's frames reached the host's present, while the panel
/// shows.
pub(super) fn frame(now: Instant) {
    let mut held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    // The size is read again under the lock that hiding the panel takes: a
    // present that read it before F3 turned the panel off must not make a
    // painter anew.
    if super::perf::size() != Size::Medium {
        return;
    }
    let Some(shown) = held.as_mut() else {
        // The first frame: no time of its own yet.
        let session = SESSIONS.fetch_add(1, Ordering::Relaxed) + 1;
        *held = Some(Shown {
            next: now,
            last: now,
            times: Times {
                ms: Vec::with_capacity(KEPT),
                next: 0,
            },
            cpu: facts::Cpu::default(),
            session,
            to_paint: painter(session),
        });
        return;
    };
    let took = now.saturating_duration_since(std::mem::replace(&mut shown.last, now));
    shown.times.push(took.as_secs_f32() * 1e3);
    if now < shown.next {
        return;
    }
    shown.next = now + EVERY;
    let Some(fps) = pill::fps_now() else {
        return;
    };
    let output = pill::output();
    let data = gathered(f64::from(fps), shown, output);
    if let Err(lost) = shown.to_paint.send((data, output.1)) {
        // The painting thread is gone (it could not start, or a paint
        // panicked): a new one, at most once a sample.
        shown.to_paint = painter(shown.session);
        let _ = shown.to_paint.send(lost.0);
    }
}

/// The panel's numbers now, at `fps` frames rendered a second.
fn gathered(fps: f64, shown: &mut Shown, output: (u32, u32)) -> PanelData {
    let generating = pill::Generating::now();
    let feature = pill::dlss_feature();
    PanelData {
        fps,
        per: generating.per.max(1),
        limit: pill::limit(),
        processor: shown.cpu.sample(),
        card: pill::card_busy(),
        shaders_left: crate::pipeline::compiling(),
        times: shown.times.oldest_first(),
        latency: leonida_core::latency::newest(),
        vram: super::live_figures().1,
        ram: facts::memory().map(|[total, free, _]| Ram {
            game: crate::host::process_memory().0 >> 20,
            free: free >> 20,
            total: total >> 20,
        }),
        preset: preset(),
        render: feature.as_ref().map(|f| f.render),
        output: feature.map_or([output.0, output.1], |f| f.output),
        making: pill::making(&generating),
        ray_tracing: crate::rt::running(),
    }
}

/// F3 changed the size to `size`: the painter goes with the panel.
pub(super) fn sized(size: Size) {
    // Under the panel's lock, which the painting thread takes to show a
    // picture: what it paints for the size left is not shown after this.
    let mut held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if size != Size::Medium {
        *held = None;
    }
}

/// Starts the painting thread of the panel's `session`; it ends when the
/// panel (the sender) goes.
fn painter(session: u64) -> Sender<(PanelData, u32)> {
    let (to, from) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("F3 panel painter".into())
        .spawn(move || paint_loop(from, session));
    to
}

fn paint_loop(from: Receiver<(PanelData, u32)>, session: u64) {
    let mut fonts = pill::letters();
    while let Ok(mut job) = from.recv() {
        // Only the newest.
        while let Ok(newer) = from.try_recv() {
            job = newer;
        }
        let (data, height) = job;
        let canvas = hud::paint_panel(&data, height, leonida_core::i18n::text, &mut fonts);
        let strip = std::sync::Arc::new((
            canvas.w.max(0) as u32,
            canvas.h.max(0) as u32,
            pill::straight(&canvas.px),
        ));
        // Under the panel's lock, which a change of size takes: a picture
        // made as the panel is hidden is not shown after, nor in a later
        // session of it.
        let held = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
        if held.as_ref().is_some_and(|s| s.session == session)
            && super::perf::size() == Size::Medium
        {
            super::show_painted_in_corner(pill::shows(strip, height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_frame_times_are_kept_oldest_first() {
        let mut t = Times::default();
        assert!(t.oldest_first().is_empty());
        for i in 0..3 {
            t.push(i as f32);
        }
        assert_eq!(t.oldest_first(), [0.0, 1.0, 2.0]);
        for i in 3..KEPT + 5 {
            t.push(i as f32);
        }
        let kept = t.oldest_first();
        assert_eq!(kept.len(), KEPT);
        assert_eq!((kept[0], kept[KEPT - 1]), (5.0, (KEPT + 4) as f32));
        assert!(kept.windows(2).all(|w| w[0] < w[1]));
    }
}
