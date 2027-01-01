//! The layer's settings for the title (`leonida_game::settings`): the
//! settings file beside the saves, the values it gives put into the
//! title's settings blocks at the title's own points, and the menu over
//! the game that changes them (F10, [`input`]).
//!
//! How a value reaches the title: at the entry of every
//! `frame_settings_mgr_apply` ([`applying`]), the block the title is about
//! to make current gets every value of ours, so the boot apply has them
//! before anything reads them. What this run puts in is fixed at the start
//! for an option that takes effect at the next start. An option that takes
//! effect while the title runs is changed the way the title's menu pages
//! change a setting: at the entry of the condition of the settings
//! manager's update ([`asking`]), which the title asks every frame, a copy
//! of the current block with the new value goes to the manager's set. The set keeps it as
//! pending, which the update then commits through the apply, or, for a
//! field of the title's restart list, as restart-pending with a frame
//! reset asked for, which the render thread commits at its next frame
//! boundary before it makes the renderer's resources again
//! (`leonida_game::settings::When::Reset`).

mod by_room;
mod by_words;
mod cards;
mod choices;
mod extra;
mod file;
mod fps_panel;
pub mod highlights;
pub(crate) mod leave;
mod live;
mod look;
mod looks;
mod menu;
mod online;
pub use online::asked as online_asked;
pub mod recommend;
mod share;
mod tune;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use leonida_game::hooks::SettingsManager;
use leonida_game::settings::{
    BLOCK_SIZE, Color, Kind, Neural, OBJECT_DISTANCE, PS5_PRO, PS5_PRO_KEPT_BY_TITLE, SETTINGS, Setting, Target, When, of_ps5_pro,
    size, size_of,
};

pub use menu::{
    BACK, COMPARE, CONFIRM, DOWN, FIRST_PERSON, LEFT, MouseAct, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, TOGGLE, UP,
    from_pad, input_with_state, is_open, mouse as menu_mouse,
};
#[cfg(test)]
pub(crate) use menu::{SWALLOW_MAX, Swallow};
pub(crate) use menu::trainer_key_text;

/// An option's value: one of its choices, or `None`, the title's own (the
/// layer's, for one of the layer's options).
type Pick = Option<usize>;

struct Opt {
    def: &'static Setting,
    /// The file's value.
    wanted: Pick,
    /// What this run puts into the title: the file's value at the start for
    /// an option that takes effect at the next start, the last one given to
    /// the title for one that takes effect at once.
    running: Pick,
    /// A change of an option that takes effect at once, waiting for the
    /// manager's next update.
    queued: Option<Pick>,
    /// The title's own value as its blocks carry it where ours is not in
    /// them (read at its first apply for every option).
    title: Option<f64>,
    /// The environment's value, when a variable fixes the option: its text
    /// and the number.
    env: Option<(String, f64)>,
    /// The output size's automatic value, what `default` gives it
    /// ([`auto_output`]), and that of the texture upgrades a frame while it
    /// goes by the card's memory ([`by_room`]); `None` for the other options
    /// and where the monitor is not known.
    auto: Option<f64>,
    /// What this run's picture preset gives the option while it is at
    /// `default` ([`PS5_PRO`], [`take_preset`]), or a run without ray tracing
    /// ([`without_rays`]).
    preset: Option<f64>,
    /// The console's own value, where the title may have saved the preset's in
    /// its own settings file in an earlier run ([`PS5_PRO_KEPT_BY_TITLE`]).
    own: Option<f64>,
}

impl Opt {
    /// How many of its choices, in their order, the menu shows: those above
    /// what holds the option ([`held`]) are left out.
    fn shown(&self) -> usize {
        match self.most(Free::now()) {
            Some(most) => self.def.choices.iter().take_while(|c| c.value <= most).count(),
            None => self.def.choices.len(),
        }
    }

    /// The most the option is let to have; none where nothing holds it.
    fn most(&self, free: Free) -> Option<f64> {
        held(self.def.key, self.title, free).map(|(most, ..)| most)
    }

    /// `pick`, brought down to the highest choice [`held`] lets the option
    /// have; the log says it ([`clamp_ultra_setting`]).
    fn within_hold(&self, pick: Pick, free: Free) -> Pick {
        let asked = pick.map(|i| self.def.choices[i].value)?;
        match clamp_ultra_setting(self.def.key, Some(asked), self.title, free) {
            Some(most) if most < asked => self.def.choices.iter().rposition(|c| c.value <= most),
            _ => pick,
        }
    }

    /// The number this run writes, if any.
    fn written(&self) -> Option<f64> {
        if let (Target::OutputSize { .. }, Some(&(w, h))) = (self.def.target, FALLEN_BACK.get()) {
            return Some(size(w, h));
        }
        self.env
            .as_ref()
            .map(|e| e.1)
            .or_else(|| self.running.map(|i| self.def.choices[i].value))
            .or(self.preset)
            .or(self.auto)
    }

    /// Whether [`Opt::preset`] is what a run without ray tracing gives it ([`without_rays`]).
    fn without_rays(&self) -> bool {
        WITHOUT_RAYS.load(Ordering::Relaxed) && WITHOUT_RAYS_VALUES.iter().any(|(key, _)| *key == self.def.key)
    }

    /// When a change takes effect in this run. One of the layer's own
    /// options does not go through the title's settings manager.
    fn when(&self, live: bool) -> When {
        match self.def.when {
            _ if matches!(self.def.target, Target::HudPlacement | Target::HudScale)
                && leonida_gpu::hud_layout::virtual_hud() =>
            {
                if leonida_gpu::hud_layout::live() {
                    When::Reset
                } else {
                    When::Start("the experimental HUD frame reset is unavailable")
                }
            }
            _ if self.def.target == Target::HudPlacement && wide_on()
                || self.def.target == Target::HudScale && wide_ran() =>
            {
                When::Start("a wide screen's interface is laid out once, at the start")
            }
            When::Now | When::Reset if !live && self.def.target.in_block() => {
                When::Start("no hook of the condition of the settings manager's update")
            }
            When::Now | When::Reset if let Some(why) = live::waits(self.def.target) => When::Start(why),
            When::Reset if matches!(self.def.target, Target::Upscaler | Target::UpscalerScale) && !leonida_gpu::dlss::live() => {
                When::Start("neither DLSS nor FSR is there, no hook of the title's frame reset, or a change waits for the next start on this card (LEONIDA_UPSCALER_RESET_LATER)")
            }
            w => w,
        }
    }

    fn text(&self, pick: Pick) -> String {
        match pick {
            Some(i) => self.def.choices[i].text.to_owned(),
            None if let Some(v) = self.preset => {
                let whose = if self.without_rays() { "ray tracing off:" } else { "PS5 Pro" };
                format!("default ({whose} {})", self.number(v))
            }
            None if let Some(v) = self.auto => format!("default (auto {})", self.number(v)),
            None if let Some(ours) = self.def.target.layer_default() => format!("default ({ours})"),
            None => match self.title {
                Some(v) => format!("title ({})", self.number(v)),
                None => "title".to_owned(),
            },
        }
    }

    /// A number as its choice's text if one has it.
    fn number(&self, v: f64) -> String {
        if let Some(c) = self.def.choices.iter().find(|c| (c.value - v).abs() < 1e-4) {
            return c.text.to_owned();
        }
        if let Target::OutputSize { .. } = self.def.target {
            let (w, h) = size_of(v);
            return format!("{w}x{h}");
        }
        let t = format!("{v:.3}");
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

struct State {
    path: PathBuf,
    file: file::File,
    opts: Vec<Opt>,
    menu: menu::Menu,
    /// The title's settings manager as the hooks found it, and whether its
    /// update is hooked (changes at once).
    manager: Option<&'static SettingsManager>,
    live: bool,
    /// The title's first apply was seen.
    applied: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// A change waits for the manager's update: the one thing the update's
/// hook reads while none does.
static QUEUED: AtomicBool = AtomicBool::new(false);
/// The title's settings manager update's condition was hooked: a change
/// made while the title runs takes effect at once, and [`asking`] runs
/// every frame (the LOD scale's hold rides on it).
static LIVE: AtomicBool = AtomicBool::new(false);
/// The world LOD scale the object detail distance (`OBJECT_DISTANCE`) asked for, as f32 bits (`0` =
/// nothing asked): the title's LOD start-up stores 1.0 over it and a
/// subsystem init 0.0, and its per-frame consumer divides by it, so
/// [`lod_scale_once`] puts the asked value back.
static LOD_WANT: AtomicU32 = AtomicU32::new(0);
/// Where the title keeps that scale in the image (the table's global; `0`
/// until `apps/leonida` `hooks.rs` `lod_scale` installed it).
static LOD_SCALE_AT: AtomicUsize = AtomicUsize::new(0);
/// Corrections said so far, to the log's sixteen lines a run.
static LOD_SAID: AtomicU8 = AtomicU8::new(0);
/// Whether the F10 settings menu overlay is currently open (lock-free read).
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// The holds lifted by the player's variables ([`held`]), each set to `1`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Free {
    local: bool,
    gi_ultra: bool,
}

impl Free {
    /// `LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL` and `LEONIDA_RT_GI_ULTRA`, read
    /// once.
    fn now() -> Free {
        static FREE: OnceLock<Free> = OnceLock::new();
        *FREE.get_or_init(|| {
            let on = |var: &str| std::env::var(var).is_ok_and(|v| v.trim() == "1");
            Free {
                local: on("LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL"),
                gi_ultra: on("LEONIDA_RT_GI_ULTRA"),
            }
        })
    }
}

/// The most the option `key` is let to have, above which the title's picture
/// is reported to break, why, and the variable that lets it run; `None`:
/// nothing holds it. `title` is the title's own value (unused today). The
/// menu and the launcher do not show what is above; only the log says it.
///
/// - `rt_local_shadows`: above Low, lamps cast blocky tiles and dark spots
///   indoors, whatever value the title starts with.
/// - `global_illumination_quality`: at Ultra, white fog outdoors.
///
/// `tree_quality` is free: above Medium trees at some distance were gone, until
/// `apps/leonida/src/trees.rs` kept them. So is `imposter_quality`: its two
/// numbers (tables at +0x615a110 and +0x5fc6ef0) are read where one of four
/// levels is picked for the stand-in's picture (+0xc7034a, +0xea1c30 and
/// +0xea1c38), at no distance of a tree's.
fn held(key: &str, _title: Option<f64>, free: Free) -> Option<(f64, &'static str, &'static str)> {
    match key {
        // Low, the console's own: the title's value read at its first apply
        // can be one an earlier run saved in the title's own settings, so it
        // is not taken as the most.
        "rt_local_shadows" if !free.local => {
            Some((0.0, "local lights cast blocky tiles and dark spots above Low", "LEONIDA_RT_LOCAL_SHADOWS_ABOVE_RETAIL"))
        }
        "global_illumination_quality" if !free.gi_ultra => {
            Some((2.0, "above it outdoor white fog appears", "LEONIDA_RT_GI_ULTRA"))
        }
        _ => None,
    }
}

/// What goes into the title for the option `key`: `written`, ours (`None`:
/// the title's own stays), brought down to what [`held`] lets it have. Said in
/// the log once for each option.
fn clamp_ultra_setting(key: &str, written: Option<f64>, title: Option<f64>, free: Free) -> Option<f64> {
    let Some((most, why, var)) = held(key, title, free) else { return written };
    if !written.or(title).is_some_and(|v| v > most) {
        return written;
    }
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if !said.iter().any(|k| k == key) {
        said.push(key.to_owned());
        println!("settings       {key} held at {most}: {why} ({var}=1 lets it run)");
    }
    Some(most)
}

/// What `rt_local_shadows` was at the title's first apply ([`LocalPool`]).
static LOCAL_POOL: AtomicU8 = AtomicU8::new(LocalPool::NotYet as u8);

/// The title makes the scene its local shadows are traced in once, at its first apply, with one
/// list of instances at Low and more above it. A change between the two later in the run does not
/// hold: turned up, the passes read past the one list; turned down, lists that the scene still
/// fills shrink under it and the heap breaks. Either ends the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum LocalPool {
    NotYet,
    Low,
    AboveLow,
}

impl LocalPool {
    /// Of a first apply at `value`.
    fn made_at(value: f64) -> LocalPool {
        if value <= 0.0 { LocalPool::Low } else { LocalPool::AboveLow }
    }

    fn now() -> LocalPool {
        match LOCAL_POOL.load(Ordering::Relaxed) {
            v if v == LocalPool::Low as u8 => LocalPool::Low,
            v if v == LocalPool::AboveLow as u8 => LocalPool::AboveLow,
            _ => LocalPool::NotYet,
        }
    }
}

/// `v` for the option `key`, with `rt_local_shadows` kept on the side of Low it started the run
/// on: at Low, or at the least above it.
fn within_local_pool(key: &str, v: Option<f64>, pool: LocalPool) -> Option<f64> {
    match (key, pool, v) {
        ("rt_local_shadows", LocalPool::Low, Some(v)) if v > 0.0 => Some(0.0),
        ("rt_local_shadows", LocalPool::AboveLow, Some(v)) if v <= 0.0 => Some(1.0),
        _ => v,
    }
}

pub(crate) fn menu_open() -> bool {
    MENU_OPEN.load(Ordering::Relaxed)
}

/// Whether the keys pressed now are none of the title's: the F1 menu is open, or a line is typed
/// over the game for an online session.
pub(super) fn keyboard_taken() -> bool {
    menu_open() || online::chatting()
}

pub(crate) use cards::font_source;
pub(crate) use cards::menu_width;
pub(crate) use online::{chat_key, draft};

pub(super) fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::Relaxed);
}

/// Held by the tests that open the menu, or what stands in its place: whether it is open is the process's.
#[cfg(test)]
fn test_menu_lock() -> std::sync::MutexGuard<'static, ()> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub(crate) fn set_menu_open_for_test(open: bool) {
    set_menu_open(open);
}

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn output_size_alias(text: &str) -> &str {
    let t = text.trim();
    if t.eq_ignore_ascii_case("4k") || t.eq_ignore_ascii_case("2160p") {
        "3840x2160"
    } else if t.eq_ignore_ascii_case("1440p") {
        "2560x1440"
    } else if t.eq_ignore_ascii_case("1080p") {
        "1920x1080"
    } else if t.eq_ignore_ascii_case("936p") {
        "1664x936"
    } else if t.eq_ignore_ascii_case("720p") {
        "1280x720"
    } else {
        t
    }
}

/// The choice of `s` whose text is `value` (any case) or whose number it
/// is; `Some(None)` for `default`, `None` if it is neither.
fn parse(s: &Setting, value: &str) -> Option<Pick> {
    if value.eq_ignore_ascii_case("default") {
        return Some(None);
    }
    let lookup = if matches!(s.target, Target::OutputSize { .. }) {
        output_size_alias(value)
    } else {
        value
    };
    if let Some(i) = s
        .choices
        .iter()
        .position(|c| c.text.eq_ignore_ascii_case(lookup))
    {
        return Some(Some(i));
    }
    let n = value.parse::<f64>().ok()?;
    s.choices
        .iter()
        .position(|c| (c.value - n).abs() < 1e-4)
        .map(Some)
}

/// A level of neural rendering as `LEONIDA_DLSS_NR_LEVEL` gives it: `x2`,
/// `2x` or `2`; out of range, the nearest level; no number, none.
fn neural_level(text: &str) -> Option<f64> {
    let t = text.trim();
    let number = t.strip_prefix(['x', 'X']).or_else(|| t.strip_suffix(['x', 'X'])).unwrap_or(t);
    number.parse::<u32>().ok().map(|v| f64::from(v.clamp(1, 3)))
}

/// The environment's value for `s`, if a variable fixes it.
fn env(s: &Setting) -> Option<(String, f64)> {
    let var = s.env?;
    let text = if matches!(s.target, Target::OutputSize { .. }) {
        ["LEONIDA_NATIVE_OUTPUT", "LEONIDA_NATIVE_SIZE", var]
            .into_iter()
            .find_map(|name| std::env::var(name).ok())?
    } else {
        std::env::var(var).ok()?
    };
    let value = match s.target {
        // One of the option's own values, by its text (as `settings.ini`
        // takes it), or a part of the output's size.
        Target::UpscalerScale => {
            let t = text.trim();
            s.choices
                .iter()
                .find(|c| c.text.eq_ignore_ascii_case(t))
                .map(|c| c.value)
                .or_else(|| t.parse::<f64>().ok().filter(|v| (0.33..=1.0).contains(v)))
        }
        Target::Field { .. } => text
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|r| (1..=1000).contains(r))
            .map(f64::from),
        // One of the option's own values, by its text, or its number; off
        // (`off` or `0`) also leaves the title's upscaler unhooked
        // (`leonida_gpu::dlss::wanted`).
        Target::Upscaler | Target::FrameGenerator => match text.trim() {
            "0" if s.target == Target::Upscaler => Some(0.0),
            "1" => Some(1.0),
            "2" => Some(2.0),
            "3" => Some(3.0),
            "4" if s.target == Target::FrameGenerator => Some(4.0),
            "5" if s.target == Target::FrameGenerator => Some(5.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // A strength from 0 to 1, or off.
        Target::Sharpening => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (0.0..=1.0).contains(v)),
        },
        // As `leonida_gpu::dlssnr` takes them.
        Target::NeuralRendering => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        Target::NeuralStrength(Neural::Skin) | Target::NeuralLocalTone if text.trim().eq_ignore_ascii_case("auto") => {
            Some(-1.0)
        }
        Target::NeuralStrength(_) | Target::NeuralLocalTone => {
            text.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
        }
        Target::NeuralStyle => text.trim().parse::<u32>().ok().filter(|v| *v < 3).map(f64::from),
        Target::NeuralLevel => neural_level(&text),
        // One of the option's own values, by its text, or a part of the output's size.
        Target::NeuralScale => {
            let t = text.trim();
            let named = s.choices.iter().find(|c| c.text == t).map(|c| c.value);
            named.or_else(|| t.parse::<f64>().ok().filter(|v| (0.25..=1.0).contains(v)))
        }
        Target::FrameWarp | Target::RayReconstruction | Target::RayRegeneration | Target::RawReflections | Target::FramePacer => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" => Some(0.0),
            "1" | "on" | "true" | "yes" => Some(1.0),
            // (On, by the other rules: `leonida_gpu::frame` reads which.)
            "steady" if s.target == Target::FramePacer => Some(1.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        Target::Exposure => match text.trim() {
            t if t.eq_ignore_ascii_case("off") => Some(0.0),
            t => t.parse::<f64>().ok().filter(|v| (-2.0..=2.0).contains(v)),
        },
        // A number in the filter's range (a colour also by its name, a
        // strength also off).
        Target::Color(part) => color_value(part, s.choices, &text),
        // One of the option's own values, by its text.
        Target::HudPlacement | Target::HudScale | Target::Reflex => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(text.trim())).map(|c| c.value),
        // The same, or the variable's numbers: 0 none, 1 or 2 one picture
        // to each frame, 3 two, 4 three, 5 four, 6 five.
        Target::FrameGeneration => match text.trim() {
            "0" => Some(0.0),
            "1" | "2" => Some(1.0),
            "3" => Some(2.0),
            "4" => Some(3.0),
            "5" => Some(4.0),
            "6" => Some(5.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // One of the title's sizes, by its text (`2560x1440`) or shorthand (`1440p`).
        Target::OutputSize { .. } => {
            let key = output_size_alias(&text);
            s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(key)).map(|c| c.value)
        }
        // The levels down, 0 to 2 (0 or 1 for a switch), or one of the
        // option's own values.
        Target::TextureDetail | Target::FirstPerson => match text.trim() {
            "0" => Some(0.0),
            "1" => Some(1.0),
            "2" if s.target == Target::TextureDetail => Some(2.0),
            t => s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)).map(|c| c.value),
        },
        // Any number of degrees between the least and the most of the option's.
        Target::FirstPersonFov => {
            let (least, most) = (s.choices.first()?.value, s.choices.last()?.value);
            text.trim().parse::<f64>().ok().filter(|v| (least..=most).contains(v))
        }
        Target::PicturePreset => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "default" => Some(0.0),
            "1" | "ps5-pro" => Some(1.0),
            _ => None,
        },
        Target::CrowdDensity | Target::TrafficDensity => parse_scale_env(&text, 0.0, 1.50),
        // The megabytes left under which it is shown: 0 never. What is no number is the default there.
        Target::MemoryWarning => text.trim().parse::<u64>().ok().map(|mb| f64::from(u8::from(mb != 0))),
        // One of the option's own values, by its text or its number.
        Target::PerfAlerts | Target::SharpAtSpeed => parse(s, text.trim()).flatten().map(|i| s.choices[i].value),
        Target::TextureSharpness => leonida_gpu::parse_texture_sharpness(&text).map(f64::from),
        // (A ratio is on, `leonida_gpu` `firefly/temporal.rs`.)
        Target::ReflectionSparkles => leonida_gpu::reflection_sparkles_variable(&text).map(|on| f64::from(u8::from(on))),
        Target::HdrPaperWhite => leonida_gpu::hdr::parse_paper_white(&text).map(f64::from),
        Target::FrameWarpReach => leonida_gpu::framewarp::parse_reach(&text).map(f64::from),
        Target::Hdr
        | Target::NeuralAutoMask
        | Target::NeuralKeepLights
        | Target::NeuralForce
        | Target::NvapiCvv
        | Target::Trainer
        | Target::UltimateEdition
        | Target::NoVignette
        | Target::EffectVignettes
        | Target::NoLetterbox
        | Target::FullReflections
        | Target::DepthOfField
        | Target::HeatHaze
        | Target::QuietBehind
        | Target::Anisotropic16 => match text.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "false" | "no" => Some(0.0),
            "1" | "on" | "true" | "yes" => Some(1.0),
            _ => None,
        },
        Target::Language => {
            let trimmed = text.trim();
            if trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("system") {
                Some(-1.0)
            } else {
                leonida_core::i18n::language_tag(trimmed)
                    .and_then(|tag| s.choices.iter().find(|c| c.text.eq_ignore_ascii_case(tag)))
                    .map(|c| c.value)
            }
        }
    };
    match value {
        Some(v) => Some((text.trim().to_owned(), v)),
        None => {
            tracing::warn!("settings: {var}={text} is not a value this option takes, not used");
            None
        }
    }
}

/// A factor as a variable gives it, between `min` and `max`: `75%` or `0.75`.
fn parse_scale_env(text: &str, min: f64, max: f64) -> Option<f64> {
    let t = text.trim();
    let v = if let Some(pct) = t.strip_suffix('%') {
        pct.trim().parse::<f64>().ok()? / 100.0
    } else {
        t.parse::<f64>().ok()?
    };
    (v.is_finite() && (min..=max).contains(&v)).then_some(v)
}

/// The layer's filter a colour option sets.
fn color_part(part: Color) -> leonida_gpu::color::Part {
    use leonida_gpu::color::Part;
    match part {
        Color::Saturation => Part::Saturation,
        Color::Contrast => Part::Contrast,
        Color::Warmth => Part::Warmth,
        Color::TintHue => Part::TintHue,
        Color::TintStrength => Part::TintStrength,
        Color::Cine => Part::Cine,
        Color::TwoStrip => Part::TwoStrip,
        Color::Clarity => Part::Clarity,
        Color::Sharpness => Part::Sharpness,
        Color::ShadowHue => Part::ShadowHue,
        Color::LightHue => Part::LightHue,
        Color::Split => Part::Split,
        Color::NeutralGreys => Part::NeutralGreys,
        Color::Grain => Part::Grain,
        Color::Vignette => Part::Vignette,
    }
}

/// A colour option's value from its text: a number in the filter's range
/// (`+0.4` as `0.4`), `off` for a strength, and for a colour one of its
/// names or a hue in degrees.
fn color_value(part: Color, choices: &[leonida_game::settings::Choice], text: &str) -> Option<f64> {
    let t = text.trim();
    if let Some(c) = choices.iter().find(|c| c.text.eq_ignore_ascii_case(t)) {
        return Some(c.value);
    }
    if t.eq_ignore_ascii_case("off") && part.is_strength() {
        return Some(0.0);
    }
    let (low, high) = color_part(part).range();
    t.trim_start_matches('+')
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (f64::from(low)..=f64::from(high)).contains(v))
}

/// Gives the layer the value of one of its own options that takes effect
/// while the title runs (`None`: its default); nothing for the others.
fn ours(target: Target, value: Option<f64>) {
    use leonida_gpu::reflex::{self, Mode};
    match target {
        Target::Reflex => reflex::set(match value {
            Some(0.0) => Mode::Off,
            Some(2.0) => Mode::Boost,
            _ => Mode::On,
        }),
        // (On where nothing is asked for, as `layer_default` says; the variable's own `0` comes here as 0.)
        Target::FramePacer => leonida_gpu::frame::ask_pacer(value != Some(0.0)),
        Target::FrameGeneration => {
            leonida_gpu::dlssfg::ask(value.unwrap_or(0.0) as u32);
        }
        Target::Upscaler => leonida_gpu::dlss::ask_upscaler(value.map(|v| v as u32)),
        Target::UpscalerScale => leonida_gpu::dlss::ask_scale(value.unwrap_or(leonida_gpu::dlss::DEFAULT_SCALE)),
        Target::Sharpening => leonida_gpu::sharpen::ask(value.unwrap_or(0.0)),
        Target::NeuralRendering => leonida_gpu::dlssnr::ask(value == Some(1.0)),
        Target::NeuralStrength(part) => leonida_gpu::dlssnr::ask_strength(
            match part {
                Neural::Intensity => leonida_gpu::dlssnr::INTENSITY,
                Neural::Tone => leonida_gpu::dlssnr::TONE,
                Neural::Structure => leonida_gpu::dlssnr::STRUCTURE,
                Neural::Skin => leonida_gpu::dlssnr::SKIN,
            },
            value.map(|v| v as f32),
        ),
        Target::NeuralStyle => leonida_gpu::dlssnr::ask_style(value.map(|v| v as u32)),
        Target::NeuralLevel => leonida_gpu::dlssnr::ask_level(value.map(|v| v as u32)),
        Target::NeuralScale => leonida_gpu::dlssnr::ask_scale(value.map(|v| v as f32)),
        Target::NeuralLocalTone => leonida_gpu::dlssnr::ask_local_tone(value.map(|v| v as f32)),
        Target::NeuralAutoMask => leonida_gpu::dlssnr::ask_auto_mask(value == Some(1.0)),
        Target::NeuralKeepLights => leonida_gpu::dlssnr::ask_keep_lights(value == Some(1.0)),
        Target::NeuralForce => leonida_gpu::dlssnr::ask_force(value == Some(1.0)),
        Target::FrameWarp => leonida_gpu::framewarp::ask(value == Some(1.0)),
        Target::FrameWarpReach => leonida_gpu::framewarp::ask_reach(value.map(|v| v as f32)),
        Target::RayReconstruction => leonida_gpu::rr::ask(value == Some(1.0)),
        Target::RayRegeneration => leonida_gpu::regeneration::ask(value == Some(1.0)),
        Target::RawReflections => leonida_gpu::rr::raw::ask(value == Some(1.0)),
        Target::Exposure => leonida_gpu::planes::ask_exposure(value.unwrap_or(0.0)),
        Target::Color(part) => leonida_gpu::color::ask(color_part(part), value),
        Target::HudPlacement => leonida_gpu::hud_layout::ask_placement(value.unwrap_or(0.0)),
        Target::HudScale => leonida_gpu::hud_layout::ask_scale(value.unwrap_or(1.0)),
        Target::FrameGenerator => leonida_gpu::dlssfg::ask_generator(value.map(|v| v as u32)),
        Target::TextureDetail => leonida_gpu::cardmem::ask_texture_drop(value.unwrap_or(0.0) as u32),
        Target::NvapiCvv => leonida_gpu::nvapi::ask(value.is_some_and(|v| v >= 0.5)),
        // Read once, with the title's question for HDR.
        Target::Hdr => leonida_gpu::hdr::ask_hdr(value.is_some_and(|v| v >= 0.5)),
        Target::HdrPaperWhite => leonida_gpu::hdr::ask_paper_white(value.map(|v| v as f32)),
        Target::FirstPerson => crate::firstperson::set(value == Some(1.0)),
        Target::FirstPersonFov => crate::firstperson::set_fov(value),
        // Asked for before the title runs ([`no_vignette`], [`effect_vignettes`], [`no_letterbox`], [`full_reflections`],
        // [`sharp_at_speed`]), and taken by their hooks as they change ([`taken_by`]).
        Target::NoVignette
        | Target::EffectVignettes
        | Target::NoLetterbox
        | Target::FullReflections
        | Target::SharpAtSpeed => live::tell(target, value),
        // Taken before the title runs ([`effects_kept`]).
        Target::DepthOfField | Target::HeatHaze => {}
        Target::ReflectionSparkles => leonida_gpu::ask_reflection_sparkles(value.map(|v| v != 0.0)),
        Target::CrowdDensity => crate::population::set_crowd(value.map(|v| v as f32)),
        Target::TrafficDensity => crate::population::set_traffic(value.map(|v| v as f32)),
        Target::PerfAlerts => {
            use leonida_gpu::overlay::advisor::{Mode, set_mode};
            set_mode(Mode::from_setting(value));
        }
        Target::MemoryWarning => leonida_gpu::ask_memory_warning(value != Some(0.0)),
        Target::QuietBehind => {
            #[cfg(windows)]
            crate::quiet::quiet_behind(value == Some(1.0));
        }
        Target::TextureSharpness => leonida_gpu::ask_texture_sharpness(value.unwrap_or(1.0) as u32),
        Target::Anisotropic16 => leonida_gpu::ask_aniso_16(value != Some(0.0)),
        // Off or on from the next sample of the menu's thread on (`leonida_menu::set_trainer`).
        Target::Trainer => leonida_menu::set_trainer(value == Some(1.0)),
        // Asked by the title with its add-ons, at its start.
        Target::UltimateEdition => crate::modules::xstore::set_ultimate_edition(value == Some(1.0)),
        Target::Language => {
            const LANG_TAGS: [&str; 11] =
                ["en", "de", "fr", "pl", "tr", "zh-CN", "zh-TW", "es", "pt-BR", "ru", "it"];
            let tag = match value {
                Some(v) if v >= 0.0 => LANG_TAGS.get(v as usize).copied(),
                _ => None,
            };
            leonida_core::i18n::set_language(tag);
        }
        // Taken at the start ([`take_preset`]).
        Target::PicturePreset => {}
        Target::Field { .. } | Target::OutputSize { .. } => {}
    }
}

fn display_choice(target: Target, text: &str) -> String {
    if target == Target::Language {
        return leonida_core::i18n::language_name(text).unwrap_or(text).to_owned();
    }
    let key = match text {
        "off" => Some("menu.choice.off"),
        "on" => Some("menu.choice.on"),
        "low" => Some("menu.choice.low"),
        "medium" => Some("menu.choice.medium"),
        "high" => Some("menu.choice.high"),
        "ultra" => Some("menu.choice.ultra"),
        "native" => Some("menu.choice.native"),
        "ultra quality" => Some("menu.choice.ultra_quality"),
        "quality" => Some("menu.choice.quality"),
        "balanced" => Some("menu.choice.balanced"),
        "performance" => Some("menu.choice.performance"),
        "ultra performance" => Some("menu.choice.ultra_performance"),
        "boost" => Some("menu.choice.boost"),
        "soft" => Some("menu.choice.soft"),
        "full" => Some("menu.choice.full"),
        "1 level down" => Some("menu.choice.1_level_down"),
        "2 levels down" => Some("menu.choice.2_levels_down"),
        "auto" => Some("menu.choice.auto"),
        "always" => Some("menu.choice.always"),
        "unlimited" => Some("menu.choice.unlimited"),
        "red" => Some("menu.choice.red"),
        "orange" => Some("menu.choice.orange"),
        "gold" => Some("menu.choice.gold"),
        "green" => Some("menu.choice.green"),
        "teal" => Some("menu.choice.teal"),
        "blue" => Some("menu.choice.blue"),
        "violet" => Some("menu.choice.violet"),
        "rose" => Some("menu.choice.rose"),
        "centered" => Some("menu.choice.centered"),
        "screen edges" => Some("menu.choice.screen_edges"),
        "style 1" | "style 2" | "style 3" => {
            return leonida_core::i18n::format("menu.choice.style", &[&text.trim_start_matches("style ")]);
        }
        // Names, written as their makers do.
        "ps5-pro" => return "PS5 Pro".to_owned(),
        "dlss" => return "DLSS".to_owned(),
        "fsr" => return "FSR".to_owned(),
        "dittosr" | "ditto" => return "DittoSR".to_owned(),
        "mvfg" => return "MVFG".to_owned(),
        "xess" => return "XeSS".to_owned(),
        "xefg" => return "XeFG".to_owned(),
        _ => None,
    };
    key.map_or_else(|| text.to_owned(), |k| leonida_core::i18n::text(k).to_owned())
}

/// How one of the layer's own options stands, where it can say: a line
/// for the menu, empty with nothing to say.
fn ours_status(target: Target) -> String {
    match target {
        Target::Reflex => leonida_gpu::reflex::status(),
        Target::FramePacer => leonida_gpu::frame::pacer_status(),
        Target::FrameGeneration => leonida_gpu::dlssfg::status(),
        Target::Upscaler | Target::UpscalerScale => leonida_gpu::dlss::status(),
        Target::Sharpening => leonida_gpu::sharpen::status(),
        Target::NeuralRendering => leonida_gpu::dlssnr::status(),
        Target::NeuralStrength(_)
        | Target::NeuralStyle
        | Target::NeuralScale
        | Target::NeuralLocalTone
        | Target::NeuralAutoMask
        | Target::NeuralKeepLights
        | Target::NeuralForce => String::new(),
        Target::NeuralLevel => leonida_gpu::dlssnr::level_status(),
        Target::FrameWarp => leonida_gpu::framewarp::status(),
        Target::RayReconstruction => leonida_gpu::rr::status(),
        Target::RayRegeneration => leonida_gpu::regeneration::status(),
        Target::RawReflections => leonida_gpu::rr::raw::status(),
        Target::Exposure => leonida_gpu::planes::exposure_status(),
        Target::Color(_) => leonida_gpu::color::status(),
        Target::HudPlacement | Target::HudScale => String::new(),
        Target::FrameGenerator => leonida_gpu::dlssfg::status(),
        Target::TextureDetail => leonida_gpu::cardmem::texture_drop_status(),
        Target::NvapiCvv => leonida_gpu::nvapi::status(),
        Target::CrowdDensity => crate::population::crowd_status(),
        Target::TrafficDensity => crate::population::traffic_status(),
        Target::PerfAlerts => leonida_gpu::overlay::advisor::status(),
        Target::Hdr => leonida_gpu::hdr::status(),
        Target::PicturePreset
        | Target::HdrPaperWhite
        | Target::FrameWarpReach
        | Target::Language
        | Target::FirstPerson
        | Target::FirstPersonFov
        | Target::NoVignette
        | Target::EffectVignettes
        | Target::NoLetterbox
        | Target::FullReflections
        | Target::DepthOfField
        | Target::HeatHaze
        | Target::ReflectionSparkles
        | Target::SharpAtSpeed
        | Target::MemoryWarning
        | Target::QuietBehind
        | Target::TextureSharpness
        | Target::Anisotropic16
        | Target::Trainer
        | Target::UltimateEdition
        | Target::Field { .. }
        | Target::OutputSize { .. } => String::new(),
    }
}

/// What is said of the peak brightness while HDR runs: the one the title was given. (While it does not, the rows that
/// count in HDR alone say so: `look::idle`.)
fn hdr_note(key: &str) -> String {
    if key != "hdr_peak_brightness" || !leonida_gpu::hdr::hdr_active() {
        return String::new();
    }
    match leonida_gpu::hdr::display_info() {
        Some([_, peak, _]) => leonida_core::i18n::format("status.hdr_peak", &[&format!("{peak:.0}")]),
        None => String::new(),
    }
}

pub use by_words::set_by_words;
pub use extra::{set_by_menu, shader_heap_is};
pub use live::{VARIABLES, advice_by, follows, taken_by};

/// Whether F1 may change the option of `target` while the title runs: no variable fixes it, and
/// `LEONIDA_LIVE_SETTINGS` is not off. For what has to be put in the title's code before it runs ([`taken_by`]).
pub fn changes(target: Target) -> bool {
    leonida_core::live::on()
        && state().as_ref().is_some_and(|s| s.opts.iter().any(|o| o.def.target == target && o.env.is_none()))
}

/// NVIDIA's shader heap as it was read at the start ([`shader_heap_is`]).
pub fn shader_heap() -> Option<Option<u32>> {
    extra::heap()
}

/// The menu's own file beside the settings file (`menu::menu_file`).
fn menu_path(settings: &Path) -> PathBuf {
    settings.with_file_name("menu_style.ini")
}

/// A settings file's text, decoded as `controls.ini` is
/// (`mouse::decode_controls`): UTF-16 by its byte order mark, else UTF-8
/// with any byte that is not (a code page's accented letter in a comment)
/// replaced, and without a leading byte order mark. Read as strict UTF-8,
/// such a file was refused whole: none of its values was used, and the
/// menu's next change wrote it anew from what it had, nothing.
fn read_text(path: &Path) -> std::io::Result<String> {
    let text = crate::modules::gameinput::mouse::decode_controls(&std::fs::read(path)?);
    Ok(match text.strip_prefix('\u{FEFF}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

/// The menu's own file as key and value.
fn menu_values(settings: &Path) -> std::collections::BTreeMap<String, String> {
    let text = read_text(&menu_path(settings)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

/// A value of the menu's own file beside `settings`.
pub fn menu_value(settings: &Path, key: &str) -> Option<String> {
    menu_values(settings).remove(key)
}

/// The settings file's keys that are the layer's own and no option of the
/// menu: `leonida run` reads them before the title starts ([`layer_value`]).
pub const LAYER_KEYS: &[&str] = &["pipeline_cache_dir", "keep_graphics_pipelines"];

/// The value of one of the layer's own keys ([`LAYER_KEYS`]) in the
/// settings file at `settings`, as written (its last line); none without
/// the file or the key.
pub fn layer_value(settings: &Path, key: &str) -> Option<String> {
    let text = read_text(settings).ok()?;
    // A value with a replaced byte (a folder named in a code page) names
    // no folder that is there: as if the key were not written.
    let value = layer_value_in(&text, key)?;
    if value.contains('\u{FFFD}') {
        tracing::warn!(
            "settings: {} `{key}` has a byte that is not text in UTF-8 or UTF-16, so it is not used",
            settings.display()
        );
        return None;
    }
    Some(value)
}

fn layer_value_in(text: &str, key: &str) -> Option<String> {
    let file = file::File::parse(text);
    let mut value = None;
    for e in file.entries() {
        if e.key == key {
            value = Some(e.value.to_owned());
        }
    }
    value
}

/// Tells the graphics layer what the settings file at `settings` says of `anisotropic_16`, before a pipeline is made or
/// named: the samplers in the title's shaders go by it, and the precompile's processes never [`load`] the file.
pub fn ask_aniso_16(settings: &Path) {
    leonida_gpu::ask_aniso_16(aniso_16_in(&read_text(settings).unwrap_or_default()));
}

/// As [`load`] takes it: the last line that has one of its values.
fn aniso_16_in(text: &str) -> bool {
    let file = file::File::parse(text);
    let Some(def) = SETTINGS.iter().find(|def| def.target == Target::Anisotropic16) else { return true };
    let pick = file.entries().filter(|e| e.key == def.key).filter_map(|e| parse(def, e.value)).last().flatten();
    pick.is_none_or(|i| def.choices[i].value != 0.0)
}

#[cfg(test)]
mod layer_tests {
    use super::{LAYER_KEYS, SETTINGS, aniso_16_in, file, layer_value, layer_value_in, menu_value};

    /// As the game's own settings have it once they are loaded: its last line with one of its values counts.
    #[test]
    fn the_anisotropic_option_is_read_before_the_settings_are_loaded() {
        for (text, on) in [
            ("", true),
            ("[picture]\nanisotropic_16 = default\n", true),
            ("[picture]\nanisotropic_16 = off\n", false),
            ("anisotropic_16 = 0\n", false),
            ("anisotropic_16 = Off ; for my card\n", false),
            ("anisotropic_16 = off\nanisotropic_16 = on\n", true),
            ("anisotropic_16 = off\nanisotropic_16 = perhaps\n", false),
            ("texture_sharpness = off\n", true),
        ] {
            assert_eq!(aniso_16_in(text), on, "{text:?}");
        }
        assert!(aniso_16_in(&file::default_text()));
    }

    #[test]
    fn a_layer_key_is_read_as_written_whatever_its_section() {
        let text = "[picture]\nresolution = default\n\n[layer]\npipeline_cache_dir = D:\\leonida cache\\pipelines ; mine\n";
        assert_eq!(layer_value_in(text, "pipeline_cache_dir").as_deref(), Some(r"D:\leonida cache\pipelines"));
    }

    #[test]
    fn the_last_line_of_a_layer_key_counts_and_a_missing_key_is_none() {
        let text = "pipeline_cache_dir = D:\\a\npipeline_cache_dir = default\n";
        assert_eq!(layer_value_in(text, "pipeline_cache_dir").as_deref(), Some("default"));
        assert_eq!(layer_value_in("[picture]\n", "pipeline_cache_dir"), None);
    }

    /// A settings file saved as UTF-16 (PowerShell 5's `>` and `Out-File`,
    /// Notepad's "Unicode") or with one code-page byte (an accented comment
    /// saved as ANSI) is read, as `controls.ini` is; a value with a byte
    /// that is not UTF-8 is taken as not written.
    #[test]
    fn a_settings_file_that_is_not_utf8_is_read() {
        let dir = std::env::temp_dir().join(format!("leonida-settings-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let settings = dir.join("settings.ini");
        let utf16 = |text: &str| {
            let mut bytes = vec![0xFF, 0xFE];
            bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            bytes
        };

        let text = "keep_graphics_pipelines = 0\r\npipeline_cache_dir = D:\\cache\r\n";
        std::fs::write(&settings, utf16(text)).unwrap();
        let from_utf16 = (
            layer_value(&settings, "keep_graphics_pipelines"),
            layer_value(&settings, "pipeline_cache_dir"),
        );

        std::fs::write(&settings, b"; r\xE9glages\npipeline_cache_dir = D:\\cache\n").unwrap();
        let beside_a_code_page_comment = layer_value(&settings, "pipeline_cache_dir");

        std::fs::write(&settings, b"pipeline_cache_dir = D:\\cach\xE9\n").unwrap();
        let a_code_page_path = layer_value(&settings, "pipeline_cache_dir");

        std::fs::write(dir.join("menu_style.ini"), utf16("console = series-s\n")).unwrap();
        let menu = menu_value(&settings, "console");

        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(from_utf16, (Some("0".to_owned()), Some(r"D:\cache".to_owned())));
        assert_eq!(beside_a_code_page_comment.as_deref(), Some(r"D:\cache"));
        assert_eq!(a_code_page_path, None);
        assert_eq!(menu.as_deref(), Some("series-s"));
    }

    #[test]
    fn layer_keys_are_no_menu_options_and_the_default_file_has_each() {
        let text = file::default_text();
        for key in LAYER_KEYS {
            assert!(SETTINGS.iter().all(|s| s.key != *key), "{key} is also an option");
            assert_eq!(layer_value_in(&text, key).as_deref(), Some("default"), "{key}");
        }
    }
}

/// Whether this run leaves out the title's dark edges while aiming and at
/// speed (the `no_vignette` option, `LEONIDA_NO_VIGNETTE`): the value the
/// settings file or the variable gave it at the start. `apps/leonida`
/// reads it once, before the title runs; false before [`load`].
pub fn no_vignette() -> bool {
    let guard = state();
    guard.as_ref().is_some_and(|s| on_in(&s.opts, Target::NoVignette))
}

/// Whether this run leaves the vignettes the title's effects ask for alone while it takes the others away (the
/// `effect_vignettes` option, `LEONIDA_EFFECT_VIGNETTES`), as [`no_vignette`].
pub fn effect_vignettes() -> bool {
    let guard = state();
    guard.as_ref().is_some_and(|s| on_in(&s.opts, Target::EffectVignettes))
}

/// Whether this run leaves out the black bars of the title's cutscenes (the
/// `no_letterbox` option, `LEONIDA_NO_LETTERBOX`), as [`no_vignette`].
pub fn no_letterbox() -> bool {
    let guard = state();
    guard.as_ref().is_some_and(|s| on_in(&s.opts, Target::NoLetterbox))
}

/// Whether this run traces the reflections on the full grid at every level (the `full_reflections` option,
/// `LEONIDA_FULL_REFLECTIONS`), as [`no_vignette`].
pub fn full_reflections() -> bool {
    let guard = state();
    guard.as_ref().is_some_and(|s| on_in(&s.opts, Target::FullReflections))
}

/// Whether this run is to give its reflections to Ray Reconstruction as their rays gave them (the `raw_reflections`
/// option, `LEONIDA_RR_RAW_REFLECTIONS`, with `dlss_rr` on), as asked at the start: what the shaders are made ready for.
/// Later changes go to `leonida_gpu::rr::raw::ask`.
pub fn raw_reflections() -> bool {
    let guard = state();
    guard.as_ref().is_some_and(|s| on_in(&s.opts, Target::RawReflections) && on_in(&s.opts, Target::RayReconstruction))
}

/// Whether this PC's card has more than 8 GB of its own (they report a little less or more than their name): where
/// finer textures at speed have room.
fn large_card() -> bool {
    recommend::hardware().vram_mb > SMALL_CARD_MB
}

/// Whether the option of finer textures at speed may be changed in play on this PC: the menu has it on a large card alone.
pub fn sharp_at_speed_changes() -> bool {
    changes(Target::SharpAtSpeed) && large_card()
}

/// 8.5 GiB, in MiB, as the reads' workers count a small card (`crate::modules::dstorage`).
const SMALL_CARD_MB: u64 = 8704;

/// How textures are loaded at high speed in this run (the `sharp_at_speed` option, `LEONIDA_SHARP_AT_SPEED`): 0 as the
/// title does, 1 finer while there is room, 2 finer. The file's on a large card alone, for it may come from another
/// PC; the variable's on any.
pub fn sharp_at_speed() -> u32 {
    let guard = state();
    let (value, by_variable) = guard.as_ref().map_or((0, false), |s| sharp_at_speed_in(&s.opts));
    drop(guard);
    if value != 0 && !by_variable && !large_card() {
        tracing::info!("settings: sharp_at_speed is left aside: the card has 8 GB of memory or less, or is not known");
        return 0;
    }
    value
}

fn sharp_at_speed_in(opts: &[Opt]) -> (u32, bool) {
    let o = opts.iter().find(|o| o.def.target == Target::SharpAtSpeed);
    o.map_or((0, false), |o| (o.written().unwrap_or(0.0) as u32, o.env.is_some()))
}

/// Whether this run keeps the title's depth of field and its heat haze (the `depth_of_field` and
/// `heat_haze` options, `LEONIDA_DEPTH_OF_FIELD`, `LEONIDA_HEAT_HAZE`), as [`no_vignette`]; both
/// kept before [`load`].
pub fn effects_kept() -> [bool; 2] {
    let guard = state();
    guard.as_ref().map_or([true; 2], |s| effects_kept_in(&s.opts))
}

fn effects_kept_in(opts: &[Opt]) -> [bool; 2] {
    [Target::DepthOfField, Target::HeatHaze]
        .map(|target| opts.iter().find(|o| o.def.target == target).and_then(Opt::written) != Some(0.0))
}

/// Whether the settings file or the variable has this switch on.
fn on_in(opts: &[Opt], target: Target) -> bool {
    opts.iter().find(|o| o.def.target == target).and_then(Opt::written) == Some(1.0)
}

/// The console chosen in the settings menu for the next start: true for
/// Series S, false for Series X, none if not chosen.
pub fn chosen_console(settings: &Path) -> Option<bool> {
    match menu_value(settings, "console")?.as_str() {
        "series-s" => Some(true),
        "series-x" => Some(false),
        _ => None,
    }
}

static CONSOLE_FROM_COMMAND_LINE: AtomicBool = AtomicBool::new(false);

/// Whether the command line chose the console (the menu's choice is then
/// not used).
pub fn console_from_command_line(given: bool) {
    CONSOLE_FROM_COMMAND_LINE.store(given, Ordering::Relaxed);
}

/// Writes the file's text, through a new file put in its place.
fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let new = path.with_extension("ini.new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path)
}

/// The output resolution `(width, height)` this run puts into the title:
/// `LEONIDA_RESOLUTION`'s, `settings.ini`'s, or at `default` the automatic
/// one for the monitor ([`auto_output`]); `None` when it is left to the
/// title (`default` with no monitor known, or one below every listed size).
pub fn requested_resolution() -> Option<(u32, u32)> {
    let guard = state();
    let s = guard.as_ref()?;
    s.opts
        .iter()
        .find(|o| matches!(o.def.target, Target::OutputSize { .. }))
        .and_then(Opt::written)
        .map(size_of)
}

/// The output size `resolution` at `default` takes this run, as a choice's
/// number, and the monitor it is for: the display the window will open on
/// (`leonida_gpu::windowplace`), the primary one where nothing says which or no
/// size fits that one. At most 1080p's pixels on the Series S console. `None`
/// where no monitor is known or no size fits either.
fn auto_output(wide: bool) -> Option<(f64, (u32, u32))> {
    let max = (crate::console::current() == crate::console::Console::SeriesS)
        .then_some(leonida_game::settings::SERIES_S_AUTO_PIXELS);
    let screens = [leonida_gpu::windowplace::opening_size(), leonida_gpu::hwinfo::primary_display_size()];
    auto_for(screens.into_iter().flatten(), wide, max)
}

/// The size for the first of `screens` that one fits, and that screen: by
/// `leonida_ultrawide::automatic` on a wide one (`wide`: it may be used), by
/// `leonida_game::settings::auto_output_size` on any other. None fits a screen
/// that stands upright, or one below 1280x720.
fn auto_for(screens: impl IntoIterator<Item = (u32, u32)>, wide: bool, max: Option<u64>) -> Option<(f64, (u32, u32))> {
    screens.into_iter().find_map(|monitor| {
        let (w, h) = wide
            .then(|| leonida_ultrawide::automatic(monitor, max))
            .flatten()
            .or_else(|| leonida_game::settings::auto_output_size(monitor, max))?;
        Some((size(w, h), monitor))
    })
}

/// `LEONIDA_ULTRAWIDE`: whether the title may be changed for a size it does
/// not list (`leonida-ultrawide`); on unless `0`. Read once.
pub fn wide_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_ULTRAWIDE"))
}

/// Whether this run has the title changed for its size: the interface then
/// takes `hud_scale` whole and at the start, not the minimap's viewport.
fn wide_ran() -> bool {
    WIDE.get().is_some()
}

/// Whether a wide screen's HUD and menus were asked for at its edges
/// (`hud_placement`), or in its 16:9 middle; none where the player says nothing.
pub fn interface_at_the_edges() -> Option<bool> {
    state().as_ref().and_then(|s| wanted_in(&s.opts, Target::HudPlacement)).map(|at| at == 1.0)
}

/// The interface's size asked for (`hud_scale`), none at its default.
pub fn interface_scale() -> Option<f64> {
    state().as_ref().and_then(|s| wanted_in(&s.opts, Target::HudScale))
}

fn wanted_in(opts: &[Opt], target: Target) -> Option<f64> {
    opts.iter().find(|o| o.def.target == target).and_then(Opt::written)
}

/// The title is changed for this run's output size (`apps/leonida` wide.rs);
/// `Some` where its interface plane is to have another size than 3840x2160.
static WIDE: OnceLock<Option<(u32, u32)>> = OnceLock::new();
/// The size this run has where the one asked for could not be given.
static FALLEN_BACK: OnceLock<(u32, u32)> = OnceLock::new();

/// The title is changed for the size asked for. `plane`: the size of its
/// interface plane, where it is not 3840x2160. Before the title runs.
pub fn wide_ready(plane: Option<(u32, u32)>) {
    let _ = WIDE.set(plane);
}

/// The output size this run has, once it is known that the title can be
/// given it: the one asked for, or another in its place. Before the title
/// runs, and before the first present.
pub fn output_settled(width: u32, height: u32) {
    if requested_resolution() != Some((width, height)) {
        let _ = FALLEN_BACK.set((width, height));
    }
    leonida_gpu::set_present_size(width, height);
}

/// Reads the settings file at `path`, writing it with its defaults first
/// if there is none, and says in the log what it changes. Call before the
/// title runs.
pub fn load(path: PathBuf) {
    let text = match read_text(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let text = file::default_text();
            match save(&path, &text) {
                Ok(()) => println!(
                    "settings       {} written with its defaults",
                    path.display()
                ),
                Err(e) => tracing::warn!(
                    "settings: {} not written ({e}), the defaults are used",
                    path.display()
                ),
            }
            text
        }
        Err(e) => {
            tracing::warn!(
                "settings: {} not read ({e}), the defaults are used",
                path.display()
            );
            String::new()
        }
    };
    // Read lossily: a menu change saves the file as UTF-8, and such a byte
    // stays U+FFFD from then on, so say where it is while it can be fixed.
    for (i, line) in text.lines().enumerate() {
        if line.contains('\u{FFFD}') {
            tracing::warn!(
                "settings: {} line {}: a byte that is not text in UTF-8 or UTF-16, read as U+FFFD (a change in the menu saves it that way)",
                path.display(),
                i + 1
            );
        }
    }
    // The notices and the trainer speak the menu's language from here on.
    leonida_menu::i18n::set_host_language(leonida_core::i18n::language);
    // The menus' size, as the F1 menu last set it.
    leonida_menu::knobs::MENU_SCALE.set(
        f32::from(menu::size_of_text(menu_value(&path, "menu_size").as_deref())) / 100.0,
    );
    let file = file::File::parse(&text);
    let mut opts: Vec<Opt> = SETTINGS
        .iter()
        .map(|def| Opt {
            def,
            wanted: None,
            running: None,
            queued: None,
            title: None,
            env: env(def),
            auto: None,
            preset: None,
            own: None,
        })
        .collect();
    for line in file.strays() {
        tracing::warn!(
            "settings: {} line {line}: not a `key = value` line, ignored",
            path.display()
        );
    }
    for e in file.entries() {
        // Read by `leonida run` before the title starts.
        if LAYER_KEYS.contains(&e.key) {
            continue;
        }
        let Some(o) = opts.iter_mut().find(|o| o.def.key == e.key) else {
            tracing::warn!(
                "settings: {} line {}: unknown key `{}`, ignored",
                path.display(),
                e.line,
                e.key
            );
            continue;
        };
        match parse(o.def, e.value) {
            Some(pick) => o.wanted = pick,
            None => tracing::warn!(
                "settings: {} line {}: `{}` is not a value of {} ({}), ignored",
                path.display(),
                e.line,
                e.value,
                e.key,
                file::values(o.def)
            ),
        }
    }
    // What `default` gives the output size: worked out whatever the file
    // says of it, so the menu's `default` row names it, and used only while
    // neither the environment nor the file gives a size.
    let auto = auto_output(wide_on() && !leonida_gpu::hud_layout::virtual_hud());
    if let Some(o) = opts.iter_mut().find(|o| matches!(o.def.target, Target::OutputSize { .. })) {
        o.auto = auto.map(|(v, _)| v);
    }
    for o in &mut opts {
        // (One held at the title's own value waits for it: `apply_to`.)
        o.wanted = o.within_hold(o.wanted, Free::now());
        o.running = o.wanted;
        if o.def.target != Target::Language || o.written().is_some() {
            ours(o.def.target, o.written());
        }
    }
    let series_x = crate::console::current() == crate::console::Console::SeriesX;
    let ran_before = menu_value(&path, PRESET_RAN).is_some();
    let radeon = || recommend::hardware().vendor == leonida_gpu::hwinfo::Vendor::Amd;
    let preset = take_preset(&mut opts, series_x, ran_before, radeon);
    let set: Vec<String> = opts
        .iter()
        .filter(|o| o.wanted.is_some())
        .map(|o| format!("{}={}", o.def.key, o.text(o.wanted)))
        .collect();
    let fixed: Vec<String> = opts
        .iter()
        .filter_map(|o| {
            o.env
                .as_ref()
                .map(|(t, _)| format!("{}={t} ({})", o.def.key, o.def.env.unwrap_or_default()))
        })
        .collect();
    println!(
        "settings       {}: {}{}",
        path.display(),
        if set.is_empty() {
            "every option at default (the title's own values)".to_owned()
        } else {
            format!(
                "{} of {} options set: {}",
                set.len(),
                opts.len(),
                set.join(", ")
            )
        },
        if fixed.is_empty() {
            String::new()
        } else {
            format!("; fixed by the environment: {}", fixed.join(", "))
        }
    );
    for o in opts.iter().filter(|o| matches!(o.def.target, Target::OutputSize { .. })) {
        if let Some(value) = o.written() {
            let (width, height) = size_of(value);
            // (Any other size waits for [`output_settled`]: the title may not take it.)
            if leonida_game::settings::title_lists(width, height) {
                leonida_gpu::set_present_size(width, height);
            }
        }
        let given = match (&o.env, o.running, auto) {
            (Some((_, v)), _, _) => format!("{} from {}", o.number(*v), o.def.env.unwrap_or_default()),
            (None, Some(i), _) => format!("{} from {}", o.def.choices[i].text, path.display()),
            (None, None, Some((v, (mw, mh)))) => {
                tracing::info!("resolution auto: {} for a {mw}x{mh} monitor", o.number(v));
                format!("{}, auto for a {mw}x{mh} monitor (resolution = default)", o.number(v))
            }
            (None, None, None) => "the title's own, its saved setting (no monitor size for auto)".to_owned(),
        };
        println!("resolution     the title's output size this run: {given}");
    }
    let mut loaded = State {
        path,
        file,
        opts,
        menu: menu::Menu::default(),
        manager: None,
        live: false,
        applied: false,
    };
    match preset {
        Preset::None => {}
        Preset::NotHere => println!("picture preset PS5 Pro: not used, it is for the Series X console"),
        Preset::Ps5Pro(n) => {
            println!("picture preset PS5 Pro: {n} of {} options, those left at default", PS5_PRO.len());
            leonida_gpu::overlay::ps5_pro_preset();
            if !ran_before {
                menu::set_value(&mut loaded, PRESET_RAN, Some("1"));
            }
        }
    }
    fps_panel::begin(&loaded.path);
    extra::apply_pad_options(&loaded);
    *state() = Some(loaded);
    leonida_gpu::on_alt_enter(alt_enter_switched);
    #[cfg(windows)]
    {
        leonida_gpu::on_presenter_message(Some(
            crate::modules::gameinput::mouse::handle_window_message,
        ));
    }
}

/// The key of the menu's own file that says a run had the picture preset on:
/// the title may have saved some of its values ([`PS5_PRO_KEPT_BY_TITLE`]).
const PRESET_RAN: &str = "picture_preset_ran";

/// What the picture preset does in this run.
#[derive(Debug, PartialEq, Eq)]
enum Preset {
    None,
    /// Chosen, but the console is the Series S.
    NotHere,
    /// On, and how many options it gives a value: those left at `default`.
    Ps5Pro(usize),
}

/// The option's number for a text of the preset's tables.
fn preset_value(def: &Setting, table: &[(&str, &str)]) -> Option<f64> {
    let (_, text) = table.iter().find(|(key, _)| *key == def.key)?;
    text_value(def, text)
}

fn text_value(def: &Setting, text: &str) -> Option<f64> {
    parse(def, text)?.map(|i| def.choices[i].value)
}

/// Gives every option what this run's picture preset has for it, beneath the
/// player's own values ([`Opt::written`]), and the console's own value where
/// the title may have saved the preset's in a run before (`ran_before`).
/// Neither the options' values nor the settings file are changed, so a start
/// without the preset is as the player left it. `radeon`: whether the card is one, asked only where the preset is on.
fn take_preset(opts: &mut [Opt], series_x: bool, ran_before: bool, radeon: impl FnOnce() -> bool) -> Preset {
    let asked = opts
        .iter()
        .find(|o| o.def.target == Target::PicturePreset)
        .and_then(Opt::written)
        .is_some_and(|v| v != 0.0);
    let on = asked && series_x;
    let radeon = on && radeon();
    let mut given = 0;
    for o in opts {
        o.preset = if on { of_ps5_pro(o.def.key, radeon).and_then(|text| text_value(o.def, text)) } else { None };
        o.own = if on || ran_before { preset_value(o.def, PS5_PRO_KEPT_BY_TITLE) } else { None };
        given += usize::from(o.preset.is_some() && o.env.is_none() && o.running.is_none());
    }
    match (asked, on) {
        (false, _) => Preset::None,
        (true, false) => Preset::NotHere,
        (true, true) => Preset::Ps5Pro(given),
    }
}

/// What the options that size the work of the rays have while they are at `default` and ray tracing is off: their
/// lowest. (None the title keeps in a file of its own, where it would stay behind once ray tracing is on again.)
const WITHOUT_RAYS_VALUES: &[(&str, &str)] = &[("global_illumination_quality", "low"), ("reflection_quality", "low")];

/// [`without_rays`] was called.
static WITHOUT_RAYS: AtomicBool = AtomicBool::new(false);

/// Ray tracing is off in this run: [`WITHOUT_RAYS_VALUES`], beneath the player's own values and above the picture
/// preset's, which are for the rays. Called once, before the title runs; no file is written.
pub fn without_rays() {
    WITHOUT_RAYS.store(true, Ordering::Relaxed);
    let Some(given) = state().as_mut().map(|s| take_without_rays(&mut s.opts)) else { return };
    if !given.is_empty() {
        println!("settings       ray tracing off: {} (those left at default)", given.join(", "));
    }
}

/// Gives `opts` their values without rays; those that take them, for the log.
fn take_without_rays(opts: &mut [Opt]) -> Vec<String> {
    let mut given = Vec::new();
    for o in opts {
        let Some(v) = preset_value(o.def, WITHOUT_RAYS_VALUES) else { continue };
        o.preset = Some(v);
        if o.written() == Some(v) && o.env.is_none() && o.running.is_none() {
            given.push(format!("{}={}", o.def.key, o.number(v)));
        }
    }
    given
}

/// Alt+Enter switched the window, on the window's thread (`leonida_gpu::on_alt_enter`).
fn alt_enter_switched(borderless: bool) {
    if let Some(s) = state().as_mut() {
        extra::alt_enter_switched(s, borderless);
    }
}

/// The title's settings manager is hooked: its apply always, its update's
/// condition if `live` (else every change waits for the next start).
pub fn hooked(manager: &'static SettingsManager, live: bool) {
    LIVE.store(live, Ordering::Relaxed);
    if let Some(s) = state().as_mut() {
        s.manager = Some(manager);
        s.live = live;
    }
    #[cfg(feature = "diagnostics")]
    if live {
        let _ = count::TABLE.set(manager);
        leonida_gpu::on_report(count::report);
    }
}

/// Whether the title's update's condition is hooked: a change made while
/// the title runs takes effect at once, and [`asking`] (with the LOD
/// scale's hold in it) runs every frame.
pub fn live() -> bool {
    LIVE.load(Ordering::Relaxed)
}

/// Where the title keeps its world LOD scale, in the image
/// (`leonida_game::hooks::LodScale`).
pub fn lod_scale_at(at: usize) {
    LOD_SCALE_AT.store(at, Ordering::Relaxed);
}

/// The value of ours the title's settings have for the object detail distance, `None` for the
/// title's own: as much of it as the hold needs (`0` = nothing asked).
fn lod_want(want: Option<f64>) {
    LOD_WANT.store(want.map_or(0, |v| (v as f32).to_bits()), Ordering::Relaxed);
}

/// One look at the title's world LOD scale and its correction: the value
/// found before the write, when it wrote. Nothing is touched while nothing
/// is asked for, and an equal value is not written again.
fn lod_hold(want: u32, at: usize) -> Option<u32> {
    if want == 0 || at == 0 {
        return None;
    }
    // SAFETY: the global the table names, in the image at `at` (the caller
    // stored the table's RVA plus the base, before the title ran): a f32,
    // read and written here as the u32 the title's own store makes it.
    let was = unsafe { (at as *const u32).read_volatile() };
    if was == want {
        return None;
    }
    // SAFETY: as above; the same width and alignment the title stores it
    // with.
    unsafe { (at as *mut u32).write_volatile(want) };
    Some(was)
}

/// Whether a correction may be said: sixteen lines a run, then silence.
fn lod_say(said: &AtomicU8) -> bool {
    let n = said.load(Ordering::Relaxed);
    if n >= 16 {
        return false;
    }
    said.store(n + 1, Ordering::Relaxed);
    true
}

/// One hold of the title's world LOD scale: what the object detail distance
/// asked for is put back whenever the title has replaced it (its LOD
/// start-up stores 1.0 at +0x1df504d, a subsystem init 0.0 at +0x5c7c855,
/// and the per-frame consumer divides by it, so 0.0 is worse than 1.0).
///
/// Called at the entry of the settings manager update's condition, which
/// the title asks every frame in the world, so the correction lands before
/// the next frame; from a thread's loop when that condition is not watched
/// (no hook of it in this build).
pub fn lod_scale_once() {
    let want = LOD_WANT.load(Ordering::Relaxed);
    let Some(was) = lod_hold(want, LOD_SCALE_AT.load(Ordering::Relaxed)) else {
        return;
    };
    if lod_say(&LOD_SAID) {
        tracing::info!(
            "settings: object detail distance put back to {} (the title's LOD start-up stored {})",
            f32::from_bits(want),
            f32::from_bits(was)
        );
    }
}

/// Diagnostics: what the hooks of the manager's update and of its condition
/// saw since the last report, so a run's log says whether a change made in
/// the menu was given, held by a flag of the manager ([`asking`] gives
/// nothing while either is set), and committed by an update.
#[cfg(feature = "diagnostics")]
mod count {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    use leonida_game::hooks::SettingsManager;

    /// The manager's offsets, read at every entry without the state's lock.
    pub(super) static TABLE: OnceLock<&'static SettingsManager> = OnceLock::new();
    /// Updates entered, and times the update's condition was asked.
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    /// Of them, with the pending flag set and with the restart flag set at
    /// entry, whether or not a change of ours waited.
    static PENDING: AtomicU64 = AtomicU64::new(0);
    static RESTART: AtomicU64 = AtomicU64::new(0);
    /// Of them, with a change of ours waiting, and of those held by a flag.
    static WAITING: AtomicU64 = AtomicU64::new(0);
    static HELD: AtomicU64 = AtomicU64::new(0);
    /// Sets of ours given, and of those the title took as no change.
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    static UNCHANGED: AtomicU64 = AtomicU64::new(0);

    /// At the update's entry.
    ///
    /// # Safety
    /// As [`super::updating`].
    pub(super) unsafe fn entered(manager: usize) {
        CALLS.fetch_add(1, Relaxed);
        let Some(m) = TABLE.get() else { return };
        // SAFETY: the manager's flag bytes (the caller; offsets of the table).
        let (pending, restart) = unsafe {
            (
                ((manager + m.pending_flag_at) as *const u8).read() != 0,
                ((manager + m.restart_flag_at) as *const u8).read() != 0,
            )
        };
        PENDING.fetch_add(u64::from(pending), Relaxed);
        RESTART.fetch_add(u64::from(restart), Relaxed);
    }

    pub(super) fn asked() {
        ASKED.fetch_add(1, Relaxed);
    }

    pub(super) fn waiting() {
        WAITING.fetch_add(1, Relaxed);
    }

    pub(super) fn held() {
        HELD.fetch_add(1, Relaxed);
    }

    pub(super) fn given(changed: bool) {
        GIVEN.fetch_add(1, Relaxed);
        UNCHANGED.fetch_add(u64::from(!changed), Relaxed);
    }

    /// The report's line: when the update ran or a change of ours waits.
    pub(super) fn report() {
        let take = |c: &AtomicU64| c.swap(0, Relaxed);
        let (calls, asked) = (take(&CALLS), take(&ASKED));
        let (pending, restart) = (take(&PENDING), take(&RESTART));
        let (waiting, held) = (take(&WAITING), take(&HELD));
        let (given, unchanged) = (take(&GIVEN), take(&UNCHANGED));
        let queued = super::QUEUED.load(Relaxed);
        if calls == 0 && given == 0 && !queued {
            return;
        }
        tracing::debug!(
            "settings manager's update since the last report: {calls} calls, at entry the pending flag set in \
             {pending} and the restart flag in {restart}; its condition asked {asked} times, {waiting} with a \
             change of ours waiting, {held} of them held by a flag; {given} sets given ({unchanged} taken as no \
             change); a change of ours waiting now: {}",
            if queued { "yes" } else { "no" }
        );
    }
}

/// Reads a field of a settings block.
///
/// # Safety
/// `block` must be a settings block of [`BLOCK_SIZE`] bytes.
unsafe fn read(block: *const u8, at: usize, kind: Kind) -> f64 {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => f64::from(p.read()),
            Kind::U32 => f64::from(p.cast::<u32>().read_unaligned()),
            Kind::I32 => f64::from(p.cast::<i32>().read_unaligned()),
            Kind::F32 => f64::from(p.cast::<f32>().read_unaligned()),
        }
    }
}

/// Writes a field of a settings block.
///
/// # Safety
/// As [`read`], and the block writable.
unsafe fn write(block: *mut u8, at: usize, kind: Kind, v: f64) {
    // SAFETY: inside the block, by the caller and the table.
    unsafe {
        let p = block.add(at);
        match kind {
            Kind::Bool => p.write(u8::from(v != 0.0)),
            Kind::U32 => p.cast::<u32>().write_unaligned(v as u32),
            Kind::I32 => p.cast::<i32>().write_unaligned(v as i32),
            Kind::F32 => p.cast::<f32>().write_unaligned(v as f32),
        }
    }
}

/// The value an option has in a settings block; `None` for one of the
/// layer's own options.
///
/// # Safety
/// As [`read`].
unsafe fn get(block: *const u8, target: Target) -> Option<f64> {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => Some(read(block, at, kind)),
            Target::OutputSize { width_at, height_at } => Some(size(
                read(block, width_at, Kind::U32) as u32,
                read(block, height_at, Kind::U32) as u32,
            )),
            Target::UpscalerScale
            | Target::Reflex
            | Target::FramePacer
            | Target::Upscaler
            | Target::Sharpening
            | Target::NeuralRendering
            | Target::NeuralStrength(_)
            | Target::NeuralStyle
            | Target::NeuralLevel
            | Target::NeuralScale
            | Target::NeuralLocalTone
            | Target::NeuralAutoMask
            | Target::NeuralKeepLights
            | Target::NeuralForce
            | Target::FrameWarp
            | Target::FrameWarpReach
            | Target::RayReconstruction
            | Target::RayRegeneration
            | Target::RawReflections
            | Target::HudPlacement
            | Target::HudScale
            | Target::Exposure
            | Target::Color(_)
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::NvapiCvv
            | Target::PicturePreset
            | Target::Hdr
            | Target::HdrPaperWhite
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::NoVignette
            | Target::EffectVignettes
            | Target::NoLetterbox
            | Target::FullReflections
            | Target::ReflectionSparkles
            | Target::DepthOfField
            | Target::HeatHaze
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PerfAlerts
            | Target::MemoryWarning
            | Target::QuietBehind
            | Target::SharpAtSpeed
            | Target::TextureSharpness
            | Target::Anisotropic16
            | Target::Trainer
            | Target::UltimateEdition
            | Target::Language => None,
        }
    }
}

/// Puts an option's value into a settings block; nothing for one of the
/// layer's own options.
///
/// # Safety
/// As [`write`].
unsafe fn put(block: *mut u8, target: Target, v: f64) {
    // SAFETY: the caller's block; the offsets lie inside it (the table).
    unsafe {
        match target {
            Target::Field { at, kind } => write(block, at, kind, v),
            Target::OutputSize { width_at, height_at } => {
                let (w, h) = size_of(v);
                write(block, width_at, Kind::U32, f64::from(w));
                write(block, height_at, Kind::U32, f64::from(h));
                // When rendering below 4K (e.g. 2560x1440 or 1920x1080 on Series X), enable
                // the title's legacy 4K UI layout flag (+0x638) and size (+0x63C/+0x640) so
                // HUD/menus scale properly and match the patched UI memory pool (Issues #7, #14).
                if (w, h) != (3840, 2160) {
                    write(block, 0x638, Kind::Bool, 1.0);
                    let active = if leonida_gpu::hud_layout::virtual_hud() {
                        leonida_gpu::hud_layout::active_virtual_size()
                    } else {
                        WIDE.get().copied().flatten()
                    };
                    let legacy = legacy_ui_size(active);
                    write(block, 0x63C, Kind::U32, f64::from(legacy.0));
                    write(block, 0x640, Kind::U32, f64::from(legacy.1));
                }
            }
            Target::UpscalerScale
            | Target::Reflex
            | Target::FramePacer
            | Target::Upscaler
            | Target::Sharpening
            | Target::NeuralRendering
            | Target::NeuralStrength(_)
            | Target::NeuralStyle
            | Target::NeuralLevel
            | Target::NeuralScale
            | Target::NeuralLocalTone
            | Target::NeuralAutoMask
            | Target::NeuralKeepLights
            | Target::NeuralForce
            | Target::FrameWarp
            | Target::FrameWarpReach
            | Target::RayReconstruction
            | Target::RayRegeneration
            | Target::RawReflections
            | Target::HudPlacement
            | Target::HudScale
            | Target::Exposure
            | Target::Color(_)
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::NvapiCvv
            | Target::PicturePreset
            | Target::Hdr
            | Target::HdrPaperWhite
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::NoVignette
            | Target::EffectVignettes
            | Target::NoLetterbox
            | Target::FullReflections
            | Target::ReflectionSparkles
            | Target::DepthOfField
            | Target::HeatHaze
            | Target::CrowdDensity
            | Target::TrafficDensity
            | Target::PerfAlerts
            | Target::MemoryWarning
            | Target::QuietBehind
            | Target::SharpAtSpeed
            | Target::TextureSharpness
            | Target::Anisotropic16
            | Target::Trainer
            | Target::UltimateEdition
            | Target::Language => {}
        }
    }
}

/// Whether `taa = 0` must not reach the title's block: DLSS or FSR is to
/// answer the next reset, and `LEONIDA_ALLOW_TAA_OFF` is not `1`. The title
/// jitters its camera only while its TAA setting is above 0 (the check in
/// `frame_settings_apply_sharpen_taa_fsr`), and a temporal upscaler given
/// no jitter resolves nothing finer than the render size.
fn jitter_needed() -> bool {
    static ALLOW_OFF: OnceLock<bool> = OnceLock::new();
    let allow_off = *ALLOW_OFF.get_or_init(|| allows_taa_off(std::env::var("LEONIDA_ALLOW_TAA_OFF").ok().as_deref()));
    !allow_off && leonida_gpu::dlss::external_requested()
}

fn allows_taa_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// The levels the title adds to every texture by hand.
const LEVEL_BIAS: &str = "texture_level_bias";

/// By which power of two the picture is smaller that the title takes the stars and halos of lamps from.
const FLARES: &str = "lens_flares_screen_res_div_exponent";

/// Another upscaler was chosen in play: the title is told its [`LEVEL_BIAS`] and its [`FLARES`] anew, which go by who upscales.
fn level_bias_anew(opts: &mut [Opt]) {
    for o in opts.iter_mut().filter(|o| [LEVEL_BIAS, FLARES].contains(&o.def.key)) {
        o.queued.get_or_insert(o.running);
        QUEUED.store(true, Ordering::Release);
    }
}

/// The [`LEVEL_BIAS`] written into a block: `asked`, ours. With none, the title's own, which is -1.5 on the Series S
/// (0 on the Series X) beside what its upscaler asks for: made for the console's upscaler, it draws fine patterns too
/// sharp for DLSS, FSR and XeSS (`ours`), as grain that changes with every frame, and is left out under them.
fn level_bias(asked: Option<f64>, title: Option<f64>, ours: bool) -> Option<f64> {
    match title {
        Some(title) if asked.is_none() && title < 0.0 => Some(if ours { 0.0 } else { title }),
        _ => asked,
    }
}

/// The [`FLARES`] written into a block: `asked`, ours. With none, the title's own, and 3 at least where that picture would have more than 270
/// lines, for the title lays the stars over the frame by the pixel. Under DLSS, FSR and XeSS (`ours`) it is taken from the frame at the size of the
/// screen (`lines`), and lamps at night had stars twice as large as with the console's upscaler. (Origin: native/NOTICE.md.)
fn flares(asked: Option<f64>, title: Option<f64>, ours: bool, lines: Option<u32>) -> Option<f64> {
    let large = ours && lines.is_some_and(|lines| lines >> 2 > 270);
    asked.or_else(|| title.map(|title| if large { title.max(3.0) } else { title }))
}

/// What goes by who upscales, of the values written into a block; any other is `asked` as it is.
fn by_upscaler(key: &str, asked: Option<f64>, title: Option<f64>, ours: bool, lines: Option<u32>) -> Option<f64> {
    match key {
        LEVEL_BIAS => level_bias(asked, title, ours),
        FLARES => flares(asked, title, ours, lines),
        _ => asked,
    }
}

/// The lines of the output this run asks for.
fn lines(opts: &[Opt]) -> Option<u32> {
    let size = opts.iter().find(|o| matches!(o.def.target, Target::OutputSize { .. }))?;
    size.written().map(|v| size_of(v).1)
}

/// The `taa` value written into a block: ours, unless it is 0 while the
/// jitter is needed ([`jitter_needed`]); then the title's own value when it
/// is above 0, else 1 (the title's default). The file keeps its `taa = 0`,
/// which applies again once the title's own upscaler runs. Said once.
fn jitter_kept(value: Option<f64>, title: Option<f64>, needed: bool) -> Option<f64> {
    if !needed || value != Some(0.0) {
        return value;
    }
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        println!("settings       taa = 0 left out while DLSS or FSR upscales: the title jitters its camera only with TAA on (LEONIDA_ALLOW_TAA_OFF=1 keeps it off)");
    });
    Some(title.filter(|&t| t > 0.0).unwrap_or(1.0))
}

/// At the entry of `frame_settings_mgr_apply(manager, block, flag)`: our
/// values into `block`, which the title is about to make current; the
/// title's own values read from it first where ours are not in it.
///
/// # Safety
/// `block` must be the title's settings block, [`BLOCK_SIZE`] bytes,
/// writable, and not read by another thread meanwhile.
pub unsafe fn applying(block: *mut u8) {
    // In-game Vibration & Haptics Strength (0..=10 at block+0x230, build
    // 1.0.2.1), read even when no option of ours is set.
    // SAFETY: the caller's block is BLOCK_SIZE bytes (0x234 <= BLOCK_SIZE).
    let feedback_strength = unsafe { block.add(0x230).cast::<u32>().read_unaligned() };
    crate::modules::gameinput::set_feedback_strength(feedback_strength);
    if let Some(s) = state().as_mut() {
        // SAFETY: the caller's.
        lod_want(unsafe { apply_to(s, block) });
    }
}

/// [`applying`], with the settings `s`. The object detail distance of ours now in the block, `None` for the title's.
///
/// # Safety
/// As [`applying`].
unsafe fn apply_to(s: &mut State, block: *mut u8) -> Option<f64> {
    let mut distance = None;
    let ours_upscales = leonida_gpu::dlss::external_requested();
    let first = !s.applied;
    s.applied = true;
    let lines = lines(&s.opts);
    let mut ours = Vec::new();
    for o in &mut s.opts {
        // SAFETY: the caller's block.
        let Some(was) = (unsafe { get(block, o.def.target) }) else {
            continue;
        };
        // Never the one-frame step as the title's own ([`hdr_step`]).
        let was = if o.def.key == "hdr_black_level" {
            hdr_title_level(was, HDR_STEP.load(Ordering::Acquire), STEP_FROM.load(Ordering::Relaxed))
        } else {
            was
        };
        if first {
            o.title = Some(o.own.unwrap_or(was));
            // A value kept above what holds the option, now that the title's
            // own is known: the menu shows what runs. The file keeps its line.
            o.wanted = o.within_hold(o.wanted, Free::now());
            o.running = o.within_hold(o.running, Free::now());
        }
        let asked = o.written().or(o.own.filter(|own| *own != was));
        let mut value = clamp_ultra_setting(o.def.key, asked, o.title, Free::now());
        if o.def.key == "taa" {
            value = jitter_kept(value, o.title, jitter_needed());
        }
        value = by_upscaler(o.def.key, value, o.title, ours_upscales, lines);
        if o.def.key == "rt_local_shadows" {
            if first {
                LOCAL_POOL.store(LocalPool::made_at(value.unwrap_or(was)) as u8, Ordering::Relaxed);
                // Said once: what the title started with, what the file asked
                // and what runs, so a report says where a value above Low came from.
                println!(
                    "settings       rt_local_shadows: the title's {was}, asked {}, runs {}",
                    asked.map_or_else(|| "nothing".to_owned(), |v| v.to_string()),
                    value.unwrap_or(was)
                );
            } else {
                value = within_local_pool(o.def.key, value, LocalPool::now());
            }
        }
        if o.def.key == OBJECT_DISTANCE {
            distance = value;
        }
        match value {
            None => o.title = Some(was),
            Some(v) => {
                // SAFETY: as above, and writable (the caller).
                unsafe { put(block, o.def.target, v) };
                if first {
                    ours.push(format!(
                        "{} {} (the title's {})",
                        o.def.key,
                        o.number(v),
                        o.number(was)
                    ));
                }
                if o.def.env == Some("LEONIDA_FRAME_RATE") && o.env.is_some() && was != v {
                    println!(
                        "frame rate     the title's settings held a cap of {was} frames a second: made {v} (LEONIDA_FRAME_RATE)"
                    );
                }
            }
        }
    }
    if HDR_STEP.load(Ordering::Acquire) == STEP_GIVEN {
        if let Some(at) = black_level_at() {
            // SAFETY: the caller's block, writable; a field of the table.
            let level = unsafe { read(block, at, Kind::U32) as u32 };
            let from = STEP_FROM.load(Ordering::Relaxed);
            if let Some(to) = keep_hdr_step(level, from) {
                // The apply of our step: our own black level, if set, would undo it.
                // SAFETY: the caller's block, writable; a field of the table.
                unsafe { write(block, at, Kind::U32, f64::from(to)) };
                HDR_STEP.store(STEP_BACK, Ordering::Release);
            } else {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!(
                    "settings       HDR refresh left the title's changed black level ({level}) alone"
                );
            }
        } else {
            HDR_STEP.store(STEP_DONE, Ordering::Release);
        }
    }
    // The cap now in the block, ours or the title's: the frame clock's.
    for o in s.opts.iter().filter(|o| o.def.key == "frame_rate") {
        // SAFETY: the caller's block.
        if let Some(cap) = unsafe { get(block, o.def.target) } {
            leonida_gpu::frame::set_cap(cap as u32, o.written().map(|v| v.round() as u32));
        }
    }
    if first {
        println!(
            "settings       the title's first settings apply: {}",
            if ours.is_empty() {
                "nothing of ours in it".to_owned()
            } else {
                format!("ours put in: {}", ours.join(", "))
            }
        );
    }
    distance
}

/// At the entry of `frame_settings_mgr_update(manager)`, in a diagnostics
/// build: counted.
///
/// # Safety
/// `manager` must be the title's settings manager.
#[cfg(feature = "diagnostics")]
pub unsafe fn updating(manager: usize) {
    // SAFETY: the caller's.
    unsafe { count::entered(manager) };
}

/// At the entry of `frame_settings_mgr_needs_update(manager)`: a change
/// waiting to take effect in this run goes to the manager's set in a copy
/// of its current block, unless the manager holds a pending or a
/// restart-pending block of its own (then at a later frame).
///
/// The place is the title's: the manager's update is a node of a job
/// graph the title begins every frame, and this function is the node's
/// condition. With the settings file idle and nothing pending it answers
/// no and the update is not entered, which is every frame of the world;
/// the update itself is no place to hand a change over. The condition is
/// asked every frame, after the frame before's run of the graph was waited
/// for and before this one's update can be queued, so the set races with
/// no update, and its answer then has the pending flag the set raised:
/// the update commits the change in the same frame. A change of the
/// restart list needs no update (`leonida_game::settings::When::Reset`).
///
/// The frame's ask is also where the world LOD scale is held
/// ([`lod_scale_once`]): before any return, so a frame that hands nothing
/// over still corrects the scale the title's LOD start-up or its
/// subsystem init has replaced.
///
/// # Safety
/// `manager` must be the title's settings manager, at the entry of its
/// update's condition.
pub unsafe fn asking(manager: usize) {
    lod_scale_once();
    #[cfg(feature = "diagnostics")]
    count::asked();
    if HDR_STEP.load(Ordering::Acquire) != STEP_DONE {
        // SAFETY: the caller's.
        unsafe { hdr_step(manager) };
    }
    // SAFETY: the caller's.
    unsafe { highlights::keep_up(manager) };
    by_room::keep_up();
    if !QUEUED.load(Ordering::Acquire) {
        return;
    }
    #[cfg(feature = "diagnostics")]
    count::waiting();
    let mut guard = state();
    let Some(s) = guard.as_mut() else { return };
    let Some(m) = s.manager else { return };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        #[cfg(feature = "diagnostics")]
        count::held();
        return;
    }
    // Aligned as the title's own blocks; a copy the title only reads.
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes; written only
    // on this thread (by the apply).
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    let mut given = Vec::new();
    let ours_upscales = leonida_gpu::dlss::external_requested();
    let lines = lines(&s.opts);
    for o in &mut s.opts {
        let Some(pick) = o.queued.take() else {
            continue;
        };
        o.running = pick;
        if o.def.target.in_block()
            && let asked = pick.map(|i| o.def.choices[i].value).or(o.preset).or(o.auto)
            && let asked = clamp_ultra_setting(o.def.key, asked, o.title, Free::now())
            && let Some(v) = by_upscaler(o.def.key, asked, o.title, ours_upscales, lines).or(o.title)
            && let Some(v) = if o.def.key == "taa" { jitter_kept(Some(v), o.title, jitter_needed()) } else { Some(v) }
        {
            let v = within_local_pool(o.def.key, Some(v), LocalPool::now()).unwrap_or(v);
            // SAFETY: our copy, BLOCK_SIZE bytes.
            unsafe { put(block, o.def.target, v) };
            given.push(format!("{}={}", o.def.key, o.number(v)));
        }
    }
    QUEUED.store(false, Ordering::Release);
    drop(guard);
    if given.is_empty() {
        return;
    }
    // SAFETY: the caller's manager and our aligned copy of its block.
    let changed = unsafe { give(manager, m, block) };
    #[cfg(feature = "diagnostics")]
    count::given(changed);
    println!(
        "settings       given at once to the title's settings manager ({}): {}{}",
        thread(),
        given.join(", "),
        if changed { "" } else { "; it took no change" }
    );
    drop(copy);
}

/// Give the manager a settings block. Its set method copies the block
/// into pending storage and returns the change bit.
///
/// # Safety
/// As [`asking`]. `m` must describe this manager and `block` must point to
/// an aligned, readable copy of its current settings with our changes.
unsafe fn give(manager: usize, m: &SettingsManager, block: *const u8) -> bool {
    // SAFETY: the manager and vtable slot match the caller's build.
    unsafe {
        let vtable = *(manager as *const usize);
        let set: extern "system" fn(usize, usize) -> u8 =
            std::mem::transmute(*((vtable + m.set_slot) as *const usize));
        set(manager, block as usize) & 1 != 0
    }
}

/// Where the one-frame step of the title's HDR black level stands
/// ([`hdr_step`]).
static HDR_STEP: AtomicU8 = AtomicU8::new(STEP_WAITING);
/// For the world to draw.
const STEP_WAITING: u8 = 0;
/// Given with the level one step off; [`applying`] keeps the step.
const STEP_GIVEN: u8 = 1;
/// Applied; the level goes back at the next frame.
const STEP_BACK: u8 = 2;
const STEP_DONE: u8 = 3;
/// The black level the step went from.
static STEP_FROM: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq, Eq)]
enum PendingHdrStep {
    Applied,
    Restore(u32),
    Changed(u32),
    NotApplied(u32),
}

fn pending_hdr_step(step: u8, level: u32, from: u32) -> PendingHdrStep {
    let to = stepped(from);
    match (step, level) {
        (STEP_GIVEN, level) if level == to => PendingHdrStep::Applied,
        (STEP_GIVEN, level) if level == from => PendingHdrStep::NotApplied(level),
        (STEP_GIVEN, level) => PendingHdrStep::Changed(level),
        (STEP_BACK, level) if level == to => PendingHdrStep::Restore(from),
        (STEP_BACK, level) => PendingHdrStep::Changed(level),
        _ => PendingHdrStep::NotApplied(level),
    }
}

fn keep_hdr_step(level: u32, from: u32) -> Option<u32> {
    let to = stepped(from);
    (level == from || level == to).then_some(to)
}

fn hdr_title_level(was: f64, step: u8, from: u32) -> f64 {
    if matches!(step, STEP_GIVEN | STEP_BACK) && was == f64::from(stepped(from)) {
        f64::from(from)
    } else {
        was
    }
}

fn parse_hdr_refresh(value: &str) -> bool {
    !matches!(value.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
}

fn hdr_refresh_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = std::env::var("LEONIDA_HDR_REFRESH").map_or(true, |v| parse_hdr_refresh(&v));
        if !enabled {
            println!("settings       startup HDR refresh disabled by LEONIDA_HDR_REFRESH");
        }
        enabled
    })
}

#[derive(Debug, PartialEq, Eq)]
enum HdrStartup {
    Unavailable,
    Wait,
    Ready,
}

fn hdr_startup(available: bool, active: bool) -> HdrStartup {
    if !available {
        HdrStartup::Unavailable
    } else if !active {
        HdrStartup::Wait
    } else {
        HdrStartup::Ready
    }
}

/// Startup workaround for intermittent dim HDR. The display query is cached,
/// but the title sometimes misses its first HDR settings apply. Replace this
/// step once the renderer's initialization or listener ordering is understood.
/// Setting unchanged values has no effect. After two seconds of world draws,
/// change black level for one frame, then restore it even if HDR goes inactive.
/// `LEONIDA_HDR_REFRESH=0` disables the workaround for diagnosis.
///
/// # Safety
/// As [`asking`].
unsafe fn hdr_step(manager: usize) {
    let step = HDR_STEP.load(Ordering::Acquire);
    if step == STEP_DONE {
        return;
    }
    if step == STEP_WAITING {
        // title_display_info includes the HDR opt-in and turns empty once
        // the swap chain refused HDR10, so this does not wait for good.
        // Swap-chain activity can change on resize or Alt+Enter.
        let available = hdr_refresh_enabled() && leonida_gpu::hdr::title_display_info().is_some();
        match hdr_startup(available, leonida_gpu::hdr::hdr_active()) {
            HdrStartup::Unavailable => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                return;
            }
            HdrStartup::Wait => return,
            HdrStartup::Ready if !world_drawn() => return,
            HdrStartup::Ready => {}
        }
    }
    let Some(at) = black_level_at() else {
        HDR_STEP.store(STEP_DONE, Ordering::Release);
        return;
    };
    let Some(m) = state().as_ref().and_then(|s| s.manager) else {
        return;
    };
    // SAFETY: the manager's flag bytes (the caller; offsets of the table).
    let busy = unsafe {
        ((manager + m.pending_flag_at) as *const u8).read() != 0
            || ((manager + m.restart_flag_at) as *const u8).read() != 0
    };
    if busy {
        return;
    }
    let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
    let block = copy.as_mut_ptr().cast::<u8>();
    // SAFETY: the manager's current block, BLOCK_SIZE bytes, as in `asking`.
    unsafe {
        std::ptr::copy_nonoverlapping((manager + m.current_at) as *const u8, block, BLOCK_SIZE)
    };
    // SAFETY: our copy.
    let level = unsafe { read(block, at, Kind::U32) } as u32;
    let from = STEP_FROM.load(Ordering::Relaxed);
    let to = if step == STEP_WAITING {
        STEP_FROM.store(level, Ordering::Relaxed);
        HDR_STEP.store(STEP_GIVEN, Ordering::Release);
        stepped(level)
    } else {
        match pending_hdr_step(step, level, from) {
            PendingHdrStep::Applied => {
                // The apply hook did not run, but the title now holds our
                // temporary value. Restore it on the next settings pass.
                HDR_STEP.store(STEP_BACK, Ordering::Release);
                println!(
                    "settings       HDR refresh apply was observed; restoring on the next pass"
                );
                return;
            }
            PendingHdrStep::Restore(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                value
            }
            PendingHdrStep::Changed(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!(
                    "settings       HDR refresh kept the title's changed black level ({value})"
                );
                return;
            }
            PendingHdrStep::NotApplied(value) => {
                HDR_STEP.store(STEP_DONE, Ordering::Release);
                println!("settings       HDR refresh was not applied; keeping black level {value}");
                return;
            }
        }
    };
    // SAFETY: our copy.
    unsafe { write(block, at, Kind::U32, f64::from(to)) };
    // SAFETY: the caller's manager and our aligned copy of its block.
    let changed = unsafe { give(manager, m, block) };
    if !changed {
        // Nothing pending, so no apply comes.
        HDR_STEP.store(STEP_DONE, Ordering::Release);
    }
    println!(
        "settings       the title's HDR picture: black level {level} -> {to} {}{}",
        if step == STEP_WAITING {
            "for a frame, so the picture takes its HDR settings"
        } else {
            "(back)"
        },
        if changed { "" } else { " (no change)" }
    );
    drop(copy);
}

/// The black level one step off, within 0 to 100.
fn stepped(level: u32) -> u32 {
    if level < 100 { level + 1 } else { level - 1 }
}

/// Where the title's settings block holds its HDR black level.
fn black_level_at() -> Option<usize> {
    SETTINGS.iter().find(|s| s.key == "hdr_black_level").and_then(|s| match s.target {
        Target::Field { at, .. } => Some(at),
        _ => None,
    })
}

/// Whether the title has had its world on the screen for two seconds without a
/// break, with no menu, cutscene or load.
fn world_drawn() -> bool {
    static SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut since = SINCE.lock().unwrap_or_else(|e| e.into_inner());
    if !leonida_gpu::in_the_world() {
        *since = None;
        return false;
    }
    since.get_or_insert_with(std::time::Instant::now).elapsed() >= std::time::Duration::from_secs(2)
}

/// Resolves the legacy UI surface size (`+0x63C/+0x640`) for sub-4K outputs.
/// Only uses a virtual HUD layout when `ultrawide_output` actually installed one, or the size
/// `leonida-ultrawide` gave the interface plane ([`wide_ready`]);
/// standard sub-4K Series X/S outputs (`2560x1440`, `1920x1080`, `1664x936`, `1280x720`)
/// use `(3840, 2160)` to match the patched UI memory pool.
fn legacy_ui_size(active_virtual: Option<(u32, u32)>) -> (u32, u32) {
    active_virtual.unwrap_or((3840, 2160))
}

/// The calling thread, for the log.
fn thread() -> String {
    // SAFETY: a plain query.
    let id = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    format!("thread {id}")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    use leonida_game::settings::{
        BLOCK_SIZE, OBJECT_DISTANCE, PICTURE_PRESET, PS5_PRO, PS5_PRO_KEPT_BY_TITLE, SETTINGS, Setting, Target,
        size_of,
    };

    use super::{FLARES, LEVEL_BIAS, allows_taa_off, auto_for, by_upscaler, jitter_kept, level_bias};
    use super::{
        Opt, Pick, Preset, State, apply_to, applying, effects_kept_in, env, file, get, legacy_ui_size, lod_hold,
        lod_say, menu, on_in, parse, parse_scale_env, put, sharp_at_speed_in, state, take_preset,
    };

    #[test]
    fn the_automatic_size_is_the_opening_screens_or_the_primary_ones_where_none_fits() {
        let auto = |screens: &[(u32, u32)], wide| {
            auto_for(screens.iter().copied(), wide, None).map(|(size, monitor)| (size_of(size), monitor))
        };
        let main = (2560, 1440);
        assert_eq!(auto(&[(1920, 1080), main], true), Some(((1920, 1080), (1920, 1080))));
        assert_eq!(auto(&[(3440, 1440), main], true), Some(((3440, 1440), (3440, 1440))));
        // Upright, or too small: the primary one's, and that is the one said.
        for none_fits in [(1080, 1920), (1280, 700), (1024, 600)] {
            assert_eq!(auto(&[none_fits, main], true), Some((main, main)), "{none_fits:?}");
            assert_eq!(auto(&[none_fits], true), None, "{none_fits:?}");
        }
        assert_eq!(auto(&[], false), None);
        // The Series S console's pixels, whichever screen it is.
        let small = auto_for([(1080, 1920), (3840, 2160)], true, Some(1920 * 1080));
        assert_eq!(small.map(|(size, _)| size_of(size)), Some((1920, 1080)));
    }

    #[test]
    fn the_interval_asked_at_start_is_the_one_the_highest_cap_gives() {
        use leonida_gpu::frame::{MAX_CAP, SIXTIETH};
        let caps: Vec<u32> = SETTINGS
            .iter()
            .filter(|s| s.key == "frame_rate")
            .flat_map(|s| s.choices.iter().filter(|c| c.text != "unlimited").map(|c| c.value as u32))
            .collect();
        let highest = *caps.iter().max().expect("frame_rate has choices");
        assert!(highest <= MAX_CAP, "the clock paces every cap the settings offer");
        // The title asks for a sixtieth at start (rounded to a microsecond):
        // never other than what the settings' highest cap gives.
        let from_cap = std::time::Duration::from_nanos(1_000_000_000 / u64::from(highest));
        let gap = SIXTIETH.abs_diff(from_cap);
        assert_eq!(highest, 60);
        assert!(gap < std::time::Duration::from_micros(1), "{gap:?}");
    }

    #[test]
    fn output_size_parses_exact_and_shorthand_presets() {
        let res = SETTINGS
            .iter()
            .find(|s| matches!(s.target, Target::OutputSize { .. }))
            .expect("resolution setting exists");
        let parsed_dims = |raw: &str| {
            parse(res, raw)
                .flatten()
                .map(|idx| size_of(res.choices[idx].value))
        };
        assert_eq!(parsed_dims("2560x1440"), Some((2560, 1440)));
        assert_eq!(parsed_dims("1440p"), Some((2560, 1440)));
        assert_eq!(parsed_dims("1080P"), Some((1920, 1080)));
        assert_eq!(parsed_dims("936p"), Some((1664, 936)));
        assert_eq!(parsed_dims("720p"), Some((1280, 720)));
        assert_eq!(parsed_dims("4k"), Some((3840, 2160)));
        assert_eq!(parsed_dims("2160p"), Some((3840, 2160)));
        assert_eq!(parse(res, "default"), Some(None));
        assert_eq!(parse(res, "800x600"), None);
    }

    /// `frame_generator = xefg` in settings.ini (or `LEONIDA_FRAME_GENERATOR=xefg`,
    /// or its number) names Intel's XeSS frame generation: the number the
    /// layer reads (`leonida_gpu::xefg::GENERATOR`), never another
    /// generator's (a value it did not know would fall back to the default,
    /// DLSS where the card has it, without a word).
    #[test]
    fn frame_generator_xefg_names_intels_generator() {
        let def = SETTINGS.iter().find(|s| s.key == "frame_generator").expect("frame_generator setting exists");
        let value = |raw: &str| parse(def, raw).flatten().map(|i| def.choices[i].value);
        let xefg = f64::from(leonida_gpu::xefg::GENERATOR);
        assert_eq!(value("xefg"), Some(xefg));
        assert_eq!(value("XeFG"), Some(xefg));
        assert_eq!(value("5"), Some(xefg));
        assert_eq!(value("dlss"), Some(1.0));
        assert_eq!(value("ditto"), Some(4.0));
        assert_eq!(parse(def, "xess"), None);
        assert_eq!(parse(def, "default"), Some(None));
    }

    #[test]
    fn legacy_ui_size_only_uses_active_virtual_hud() {
        assert_eq!(legacy_ui_size(None), (3840, 2160));
        assert_eq!(legacy_ui_size(Some((5160, 2160))), (5160, 2160));
    }

    /// The hold writes only when the title's value differs from what was
    /// asked for: a correction says its line once, an equal value and a run
    /// with nothing asked for are silent, and the log stops at sixteen.
    #[test]
    fn the_lod_hold_corrects_only_a_differing_value_and_says_it_sixteen_times() {
        let mut cell = 1.0f32.to_bits();
        let at = std::ptr::addr_of_mut!(cell) as usize;
        let read = || unsafe { (at as *const u32).read_volatile() };
        // The title's LOD start-up stored 1.0: the asked 2.0 goes back, once.
        assert_eq!(lod_hold(2.0f32.to_bits(), at), Some(1.0f32.to_bits()));
        assert_eq!(f32::from_bits(read()), 2.0);
        // Already the asked value: nothing written, nothing said.
        assert_eq!(lod_hold(2.0f32.to_bits(), at), None);
        // Nothing asked for: the title's own value stays as it is.
        assert_eq!(lod_hold(0, at), None);
        assert_eq!(f32::from_bits(read()), 2.0);
        // No global installed yet: nothing.
        assert_eq!(lod_hold(2.0f32.to_bits(), 0), None);
        let said = std::sync::atomic::AtomicU8::new(0);
        for i in 0..16 {
            assert!(lod_say(&said), "line {i}");
        }
        assert_eq!(said.load(Ordering::Relaxed), 16);
        assert!(!lod_say(&said), "sixteen lines a run");
        assert_eq!(said.load(Ordering::Relaxed), 16);
    }

    /// The object detail distance kept in the file is the one the hold is given at each apply, and none when it is
    /// left to the title: once the option had another key than the one looked for here, and nothing was held.
    #[test]
    fn the_distance_kept_is_the_one_held_in_the_world() {
        let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
        let block = copy.as_mut_ptr().cast::<u8>();
        let mut held = |values: &[(&str, &str)]| {
            let mut s = state_of(options_with(values));
            let target = s.opts[at(&s.opts, OBJECT_DISTANCE)].def.target;
            // SAFETY: our copy, BLOCK_SIZE bytes, on this thread only.
            unsafe {
                put(block, target, 1.0);
                let held = apply_to(&mut s, block);
                (held, get(block, target))
            }
        };
        assert_eq!(held(&[(OBJECT_DISTANCE, "0.5")]), (Some(0.5), Some(0.5)));
        assert_eq!(held(&[(OBJECT_DISTANCE, "4")]), (Some(4.0), Some(4.0)));
        assert_eq!(held(&[]), (None, Some(1.0)));
    }

    /// The Series S's sharpness by hand goes under our upscalers alone, comes back with the title's own, and is never
    /// put in the place of the player's.
    #[test]
    fn the_titles_level_bias_is_left_out_under_an_external_upscaler() {
        assert_eq!(level_bias(None, Some(-1.5), true), Some(0.0));
        assert_eq!(level_bias(None, Some(-1.5), false), Some(-1.5));
        assert_eq!(level_bias(Some(-1.0), Some(-1.5), true), Some(-1.0));
        assert_eq!(level_bias(None, Some(0.0), true), None, "Series X");
        assert_eq!(level_bias(None, None, true), None);
        assert!(SETTINGS.iter().any(|o| o.key == LEVEL_BIAS));
    }

    /// Lamps at night have no larger stars under our upscalers; the player's choice and a coarser one of the title's stay.
    #[test]
    fn the_stars_of_lamps_come_from_270_lines_at_most_under_an_external_upscaler() {
        let at = |title, ours, lines| by_upscaler(FLARES, None, Some(title), ours, Some(lines));
        assert_eq!([720, 1080, 1440, 2160].map(|n| at(2.0, true, n)), [Some(2.0), Some(2.0), Some(3.0), Some(3.0)]);
        assert_eq!((at(2.0, false, 2160), at(4.0, true, 2160)), (Some(2.0), Some(4.0)));
        assert_eq!(by_upscaler(FLARES, Some(1.0), Some(2.0), true, Some(2160)), Some(1.0));
        assert_eq!(by_upscaler(FLARES, None, Some(2.0), true, None), Some(2.0));
        assert_eq!(by_upscaler("grass_lod", None, Some(2.0), true, Some(2160)), None);
        assert!(SETTINGS.iter().any(|o| o.key == FLARES));
    }

    /// `taa = 0` is kept out of the block only while DLSS or FSR is to
    /// upscale, and then gives the title's positive value or 1.
    #[test]
    fn taa_off_keeps_the_jitter_under_an_external_upscaler() {
        assert_eq!(jitter_kept(Some(0.0), Some(2.0), true), Some(2.0));
        assert_eq!(jitter_kept(Some(0.0), Some(0.0), true), Some(1.0));
        assert_eq!(jitter_kept(Some(0.0), None, true), Some(1.0));
        assert_eq!(jitter_kept(Some(0.0), Some(2.0), false), Some(0.0));
        assert_eq!(jitter_kept(Some(1.0), Some(2.0), true), Some(1.0));
        assert_eq!(jitter_kept(None, Some(2.0), true), None);
        assert!(allows_taa_off(Some(" 1 ")));
        assert!(!allows_taa_off(Some("0")));
        assert!(!allows_taa_off(None));
    }

    /// The title's first [`applying`] of a block holding its own `taa`:
    /// with `taa` at default the block keeps the title's value (nothing of
    /// ours goes in); an explicit 0, 1 or 2 is written over it. Either way
    /// the title's value is read first. The only test of this module that
    /// sets [`super::STATE`].
    #[test]
    fn taa_at_default_leaves_the_titles_value_untouched() {
        let taa = SETTINGS
            .iter()
            .find(|s| s.key == "taa")
            .expect("setting exists");
        let values: Vec<f64> = taa.choices.iter().map(|c| c.value).collect();
        assert_eq!(values, [0.0, 1.0, 2.0]);
        // Non-zero title value (`1` or `2` depending on profile).
        const TITLE: f64 = 2.0;
        // With `taa` at `pick`: the block's `taa` after the apply, and the
        // title's value as read.
        let apply = |pick: Pick| {
            *state() = Some(State {
                path: PathBuf::new(),
                file: file::File::parse(""),
                opts: vec![Opt {
                    def: taa,
                    wanted: pick,
                    running: pick,
                    queued: None,
                    title: None,
                    env: None,
                    auto: None,
                    preset: None,
                    own: None,
                }],
                menu: menu::Menu::default(),
                manager: None,
                live: false,
                applied: false,
            });
            let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
            let block = copy.as_mut_ptr().cast::<u8>();
            // SAFETY: our copy, BLOCK_SIZE bytes, on this thread only.
            let after = unsafe {
                put(block, taa.target, TITLE);
                applying(block);
                get(block, taa.target)
            };
            let title = state().take().and_then(|s| s.opts[0].title);
            (after, title)
        };
        assert_eq!(apply(None), (Some(TITLE), Some(TITLE)));
        for (i, c) in taa.choices.iter().enumerate() {
            assert_eq!(apply(Some(i)), (Some(c.value), Some(TITLE)), "taa {}", c.text);
        }
    }

    fn options() -> Vec<Opt> {
        SETTINGS
            .iter()
            .map(|def| Opt {
                def,
                wanted: None,
                running: None,
                queued: None,
                title: None,
                env: None,
                auto: None,
                preset: None,
                own: None,
            })
            .collect()
    }

    #[test]
    fn colour_options_read_their_numbers_names_and_off() {
        use super::{color_part, color_value, display_choice};
        use leonida_game::settings::{Color, When};
        let def = |key: &str| SETTINGS.iter().find(|s| s.key == key).expect("the option");
        let sat = def("color_saturation");
        assert_eq!(color_value(Color::Saturation, sat.choices, " 1.3 "), Some(1.3));
        assert_eq!(color_value(Color::Saturation, sat.choices, "1.25"), Some(1.25));
        assert_eq!(color_value(Color::Saturation, sat.choices, "2"), None);
        assert_eq!(color_value(Color::Saturation, sat.choices, "off"), None);
        let warmth = def("color_warmth");
        assert_eq!(color_value(Color::Warmth, warmth.choices, "+0.4"), Some(0.4));
        assert_eq!(color_value(Color::Warmth, warmth.choices, "-1"), Some(-1.0));
        let tint = def("color_tint");
        assert_eq!(color_value(Color::TintHue, tint.choices, "Teal"), Some(180.0));
        assert_eq!(color_value(Color::TintHue, tint.choices, "95"), Some(95.0));
        assert_eq!(color_value(Color::TintHue, tint.choices, "purple"), None);
        assert_eq!(color_value(Color::ShadowHue, def("color_shadow_tint").choices, "Blue"), Some(215.0));
        assert_eq!(color_value(Color::LightHue, def("color_light_tint").choices, "off"), None);
        assert_eq!(color_value(Color::Saturation, sat.choices, "0"), Some(0.0));
        for (key, part) in [
            ("color_tint_strength", Color::TintStrength),
            ("color_cine", Color::Cine),
            ("color_two_strip", Color::TwoStrip),
            ("color_split", Color::Split),
            ("color_neutral_greys", Color::NeutralGreys),
            ("color_clarity", Color::Clarity),
            ("color_sharpness", Color::Sharpness),
            ("color_grain", Color::Grain),
            ("color_vignette", Color::Vignette),
        ] {
            assert_eq!(color_value(part, def(key).choices, "OFF"), Some(0.0), "{key}");
            assert_eq!(color_value(part, def(key).choices, "0.35"), Some(0.35), "{key}");
            assert_eq!(color_value(part, def(key).choices, "1.5"), None, "{key}");
        }
        // Every colour option is live, of the layer's own, and its default
        // changes nothing.
        let mut seen = 0;
        for s in SETTINGS.iter().filter(|s| matches!(s.target, Target::Color(_))) {
            seen += 1;
            assert_eq!(s.when, When::Now, "{}", s.key);
            assert!(!s.target.in_block(), "{}", s.key);
            let Target::Color(part) = s.target else { unreachable!() };
            let default = s.target.layer_default().expect("a default");
            let value = color_value(part, s.choices, default).expect("the default is a value");
            assert_eq!(value as f32, color_part(part).default_value(), "{}", s.key);
            assert!(!display_choice(s.target, default).is_empty());
        }
        assert_eq!(seen, 15);
    }

    /// A choice that has a word in the menu's languages is shown by it, not by the settings file's own.
    #[test]
    fn a_choice_with_a_translation_is_shown_by_it() {
        let mut seen = 0;
        for s in SETTINGS.iter().filter(|s| s.target != Target::Language) {
            for c in s.choices {
                let key = format!("menu.choice.{}", c.text.replace(' ', "_"));
                if let Some(word) = leonida_core::i18n::lookup(&key) {
                    seen += 1;
                    assert_eq!(super::display_choice(s.target, c.text), word, "{} = {}", s.key, c.text);
                }
            }
        }
        assert!(seen > 20, "{seen}");
    }

    fn at(opts: &[Opt], key: &str) -> usize {
        opts.iter().position(|o| o.def.key == key).unwrap_or_else(|| panic!("{key} is no option"))
    }

    /// The options as a start reads them from a file that gives `values`.
    pub(super) fn options_with(values: &[(&str, &str)]) -> Vec<Opt> {
        let mut opts = options();
        for (key, text) in values {
            let i = at(&opts, key);
            opts[i].wanted = parse(opts[i].def, text).unwrap_or_else(|| panic!("{key} has no {text}"));
            opts[i].running = opts[i].wanted;
        }
        opts
    }

    fn written(opts: &[Opt]) -> Vec<Option<f64>> {
        opts.iter().map(Opt::written).collect()
    }

    /// What the title draws around its picture (its dark edges, the bars of its
    /// cutscenes) is kept unless the file or the variable has it left out, and its reflections are its levels' own.
    #[test]
    fn the_picture_s_edges_are_kept_unless_asked() {
        let switches = [
            ("no_vignette", Target::NoVignette, "LEONIDA_NO_VIGNETTE"),
            ("effect_vignettes", Target::EffectVignettes, "LEONIDA_EFFECT_VIGNETTES"),
            ("no_letterbox", Target::NoLetterbox, "LEONIDA_NO_LETTERBOX"),
            ("full_reflections", Target::FullReflections, "LEONIDA_FULL_REFLECTIONS"),
        ];
        for (key, target, variable) in switches {
            assert!(!on_in(&options(), target));
            for text in ["0", "off", "default"] {
                assert!(!on_in(&options_with(&[(key, text)]), target), "{key} {text}");
            }
            for text in ["1", "on", "ON"] {
                assert!(on_in(&options_with(&[(key, text)]), target), "{key} {text}");
            }
            let mut env = options();
            let i = at(&env, key);
            env[i].env = Some(("1".to_owned(), 1.0));
            assert!(on_in(&env, target), "{variable}=1 over a file without it");
            let mut env_off = options_with(&[(key, "on")]);
            env_off[i].env = Some(("0".to_owned(), 0.0));
            assert!(!on_in(&env_off, target), "{variable}=0 over the file's on");
            let no = SETTINGS.iter().find(|s| s.key == key).expect("the option");
            assert_eq!((no.env, no.target.layer_default(), no.target.in_block()), (Some(variable), Some("off"), false));
        }
    }

    /// An option whose hooks are not in the title (another build, the switch off) waits for the next start, as the menu
    /// says then; one that is taken changes at once, and what takes it is told the value.
    #[test]
    fn an_option_changes_in_play_only_where_something_takes_it() {
        use super::When;
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static TOLD: AtomicU32 = AtomicU32::new(0);
        let when = |key: &str| {
            let opts = options();
            opts[at(&opts, key)].when(true)
        };
        for key in ["effect_vignettes", "no_letterbox", "sharp_at_speed", "full_reflections"] {
            assert!(matches!(when(key), When::Start(_)), "{key}: nothing of the title is there");
        }
        super::taken_by(Target::NoVignette, |value| {
            TOLD.store(value.map_or(9, |v| v as u32), Relaxed);
        });
        assert_eq!(when("no_vignette"), When::Now);
        for (value, told) in [(Some(1.0), 1), (Some(0.0), 0), (None, 9)] {
            super::ours(Target::NoVignette, value);
            assert_eq!(TOLD.load(Relaxed), told, "{value:?}");
        }
        // The samplers are the layer's own to make again.
        assert_eq!((when("texture_sharpness"), when("anisotropic_16")), (When::Now, When::Now));
        // Made once, as the title starts: these say so whatever is there.
        for key in ["resolution", "hdr", "depth_of_field", "heat_haze", PICTURE_PRESET, "nvapi_cvv"] {
            assert!(matches!(when(key), When::Start(_)), "{key}");
        }
    }

    /// The title's screen effects stay unless the file or the variable has one left out, and one alone is.
    #[test]
    fn the_screen_effects_are_kept_unless_asked() {
        assert_eq!(effects_kept_in(&options()), [true; 2]);
        assert_eq!(effects_kept_in(&options_with(&[("depth_of_field", "on"), ("heat_haze", "default")])), [true; 2]);
        assert_eq!(effects_kept_in(&options_with(&[("depth_of_field", "off")])), [false, true]);
        assert_eq!(effects_kept_in(&options_with(&[("heat_haze", "0")])), [true, false]);
        let mut env = options_with(&[("heat_haze", "off")]);
        let i = at(&env, "heat_haze");
        env[i].env = Some(("1".to_owned(), 1.0));
        assert_eq!(effects_kept_in(&env), [true; 2], "the variable over the file");
        for (key, variable) in [("depth_of_field", "LEONIDA_DEPTH_OF_FIELD"), ("heat_haze", "LEONIDA_HEAT_HAZE")] {
            let def = SETTINGS.iter().find(|s| s.key == key).expect("the option");
            assert_eq!((def.env, def.target.layer_default(), def.target.in_block()), (Some(variable), Some("on"), false));
            assert!(matches!(def.when, leonida_game::settings::When::Start(_)), "before the first translation");
        }
    }

    /// Off by itself, the file's, and the variable's over it, told apart: a file may come from a PC with a larger card.
    #[test]
    fn textures_at_speed_are_the_titles_unless_asked() {
        assert_eq!(sharp_at_speed_in(&options()), (0, false));
        for (text, value) in [("off", 0), ("default", 0), ("auto", 1), ("ALWAYS", 2)] {
            assert_eq!(sharp_at_speed_in(&options_with(&[("sharp_at_speed", text)])), (value, false), "{text}");
        }
        let mut env = options_with(&[("sharp_at_speed", "always")]);
        let i = at(&env, "sharp_at_speed");
        env[i].env = Some(("auto".to_owned(), 1.0));
        assert_eq!(sharp_at_speed_in(&env), (1, true));
        let def = SETTINGS.iter().find(|s| s.key == "sharp_at_speed").expect("the option");
        assert_eq!((def.env, def.target.layer_default()), (Some("LEONIDA_SHARP_AT_SPEED"), Some("off")));
    }

    /// The streets' factors by a variable: a percentage or a number, none out of what the menu offers.
    #[test]
    fn a_factor_is_read_as_a_percentage_or_a_number() {
        let read = |text| parse_scale_env(text, 0.0, 1.5);
        assert_eq!([read("75%"), read(" 0.75 "), read("0%"), read("1.5")], [Some(0.75), Some(0.75), Some(0.0), Some(1.5)]);
        assert_eq!([read("160%"), read("-0.1"), read("NaN"), read("many")], [None; 4]);
    }

    /// The preset is beneath the player's values: it gives the options left at
    /// default theirs, changes no other, and a start without it is what it was.
    #[test]
    fn the_picture_preset_fills_only_the_defaults_and_goes_without_a_trace() {
        let player = [("reflection_quality", "low"), ("gamma", "18"), ("upscaler_mode", "balanced"), ("frame_generation", "3x")];
        let mut before = options_with(&player);
        assert_eq!(take_preset(&mut before, true, false, || false), Preset::None);

        let mut with: Vec<(&str, &str)> = player.to_vec();
        with.push((PICTURE_PRESET, "ps5-pro"));
        let mut on = options_with(&with);
        assert_eq!(take_preset(&mut on, true, false, || false), Preset::Ps5Pro(PS5_PRO.len() - 1), "all but the player's reflections");
        for (o, was) in on.iter().zip(&before) {
            let ours = PS5_PRO.iter().find(|(key, _)| *key == o.def.key);
            match ours {
                _ if o.def.key == PICTURE_PRESET => {}
                Some((key, text)) if *key != "reflection_quality" => {
                    let i = parse(o.def, text).flatten().expect("a value of the option");
                    assert_eq!(o.written(), Some(o.def.choices[i].value), "{key}");
                    assert_eq!(o.wanted, None, "{key}: the option itself stays at default");
                }
                _ => assert_eq!(o.written(), was.written(), "{}", o.def.key),
            }
        }

        // A Radeon has one line of its own, and the player's choice goes before it, too.
        let sun = at(&on, "rt_directional_shadows");
        let value = |opts: &mut Vec<super::Opt>| {
            take_preset(opts, true, false, || true);
            opts[sun].written()
        };
        assert_eq!((on[sun].written(), value(&mut options_with(&with))), (Some(2.0), Some(0.0)));
        with.push(("rt_directional_shadows", "ultra"));
        assert_eq!(value(&mut options_with(&with)), Some(3.0));
        with.pop();

        // Back to the Series X, and to the Series S: everything as before.
        let mut off = options_with(&player);
        assert_eq!(take_preset(&mut off, true, true, || false), Preset::None);
        assert_eq!(written(&off), written(&before));
        let mut series_s = options_with(&with);
        assert_eq!(take_preset(&mut series_s, false, true, || false), Preset::NotHere);
        let preset = at(&series_s, PICTURE_PRESET);
        series_s[preset].running = None;
        assert_eq!(written(&series_s), written(&before));
    }

    /// What the menu writes when the preset is chosen and left again: its own
    /// line alone.
    #[test]
    fn choosing_the_preset_in_the_menu_writes_its_own_line_alone() {
        let dir = std::env::temp_dir().join(format!("leonida-picture-preset-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let text = "[picture]\ngamma = 18\npicture_preset = default\n\n[untested]\nreflection_quality = low ; mine\n";
        let mut s = state_of(options_with(&[("gamma", "18"), ("reflection_quality", "low")]));
        s.path = dir.join("settings.ini");
        s.file = file::File::parse(text);
        let o = at(&s.opts, PICTURE_PRESET);
        menu::change(&mut s, o, Some(0));
        let on = std::fs::read_to_string(&s.path).expect("written");
        menu::change(&mut s, o, None);
        let off = std::fs::read_to_string(&s.path).expect("written");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(on, text.replace("picture_preset = default", "picture_preset = ps5-pro"));
        assert_eq!(off, text);
    }

    fn state_of(opts: Vec<Opt>) -> State {
        State {
            path: PathBuf::new(),
            file: file::File::parse(""),
            opts,
            menu: menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    /// A block as the title fills it, given to its first apply: what it has
    /// after, by key.
    fn applied(opts: Vec<Opt>, title: &[(&str, f64)]) -> (Vec<f64>, State) {
        let mut s = state_of(opts);
        let mut copy = vec![0u128; BLOCK_SIZE.div_ceil(16)];
        let block = copy.as_mut_ptr().cast::<u8>();
        // SAFETY: our copy, BLOCK_SIZE bytes, on this thread only.
        let after = unsafe {
            for (key, v) in title {
                put(block, s.opts[at(&s.opts, key)].def.target, *v);
            }
            apply_to(&mut s, block);
            title.iter().map(|(key, _)| get(block, s.opts[at(&s.opts, key)].def.target).expect("the title's")).collect()
        };
        (after, s)
    }

    /// Without ray tracing the two options that size its work go to their lowest, the player's own value first and the
    /// picture preset's after; nothing else moves, and none of them is one the title keeps in its own file.
    #[test]
    fn without_rays_their_work_is_the_least_unless_the_player_says() {
        use super::{WITHOUT_RAYS_VALUES, take_without_rays};
        for (player, given) in [
            (&[][..], &["global_illumination_quality=low", "reflection_quality=low"][..]),
            (&[("reflection_quality", "high")], &["global_illumination_quality=low"]),
            (&[(PICTURE_PRESET, "ps5-pro")], &["global_illumination_quality=low", "reflection_quality=low"]),
        ] {
            let (mut opts, mut before) = (options_with(player), options_with(player));
            for opts in [&mut opts, &mut before] {
                take_preset(opts, true, false, || false);
            }
            assert_eq!(take_without_rays(&mut opts), given);
            for (o, was) in opts.iter().zip(&before) {
                match given.iter().any(|g| g.starts_with(o.def.key)) {
                    true => assert_eq!((o.written(), o.wanted), (Some(0.0), None), "{}", o.def.key),
                    false => assert_eq!(o.written(), was.written(), "{}", o.def.key),
                }
            }
        }
        for (key, _) in WITHOUT_RAYS_VALUES {
            assert!(PS5_PRO_KEPT_BY_TITLE.iter().all(|(kept, _)| kept != key), "{key}");
        }
    }

    /// The preset's value takes the title's place, where that one is higher too
    /// (its Custom level, 4), and the player's takes the preset's.
    #[test]
    fn the_preset_has_its_value_whatever_the_titles_own() {
        let mut opts = options_with(&[(PICTURE_PRESET, "ps5-pro"), ("reflection_quality", "high")]);
        take_preset(&mut opts, true, false, || false);
        let title = [
            ("timecycle_quality", 3.0),
            ("volumetrics_lighting_quality", 4.0),
            ("bvh_quality", 2.0),
            ("local_shadow_quality", 0.0),
            ("rt_directional_shadows", 0.0),
            ("water_quality", 4.0),
            ("async_compute_enabled", 1.0),
            ("reflection_quality", 1.0),
        ];
        let (after, s) = applied(opts, &title);
        assert_eq!(after, [1.0, 1.0, 3.0, 2.0, 2.0, 2.0, 1.0, 2.0]);
        assert_eq!(s.opts[at(&s.opts, "bvh_quality")].title, Some(2.0), "the console's own is still known");
    }

    /// The title may have saved the preset's switches in its own file: a later
    /// run without the preset puts the console's back, and only where the
    /// player asked for nothing. A PC the preset never ran on is left alone.
    #[test]
    fn a_switch_the_title_saved_from_the_preset_goes_back_to_the_consoles() {
        let all = options();
        let number = |key: &str, text: &str| {
            let def = all[at(&all, key)].def;
            def.choices[parse(def, text).flatten().expect("a value of the option")].value
        };
        // (One the preset no longer has is as the console has it.)
        let ours = |key: &str, own: &str| PS5_PRO.iter().find(|(k, _)| *k == key).map_or(number(key, own), |(_, text)| number(key, text));
        let saved: Vec<(&str, f64)> = PS5_PRO_KEPT_BY_TITLE.iter().map(|&(key, own)| (key, ours(key, own))).collect();
        let presets: Vec<f64> = saved.iter().map(|(_, v)| *v).collect();
        let consoles: Vec<f64> = PS5_PRO_KEPT_BY_TITLE.iter().map(|&(key, own)| number(key, own)).collect();
        assert_ne!(presets, consoles);
        let run = |values: &[(&str, &str)], ran_before: bool| {
            let mut opts = options_with(values);
            take_preset(&mut opts, true, ran_before, || false);
            applied(opts, &saved).0
        };
        assert_eq!(run(&[], true), consoles);
        let mut chosen = consoles.clone();
        chosen[0] = 1.0;
        assert_eq!(PS5_PRO_KEPT_BY_TITLE[0], ("shadow_long_shadows", "off"));
        assert_eq!(run(&[("shadow_long_shadows", "on")], true), chosen);
        assert_eq!(run(&[], false), presets);
        assert_eq!(run(&[(PICTURE_PRESET, "ps5-pro")], true), presets);
    }

    #[test]
    fn local_shadows_are_held_at_low_and_the_other_options_are_free() {
        use super::{Free, clamp_ultra_setting};
        let none = Free::default();
        assert_eq!(clamp_ultra_setting("rt_local_shadows", Some(3.0), Some(0.0), none), Some(0.0));
        // Above Low even where the title started higher (a value an earlier
        // run saved in the title's own settings).
        assert_eq!(clamp_ultra_setting("rt_local_shadows", Some(1.0), Some(2.0), none), Some(0.0));
        assert_eq!(clamp_ultra_setting("rt_local_shadows", None, Some(3.0), none), Some(0.0));
        // The title's not known yet: held all the same.
        assert_eq!(clamp_ultra_setting("rt_local_shadows", Some(3.0), None, none), Some(0.0));
        // Low asked, or left at a Low title: as asked.
        assert_eq!(clamp_ultra_setting("rt_local_shadows", Some(0.0), Some(2.0), none), Some(0.0));
        assert_eq!(clamp_ultra_setting("rt_local_shadows", None, Some(0.0), none), None);
        let local = Free { local: true, ..none };
        assert_eq!(clamp_ultra_setting("rt_local_shadows", Some(3.0), Some(0.0), local), Some(3.0));
        for key in [
            "rt_directional_shadows",
            "imposter_quality",
            "alpha_transmission",
            "shadow_soft_shadows",
            "directional_shadow_quality",
        ] {
            assert_eq!(clamp_ultra_setting(key, Some(3.0), Some(0.0), none), Some(3.0), "{key}");
        }
    }

    /// A value kept above a hold comes down to it, and the menu offers none
    /// above; an option nothing holds keeps both.
    #[test]
    fn a_kept_value_above_a_hold_comes_down_and_is_not_shown() {
        let keys = ["global_illumination_quality", "rt_local_shadows", "tree_quality", "imposter_quality"];
        let opts = options_with(&keys.map(|key| (key, "ultra")));
        let (after, s) = applied(opts, &keys.map(|key| (key, 1.0)));
        // rt_local_shadows at Low though the title started at medium.
        assert_eq!(after, [2.0, 0.0, 3.0, 3.0]);
        let now = |key: &str| {
            let o = &s.opts[at(&s.opts, key)];
            (o.wanted.map(|i| o.def.choices[i].text), o.running == o.wanted, o.shown())
        };
        assert_eq!(now("global_illumination_quality"), (Some("high"), true, 3));
        assert_eq!(now("rt_local_shadows"), (Some("low"), true, 1));
        assert_eq!(now("tree_quality"), (Some("ultra"), true, 4));
        assert_eq!(now("imposter_quality"), (Some("ultra"), true, 4));
    }

    /// A player who had taken Ultra gets High in the title and in the menu; the settings file keeps what they wrote,
    /// comment and all, also once another option is changed.
    #[test]
    fn a_quality_kept_above_its_hold_stays_in_the_file() {
        let dir = std::env::temp_dir().join(format!("leonida-holds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let text = "[picture]\ngamma = 18\n\n[untested]\nglobal_illumination_quality = ultra ; mine\n";
        let opts = options_with(&[("gamma", "18"), ("global_illumination_quality", "ultra")]);
        let (after, mut s) = applied(opts, &[("global_illumination_quality", 0.0)]);
        assert_eq!(after, [2.0]);
        let light = &s.opts[at(&s.opts, "global_illumination_quality")];
        assert_eq!(light.wanted.map(|i| light.def.choices[i].text), Some("high"));
        s.path = dir.join("settings.ini");
        s.file = file::File::parse(text);
        let gamma = at(&s.opts, "gamma");
        let other = parse(s.opts[gamma].def, "20").expect("a gamma");
        menu::change(&mut s, gamma, other);
        let kept = std::fs::read_to_string(&s.path).expect("written");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept, text.replace("gamma = 18", "gamma = 20"));
    }

    /// A state on `settings.ini` in a scratch folder of its own, and that folder.
    fn state_on_disk(name: &str) -> (State, PathBuf) {
        let dir = std::env::temp_dir().join(format!("leonida-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = state_of(options_with(&[("gamma", "18"), ("reflection_quality", "low")]));
        s.path = dir.join("settings.ini");
        (s, dir)
    }

    const AT_START: &str = "[picture]\ngamma = 18\n\n[untested]\nreflection_quality = low\n";
    const OUTSIDE: &str =
        "; mine\n[picture]\ngamma = 18\nmotion_blur = off ; launcher\n\n[untested]\nreflection_quality = low\n";

    fn gamma_to_20(s: &mut State) {
        let gamma = at(&s.opts, "gamma");
        let other = parse(s.opts[gamma].def, "20").expect("a gamma");
        menu::change(s, gamma, other);
    }

    /// What the launcher or the player writes while the game is open stays: a change in the menu reads the file first.
    #[test]
    fn a_change_keeps_what_was_written_to_the_file_meanwhile() {
        let (mut s, dir) = state_on_disk("outside");
        s.file = file::File::parse(AT_START);
        std::fs::write(&s.path, OUTSIDE).expect("written");
        gamma_to_20(&mut s);
        let kept = std::fs::read_to_string(&s.path).expect("written");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(kept, OUTSIDE.replace("gamma = 18", "gamma = 20"));
    }

    /// A change that could not be written goes in with the next one, on the file as it is by then.
    #[test]
    fn a_failed_write_keeps_the_change_and_what_was_written_since() {
        let (mut s, dir) = state_on_disk("unwritten");
        std::fs::write(&s.path, AT_START).expect("written");
        // A folder where the new file would be written.
        let new = s.path.with_extension("ini.new");
        std::fs::create_dir(&new).expect("a folder");
        gamma_to_20(&mut s);
        assert_eq!(std::fs::read_to_string(&s.path).expect("read"), AT_START);
        std::fs::write(&s.path, OUTSIDE).expect("written");
        std::fs::remove_dir(&new).expect("removed");
        let reflections = at(&s.opts, "reflection_quality");
        menu::change(&mut s, reflections, None);
        let kept = std::fs::read_to_string(&s.path).expect("written");
        let _ = std::fs::remove_dir_all(&dir);
        let want = OUTSIDE.replace("gamma = 18", "gamma = 20");
        assert_eq!(kept, want.replace("reflection_quality = low", "reflection_quality = default"));
    }

    /// A file that cannot be read (here: a folder in its place) is not written; the change goes in once it can be.
    #[test]
    fn a_failed_read_keeps_the_change_for_the_next_write() {
        let (mut s, dir) = state_on_disk("unread");
        std::fs::create_dir(&s.path).expect("a folder in the file's place");
        gamma_to_20(&mut s);
        assert!(!s.path.with_extension("ini.new").exists(), "no write is tried");
        std::fs::remove_dir(&s.path).expect("removed");
        std::fs::write(&s.path, OUTSIDE).expect("written");
        let reflections = at(&s.opts, "reflection_quality");
        menu::change(&mut s, reflections, None);
        let kept = std::fs::read_to_string(&s.path).expect("written");
        let _ = std::fs::remove_dir_all(&dir);
        let want = OUTSIDE.replace("gamma = 18", "gamma = 20");
        assert_eq!(kept, want.replace("reflection_quality = low", "reflection_quality = default"));
    }

    #[test]
    fn gi_ultra_stays_clamped_at_high_unless_opted_in() {
        use super::{Free, clamp_ultra_setting};
        let gi = |written, title, gi_ultra| {
            clamp_ultra_setting("global_illumination_quality", written, title, Free { gi_ultra, ..Free::default() })
        };
        assert_eq!(gi(Some(3.0), Some(2.0), false), Some(2.0));
        assert_eq!(gi(None, Some(3.0), false), Some(2.0));
        assert_eq!(gi(Some(2.0), Some(2.0), false), Some(2.0));
        assert_eq!(gi(Some(1.0), Some(2.0), false), Some(1.0));
        assert_eq!(gi(None, Some(2.0), false), None);
        assert_eq!(gi(Some(3.0), Some(2.0), true), Some(3.0));
    }

    #[test]
    fn the_local_shadows_stay_on_the_side_of_low_the_run_started_on() {
        use super::{LocalPool, within_local_pool};
        let within = |v, pool| within_local_pool("rt_local_shadows", v, pool);
        assert_eq!((LocalPool::made_at(0.0), LocalPool::made_at(1.0)), (LocalPool::Low, LocalPool::AboveLow));
        for v in [0.0, 1.0, 2.0, 3.0] {
            assert_eq!(within(Some(v), LocalPool::NotYet), Some(v), "before the scene is made");
            assert_eq!(within(Some(v), LocalPool::Low), Some(0.0));
            assert_eq!(within(Some(v), LocalPool::AboveLow), Some(v.max(1.0)));
        }
        for pool in [LocalPool::NotYet, LocalPool::Low, LocalPool::AboveLow] {
            assert_eq!(within(None, pool), None);
            assert_eq!(within_local_pool("local_shadow_quality", Some(0.0), pool), Some(0.0));
        }
    }

    /// The PS5 Pro preset asks for nothing that is held.
    #[test]
    fn the_preset_stays_within_the_holds() {
        use super::{Free, held, preset_value};
        for def in SETTINGS {
            let Some(v) = preset_value(def, PS5_PRO) else { continue };
            if let Some((most, ..)) = held(def.key, Some(0.0), Free::default()) {
                assert!(v <= most, "{}: {v} above {most}", def.key);
            }
        }
    }

    /// `upscaler_mode` read from a variable of its own, so no other test
    /// or the user's environment can race it.
    fn scale_from_env(value: &str) -> Option<(String, f64)> {
        const VAR: &str = "LEONIDA_TEST_663_UPSCALER_SCALE";
        let def = SETTINGS
            .iter()
            .find(|s| s.target == Target::UpscalerScale)
            .unwrap();
        let s = Setting {
            env: Some(VAR),
            ..*def
        };
        // SAFETY: only this test reads or writes this variable.
        unsafe { std::env::set_var(VAR, value) };
        let got = env(&s);
        // SAFETY: as above.
        unsafe { std::env::remove_var(VAR) };
        got
    }

    #[test]
    fn a_neural_level_is_x_or_a_number_and_held_to_1_to_3() {
        assert_eq!(super::neural_level("x1"), Some(1.0));
        assert_eq!(super::neural_level(" X3 "), Some(3.0));
        assert_eq!(super::neural_level("2x"), Some(2.0));
        assert_eq!(super::neural_level("2"), Some(2.0));
        assert_eq!(super::neural_level("0"), Some(1.0));
        assert_eq!(super::neural_level("8"), Some(3.0));
        assert_eq!(super::neural_level("strong"), None);
        assert_eq!(super::neural_level(""), None);
        // The menu's and settings.ini's texts are its choices, x1 the default.
        let def = SETTINGS.iter().find(|s| s.key == "neural_level").unwrap();
        assert_eq!(def.target, Target::NeuralLevel);
        assert_eq!(def.target.layer_default(), Some(def.choices[0].text));
        for c in def.choices {
            assert_eq!(super::neural_level(c.text), Some(c.value), "{}", c.text);
        }
    }

    /// `steady` names other rules for the same option: on, and for no other.
    #[test]
    fn the_frame_pacer_s_variable_also_takes_steady() {
        const VAR: &str = "LEONIDA_TEST_220_FRAME_PACER";
        let from_env = |target: Target, value: &str| {
            let def = SETTINGS.iter().find(|s| s.target == target).unwrap();
            let s = Setting { env: Some(VAR), ..*def };
            // SAFETY: only this test reads or writes this variable.
            unsafe { std::env::set_var(VAR, value) };
            let got = env(&s).map(|(_, v)| v);
            // SAFETY: as above.
            unsafe { std::env::remove_var(VAR) };
            got
        };
        for (text, value) in [("steady", 1.0), (" Steady ", 1.0), ("1", 1.0), ("on", 1.0), ("0", 0.0), ("off", 0.0)] {
            assert_eq!(from_env(Target::FramePacer, text), Some(value), "{text}");
        }
        assert_eq!(from_env(Target::FramePacer, "2"), None);
        assert_eq!(from_env(Target::FrameWarp, "steady"), None);
    }

    /// Left at default the option is on, as the menu and the file say it is: every bench and every player
    /// without a value of their own had it turned off by the first look at the settings.
    #[test]
    fn the_frame_pacer_left_at_default_stays_on() {
        assert_eq!(Target::FramePacer.layer_default(), Some("on"));
        let on = || !super::ours_status(Target::FramePacer).is_empty();
        for (value, wanted) in [(None, true), (Some(0.0), false), (Some(1.0), true), (Some(0.0), false), (None, true)] {
            super::ours(Target::FramePacer, value);
            assert_eq!(on(), wanted, "{value:?}");
        }
    }

    #[test]
    fn upscaler_scale_env_takes_the_choice_names() {
        assert_eq!(
            scale_from_env("quality"),
            Some(("quality".to_owned(), 2.0 / 3.0))
        );
        assert_eq!(
            scale_from_env(" Ultra Performance "),
            Some(("Ultra Performance".to_owned(), 1.0 / 3.0))
        );
        assert_eq!(scale_from_env("NATIVE"), Some(("NATIVE".to_owned(), 1.0)));
        // A number still works, in range only.
        assert_eq!(scale_from_env("0.75"), Some(("0.75".to_owned(), 0.75)));
        assert_eq!(scale_from_env("0.2"), None);
        assert_eq!(scale_from_env("junk"), None);
    }
}

#[cfg(test)]
mod hdr_tests {
    use super::*;

    #[test]
    fn hdr_refresh_does_not_replace_the_title_default() {
        for step in [STEP_GIVEN, STEP_BACK] {
            assert_eq!(hdr_title_level(51.0, step, 50), 50.0);
            assert_eq!(hdr_title_level(99.0, step, 100), 100.0);
            assert_eq!(hdr_title_level(55.0, step, 50), 55.0);
        }
        assert_eq!(hdr_title_level(51.0, STEP_DONE, 50), 51.0);
    }

    #[test]
    fn hdr_refresh_preserves_changes_and_recovers_when_apply_is_missing() {
        assert_eq!(keep_hdr_step(50, 50), Some(51));
        assert_eq!(keep_hdr_step(51, 50), Some(51));
        assert_eq!(keep_hdr_step(55, 50), None);
        assert_eq!(keep_hdr_step(100, 100), Some(99));

        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 50, 50),
            PendingHdrStep::NotApplied(50)
        );
        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 51, 50),
            PendingHdrStep::Applied
        );
        assert_eq!(
            pending_hdr_step(STEP_GIVEN, 55, 50),
            PendingHdrStep::Changed(55)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 51, 50),
            PendingHdrStep::Restore(50)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 55, 50),
            PendingHdrStep::Changed(55)
        );
        assert_eq!(
            pending_hdr_step(STEP_BACK, 99, 100),
            PendingHdrStep::Restore(100)
        );
    }

    #[test]
    fn hdr_paper_white_setting_reaches_the_interface_at_once() {
        let def = SETTINGS.iter().find(|d| d.target == Target::HdrPaperWhite).unwrap();
        assert!(file::default_text().contains("hdr_paper_white = default\n"));
        assert_eq!(parse(def, "190"), None);
        if std::env::var_os("LEONIDA_HDR_PAPER_WHITE").is_some() || std::env::var_os("DARNER_HDR_PAPER_WHITE").is_some() {
            return;
        }
        for (text, nits) in [("203", 203.0), ("80", 80.0), ("default", 150.0)] {
            let pick = parse(def, text).unwrap();
            ours(def.target, pick.map(|i| def.choices[i].value));
            assert_eq!(leonida_gpu::hdr::paper_white(), nits, "{text}");
        }
    }
}
