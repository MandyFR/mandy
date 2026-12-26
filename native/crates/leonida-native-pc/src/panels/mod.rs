//! Panels of ours over the picture (`docs/PC_RENDER.md`, "Panels"): how the game runs (F3, F9: [`overlay`]), what limits its frames (F2), the frame rate
//! alone (F4), and words for the player. There is no menu here yet.
//!
//! A thread of its own has them. It paints a panel anew when something on it has changed. The renderer asks with every picture what lies over it: a look
//! at one number as long as nothing does.
pub(crate) mod building;
mod figures;
mod limits;
mod load;
mod notice;
mod overlay;
mod page;
mod paint;
mod pc;
pub(crate) mod waiting;

pub(crate) use pc::{on_wine, windows_build};

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use leonida_native_input::{Asked, mnk};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP};

use crate::{render, rows, screenshot, settings};
use figures::Figures;
use load::Load;
use notice::Notices;
pub(crate) use notice::{brief, lasting as lasting_notice, show as notice};
use page::Page;

/// A panel as it lies over a picture.
pub(crate) struct Pane {
    /// Its upper left corner in the picture.
    pub(crate) at: [u32; 2],
    pub(crate) size: [u32; 2],
    /// Row by row: blue in the lowest byte, green, red, and how much it covers. The colours are multiplied by that.
    pub(crate) texels: Vec<u32>,
}

/// How much there is of the figures: none, how fast the game runs, all.
static FIGURES: AtomicU8 = AtomicU8::new(0);
/// The size of the pictures the panels lie over: width, height.
static PICTURE: AtomicU64 = AtomicU64::new(0);
/// Something lies over them.
static ANY: AtomicBool = AtomicBool::new(false);
static PANES: Mutex<Vec<Arc<Pane>>> = Mutex::new(Vec::new());
static THREAD: OnceLock<Sender<Changed>> = OnceLock::new();

/// What the thread hears of: there are more or fewer figures, or the picture has another size.
struct Changed;

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tell() {
    if let Some(thread) = THREAD.get() {
        let _ = thread.send(Changed);
    }
}

/// Something that a panel shows was turned on or off elsewhere.
pub(crate) fn changed() {
    tell();
}

/// Begins the thread that has the panels. Without it there are none, and the game runs as well.
pub fn install() {
    let (say, heard) = channel();
    match std::thread::Builder::new().name("pc-panels".into()).spawn(move || Panels::default().run(&heard)) {
        Ok(_) => _ = THREAD.set(say),
        Err(e) => tracing::warn!("panels: there are none: {e}"),
    }
    let begins = std::env::var("LEONIDA_NATIVE_PERF_OVERLAY").unwrap_or_default();
    let figures = match begins.trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => 0,
        "mini" | "small" | "simple" => 1,
        _ => 2,
    };
    FIGURES.store(figures, Relaxed);
    if figures > 0 || rows::limits() || rows::fps_line() {
        tell();
    }
}

/// What this PC is, in a line for the log.
pub(crate) fn pc() -> String {
    let mut memory = windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: 64, ..Default::default() };
    // SAFETY: a structure of the size it says.
    unsafe { windows_sys::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut memory) };
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    let windows = windows_build().map_or("?".into(), |build| build.to_string());
    let (all, free, kept) = (gib(memory.ullTotalPhys), gib(memory.ullAvailPhys), gib(memory.ullTotalPageFile));
    format!("{}; {all:.1} GiB of memory, {free:.1} free, {kept:.1} with the page file; Windows build {windows}", overlay::pc())
}

/// Whether pads, keys and the mouse are a panel's own: none here takes any.
pub fn open() -> bool {
    false
}

fn more_figures() {
    FIGURES.store((FIGURES.load(Relaxed) + 1) % 3, Relaxed);
    tell();
}

/// Does what the player asked with a pad.
pub(crate) fn asked(what: Asked) {
    match what {
        Asked::Figures => more_figures(),
        Asked::FirstPerson => settings::change_first_person(),
        Asked::Screenshot => screenshot::take(),
        Asked::Menu | Asked::Trainer(_) => tracing::debug!("panels: {what:?} was asked for, which is not here"),
    }
}

/// What lies over a picture of this size.
pub(crate) fn over(size: [u32; 2]) -> Vec<Arc<Pane>> {
    let picture = u64::from(size[0]) << 32 | u64::from(size[1]);
    if PICTURE.load(Relaxed) != picture {
        PICTURE.store(picture, Relaxed);
        tell();
    }
    if ANY.load(Acquire) { lock(&PANES).clone() } else { Vec::new() }
}

/// A message for the game's window. True: it was for a panel, and Windows has nothing more to do with it.
pub(crate) fn message(message: u32, wparam: usize, lparam: isize) -> bool {
    const F2: usize = 0x71;
    const F3: usize = 0x72;
    const F4: usize = 0x73;
    const F9: usize = 0x78;
    const STILL_DOWN: isize = 1 << 30;
    // (While somebody waits for a key to bind, any may be it.)
    if THREAD.get().is_none() || mnk::capturing_rebind() {
        return false;
    }
    let does: fn() = match wparam {
        F2 => rows::turn_limits,
        F3 => || {
            FIGURES.store(overlay::shown_or_not(FIGURES.load(Relaxed)), Relaxed);
            tell();
        },
        F4 => rows::turn_fps_line,
        F9 => more_figures,
        key if screenshot::is_key(key) => screenshot::take,
        _ => return false,
    };
    match message {
        // (With Alt it closes the window, which is Windows' affair.)
        WM_SYSKEYDOWN | WM_SYSKEYUP if wparam == F4 => false,
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if lparam & STILL_DOWN == 0 {
                does();
            }
            true
        }
        WM_KEYUP | WM_SYSKEYUP => matches!(wparam, F2 | F3 | F4 | F9),
        _ => false,
    }
}

/// Words the player's input method has finished: no panel takes text.
pub(crate) fn typed(_text: String) {}

/// The mouse over the game's window: no panel takes clicks.
pub(crate) fn pointer(_window: HWND, _message: u32, _wparam: usize, _lparam: isize) {}

/// What the thread has.
#[derive(Default)]
struct Panels {
    /// The figures: how much of them is painted, and when they are painted anew.
    figures: u8,
    load: Option<Load>,
    overlay: overlay::Overlay,
    next: Option<Instant>,
    notices: Notices,
    /// What limits the frames is painted.
    limits: bool,
    /// The frame rate is, while there are no figures.
    rate: Option<overlay::line::Line>,
    /// The panels as they were painted last: the figures, a notice, what limits the frames, the frame rate.
    painted: [Option<Arc<Pane>>; 4],
    /// The size of the picture they were painted for.
    picture: [u32; 2],
    failed: bool,
}

impl Panels {
    /// How long it sleeps while nothing is due.
    const REST: Duration = Duration::from_millis(50);
    /// How often there are new figures.
    const FIGURES: Duration = overlay::EVERY;

    fn run(mut self, heard: &Receiver<Changed>) {
        loop {
            let next = self.next.into_iter().chain(self.notices.until()).min();
            let wait = next.map_or(Self::REST, |next| next.saturating_duration_since(Instant::now()).min(Self::REST));
            if let Err(RecvTimeoutError::Disconnected) = heard.recv_timeout(wait) {
                return;
            }
            self.turn(Instant::now());
        }
    }

    fn turn(&mut self, now: Instant) {
        let packed = PICTURE.load(Relaxed);
        let picture = [(packed >> 32) as u32, packed as u32];
        let another = std::mem::replace(&mut self.picture, picture) != picture;
        let figures = FIGURES.load(Relaxed);
        let limits = rows::limits();
        let rate = figures == 0 && rows::fps_line();
        let another_kind = figures != self.figures || limits != self.limits || rate != self.rate.is_some();
        let figures_due = (figures > 0 || limits || rate) && (another || another_kind || self.next.is_none_or(|next| now >= next));
        // (Without a picture nobody would see it: it waits.)
        let notice_changed = picture[0] != 0 && (self.notices.turn(now) || another);
        if !figures_due && !notice_changed && !another_kind {
            return;
        }
        (self.figures, self.limits) = (figures, limits);
        if rate != self.rate.is_some() {
            (self.rate, self.painted[3]) = (rate.then(Default::default), None);
        }
        if picture[0] == 0 {
            return;
        }
        if notice_changed {
            self.painted[1] = self.notices.page().and_then(|page| self.paint(&page, 1.0, Place::Below));
        }
        if figures == 0 {
            (self.painted[0], self.overlay) = (None, Default::default());
        }
        if !limits {
            self.painted[2] = None;
        }
        if figures != 2 && !limits {
            self.load = None;
        }
        if figures == 0 && !limits && !rate {
            self.next = None;
        } else if figures_due {
            self.next = Some(now + Self::FIGURES);
            let all = figures == 2;
            let mut numbers = Figures::of_frames(&render::frames::last_minute());
            numbers.shown = render::frames::with_generated();
            if all || limits {
                self.load.get_or_insert_with(Load::default).fill(&mut numbers, now);
            }
            if let Some(line) = &mut self.rate {
                self.painted[3] = line.pane(numbers.frame, numbers.shown, picture);
            }
            let [place, other] = if settings::panel_left() { [Place::Left, Place::Right] } else { [Place::Right, Place::Left] };
            if figures > 0 {
                // (The plain panel stands in where an earlier port's cannot be painted.)
                let own = self.overlay.pane(&numbers, all, picture, now);
                self.painted[0] = own.or_else(|| self.paint(&numbers.page(all), settings::panel_scale(), place));
            }
            if limits {
                self.painted[2] = self.paint(&limits::page(&numbers, &limits::Also::now()), settings::panel_scale(), other);
            }
        }
        let panes: Vec<_> = self.painted.iter().rev().flatten().cloned().collect();
        let any = !panes.is_empty();
        *lock(&PANES) = panes;
        ANY.store(any, Release);
    }

    /// A panel for the picture as it is; `scale`: of the usual size of its text.
    fn paint(&mut self, page: &Page, scale: f32, place: Place) -> Option<Arc<Pane>> {
        let [width, height] = self.picture.map(|n| n as f32);
        // Text is a little over a sixtieth of the picture high, and smaller where the panel would not fit.
        let em = (height / 64.0 * scale).min(0.94 * width / page.size[0]).min(0.94 * height / page.size[1]).max(6.0);
        match paint::paint(page, em) {
            Ok((size, texels)) => {
                let free = [0, 1].map(|i| self.picture[i].saturating_sub(size[i]));
                let margin = em.round() as u32;
                let at = match place {
                    Place::Below => [free[0] / 2, free[1].saturating_sub(4 * margin)],
                    Place::Left => free.map(|n| margin.min(n)),
                    Place::Right => [free[0].saturating_sub(margin), margin.min(free[1])],
                };
                Some(Arc::new(Pane { at, size, texels }))
            }
            Err(why) => {
                if !std::mem::replace(&mut self.failed, true) {
                    tracing::warn!("panels: {why}");
                }
                None
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Place {
    /// In the middle, near the lower edge.
    Below,
    Left,
    Right,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_taken_from_the_game_without_panels() {
        // (No thread has them here.)
        assert!([0x70, 0x71, 0x72, 0x78, 0x79].iter().all(|&key| !message(WM_KEYDOWN, key, 0)) && !open());
        asked(Asked::Menu);
        assert!(!open());
    }
}
