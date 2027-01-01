//! How the game runs (F3), as the usual engine shows it: a line at the upper left with the frame rate and what makes the picture, then the panel with what
//! holds the frame rate, how even the frames come and the memory, then nothing. The next start begins with the one it was left at.
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use leonida_native_menu::hud::{Fg, FgOff, FgRun, Kinds, Level, Limit, Making, PanelData, PillData, Ram, Tech, Up};
use leonida_native_menu::shown::Live;
use leonida_native_menu::Painter;

use super::Pane;
use super::figures::Figures;
use super::load::Load;
use crate::render::figures::{Made, Runs};
use crate::render::rr::State;
use crate::render;

/// How often there are new numbers.
const EVERY: Duration = Duration::from_millis(500);

/// The names of the sizes in the menu's file (`fps_panel`) and in `LEONIDA_FPS_PANEL`.
const NAMES: [(Level, &str); 3] = [(Level::Off, "off"), (Level::Pill, "small"), (Level::Panel, "full")];

fn named(text: &str) -> Option<Level> {
    let text = text.trim();
    NAMES.iter().enumerate().find(|(i, (_, name))| text.eq_ignore_ascii_case(name) || text == i.to_string()).map(|(_, (level, _))| *level)
}

/// What holds the frame rate, from the numbers of the last seconds. The card has to be busy nearly all the time to be it, and stays it until it is clearly
/// not: a number that wavers does not have the words change.
#[derive(Default)]
struct Holds {
    /// How busy the card is, 0 to 1, smoothed over a few seconds.
    busy: Option<f64>,
    now: Option<Limit>,
}

impl Holds {
    const BUSY_FROM: f64 = 0.88;
    const BUSY_UNDER: f64 = 0.80;
    /// Within this share of the limit it is reached.
    const AT_LIMIT: f64 = 0.96;

    /// `measured`: how busy the card is will be known, if it is not yet.
    fn sample(&mut self, busy: Option<f64>, measured: bool, fps: f64, most: Option<u32>) {
        let at_limit = most.is_some_and(|most| fps >= f64::from(most) * Self::AT_LIMIT);
        let Some(share) = busy else {
            // (That the limit is reached is known without the card.)
            *self = Holds { busy: None, now: (!measured).then_some(if at_limit { Limit::Cap } else { Limit::NotMeasured }) };
            return;
        };
        let busy = self.busy.map_or(share, |before| (before * 5.0 + share) / 6.0);
        self.busy = Some(busy);
        self.now = if busy >= Self::BUSY_FROM {
            Some(Limit::Card)
        } else if at_limit {
            Some(Limit::Cap)
        } else if busy < Self::BUSY_UNDER {
            Some(Limit::Processor)
        } else {
            self.now.filter(|limit| *limit != Limit::Cap)
        };
    }

    /// The same for the settings menu, which says with a reached limit that the PC has room to spare: of a card that is not measured nobody knows that.
    fn for_the_menu(&self) -> Option<Limit> {
        self.now.map(|limit| if limit == Limit::Cap && self.busy.is_none() { Limit::NotMeasured } else { limit })
    }
}

/// The file version of a library that is loaded; none: it is not, or has none.
fn version(name: &str) -> Option<[u16; 4]> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: plain questions with room as large as they say; what the last one points to lies in `data`, which lives until it is read.
    unsafe {
        let module = GetModuleHandleW(wide(name).as_ptr());
        let mut path = vec![0u16; 1024];
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        // (Without a module it would be the program's own.)
        if module.is_null() || n == 0 || n >= path.len() {
            return None;
        }
        let mut data = vec![0u8; GetFileVersionInfoSizeW(path.as_ptr(), &mut 0) as usize];
        if data.is_empty() || GetFileVersionInfoW(path.as_ptr(), 0, data.len() as u32, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut info, mut bytes) = (std::ptr::null_mut(), 0);
        if VerQueryValueW(data.as_ptr().cast(), wide("\\").as_ptr(), &mut info, &mut bytes) == 0 || info.is_null() || (bytes as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let fixed = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (high, low) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
        Some([(high >> 16) as u16, high as u16, (low >> 16) as u16, low as u16])
    }
}

/// The same, kept once it was read: a library that is loaded stays what it is.
fn library(name: &'static str, kept: &'static OnceLock<[u16; 4]>) -> Option<[u16; 4]> {
    kept.get().copied().or_else(|| version(name).map(|v| *kept.get_or_init(|| v)))
}

fn dlss(kept: &'static OnceLock<[u16; 4]>, name: &'static str) -> Tech {
    Tech { family: "DLSS", version: library(name, kept) }
}

/// The name of an upscaler's mode by how much of the picture is drawn for it.
fn mode(part: f32) -> &'static str {
    const MODES: [(f32, &str); 6] = [
        (1.0, "menu.choice.native"),
        (0.77, "menu.choice.ultra_quality"),
        (0.667, "menu.choice.quality"),
        (0.58, "menu.choice.balanced"),
        (0.5, "menu.choice.performance"),
        (0.333, "menu.choice.ultra_performance"),
    ];
    MODES.iter().min_by(|a, b| (a.0 - part).abs().total_cmp(&(b.0 - part).abs())).map_or("", |m| m.1)
}

/// What makes the picture now.
fn making(made: &Made, runs: &Runs, mac: bool) -> Making {
    static SUPER: OnceLock<[u16; 4]> = OnceLock::new();
    static GENERATED: OnceLock<[u16; 4]> = OnceLock::new();
    static AMD: OnceLock<[u16; 4]> = OnceLock::new();
    let up = match made.upscaler.map(|(name, _)| name) {
        // (It is Apple's that answers for it there: docs/macos.md.)
        Some("DLSS") if mac => Up::Other("MetalFX"),
        Some("DLSS") => Up::Dlss(dlss(&SUPER, "nvngx_dlss.dll"), runs.newer_model),
        Some("FSR") => Up::Fsr(library("amd_fidelityfx_upscaler_dx12.dll", &AMD)),
        Some(name) => Up::Other(name),
        None => Up::Own,
    };
    let running = match (runs.each, runs.by) {
        (0, _) => FgRun::Off,
        (each, "DLSS") if mac => FgRun::Other("MetalFX", each + 1),
        (each, "DLSS") => FgRun::Dlss(each + 1, dlss(&GENERATED, "nvngx_dlssg.dll")),
        (_, "FSR") => FgRun::Fsr(Tech { family: "FSR", version: None }),
        (each, name) => FgRun::Other(name, each + 1),
    };
    let off = match (runs.each, runs.asked) {
        (0, 1..) if made.upscaler.is_none() => Some(FgOff::NeedsUpscaler),
        (0, 1..) => Some(FgOff::NotStarted),
        _ => None,
    };
    Making {
        mode: made.upscaler.map(|_| mode(runs.part)),
        neural: None,
        // (Only where it was asked for: whether the last picture had it.)
        reconstruction: match made.reconstruction {
            State::Off => None,
            State::Makes | State::Filtered { .. } => Some(true),
            State::Waits | State::Not(_) => Some(false),
        },
        fg: Fg { running, off },
        up,
    }
}

/// The counter as the panels' thread has it.
pub(super) struct Shown {
    level: Level,
    /// A variable says what this run shows: what F3 does then is not kept.
    forced: bool,
    next: Option<Instant>,
    load: Load,
    holds: Holds,
    numbers: Figures,
    /// It is to be painted anew.
    changed: bool,
}

impl Shown {
    /// As the last run was left (`kept`), or as `LEONIDA_FPS_PANEL` says; the line at a first start.
    pub(super) fn begin(kept: Option<&str>) -> Shown {
        let said = std::env::var("LEONIDA_FPS_PANEL").ok();
        let forced = said.as_deref().and_then(named);
        let level = forced.or_else(|| kept.and_then(named)).unwrap_or(Level::Pill);
        Shown { level, forced: forced.is_some(), next: None, load: Load::default(), holds: Holds::default(), numbers: Figures::default(), changed: true }
    }

    /// The next size: the panel after the line, nothing, and the line again. What the menu's file is to say of it from now on (nothing: as at a first
    /// start); none where this run does not count.
    pub(super) fn next(&mut self) -> Option<Option<&'static str>> {
        self.level = self.level.next(true);
        (self.next, self.changed) = (None, true);
        (!self.forced).then(|| NAMES.iter().find(|(level, _)| *level == self.level && *level != Level::Pill).map(|(_, name)| *name))
    }

    /// When there are new numbers; none while nobody looks.
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }

    /// New numbers, where it is time for them: for itself, or for the settings menu that is open. Whether there are any.
    pub(super) fn look(&mut self, now: Instant, another: bool, menu: bool) -> bool {
        self.changed |= another;
        if self.level == Level::Off && !menu {
            self.next = None;
            return false;
        }
        if self.next.is_some_and(|next| now < next) {
            return false;
        }
        self.next = Some(now + EVERY);
        self.numbers = Figures::of_frames(&render::frames::last_minute());
        // (While somebody asks how busy the card is, each of its lists has a clock: not for the line, which does not say it.)
        if self.level != Level::Panel && !menu {
            self.numbers.waiting = render::pipelines_waiting();
            self.changed = true;
            return true;
        }
        self.load.fill(&mut self.numbers, now);
        self.holds.sample(self.numbers.card.map(|percent| f64::from(percent) / 100.0), render::card_is_measured(), self.fps(), render::frames::most());
        self.changed = true;
        true
    }

    /// Frames of the engine's a second.
    fn fps(&self) -> f64 {
        self.numbers.frame.filter(|&ms| ms > 0.0).map_or(0.0, |ms| 1000.0 / f64::from(ms))
    }

    /// The numbers of the settings menu, and what holds the frame rate.
    pub(super) fn live(&self) -> (Live, Option<Limit>) {
        let shown = (self.fps() * f64::from(render::figures::runs().each + 1)) as f32;
        let vram = self.numbers.card_memory.map(|[has, may]| (has >> 20, may >> 20));
        (Live { fps: Some(shown).filter(|&fps| fps > 0.0), vram }, self.holds.for_the_menu())
    }

    /// The counter, where it is to be painted anew; `Some(None)`: there is none.
    pub(super) fn paint(&mut self, painter: &mut Painter, picture: [u32; 2]) -> Option<Option<Pane>> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let fps = self.fps();
        if self.level == Level::Off || fps <= 0.0 {
            return Some(None);
        }
        let (made, runs) = (render::figures::made(picture), render::figures::runs());
        let (per, making) = (runs.each + 1, making(&made, &runs, super::on_mac()));
        let shaders_left = self.numbers.waiting;
        let painted = if self.level == Level::Pill {
            painter.pill(&PillData { fps, per, making, shaders_left }, picture)
        } else {
            let mb = |bytes: u64| bytes >> 20;
            let kept = render::figures::kept();
            let data = PanelData {
                engine: "f3.engine.native",
                fps,
                per,
                limit: self.holds.now,
                processor: self.numbers.processor.map(|[_, all]| f64::from(all) / 100.0),
                card: self.holds.busy,
                shaders_left,
                times: self.numbers.last.clone(),
                latency: leonida_core::latency::newest(),
                vram: self.numbers.card_memory.map(|[has, may]| (mb(has), mb(may))),
                kinds: Some(Kinds {
                    textures: mb(kept.files + kept.later + kept.free),
                    drawn: mb(kept.drawn),
                    buffers: mb(kept.buffers),
                    rays: mb(render::figures::for_rays()),
                }),
                longest: self.numbers.longest,
                pipelines: Some(render::figures::counted().pipelines).filter(|&n| n > 0),
                ram: self.numbers.memory.map(|[game, free]| Ram { game: mb(game), free: mb(free), total: mb(super::load::all_memory()) }),
                preset: crate::start::shown_as(),
                render: made.upscaler.map(|(_, drawn)| drawn),
                output: made.output,
                making,
                ray_tracing: made.rays,
            };
            painter.panel(&data, picture)
        };
        Some(Some(painted.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs() -> Runs {
        Runs { newer_model: false, part: 2.0 / 3.0, each: 0, asked: 0, by: "DLSS" }
    }

    #[test]
    fn f3_goes_from_the_line_to_the_panel_to_nothing_and_the_next_start_begins_there() {
        let mut shown = Shown::begin(None);
        assert_eq!(shown.level, Level::Pill);
        assert_eq!([(); 3].map(|()| shown.next()), [Some(Some("full")), Some(Some("off")), Some(None)]);
        for (kept, level) in [("off", Level::Off), ("full", Level::Panel), ("2", Level::Panel), ("nonsense", Level::Pill)] {
            assert_eq!(Shown::begin(Some(kept)).level, level, "{kept}");
        }
    }

    /// Where nobody measures how busy the card is, that is said in the place of what holds the frames; where it is only not known yet, nothing is. The counter
    /// names a reached limit there too, the menu does not: it would say that the PC has room to spare.
    #[test]
    fn a_card_that_is_not_measured_is_said_not_to_be() {
        let mut holds = Holds::default();
        holds.sample(None, true, 60.0, Some(60));
        assert_eq!((holds.busy, holds.now, holds.for_the_menu()), (None, None, None));
        for (fps, most, says) in [(42.0, Some(60), Limit::NotMeasured), (59.8, Some(60), Limit::Cap), (59.8, None, Limit::NotMeasured)] {
            holds.sample(None, false, fps, most);
            assert_eq!((holds.busy, holds.now), (None, Some(says)), "{fps} of {most:?}");
            assert_eq!(holds.for_the_menu(), Some(Limit::NotMeasured), "the menu, {fps} of {most:?}");
        }
        holds.sample(Some(0.97), true, 42.0, Some(60));
        assert_eq!((holds.busy, holds.now, holds.for_the_menu()), (Some(0.97), Some(Limit::Card), Some(Limit::Card)));
        let mut spare = Holds::default();
        spare.sample(Some(0.6), true, 59.8, Some(60));
        assert_eq!((spare.now, spare.for_the_menu()), (Some(Limit::Cap), Some(Limit::Cap)), "a card with time to spare");
    }

    #[test]
    fn what_holds_the_frame_rate_does_not_waver() {
        let after = |seconds: &[(f64, f64)]| {
            let mut holds = Holds::default();
            seconds.iter().for_each(|&(busy, fps)| holds.sample(Some(busy), true, fps, Some(60)));
            holds.now
        };
        assert_eq!(after(&[(0.97, 42.0); 6]), Some(Limit::Card));
        assert_eq!(after(&[(0.6, 42.0); 6]), Some(Limit::Processor));
        assert_eq!(after(&[(0.6, 59.8); 6]), Some(Limit::Cap));
        assert_eq!(after(&[(0.95, 42.0), (0.95, 42.0), (0.84, 42.0), (0.84, 42.0)]), Some(Limit::Card));
        let mut holds = Holds::default();
        holds.sample(None, true, 40.0, None);
        assert!(holds.now.is_none());
    }

    #[test]
    fn the_picture_is_named_as_it_is_made() {
        let mut made = Made { output: [2560, 1440], upscaler: Some(("DLSS", [1706, 960])), ..Default::default() };
        let of = |made: &Made, runs: &Runs| {
            let m = making(made, runs, false);
            (m.tags(|key| key).into_iter().map(|(text, _)| text).collect::<Vec<_>>(), m.mode, m.reconstruction)
        };
        // (The library is not loaded here: the family alone.)
        assert_eq!(of(&made, &runs()), (vec!["DLSS".to_owned()], Some("menu.choice.quality"), None));
        assert_eq!(of(&made, &Runs { newer_model: true, each: 1, asked: 1, ..runs() }).0, ["DLSS 4.5", "FG 2x"]);
        // Each generator has its own name.
        let by = |by| making(&made, &Runs { each: 2, asked: 2, by, ..runs() }, false).fg.running.name();
        assert_eq!(["DLSS", "FSR", "MVFG", "DittoSR", "XeFG"].map(|name| by(name).unwrap()), ["DLSS FG 3x", "FSR FG", "MVFG FG 3x", "DittoSR FG 3x", "XeFG FG 3x"]);
        let on_a_mac = making(&made, &Runs { newer_model: true, each: 1, asked: 1, ..runs() }, true);
        assert_eq!((on_a_mac.up.name(), on_a_mac.fg.running.name()), (Some("MetalFX".to_owned()), Some("MetalFX FG 2x".to_owned())));
        made.reconstruction = State::Not("no rays".into());
        assert_eq!(of(&made, &runs()).2, Some(false));
        (made.upscaler, made.reconstruction) = (None, State::Off);
        let (tags, mode, _) = of(&made, &Runs { asked: 1, ..runs() });
        assert_eq!((tags.len(), mode), (1, None), "asked for, and not without an upscaler: {tags:?}");
        assert_eq!([1.0, 0.77, 0.58, 0.5, 1.0 / 3.0].map(mode_of), ["native", "ultra_quality", "balanced", "performance", "ultra_performance"]);
    }

    fn mode_of(part: f32) -> &'static str {
        mode(part).trim_start_matches("menu.choice.")
    }

    #[test]
    fn a_library_of_windows_has_a_version() {
        assert!(version("kernel32.dll").is_some_and(|v| v[0] >= 6) && version("not there.dll").is_none());
    }
}
