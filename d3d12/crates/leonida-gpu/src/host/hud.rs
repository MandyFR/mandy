//! Leonida: F3 in the launcher's look (`leonida_menu::hud`, in every
//! build): F3 cycles off, a one-line fps pill in the top left corner (level
//! 1), the full stats panel (level 2, `super::panel`, every build),
//! and off again. The pill takes the place of the frame-rate line
//! (`LEONIDA_FPS_LINE`, on unless `0`: the pill is shown at start); with
//! `LEONIDA_PANEL=1` the panel is.
//!
//! `LEONIDA_PANEL_STYLE=classic` keeps the old look: the white-on-black dot
//! letters of the panel, the frame-rate line and the F1 settings menu, F3
//! showing and hiding the panel alone.
//!
//! The pictures are painted on a thread of their own ([`Painter`]) from the
//! numbers a present hands it twice a second, and laid over the frame as
//! the trainer menu is (`super::trainer`, premultiplied alpha), so a present
//! pays for gathering the numbers and, when a new picture is ready, its
//! upload.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F3};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use leonida_menu::hud::{self, Chip, Fg, FgRun, Level, PillData};
use leonida_menu::paint::Layers;
use leonida_menu::style::Type;

use super::{Host, HostList, facts, trainer};

/// Whether the old look is asked for (`LEONIDA_PANEL_STYLE=classic`).
pub(super) fn classic() -> bool {
    static CLASSIC: OnceLock<bool> = OnceLock::new();
    *CLASSIC.get_or_init(|| classic_value(std::env::var("LEONIDA_PANEL_STYLE").ok().as_deref()))
}

fn classic_value(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("classic"))
}

/// The full panel is in every build (its lines that need the diagnostics only in those): F3 reaches it in the
/// release build PLAY runs too.
const PANEL_AVAILABLE: bool = true;

fn level_cell() -> &'static AtomicU8 {
    static LEVEL: OnceLock<AtomicU8> = OnceLock::new();
    LEVEL.get_or_init(|| {
        #[cfg(feature = "diagnostics")]
        let panel = crate::switch::on("LEONIDA_PANEL");
        #[cfg(not(feature = "diagnostics"))]
        let panel = false;
        let fps_line = std::env::var_os("LEONIDA_FPS_LINE").is_none_or(|v| v != "0");
        AtomicU8::new(Level::at_start(panel, fps_line, PANEL_AVAILABLE) as u8)
    })
}

/// What F3 shows now. (Classic: the pill's level stands for the frame-rate
/// line's place, which `super::menu` keeps.)
pub(super) fn level() -> Level {
    Level::from_u8(level_cell().load(Ordering::Relaxed))
}

pub(super) fn set_level(level: Level) {
    level_cell().store(level as u8, Ordering::Relaxed);
}

/// Whether the full panel is shown.
pub(super) fn panel_shown() -> bool {
    level() == Level::Panel
}

/// The panel shown or hidden (the F1 menu, the trainer menu): hidden, the
/// pill stays if the frame-rate line is on.
pub(super) fn show_panel(on: bool) {
    if on {
        set_level(Level::Panel);
    } else if panel_shown() {
        set_level(if !classic() && super::menu::fps_line_wanted() { Level::Pill } else { Level::Off });
    }
}

/// The frame-rate line turned on or off (the F1 menu): the pill with it,
/// unless the panel is shown.
pub(super) fn show_pill(on: bool) {
    match level() {
        Level::Panel => {}
        _ => set_level(if on { Level::Pill } else { Level::Off }),
    }
}

/// F3 was pressed since the last call, with one of our windows in front.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(super) fn f3_pressed() -> bool {
    static DOWN: AtomicBool = AtomicBool::new(false);
    // SAFETY: a plain query.
    let down = unsafe { GetAsyncKeyState(i32::from(VK_F3)) } < 0;
    if DOWN.swap(down, Ordering::Relaxed) || !down {
        return false;
    }
    let mut process = 0;
    // SAFETY: plain queries; room for the answer.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

/// F3 was pressed (in the launcher's look): the next level. The settings
/// menu's key thread (`super::menu`) sees the press, every 10 ms: asked once
/// a frame, a short press fell between two frames at 10 frames a second.
pub(super) fn cycle() {
    set_level(level().next(PANEL_AVAILABLE));
}

/// What the overlay of F3 takes from the top left corner (for the trainer menu beside or below it): its right
/// edge in the high half, its bottom in the low one.
static TAKEN: AtomicU64 = AtomicU64::new(0);

/// The right edge and the bottom of the overlay of F3, (0, 0) while it is off.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(super) fn taken() -> (u32, u32) {
    if level() == Level::Off {
        return (0, 0);
    }
    let both = TAKEN.load(Ordering::Relaxed);
    ((both >> 32) as u32, both as u32)
}

pub(super) fn set_taken(right: u32, bottom: u32) {
    TAKEN.store(u64::from(right) << 32 | u64::from(bottom), Ordering::Relaxed);
}

type Job = Box<dyn FnOnce(&mut Type) -> Layers + Send>;

#[derive(Default)]
struct Shared {
    job: Mutex<Option<Job>>,
    wake: Condvar,
    /// The newest picture and its number; how long the last one took to paint.
    done: Mutex<(u64, Option<Arc<Layers>>, Duration)>,
}

/// A thread that paints pictures from the newest job handed to it (older
/// ones not yet started are dropped).
pub(super) struct Painter {
    shared: Arc<Shared>,
    started: bool,
    name: &'static str,
}

impl Painter {
    pub(super) fn new(name: &'static str) -> Painter {
        Painter { shared: Arc::new(Shared::default()), started: false, name }
    }

    /// Paints `job` on the painter's thread (started at the first job).
    pub(super) fn submit(&mut self, job: Job) {
        if !self.started {
            self.started = true;
            let shared = Arc::clone(&self.shared);
            let _ = std::thread::Builder::new().name(self.name.into()).spawn(move || {
                let mut fonts = Type::new(Box::new(leonida_menu::gdi::GdiSmooth));
                loop {
                    let job = {
                        let mut slot = shared.job.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(job) = slot.take() {
                                break job;
                            }
                            slot = shared.wake.wait(slot).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let began = Instant::now();
                    let layers = job(&mut fonts);
                    let mut done = shared.done.lock().unwrap_or_else(|e| e.into_inner());
                    *done = (done.0 + 1, Some(Arc::new(layers)), began.elapsed());
                }
            });
        }
        *self.shared.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
        self.shared.wake.notify_one();
    }

    /// The newest picture painted and its number.
    pub(super) fn latest(&self) -> Option<(u64, Arc<Layers>)> {
        let done = self.shared.done.lock().unwrap_or_else(|e| e.into_inner());
        done.1.clone().map(|l| (done.0, l))
    }

    /// How long the last picture took to paint.
    pub(super) fn paint_time(&self) -> Duration {
        self.shared.done.lock().unwrap_or_else(|e| e.into_inner()).2
    }

    /// Forgets the pictures (a hidden overlay shows no old one when shown again).
    pub(super) fn clear(&self) {
        self.shared.done.lock().unwrap_or_else(|e| e.into_inner()).1 = None;
    }
}

/// Frame generation as it runs, and why not when asked for.
pub(super) fn frame_generation() -> Fg {
    if crate::fsr::shown_per_frame().is_some() {
        return Fg { running: FgRun::Fsr(facts::fsr_fg()), off_reason: None };
    }
    let per = crate::fg::shown_per_frame();
    if crate::fg::active() && per > 1 {
        return Fg { running: FgRun::Dlss(per, facts::dlss_g()), off_reason: None };
    }
    let dlss_asked = std::env::var("LEONIDA_FRAME_GEN").ok().and_then(|v| v.trim().parse::<u32>().ok()).is_some_and(|n| n > 1);
    let fsr_asked = std::env::var("LEONIDA_FSR_FRAMEGEN").is_ok_and(|v| matches!(v.trim(), "1" | "4" | "auto"));
    let rt = crate::fg::left_off_with_rt();
    let off_reason = if dlss_asked && rt && !crate::fg::active() {
        Some("RT".to_owned())
    } else if dlss_asked && !crate::fg::active() {
        Some("not started".to_owned())
    } else if dlss_asked {
        // Streamline runs and shows no made frames (between loads, or paused).
        Some("idle".to_owned())
    } else if fsr_asked && !crate::fsr::live_swap_chain() {
        Some("not started".to_owned())
    } else if fsr_asked {
        Some("idle".to_owned())
    } else {
        None
    };
    // NVIDIA's driver Smooth Motion, turned on by the launcher with the menu's choice (`LEONIDA_MENU_SMOOTH_MOTION`):
    // the driver makes its frames, so this process can only tell that it was asked for.
    if off_reason.is_none() && !dlss_asked && !fsr_asked && std::env::var("LEONIDA_MENU_SMOOTH_MOTION").is_ok_and(|v| v.trim() == "1") {
        return Fg { running: FgRun::Smooth, off_reason: None };
    }
    Fg { running: FgRun::Off, off_reason }
}

/// The upscaler that made the last picture: ours as noted by the upscale (DLSS with its model, AMD's FSR 4 with the
/// provider it runs, the stretch), else the title's own (FSR 3.1 where it upscales through FidelityFX). None while F3
/// shows nothing (nothing is noted then).
pub(super) fn upscaler() -> Option<leonida_menu::hud::Up> {
    use leonida_menu::hud::Up;
    if !facts::upscale_wanted() {
        return None;
    }
    Some(match facts::upscale() {
        Some((facts::Ran::Dlss, ..)) => Up::Dlss(facts::dlss(), facts::dlss_45(&std::env::var("LEONIDA_DLSS_PRESET").unwrap_or_default())),
        Some((facts::Ran::Fsr4, ..)) => Up::Fsr(facts::fsr4_version()),
        Some((facts::Ran::Stretch, ..)) => Up::Simple,
        None => {
            let series_s = crate::console::current() == crate::console::Console::SeriesS;
            if facts::own_is_fsr(series_s, std::env::var("LEONIDA_FSR_UPSCALER").ok().as_deref()) { Up::GameFsr } else { Up::Own }
        }
    })
}

/// Whether the tracking panel (`overlay::perf`, feature `hud`) shows now: it asks for the upscaler's facts as the
/// pill does, whatever F3 shows.
fn tracking_panel_shows() -> bool {
    #[cfg(feature = "hud")]
    {
        crate::overlay::perf::showing()
    }
    #[cfg(not(feature = "hud"))]
    {
        false
    }
}

/// How often the numbers change.
const EVERY: Duration = Duration::from_millis(500);

/// Whether the diagnostic banner is shown: crash tracing that records the
/// card's breadcrumbs is on (`LEONIDA_D3D12_DRED=1` or `light`, diagnostics
/// builds), which costs many frames a second. `faults`, the play set's, and
/// off show nothing.
pub(super) fn diag_mode() -> bool {
    super::dred_on() || super::dred_light()
}

/// The pill of a presenter.
pub(super) struct Hud {
    painter: Painter,
    overlay: trainer::Overlay,
    next: Instant,
    shown: Level,
    /// Time spent on the present thread since `since`, and frames.
    cost: Duration,
    frames: u32,
    since: Instant,
    logged: Instant,
    /// The diagnostic banner ([`diag_mode`]): its painter, its overlay and
    /// the picture height it was painted for (0: not yet).
    banner: Painter,
    banner_overlay: trainer::Overlay,
    banner_for: (u32, Option<(u32, u32)>),
}

// SAFETY: as `trainer::Overlay`: free-threaded objects, used under the presenter's lock.
unsafe impl Send for Hud {}

impl Hud {
    pub(super) fn new() -> Hud {
        let now = Instant::now();
        Hud {
            painter: Painter::new("F3 pill painter"),
            overlay: trainer::Overlay::idle(),
            next: now,
            shown: Level::Off,
            cost: Duration::ZERO,
            frames: 0,
            since: now,
            logged: now,
            banner: Painter::new("diagnostic banner painter"),
            banner_overlay: trainer::Overlay::idle(),
            banner_for: (0, None),
        }
    }

    /// A frame was presented: F3, and the pill's numbers twice a second.
    pub(super) fn frame(&mut self, height: u32) {
        // The tracking panel reads the upscaler and frame generation as the pill does: the facts stay on while it
        // shows, whatever F3 shows and in the classic look too.
        let tracking = tracking_panel_shows();
        if tracking {
            facts::want_upscale(true);
        }
        // The diagnostic banner, painted once for each picture height (in
        // the classic look too).
        let shown = leonida_menu::shown::get();
        if diag_mode() && height > 0 && self.banner_for != (height, shown) {
            self.banner_for = (height, shown);
            let lang = leonida_menu::i18n::current();
            self.banner.submit(Box::new(move |fonts| {
                hud::layers(hud::paint_diag_banner(lang, height, fonts), hud::scale(height))
            }));
        }
        if classic() {
            return;
        }
        let began = Instant::now();
        let level = level();
        facts::want_upscale(level != Level::Off || tracking);
        if level != self.shown {
            self.shown = level;
            self.painter.clear();
            self.next = began;
        }
        if level != Level::Pill {
            return;
        }
        self.frames += 1;
        if began >= self.next {
            self.next = began + EVERY;
            let fps = f64::from(super::METER_FPS_TENTHS.load(Ordering::Relaxed)) / 10.0;
            if fps > 0.0 {
                let data = PillData {
                    fps,
                    per: crate::fg::shown_per_frame(),
                    badges: hud::badges(upscaler().as_ref(), &frame_generation(), leonida_menu::i18n::current()),
                    shaders_left: crate::pipeline::compiling(),
                    lang: leonida_menu::i18n::current(),
                };
                self.painter.submit(Box::new(move |fonts| hud::layers(hud::paint_pill(&data, height, fonts), hud::scale(height))));
            }
        }
        self.cost += began.elapsed();
        if self.logged.elapsed() >= Duration::from_secs(60) {
            self.logged = Instant::now();
            let frames = self.frames.max(1);
            tracing::info!(
                us_a_frame = format!("{:.1}", self.cost.as_secs_f64() * 1e6 / f64::from(frames)),
                paint_ms = format!("{:.2}", self.painter.paint_time().as_secs_f64() * 1e3),
                "F3 fps pill: its cost on the present thread, and painting on its own thread"
            );
            (self.cost, self.frames, self.since) = (Duration::ZERO, 0, Instant::now());
        }
    }

    /// Records the pill onto `back` (in the copy-destination state, left in it).
    pub(super) fn draw(&mut self, host: &Host, list: &HostList, back: &ID3D12Resource, size: (u32, u32), format: DXGI_FORMAT) {
        // The diagnostic banner first, whatever F3 shows (not over the
        // trainer menu).
        if diag_mode()
            && leonida_menu::work() & leonida_menu::DRAW == 0
            && let Some((version, layers)) = self.banner.latest()
        {
            let origin = hud::diag_banner_origin(size, layers.width);
            self.banner_overlay.draw_picture(host, list, back, size, format, version, layers, origin);
        }
        // (The trainer menu stands against the right side (`super::trainer`): the pill stays with it open.)
        if classic() || level() != Level::Pill {
            return;
        }
        let began = Instant::now();
        let Some((version, layers)) = self.painter.latest() else { return };
        let origin = hud::pill_origin(size.1);
        set_taken(origin.0.max(0) as u32 + layers.width, origin.1 as u32 + layers.height);
        self.overlay.draw_picture(host, list, back, size, format, version, layers, origin);
        self.cost += began.elapsed();
    }
}

/// The badge text for the panel's Picture section: the badges joined.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(super) fn badge_text(badges: &[(String, Chip)]) -> String {
    badges.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join(" \u{b7} ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_style_switch_takes_classic_in_any_case() {
        assert!(classic_value(Some("classic")));
        assert!(classic_value(Some(" Classic ")));
        assert!(!classic_value(Some("new")));
        assert!(!classic_value(None));
    }

    #[test]
    fn a_painter_gives_the_newest_picture() {
        let mut p = Painter::new("test painter");
        assert!(p.latest().is_none());
        p.submit(Box::new(|_| Layers { width: 3, ..Default::default() }));
        let deadline = Instant::now() + Duration::from_secs(5);
        while p.latest().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let (version, layers) = p.latest().expect("painted");
        assert_eq!((version, layers.width), (1, 3));
        p.clear();
        assert!(p.latest().is_none());
    }

    #[test]
    fn badge_text_joins_the_badges() {
        let b = vec![("DLSS 4".to_owned(), Chip::Plain), ("FG off: RT".to_owned(), Chip::Warn)];
        assert_eq!(badge_text(&b), "DLSS 4 \u{b7} FG off: RT");
    }
}
