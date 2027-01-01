//! Leonida: what F3 shows, in the F1 menu's look ([`crate::settings`]): its letters, its near-black ground, its thin
//! lines, a grey name and a white value. Two pictures: the one-line pill (level 1: the frame rate, what enlarges the
//! picture and what generates frames) and the panel (level 2: what holds the frame rate, how even the frames come, the
//! memory, how the picture is made). A colour says that something is wrong; the one accent is the end of the curve.
//!
//! The renderer (`leonida-gpu`, `overlay/pill.rs` and `overlay/panel.rs`) gathers the numbers and lays the pictures over
//! the frame; everything here is plain data in, pixels out, the words by their key in the host's catalogue ([`Say`]).

use crate::font::{Atlas, Face};
use crate::i18n::{Lang, letters, tr_in};
use crate::paint::Layers;
use crate::settings::ink;
use crate::style::{Canvas, Rect, Rgba, Type, baseline, fit};

/// The text of a key of the host's catalogue (`locales/*.json`) in the language shown.
pub type Say = fn(&str) -> &str;

/// The text of `key` with `value` in its `{0}`.
fn say_with(say: Say, key: &str, value: &str) -> String {
    say(key).replace("{0}", value)
}

/// A figure to one decimal, with the sign the language has before it.
fn tenths(say: Say, figure: f64) -> String {
    format!("{figure:.1}").replace('.', say("cards.decimal"))
}

/// What F3 shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Off = 0,
    /// The one-line fps pill in the top left corner.
    Pill = 1,
    /// The full panel.
    Panel = 2,
}

impl Level {
    pub fn from_u8(v: u8) -> Level {
        match v {
            1 => Level::Pill,
            2 => Level::Panel,
            _ => Level::Off,
        }
    }

    /// F3: off, the pill, the panel, off again. Without the panel (builds
    /// without diagnostics) off and the pill.
    pub fn next(self, panel_available: bool) -> Level {
        match self {
            Level::Off => Level::Pill,
            Level::Pill if panel_available => Level::Panel,
            _ => Level::Off,
        }
    }

    /// At start: the panel with `LEONIDA_PANEL` on, else the pill unless the
    /// fps line is off (`LEONIDA_FPS_LINE=0`).
    pub fn at_start(panel: bool, fps_line: bool, panel_available: bool) -> Level {
        if panel && panel_available {
            Level::Panel
        } else if fps_line {
            Level::Pill
        } else {
            Level::Off
        }
    }
}

/// The ink of a frame rate, by the frames really rendered: plain, amber under 30, red under 20.
pub fn fps_ink(rendered: f64) -> Rgba {
    if rendered < 20.0 {
        ink::BAD
    } else if rendered < 30.0 {
        ink::WARN
    } else {
        ink::TEXT
    }
}

/// An upscaler or a frame generator: its family and the file version of
/// the library loaded for it (none when it could not be read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tech {
    /// `DLSS` or `FSR`.
    pub family: &'static str,
    pub version: Option<[u16; 4]>,
}

/// The generation the vendor calls a library of `family` with file version
/// `v` by, or `None` for one not in the table. The one table to change when
/// a new generation ships:
/// - NVIDIA numbered DLSS libraries 1.x, 2.x and 3.x by generation, then
///   moved to 310.x with DLSS 4 (`nvngx_dlss.dll` and `nvngx_dlssg.dll`
///   310.9.16 here, the SDK's v310.9.16 tag).
/// - AMD numbers its FidelityFX providers by the FSR generation they are:
///   3.1.x is FSR 3, 4.0.x FSR 4 (`amd_fidelityfx_framegeneration_dx12.dll`).
pub fn generation(family: &str, v: [u16; 4]) -> Option<u16> {
    match (family, v[0]) {
        ("DLSS", 1..=3) => Some(v[0]),
        ("DLSS", 310) => Some(4),
        ("FSR", 3..=9) => Some(v[0]),
        _ => None,
    }
}

impl Tech {
    /// `DLSS 4`, `FSR 3`; a version the table does not know as itself
    /// (`DLSS 320.1`); no version read: the family alone.
    pub fn badge(&self) -> String {
        match self.version {
            None => self.family.to_owned(),
            Some(v) => match generation(self.family, v) {
                Some(g) => format!("{} {g}", self.family),
                None => format!("{} {}.{}", self.family, v[0], v[1]),
            },
        }
    }
}

/// An FSR version as AMD names it: `3.1` for 3.1.x, `4` for 4.x.
pub fn fsr_number(v: [u16; 4]) -> String {
    if v[0] <= 3 {
        format!("{}.{}", v[0], v[1])
    } else {
        v[0].to_string()
    }
}

/// The upscaler that made the last picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Up {
    /// DLSS super resolution; `true`: one of its 4.5 models (M, L).
    Dlss(Tech, bool),
    /// AMD's PC upscaler (FSR 4): the version of the provider it runs (`4.1.2`; none: not read).
    Fsr(Option<[u16; 4]>),
    /// The title's own upscaler.
    Own,
    /// Another upscaler in the title's place, by its name (`DittoSR`).
    Other(&'static str),
}

impl Up {
    /// `DLSS 4`, `DLSS 4.5`, `FSR 4`, `DittoSR`; none for the title's own.
    pub fn name(&self) -> Option<String> {
        match self {
            Up::Dlss(tech, newer) => {
                let four = tech
                    .version
                    .is_none_or(|v| generation(tech.family, v) == Some(4));
                Some(if *newer && four {
                    "DLSS 4.5".to_owned()
                } else {
                    tech.badge()
                })
            }
            Up::Fsr(v) => Some(format!("FSR {}", v.map_or_else(|| "4".to_owned(), fsr_number))),
            Up::Own => None,
            Up::Other(name) => Some((*name).to_owned()),
        }
    }
}

/// Frame generation as it runs now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FgRun {
    Off,
    /// DLSS frame generation, frames shown per frame rendered.
    Dlss(u32, Tech),
    /// FSR frame generation (two frames shown per frame rendered).
    Fsr(Tech),
    /// NVIDIA's driver Smooth Motion (its frames are the driver's, not counted here).
    Smooth,
    /// Another generator by its name (`MVFG`, `DittoSR`), frames shown per frame rendered.
    Other(&'static str, u32),
}

impl FgRun {
    /// `DLSS FG 2x`, `FSR FG 3.1`, `FSR FG 4`, `Smooth Motion`, `MVFG FG 2x`; none when off.
    pub fn name(&self) -> Option<String> {
        match self {
            FgRun::Off => None,
            FgRun::Dlss(per, _) => Some(format!("DLSS FG {per}x")),
            FgRun::Fsr(tech) => Some(match tech.version {
                Some(v) => format!("FSR FG {}", fsr_number(v)),
                None => "FSR FG".to_owned(),
            }),
            FgRun::Smooth => Some("Smooth Motion".to_owned()),
            FgRun::Other(name, per) => Some(format!("{name} FG {per}x")),
        }
    }

    /// The same beside the words "frame generation": `DLSS 2x`, `FSR 2x`, `Smooth Motion`, `MVFG 2x`.
    fn short(&self) -> Option<String> {
        match self {
            FgRun::Off => None,
            FgRun::Dlss(per, tech) => Some(format!("{} {per}x", tech.family)),
            FgRun::Fsr(tech) => Some(format!("{} 2x", tech.family)),
            FgRun::Smooth => self.name(),
            FgRun::Other(name, per) => Some(format!("{name} {per}x")),
        }
    }
}

/// Why frame generation that was asked for makes no frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FgOff {
    /// No upscaler of ours answers, whose picture every generator starts from.
    NeedsUpscaler,
    /// The game's window has no focus.
    NoFocus,
    /// It runs and shows no made frames (between loads, or paused).
    Paused,
    NotStarted,
}

impl FgOff {
    fn key(self) -> &'static str {
        match self {
            FgOff::NeedsUpscaler => "f3.fg.needs_upscaler",
            FgOff::NoFocus => "f3.fg.no_focus",
            FgOff::Paused => "f3.fg.paused",
            FgOff::NotStarted => "f3.fg.not_started",
        }
    }
}

/// Frame generation: what runs, and why not when it was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fg {
    pub running: FgRun,
    /// Asked for but not running.
    pub off: Option<FgOff>,
}

/// What makes the picture shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Making {
    pub up: Up,
    /// The upscaler's mode by its key (`menu.choice.quality`), where it is known.
    pub mode: Option<&'static str>,
    /// Neural rendering where it was asked for: whether it runs.
    pub neural: Option<bool>,
    /// DLSS Ray Reconstruction where it was asked for: whether the last frame had it.
    pub reconstruction: Option<bool>,
    pub fg: Fg,
}

/// The name players know neural rendering by.
const NEURAL: &str = "DLSS 5";
/// DLSS Ray Reconstruction by the name NVIDIA gives it, and in short.
const RECONSTRUCTION: &str = "Ray Reconstruction";
const RR: &str = "RR";
/// Frame generation in short, as it is written on the boxes of graphics cards.
const FG: &str = "FG";

impl Making {
    /// The upscaler's name; over DLSS, neural rendering's while it runs.
    fn upscaler(&self) -> Option<String> {
        match self.up {
            Up::Dlss(..) if self.neural == Some(true) => Some(NEURAL.to_owned()),
            // (The 4.5 models are Super Resolution's: Ray Reconstruction has its own.)
            Up::Dlss(ref tech, _) if self.reconstruction == Some(true) => Some(tech.badge()),
            _ => self.up.name(),
        }
    }

    /// The pill's words after the frame rate, and whether each says that something asked for does not run: the upscaler
    /// (none for the title's own: the pill names only what we put in its place), then frame generation (by its rate
    /// alone where the upscaler already names its family: `DLSS 4`, `FG 2x`).
    pub fn tags(&self, say: Say) -> Vec<(String, bool)> {
        let mut out: Vec<(String, bool)> = self.upscaler().map(|n| (n, false)).into_iter().collect();
        match (&self.fg.running, &self.up) {
            (FgRun::Dlss(per, _), Up::Dlss(..)) => out.push((format!("{FG} {per}x"), false)),
            (running, _) => out.extend(running.name().map(|n| (n, false))),
        }
        if self.fg.off.is_some() {
            out.push((say_with(say, "f3.off", FG), true));
        }
        if self.neural == Some(false) {
            out.push((say_with(say, "f3.off", NEURAL), true));
        }
        if self.reconstruction == Some(false) {
            out.push((say_with(say, "f3.off", RR), true));
        }
        out
    }
}

/// What holds the frame rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The card is busy nearly all the time.
    Card,
    /// The card waits for work, and no cap of the title's is reached.
    Processor,
    /// The title's own frame-rate cap.
    Cap,
    /// Nobody can say: how busy the card is, is not measured on this one.
    NotMeasured,
}

impl Limit {
    fn key(self) -> &'static str {
        match self {
            Limit::Card => "f3.limit.card",
            Limit::Processor => "f3.limit.processor",
            Limit::Cap => "f3.limit.cap",
            Limit::NotMeasured => "f3.limit.not_measured",
        }
    }
}

/// The pill's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct PillData {
    /// Frames rendered a second.
    pub fps: f64,
    /// Frames shown per frame rendered (1 without frame generation).
    pub per: u32,
    pub making: Making,
    /// Host pipelines still being made (0: none).
    pub shaders_left: u64,
}

/// How high the pill is at a 1080-line picture.
pub const PILL_HEIGHT: f32 = 22.0;

/// Its other sizes at a 1080-line picture.
mod pill {
    pub const PAD: f32 = 8.0;
    pub const RADIUS: f32 = 6.0;
    pub const NUMBER_PX: f32 = 14.0;
    pub const TEXT_PX: f32 = 12.0;
    /// Between the number and its unit, and around the line before the words.
    pub const UNIT_GAP: f32 = 3.0;
    pub const GAP: f32 = 8.0;
    pub const LINE_HEIGHT: f32 = 10.0;
    /// How solid the ground is (of 255).
    pub const GROUND: u8 = 204;
}

/// Where the pill and the panel stand in the title's interface, in shares of its height: from its left edge, where its
/// own bars and its minimap begin, and under its bars. It shows up to three of them at once, one under the other
/// (health, stamina, focus), and the third ends at 0.1003. Measured on pictures of the game 1440 and 1381 lines high.
const LEFT: f32 = 44.0 / 1440.0;
const TOP: f32 = 0.108;
/// Where the title's own bars begin (the ring around the heart), as a share of its height: the pill fits over them.
const BARS_TOP: f32 = 31.0 / 1440.0;

/// Whether the title's interface goes to the edges of a wide picture where the player says nothing (`hud_placement`): on one up to 21:9. The corners
/// of a wider one (32:9) are too far from where one looks, and there it stays in the 16:9 middle.
pub fn at_the_edges_by_itself((width, height): (u32, u32)) -> bool {
    u64::from(width) * 2 <= u64::from(height) * 5
}

/// Whether the title's interface goes to the edges of a picture wider than 16:9, and is not in its middle.
static TO_THE_EDGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The title's interface goes to the edges of a wide picture in this run.
pub fn interface_to_the_edges() {
    TO_THE_EDGES.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The top left corner of what F3 shows on the title's picture, `size` big, in its pixels. The title's interface is
/// the whole of a 16:9 picture (and of a narrower one, pressed in), and the middle of a wider one or the whole of it.
pub fn corner(size: (u32, u32)) -> (f32, f32) {
    corner_of(size, TO_THE_EDGES.load(std::sync::atomic::Ordering::Relaxed))
}

fn corner_of(size: (u32, u32), to_the_edges: bool) -> (f32, f32) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let interface = (h * 16.0 / 9.0).min(w);
    let side = if to_the_edges { 0.0 } else { (w - interface) / 2.0 };
    (side + interface * LEFT * 9.0 / 16.0, h * TOP)
}

/// The line of the title's picture, `height` lines high, where its own bars begin ([`corner`] is under them).
pub fn bars_top(height: u32) -> f32 {
    height as f32 * BARS_TOP
}

/// The smallest scale: below it the letters cannot be read (a 1280x720 window).
const SMALLEST: f32 = 0.8;

/// The scale of the overlays for a picture `height` lines high (1 at 1080 shown on screen): for the height it is shown
/// at, as the renderer gave it ([`crate::shown`]), in the picture's pixels; the picture's own height when unknown.
pub fn scale(height: u32) -> f32 {
    scale_shown(height, crate::shown::get().map(|s| s.1))
}

/// [`scale`] for a picture `height` lines high shown `shown` lines high on screen (`None`: unknown).
pub fn scale_shown(height: u32, shown: Option<u32>) -> f32 {
    crate::shown::scale_on(height, shown, |h| (h.max(1) as f32 / 1080.0).max(SMALLEST))
}

/// A picture of one layer as the trainer overlay takes it (the second,
/// "selected" layer is never shown: no rows).
pub fn layers(canvas: Canvas, scale: f32) -> Layers {
    let (w, h) = (canvas.w as usize, canvas.h as usize);
    let mut pixels = vec![0u8; w * h * 8];
    for y in 0..h {
        pixels[y * w * 8..y * w * 8 + w * 4]
            .copy_from_slice(&canvas.px[y * w * 4..(y + 1) * w * 4]);
    }
    Layers {
        width: w as u32,
        height: h as u32,
        pixels,
        scale,
        ..Default::default()
    }
}

/// The ground of what F3 shows: the F1 menu's, `solid` of 255, with its thin line around.
fn ground(w: f32, h: f32, radius: f32, solid: u8) -> Canvas {
    let mut c = Canvas::new(w as u32, h as u32);
    let all = Rect::new(0.0, 0.0, w, h);
    c.round_rect(all, radius, ink::with_alpha(ink::GROUND, solid));
    c.outline(all, radius, 1.0, ink::LINE);
    c
}

/// Paints the pill for a picture `height` lines high.
pub fn paint_pill(data: &PillData, height: u32, say: Say, fonts: &mut Type) -> Canvas {
    use pill::*;
    let s = scale(height);
    let mut tags = data.making.tags(say);
    if data.shaders_left > 0 {
        tags.push((say_with(say, "f3.shaders", &data.shaders_left.to_string()), false));
    }
    for (text, _) in &tags {
        fonts.want(text);
    }
    let px = |v: f32| (v * s).round() as u32;
    let [number, text] = fonts.atlases([(Face::Bold, px(NUMBER_PX)), (Face::Body, px(TEXT_PX))]);
    let shown = format!("{:.0}", data.fps * f64::from(data.per.max(1)));
    let dot = " \u{b7} ";
    // Its width first.
    let mut w = PAD * s + number.measure(&shown) as f32 + UNIT_GAP * s + text.measure("fps") as f32;
    if !tags.is_empty() {
        let words: i32 = tags.iter().map(|(t, _)| text.measure(t)).sum();
        w += 2.0 * GAP * s + (words + (tags.len() as i32 - 1) * text.measure(dot)) as f32;
    }
    let (w, h) = ((w + PAD * s).ceil(), (PILL_HEIGHT * s).round());
    let mut c = ground(w, h, RADIUS * s, GROUND);
    let base = baseline(number, 0.0, h);
    let x = c.text(number, PAD * s, base, &shown, fps_ink(data.fps));
    let mut x = c.text(text, x + UNIT_GAP * s, base, "fps", ink::MUTED);
    if !tags.is_empty() {
        x += GAP * s;
        let line = (LINE_HEIGHT * s).round();
        c.rect(Rect::new(x, (h - line) / 2.0, 1.0, line), ink::GHOST);
        x += GAP * s;
    }
    for (i, (t, wrong)) in tags.iter().enumerate() {
        if i > 0 {
            x = c.text(text, x, base, dot, ink::SUB);
        }
        x = c.text(text, x, base, t, if *wrong { ink::WARN } else { ink::MUTED });
    }
    c
}

/// The diagnostic banner's words (English; [`paint_diag_banner`] shows them
/// in the player's language).
pub const DIAG_TEXT: &str = "Diagnostic mode: the game runs slower";

/// The banner's sizes at a 1080-line picture, and its colours: a softened red,
/// a little see-through, with a lighter hairline and a white dot.
const BANNER_MARGIN: f32 = 12.0;
const BANNER_HEIGHT: f32 = 30.0;
const BANNER_PAD: f32 = 14.0;
const BANNER_DOT: f32 = 3.5;
const BANNER_GAP: f32 = 8.0;
const BANNER_PX: f32 = 16.0;
const BANNER_RED: Rgba = [0xc4, 0x3e, 0x52, 222];
const BANNER_EDGE: Rgba = [0xf2, 0x8c, 0x98, 110];
const BANNER_INK: Rgba = [0xff, 0xff, 0xff, 0xff];

/// Paints the diagnostic banner for a picture `height` lines high: a slim
/// red pill with a white dot and the words, shown at the top while the crash
/// tracing that costs frames is on (whatever F3 shows).
pub fn paint_diag_banner(lang: Lang, height: u32, fonts: &mut Type) -> Canvas {
    let s = scale(height);
    fonts.want(letters(lang));
    let [text] = fonts.atlases([(Face::Bold, (BANNER_PX * s).round() as u32)]);
    let words = tr_in(lang, DIAG_TEXT);
    let lead = BANNER_PAD * s + 2.0 * BANNER_DOT * s + BANNER_GAP * s;
    let w = (lead + text.measure(words) as f32 + BANNER_PAD * s).ceil() as u32;
    let h = (BANNER_HEIGHT * s).round() as u32;
    let mut c = Canvas::new(w, h);
    let all = Rect::new(0.0, 0.0, w as f32, h as f32);
    let radius = h as f32 / 2.0;
    c.round_rect(all, radius, BANNER_RED);
    c.outline(all, radius, 1.0, BANNER_EDGE);
    c.dot(
        BANNER_PAD * s + BANNER_DOT * s,
        h as f32 / 2.0,
        BANNER_DOT * s,
        BANNER_INK,
    );
    c.text(text, lead, baseline(text, 0.0, h as f32), words, BANNER_INK);
    c
}

/// Where the banner `banner_width` wide stands on a picture `size` big: its
/// top left corner, centred across the top.
pub fn diag_banner_origin(size: (u32, u32), banner_width: u32) -> (i32, i32) {
    let m = (BANNER_MARGIN * scale(size.1)).round() as i32;
    ((size.0.saturating_sub(banner_width) / 2) as i32, m)
}

/// The PC's memory, in MB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ram {
    /// What the game holds of it.
    pub game: u64,
    /// What is free, and all there is.
    pub free: u64,
    pub total: u64,
}

/// The card's memory in use by what it is for, in MB. What none of these is belongs to the driver, an upscaler, and
/// whatever else nobody counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kinds {
    /// The textures of the game's files.
    pub textures: u64,
    /// The pictures the game draws into.
    pub drawn: u64,
    pub buffers: u64,
    /// The structures rays are traced in.
    pub rays: u64,
}

impl Kinds {
    /// These and the rest of `used`, each with the key of its name and its ink.
    fn all(&self, used: u64) -> [(&'static str, u64, Rgba); 5] {
        let counted = self.textures + self.drawn + self.buffers + self.rays;
        [
            ("f3.kind.textures", self.textures, KINDS[0]),
            ("f3.kind.drawn", self.drawn, KINDS[1]),
            ("f3.kind.buffers", self.buffers, KINDS[2]),
            ("f3.kind.rays", self.rays, KINDS[3]),
            ("f3.kind.other", used.saturating_sub(counted), KINDS[4]),
        ]
    }
}

/// The inks of a memory's kinds: the accent, and from it to the letters' white.
const KINDS: [Rgba; 5] = [
    ink::PINK,
    [0xb0, 0x6a, 0xf5, 255],
    [0x7d, 0x8c, 0xf8, 255],
    [0x6f, 0xc3, 0xe8, 255],
    [0xb9, 0xb2, 0xc4, 255],
];

/// The panel's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelData {
    /// Which of the engines runs, by the key of its name (`f3.engine.native`, `f3.engine.stable`).
    pub engine: &'static str,
    /// Frames rendered a second, and frames shown for each (1 without frame generation).
    pub fps: f64,
    pub per: u32,
    pub limit: Option<Limit>,
    /// How busy the PC's processor and the card are, 0 to 1; none where it is not measured.
    pub processor: Option<f64>,
    pub card: Option<f64>,
    /// Host pipelines still being made (0: none).
    pub shaders_left: u64,
    /// How long each of the last frames took, in ms, oldest first ([`SPAN_MS`] of them count).
    pub times: Vec<f32>,
    /// How old a frame is when the card is through with it, in ms, by the driver; none where it does not say.
    pub latency: Option<f64>,
    /// The card's memory in use and the budget the system gives the game, in MB, as the F1 menu has it.
    pub vram: Option<(u64, u64)>,
    /// What that is in use for.
    pub kinds: Option<Kinds>,
    pub ram: Option<Ram>,
    /// The longest frame of the last minute, in ms.
    pub longest: Option<f32>,
    /// Pipelines there are for the game to draw with.
    pub pipelines: Option<u64>,
    /// The console the game believes it runs on, as the F1 menu names it.
    pub preset: &'static str,
    /// The size the scene is drawn at, where the upscaler said it, and the picture's.
    pub render: Option<[u32; 2]>,
    pub output: [u32; 2],
    pub making: Making,
    /// Whether the card traces the game's rays.
    pub ray_tracing: bool,
}

/// Panel sizes at a 1080-line picture.
pub mod panel {
    pub const WIDTH: f32 = 264.0;
    pub const PAD: f32 = 12.0;
    /// The room over the first line and under the last.
    pub const PAD_Y: f32 = 8.0;
    /// As a card of the F1 menu's ([`crate::settings::size::R_CARD`]).
    pub const RADIUS: f32 = 8.0;
    pub const FIGURE_PX: f32 = 22.0;
    pub const TEXT_PX: f32 = 12.0;
    pub const HEAD: f32 = 26.0;
    pub const LOGO: f32 = 13.0;
    pub const TITLE: f32 = 18.0;
    pub const ROW: f32 = 17.0;
    /// The square before a name that says which part of a bar it is.
    pub const KEY: f32 = 7.0;
    pub const CURVE: f32 = 28.0;
    /// The room above and below a line between two parts.
    pub const RULE: f32 = 6.0;
    pub const BAR: f32 = 3.0;
    pub const BAR_ROOM: f32 = 10.0;
    /// The bar that shows what a memory is used for.
    pub const KINDS_BAR: f32 = 5.0;
    /// Pictures of fewer lines than this have a panel without the parts that explain the others: letters no smaller than
    /// they can be read ([`super::scale`]) leave no room for them over the title's minimap.
    pub const WHOLE_FROM: u32 = 860;
    /// How solid the ground is (of 255).
    pub const GROUND: u8 = 230;
}

/// How much time the curve shows and the words beside it count, and the curve's points.
pub const SPAN_MS: f32 = 10_000.0;
const POINTS: usize = 120;

/// Of the frame times `times` (ms, oldest first), those of the last [`SPAN_MS`].
fn recent(times: &[f32]) -> &[f32] {
    let mut span = 0.0;
    let kept = times.iter().rev().take_while(|ms| {
        let inside = span < SPAN_MS;
        span += ms.max(0.0);
        inside
    });
    &times[times.len() - kept.count()..]
}

/// The curve's points for the frame times `times` (ms, oldest first), oldest first: the last [`SPAN_MS`] in [`POINTS`]
/// equal slices of time, each the longest frame that was shown in it, so that no hitch falls between two points. Fewer
/// points when the times do not go back so far.
fn curve(times: &[f32]) -> Vec<f32> {
    let slice = SPAN_MS / POINTS as f32;
    let mut out: Vec<f32> = Vec::with_capacity(POINTS);
    let mut from = 0.0;
    for &ms in recent(times).iter().rev() {
        let first = ((from / slice) as usize).min(POINTS - 1);
        from += ms.max(0.0);
        let last = ((from / slice) as usize).min(POINTS - 1);
        out.resize(out.len().max(last + 1), 0.0);
        for point in &mut out[first..=last] {
            *point = point.max(ms);
        }
    }
    out.reverse();
    out
}

/// The "1 % low" of the last [`SPAN_MS`]: the frame rate of the slowest hundredth of the frames, by their mean time; none
/// before there are a hundred.
fn low(times: &[f32]) -> Option<f32> {
    let mut slowest = recent(times).to_vec();
    let n = slowest.len() / 100;
    if n == 0 {
        return None;
    }
    slowest.sort_unstable_by(|a, b| b.total_cmp(a));
    Some(1e3 * n as f32 / slowest[..n].iter().sum::<f32>().max(0.1))
}

/// A frame this many times as long as the mean is a hitch the player feels.
const HITCH: f32 = 2.0;

/// `n` in groups of three digits, as [`tenths`] has its sign: 3,916 or 3 916.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let first = (digits.len() - 1) % 3 + 1;
    let (head, rest) = digits.split_at(first);
    rest.as_bytes().chunks(3).fold(head.to_owned(), |all, three| format!("{all}\u{a0}{}", String::from_utf8_lossy(three)))
}

/// A name with its figure and, before it, the ink it has in the bar above.
type Named = (Rgba, String, String);

/// A part of the panel, from the top down.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    /// The logo, the engine with its version, and the console the game believes it runs on.
    Title { engine: String, console: String },
    /// The frames shown a second, and those rendered with frame generation.
    Head { shown: String, rendered: Option<String> },
    /// A sentence.
    Text(String),
    /// A grey name (a shorter one for a value that needs its room), a value and a quieter word after it.
    Row { name: String, short: Option<&'static str>, value: String, ink: Rgba, after: String },
    /// Two names with a value each, one at either side.
    Pair([(String, String); 2]),
    Curve(Vec<f32>),
    /// A memory's bar, filled to this share.
    Bar(f32),
    /// The same in parts, each its share of the whole and its ink.
    Kinds([(f32, Rgba); 5]),
    /// What two of them are.
    Keys([Option<Named>; 2]),
    Rule,
}

impl Part {
    /// Its height at a 1080-line picture.
    fn high(&self) -> f32 {
        use panel::*;
        match self {
            Part::Title { .. } => TITLE,
            Part::Head { .. } => HEAD,
            Part::Text(_) | Part::Row { .. } | Part::Pair(_) | Part::Keys(_) => ROW,
            Part::Curve(_) => CURVE,
            Part::Bar(_) => BAR_ROOM,
            Part::Kinds(_) => BAR_ROOM + KINDS_BAR - BAR,
            Part::Rule => 2.0 * RULE + 1.0,
        }
    }
}

/// What both engines call the picture preset of the PS5 Pro ([`PanelData::preset`]).
const PS5_PRO: &str = "PS5 Pro";

/// The console as the title says it. The PS5 Pro's picture is one of the Series X: both are named.
fn console(preset: &str) -> String {
    if preset == PS5_PRO { format!("Series X \u{b7} {PS5_PRO}") } else { preset.to_owned() }
}

/// What the panel says of `data` on a picture `height` lines high.
fn parts(data: &PanelData, height: u32, say: Say) -> Vec<Part> {
    let whole = height >= panel::WHOLE_FROM;
    let line = |name: &str, short, value: String, ink, after: String| Part::Row {
        name: name.to_owned(),
        short,
        value,
        ink,
        after,
    };
    let row = |name: &str, value: String, after: String| line(name, None, value, ink::TEXT, after);
    let wrong = |name: &str, value: String| line(name, None, value, ink::WARN, String::new());
    let per = data.per.max(1);
    let mut out = vec![
        Part::Title { engine: format!("Mandy {} {}", say(data.engine), env!("CARGO_PKG_VERSION")), console: console(data.preset) },
        Part::Head {
            shown: format!("{:.0}", data.fps * f64::from(per)),
            rendered: (per > 1).then(|| say_with(say, "f3.rendered", &format!("{:.0}", data.fps))),
        },
    ];
    // While shaders are made, they are what holds it back.
    if data.shaders_left > 0 {
        out.push(Part::Text(say_with(say, "f3.shaders", &data.shaders_left.to_string())));
    } else if let Some(limit) = data.limit {
        out.push(Part::Text(say(limit.key()).to_owned()));
    }
    let none = || "\u{2013}".to_owned();
    let busy = |share: Option<f64>| share.map_or_else(none, |b| format!("{:.0} %", b * 100.0));
    out.push(Part::Pair([
        (say("f3.processor").to_owned(), busy(data.processor)),
        (say("f3.card").to_owned(), busy(data.card)),
    ]));

    let longest = recent(&data.times).iter().copied().fold(0.0, f32::max);
    out.push(Part::Rule);
    out.push(row(
        say("f3.frame_time"),
        say_with(say, "f3.ms", &tenths(say, f64::from(1e3 / data.fps.max(0.1)))),
        say_with(say, "f3.longest", &format!("{longest:.0}")),
    ));
    if let Some(ms) = data.longest.filter(|_| whole) {
        let ink = if f64::from(ms) > 3e3 / data.fps.max(0.1) { ink::WARN } else { ink::TEXT };
        out.push(line(say("f3.longest_minute"), None, say_with(say, "f3.ms", &format!("{ms:.0}")), ink, String::new()));
    }
    // (Of the frames rendered, and said so where others are shown between them.)
    let low = low(&data.times).map_or_else(none, |low| match per {
        1 => format!("{low:.0} fps"),
        _ => say_with(say, "f3.rendered", &format!("{low:.0}")),
    });
    out.push(row(say("f3.low"), low, String::new()));
    // (What does not run is told in its place: the panel is to stay over the title's minimap.)
    let missing = [data.making.neural, data.making.reconstruction].contains(&Some(false));
    if let Some(ms) = data.latency.filter(|_| !missing) {
        // (Frame generation keeps a frame back on top of it, which the driver does not count here.)
        let after = if per > 1 { say("f3.without_generated").to_owned() } else { String::new() };
        out.push(row(say("f3.latency"), say_with(say, "f3.ms", &format!("{ms:.0}")), after));
    }
    out.push(Part::Curve(curve(&data.times)));

    out.push(Part::Rule);
    let gb = |mb: u64| mb as f64 / 1024.0;
    if let Some((used, budget)) = data.vram.filter(|v| v.1 > 0) {
        let of = format!("/ {} {}", tenths(say, gb(budget)), say("cards.gb"));
        let share = used as f32 / budget as f32;
        match data.kinds.filter(|_| whole) {
            None => {
                out.push(row(say("cards.video_memory"), tenths(say, gb(used)), of));
                out.push(Part::Bar(share));
            }
            // (The bar has the kinds' inks, so the figure says that it is nearly full.)
            Some(kinds) => {
                let ink = if ink::memory(share) == ink::CREAM { ink::TEXT } else { ink::memory(share) };
                out.push(line(say("cards.video_memory"), None, tenths(say, gb(used)), ink, of));
                let kinds = kinds.all(used);
                out.push(Part::Kinds(kinds.map(|(_, mb, ink)| (mb as f32 / used.max(budget) as f32, ink))));
                let named = |(name, mb, ink): (&str, u64, Rgba)| Some((ink, say(name).to_owned(), tenths(say, gb(mb))));
                let left = (ink::OFF, say("f3.kind.left").to_owned(), tenths(say, gb(budget.saturating_sub(used))));
                let [a, b, c, d, e] = kinds.map(named);
                out.extend([Part::Keys([a, b]), Part::Keys([c, d]), Part::Keys([e, Some(left)])]);
            }
        }
    }
    if let Some(ram) = data.ram.filter(|r| r.total > 0) {
        let full = 1.0 - ram.free as f32 / ram.total as f32;
        if ink::memory(full) == ink::CREAM {
            let of = format!("/ {:.0} {}", gb(ram.total), say("cards.gb"));
            out.push(row(say("f3.ram"), tenths(say, gb(ram.game)), of));
        } else {
            let left = format!("{} {}", tenths(say, gb(ram.free)), say("cards.gb"));
            out.push(wrong(say("f3.ram"), say_with(say, "f3.left", &left)));
            out.push(Part::Bar(full));
        }
    }

    out.push(Part::Rule);
    let making = &data.making;
    let size = |[w, h]: [u32; 2]| format!("{w}\u{d7}{h}");
    let sizes = data.render.map_or_else(String::new, |r| format!("{} \u{2192} ", size(r))) + &size(data.output);
    out.push(row(say("setting.resolution.label"), sizes, String::new()));
    out.push(match (making.upscaler(), making.mode) {
        (Some(name), Some(mode)) => row(&name, say(mode).to_owned(), String::new()),
        (name, _) => {
            let name = name.unwrap_or_else(|| say("f3.own_upscaler").to_owned());
            row(say("setting.upscaler.label"), name, String::new())
        }
    });
    if making.neural == Some(false) {
        out.push(wrong(NEURAL, say("menu.choice.off").to_owned()));
    }
    if making.reconstruction == Some(false) {
        out.push(wrong(RECONSTRUCTION, say("menu.choice.off").to_owned()));
    }
    let (generating, ink) = match (making.fg.running.short(), making.fg.off) {
        (Some(name), _) => (name, ink::TEXT),
        (None, Some(why)) => (say(why.key()).to_owned(), ink::WARN),
        (None, None) => (say("menu.choice.off").to_owned(), ink::TEXT),
    };
    out.push(line(say("setting.frame_generation.label"), Some(FG), generating, ink, String::new()));
    let traced = if data.ray_tracing { "f3.hardware" } else { "menu.choice.off" };
    // (Ray Reconstruction changes how reflections look: a picture sent to us says whether it ran.)
    let cleaned = if making.reconstruction == Some(true) { format!("+ {RR}") } else { String::new() };
    out.push(row(say("f3.ray_tracing"), say(traced).to_owned(), cleaned));
    if let Some(n) = data.pipelines.filter(|_| whole) {
        out.push(row(say("f3.pipelines"), thousands(n), say("f3.ready").to_owned()));
    }
    out
}

/// The panel's height for `parts` at scale `s`, in pixels.
fn panel_height(parts: &[Part], s: f32) -> f32 {
    ((parts.iter().map(Part::high).sum::<f32>() + 2.0 * panel::PAD_Y) * s).round()
}

/// The two faces of the panel's lines.
struct Faces<'a> {
    text: &'a Atlas,
    strong: &'a Atlas,
}

/// The room between a row's name and its value, and before the word after it.
const APART: f32 = 8.0;
const AFTER: f32 = 4.0;
/// Between two names of a bar's parts, and between a part's square and its name.
const KEYS_APART: f32 = 16.0;
const KEY_GAP: f32 = 5.0;

/// How wide a row's value is with the word after it.
fn value_width(f: &Faces, s: f32, value: &str, after: &str) -> f32 {
    let after = if after.is_empty() { 0.0 } else { AFTER * s + f.text.measure(after) as f32 };
    f.strong.measure(value) as f32 + after
}

/// Which of a row's names there is room for.
fn row_name<'n>(f: &Faces, name: &'n str, short: Option<&'n str>, room: f32) -> &'n str {
    short.filter(|_| f.text.measure(name) as f32 > room).unwrap_or(name)
}

/// Has the letters of `parts` made.
fn want_words(parts: &[Part], fonts: &mut Type) {
    for part in parts {
        match part {
            Part::Title { engine, console } => [engine, console].into_iter().for_each(|t| fonts.want(t)),
            Part::Head { rendered: Some(t), .. } | Part::Text(t) => fonts.want(t),
            Part::Keys(both) => both.iter().flatten().for_each(|(_, name, value)| fonts.want(&format!("{name}{value}"))),
            Part::Row { name, value, after, .. } => [name, value, after].into_iter().for_each(|t| fonts.want(t)),
            Part::Pair(both) => both.iter().for_each(|(name, value)| fonts.want(&format!("{name}{value}"))),
            _ => {}
        }
    }
}

/// Paints the panel for a picture `height` lines high.
pub fn paint_panel(data: &PanelData, height: u32, say: Say, fonts: &mut Type) -> Canvas {
    use panel::*;
    let s = scale(height);
    let parts = parts(data, height, say);
    want_words(&parts, fonts);
    let px = |v: f32| (v * s).round() as u32;
    let [figure, text, strong] =
        fonts.atlases([(Face::Bold, px(FIGURE_PX)), (Face::Body, px(TEXT_PX)), (Face::Bold, px(TEXT_PX))]);
    let f = Faces { text, strong };
    let (w, h) = ((WIDTH * s).round(), panel_height(&parts, s));
    let mut c = ground(w, h, RADIUS * s, GROUND);
    let (left, right) = (PAD * s, w - PAD * s);
    let mut top = PAD_Y * s;
    for part in &parts {
        let high = part.high() * s;
        match part {
            Part::Title { engine, console } => {
                let (base, logo) = (baseline(text, top, high), LOGO * s);
                crate::mark::paint_logo(&mut c, left, top + (high - logo) / 2.0, logo);
                c.text(strong, left + crate::mark::logo_width(logo) + 6.0 * s, base, engine, ink::TEXT);
                c.text_right(text, right, base, console, ink::MUTED);
            }
            Part::Head { shown, rendered } => {
                let base = baseline(figure, top, high);
                let x = c.text(figure, left, base, shown, fps_ink(data.fps));
                let x = c.text(text, x + AFTER * s, base, "fps", ink::MUTED);
                if let Some(rendered) = rendered {
                    c.text(text, x, base, &format!(" \u{b7} {rendered}"), ink::SUB);
                }
            }
            Part::Text(t) => {
                c.text(text, left, baseline(text, top, high), &fit(text, t, right - left), ink::MUTED);
            }
            Part::Row { name, short, value, ink, after } => {
                let base = baseline(text, top, high);
                let at = right - value_width(&f, s, value, after);
                let x = c.text(strong, at, base, value, *ink);
                c.text(text, x + AFTER * s, base, after, ink::SUB);
                let room = at - APART * s - left;
                c.text(text, left, base, &fit(text, row_name(&f, name, *short, room), room), ink::MUTED);
            }
            Part::Pair([(name, value), (other, its)]) => {
                let base = baseline(text, top, high);
                let x = c.text(text, left, base, name, ink::MUTED);
                c.text(strong, x + APART * s, base, value, ink::TEXT);
                let x = c.text_right(strong, right, base, its, ink::TEXT);
                c.text_right(text, x - APART * s, base, other, ink::MUTED);
            }
            Part::Curve(points) => {
                paint_curve(&mut c, s, points, Rect::new(left, top + 4.0 * s, right - left, high - 4.0 * s));
            }
            Part::Bar(share) => {
                let tall = (BAR * s).round();
                let track = Rect::new(left, (top + 2.0 * s).round(), right - left, tall);
                c.round_rect(track, tall / 2.0, ink::OFF);
                let filled = (track.w() * share.clamp(0.0, 1.0)).max(tall);
                c.round_rect(Rect::new(left, track.y0, filled, tall), tall / 2.0, ink::memory(*share));
            }
            Part::Kinds(kinds) => {
                let (tall, y, gap) = ((KINDS_BAR * s).round(), (top + 2.0 * s).round(), s.round().max(1.0));
                c.round_rect(Rect::new(left, y, right - left, tall), tall / 2.0, ink::OFF);
                let mut from = left;
                for &(share, ink) in kinds {
                    let wide = (right - left) * share;
                    // (Less than a hair of it is there in its name's figure alone.)
                    if wide > gap + 1.0 {
                        c.round_rect(Rect::new(from.round(), y, (from + wide).round() - gap - from.round(), tall), 1.5 * s, ink);
                    }
                    from += wide;
                }
            }
            Part::Keys(both) => {
                let base = baseline(text, top, high);
                let half = (right - left - KEYS_APART * s) / 2.0;
                for (i, (ink, name, value)) in both.iter().enumerate().filter_map(|(i, one)| one.as_ref().map(|one| (i, one))) {
                    let x = left + i as f32 * (half + KEYS_APART * s);
                    let key = KEY * s;
                    c.round_rect(Rect::new(x, top + (high - key) / 2.0, key, key), 2.0 * s, *ink);
                    c.text(text, x + key + KEY_GAP * s, base, name, ink::MUTED);
                    c.text_right(strong, x + half, base, value, ink::TEXT);
                }
            }
            Part::Rule => c.rect(Rect::new(left, (top + RULE * s).round(), right - left, 1.0), ink::LINE),
        }
        top += high;
    }
    c
}

/// The frame times' curve in `b`, the newest at the right: from nothing at the bottom, a soft light under it, amber where
/// a frame took far longer than the others, and the accent on the newest.
fn paint_curve(c: &mut Canvas, s: f32, points: &[f32], b: Rect) {
    let (Some(newest), true) = (points.last(), points.len() > 1) else {
        return;
    };
    let mean = points.iter().sum::<f32>() / points.len() as f32;
    let longest = points.iter().copied().fold(0.0, f32::max);
    // One long hitch must not press the rest flat: what is past four times the mean ends at the top.
    let most = (longest * 1.1).clamp(1.6 * mean, 4.0 * mean).max(1.0);
    let radius = 2.0 * s;
    let (x1, y0) = (b.x1 - radius, b.y0 + radius);
    let step = (x1 - b.x0) / (POINTS - 1) as f32;
    let up = |ms: &f32| b.y1 - (b.y1 - y0) * (ms / most).min(1.0);
    let at: Vec<(f32, f32)> =
        points.iter().rev().enumerate().map(|(i, ms)| (x1 - i as f32 * step, up(ms))).rev().collect();
    for pair in at.windows(2) {
        let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
        for x in ax.round() as i32..bx.round() as i32 {
            let t = ((x as f32 + 0.5 - ax) / (bx - ax)).clamp(0.0, 1.0);
            let line = ay + (by - ay) * t;
            for y in line.round() as i32..b.y1.round() as i32 {
                let fade = 1.0 - (y as f32 + 0.5 - line) / (b.y1 - line).max(1.0);
                c.blend(x, y, ink::WHITE, (44.0 * fade.clamp(0.0, 1.0)) as u8);
            }
        }
    }
    let wide = (1.3 * s).max(1.1);
    c.polyline(&at, wide, ink::CREAM);
    for (pair, ms) in at.windows(2).zip(points.windows(2)) {
        if ms[0].max(ms[1]) > HITCH * mean {
            c.polyline(pair, wide, ink::WARN);
        }
    }
    c.dot(x1, up(newest), radius, ink::PINK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    fn dlss(v: [u16; 4]) -> Tech {
        Tech {
            family: "DLSS",
            version: Some(v),
        }
    }
    fn fsr(v: [u16; 4]) -> Tech {
        Tech {
            family: "FSR",
            version: Some(v),
        }
    }
    /// The keys themselves for words, in a language that writes "6,4".
    fn keys(key: &str) -> &str {
        if key == "cards.decimal" { "," } else { key }
    }
    fn making(up: Up, running: FgRun, off: Option<FgOff>) -> Making {
        Making { up, mode: None, neural: None, reconstruction: None, fg: Fg { running, off } }
    }
    fn four() -> Up {
        Up::Dlss(dlss([310, 9, 16, 0]), false)
    }
    /// A panel with every figure, nothing wrong.
    fn full() -> PanelData {
        PanelData {
            engine: "f3.engine.native",
            fps: 34.0,
            per: 2,
            limit: Some(Limit::Card),
            processor: Some(0.46),
            card: Some(0.97),
            shaders_left: 0,
            times: vec![29.4; 400],
            latency: Some(41.6),
            vram: Some((6_560, 7_170)),
            kinds: Some(Kinds { textures: 2_900, drawn: 1_350, buffers: 1_100, rays: 420 }),
            longest: Some(76.4),
            pipelines: Some(3_916),
            ram: Some(Ram { game: 13_700, free: 9_500, total: 32_400 }),
            preset: "Series X",
            render: Some([1706, 960]),
            output: [2560, 1440],
            making: Making {
                mode: Some("menu.choice.quality"),
                ..making(four(), FgRun::Dlss(2, dlss([310, 9, 16, 0])), None)
            },
            ray_tracing: true,
        }
    }
    /// The value of the row named `name`, with the word after it, and its ink.
    fn row(data: &PanelData, name: &str) -> Option<(String, Rgba)> {
        parts(data, 1080, keys).into_iter().find_map(|part| match part {
            Part::Row { name: n, value, ink, after, .. } if n == name => {
                Some((format!("{value} {after}").trim_end().to_owned(), ink))
            }
            _ => None,
        })
    }

    #[test]
    fn the_latency_is_told_where_the_driver_says_it() {
        let told = |data: &PanelData| row(data, "f3.latency").map(|r| r.0);
        assert_eq!(told(&full()).as_deref(), Some("f3.ms f3.without_generated"));
        assert_eq!(told(&PanelData { per: 1, ..full() }).as_deref(), Some("f3.ms"));
        assert_eq!(told(&PanelData { latency: None, ..full() }), None);
        let making = Making { neural: Some(false), ..full().making };
        assert_eq!(told(&PanelData { making, ..full() }), None, "what is missing takes its place");
    }

    #[test]
    fn f3_cycles_off_pill_panel_off() {
        let mut level = Level::Off;
        let mut seen = Vec::new();
        for _ in 0..4 {
            level = level.next(true);
            seen.push(level);
        }
        assert_eq!(seen, [Level::Pill, Level::Panel, Level::Off, Level::Pill]);
        // Without the panel (no diagnostics): off and the pill.
        assert_eq!(Level::Pill.next(false), Level::Off);
        assert_eq!(Level::Off.next(false), Level::Pill);
        for v in 0..3 {
            assert_eq!(Level::from_u8(v) as u8, v);
        }
    }

    #[test]
    fn the_start_level_follows_the_switches() {
        assert_eq!(Level::at_start(true, true, true), Level::Panel);
        assert_eq!(Level::at_start(true, false, false), Level::Off);
        assert_eq!(Level::at_start(false, true, true), Level::Pill);
        assert_eq!(Level::at_start(false, false, true), Level::Off);
    }

    #[test]
    fn frame_rates_are_plain_amber_under_30_red_under_20() {
        assert_eq!(fps_ink(64.0), ink::TEXT);
        assert_eq!(fps_ink(30.0), ink::TEXT);
        assert_eq!(fps_ink(29.9), ink::WARN);
        assert_eq!(fps_ink(20.0), ink::WARN);
        assert_eq!(fps_ink(19.9), ink::BAD);
        assert_eq!(fps_ink(0.0), ink::BAD);
    }

    #[test]
    fn a_memorys_bar_is_amber_past_90_percent_and_red_past_it_all() {
        assert_eq!(ink::memory(0.9), ink::CREAM);
        assert_eq!(ink::memory(0.92), ink::WARN);
        assert_eq!(ink::memory(1.01), ink::BAD);
    }

    #[test]
    fn versions_map_to_generations_through_the_table() {
        assert_eq!(dlss([310, 9, 16, 0]).badge(), "DLSS 4");
        assert_eq!(dlss([3, 7, 20, 0]).badge(), "DLSS 3");
        assert_eq!(dlss([2, 5, 1, 0]).badge(), "DLSS 2");
        // Not in the table: the version itself.
        assert_eq!(dlss([320, 1, 0, 0]).badge(), "DLSS 320.1");
        assert_eq!(fsr([3, 1, 5, 0]).badge(), "FSR 3");
        assert_eq!(fsr([4, 0, 2, 0]).badge(), "FSR 4");
        assert_eq!(fsr([1, 1, 4, 0]).badge(), "FSR 1.1");
        // No version read: no number made up.
        assert_eq!(
            Tech {
                family: "DLSS",
                version: None
            }
            .badge(),
            "DLSS"
        );
    }

    #[test]
    fn the_pills_words_say_what_runs() {
        let said = |m: &Making| {
            let tags = m.tags(keys);
            assert!(tags.iter().all(|(_, wrong)| !wrong), "{tags:?}");
            tags.into_iter().map(|(t, _)| t).collect::<Vec<_>>().join(" | ")
        };
        let newer = |v| Up::Dlss(dlss(v), true);
        let two = || FgRun::Dlss(2, dlss([310, 9, 16, 0]));
        for (up, running, words) in [
            (four(), FgRun::Off, "DLSS 4"),
            (four(), two(), "DLSS 4 | FG 2x"),
            (newer([310, 5, 0, 0]), FgRun::Dlss(3, dlss([310, 5, 0, 0])), "DLSS 4.5 | FG 3x"),
            // An unknown DLSS version stays itself, model or not.
            (newer([320, 1, 0, 0]), FgRun::Off, "DLSS 320.1"),
            // Frame generation of another family than the upscaler's is named by it.
            (four(), FgRun::Fsr(fsr([3, 1, 5, 0])), "DLSS 4 | FSR FG 3.1"),
            (Up::Fsr(Some([4, 1, 2, 0])), FgRun::Fsr(fsr([4, 0, 2, 0])), "FSR 4 | FSR FG 4"),
            (Up::Fsr(Some([4, 1, 2, 0])), two(), "FSR 4 | DLSS FG 2x"),
            (Up::Fsr(None), FgRun::Off, "FSR 4"),
            // AMD's DLL fell back to an FSR 3.1 provider: what ran.
            (Up::Fsr(Some([3, 1, 6, 0])), FgRun::Off, "FSR 3.1"),
            (four(), FgRun::Smooth, "DLSS 4 | Smooth Motion"),
            (Up::Other("DittoSR"), FgRun::Other("MVFG", 2), "DittoSR | MVFG FG 2x"),
            // The title's own upscaler: no word of it, only frame generation's.
            (Up::Own, FgRun::Off, ""),
            (Up::Own, two(), "DLSS FG 2x"),
        ] {
            assert_eq!(said(&making(up, running, None)), words);
        }
        // Neural rendering takes the upscaler's name while it runs, a 4.5 model's too.
        for up in [four(), newer([310, 9, 16, 0])] {
            let m = Making { neural: Some(true), ..making(up, two(), None) };
            assert_eq!(said(&m), "DLSS 5 | FG 2x");
        }
        assert_eq!(said(&Making { neural: Some(true), ..making(Up::Own, FgRun::Off, None) }), "");
    }

    #[test]
    fn what_was_asked_for_and_does_not_run_is_said_as_wrong() {
        let m = Making { neural: Some(false), ..making(four(), FgRun::Off, Some(FgOff::Paused)) };
        let wrong: Vec<bool> = m.tags(keys).iter().map(|t| t.1).collect();
        assert_eq!(wrong, [false, true, true]);
        let data = PanelData { making: m, ..full() };
        assert_eq!(row(&data, "setting.frame_generation.label"), Some(("f3.fg.paused".into(), ink::WARN)));
        assert_eq!(row(&data, "DLSS 5"), Some(("menu.choice.off".into(), ink::WARN)));
        // Not asked for: only that it is off, and nothing of neural rendering.
        let data = PanelData { making: making(four(), FgRun::Off, None), ..full() };
        assert_eq!(row(&data, "setting.frame_generation.label"), Some(("menu.choice.off".into(), ink::TEXT)));
        assert_eq!(row(&data, "DLSS 5"), None);
    }

    #[test]
    fn ray_reconstruction_asked_for_and_not_used_is_said_as_wrong() {
        let of = |reconstruction| Making { reconstruction, ..making(four(), FgRun::Off, None) };
        let tags = of(Some(false)).tags(keys);
        assert_eq!(tags.iter().map(|t| t.1).collect::<Vec<_>>(), [false, true]);
        let data = PanelData { making: of(Some(false)), ..full() };
        assert_eq!(row(&data, RECONSTRUCTION), Some(("menu.choice.off".into(), ink::WARN)));
        // Used, or not asked for: no word of it.
        for reconstruction in [Some(true), None] {
            assert_eq!(of(reconstruction).tags(keys).len(), 1);
            let data = PanelData { making: of(reconstruction), ..full() };
            assert_eq!(row(&data, RECONSTRUCTION), None);
            let traced = if reconstruction.is_some() { "f3.hardware + RR" } else { "f3.hardware" };
            assert_eq!(row(&data, "f3.ray_tracing"), Some((traced.to_owned(), ink::TEXT)));
        }
    }

    #[test]
    fn a_newer_model_is_not_named_while_ray_reconstruction_makes_the_picture() {
        let up = Up::Dlss(
            Tech {
                family: "DLSS",
                version: Some([310, 5, 0, 0]),
            },
            true,
        );
        let name = |reconstruction| {
            Making {
                up: up.clone(),
                reconstruction,
                ..making(four(), FgRun::Off, None)
            }
            .upscaler()
        };
        assert_eq!(name(Some(true)).as_deref(), Some("DLSS 4"));
        // Not asked for, or fallen back to Super Resolution: the model chosen for it draws.
        for reconstruction in [None, Some(false)] {
            assert_eq!(name(reconstruction).as_deref(), Some("DLSS 4.5"));
        }
    }

    #[test]
    fn the_diagnostic_banner_is_translated_and_centred() {
        assert!(crate::i18n::known(DIAG_TEXT));
        assert_ne!(tr_in(Lang::Fr, DIAG_TEXT), DIAG_TEXT);
        assert_eq!(diag_banner_origin((1920, 1080), 400), (760, 12));
        assert_eq!(diag_banner_origin((3840, 2160), 800), (1520, 24));
        // A banner wider than the picture starts at its left edge.
        assert_eq!(diag_banner_origin((300, 1080), 400).0, 0);
    }

    #[test]
    fn the_diagnostic_banner_is_a_slim_pill() {
        let mut fonts = Type::new(Box::new(Dots));
        let c = paint_diag_banner(Lang::Fr, 1080, &mut fonts);
        // Its corners see-through, its middle red.
        assert_eq!(c.h, 30);
        assert_eq!(c.at(0, 0)[3], 0);
        assert!(c.at(c.w / 2, 2)[3] > 200);
        assert_eq!(paint_diag_banner(Lang::Fr, 2160, &mut fonts).h, 60);
    }

    #[test]
    fn letters_of_other_scripts_are_made_before_the_overlays_are_painted() {
        fn russian(_: &str) -> &str {
            "Яё"
        }
        let pill = PillData { fps: 32.0, per: 2, making: full().making, shaders_left: 3 };
        type Paint<'a> = &'a dyn Fn(&mut Type);
        let painters: [Paint; 3] = [
            &|f| drop(paint_pill(&pill, 1080, russian, f)),
            &|f| drop(paint_panel(&full(), 1080, russian, f)),
            &|f| drop(paint_diag_banner(Lang::Ru, 1080, f)),
        ];
        for paint in painters {
            let source = crate::font::Asked::default();
            paint(&mut Type::new(Box::new(source.clone())));
            let asked = source.0.lock().unwrap();
            assert!(asked.contains('Я') && asked.contains('ё'), "{asked}");
        }
        // A language whose letters every atlas holds asks for nothing.
        let source = crate::font::Asked::default();
        drop(paint_diag_banner(
            Lang::De,
            1080,
            &mut Type::new(Box::new(source.clone())),
        ));
        assert!(source.0.lock().unwrap().is_empty());
    }

    #[test]
    fn the_pill_is_small_and_grows_with_its_words() {
        let mut fonts = Type::new(Box::new(Dots));
        let plain = PillData {
            fps: 32.0,
            per: 1,
            making: making(Up::Own, FgRun::Off, None),
            shaders_left: 0,
        };
        let a = paint_pill(&plain, 1080, keys, &mut fonts);
        let b = paint_pill(&PillData { making: full().making, ..plain.clone() }, 1080, keys, &mut fonts);
        assert!(a.w < 80 && a.h == 22, "{}x{}", a.w, a.h);
        assert!(b.w > a.w && b.h == a.h);
        // In a 720-line window it is no smaller than can be read.
        assert_eq!(paint_pill(&plain, 720, keys, &mut fonts).h, 18);
        assert_eq!(paint_pill(&plain, 2160, keys, &mut fonts).h, 44);
    }

    #[test]
    fn a_point_of_the_curve_is_the_longest_frame_of_its_time() {
        assert!(curve(&[]).is_empty());
        let slice = SPAN_MS / POINTS as f32;
        // Even frames, four to a point, with one hitch: it shows in the point it was in, and in no more than it lasted.
        let mut times = vec![slice / 4.0; 8 * 4];
        times[13] = slice;
        let points = curve(&times);
        assert_eq!(points.len(), 9);
        let high = points.iter().filter(|p| **p == slice).count();
        assert!((1..=2).contains(&high), "{points:?}");
        // No more than the span, however many frames there are, and a frame longer than all of it.
        assert_eq!(curve(&vec![5.0; 10_000]).len(), POINTS);
        assert_eq!(curve(&[16.0, 60_000.0]), vec![60_000.0; POINTS]);
        assert_eq!(recent(&[7.0, 16.0, 60_000.0]), [60_000.0]);
        assert_eq!(recent(&vec![10.0; 5_000]).len(), 1_000);
    }

    #[test]
    fn the_1_percent_low_is_the_rate_of_the_slowest_frames() {
        let mut times = vec![10.0; 300];
        assert_eq!(low(&times), Some(100.0));
        (times[20], times[120], times[220]) = (30.0, 40.0, 50.0);
        assert_eq!(low(&times), Some(25.0));
        assert_eq!(low(&times[..99]), None, "a hundredth of too few");
    }

    #[test]
    fn the_panel_gives_the_figures_it_has() {
        let data = full();
        // (Nearly full: amber, as its bar was before that said what is in it.)
        assert_eq!(row(&data, "cards.video_memory"), Some(("6,4 / 7,0 cards.gb".into(), ink::WARN)));
        assert_eq!(row(&data, "f3.ram"), Some(("13,4 / 32 cards.gb".into(), ink::TEXT)));
        let sizes = "1706\u{d7}960 \u{2192} 2560\u{d7}1440";
        assert_eq!(row(&data, "setting.resolution.label"), Some((sizes.into(), ink::TEXT)));
        assert_eq!(row(&data, "DLSS 4"), Some(("menu.choice.quality".into(), ink::TEXT)));
        let bars = |d: &PanelData| parts(d, 1080, keys).iter().filter(|p| matches!(p, Part::Bar(_) | Part::Kinds(_))).count();
        assert_eq!(bars(&data), 1);
        // The PC's memory nearly full: what is left of it, and its bar.
        let short = PanelData { ram: Some(Ram { game: 11_300, free: 1_430, total: 16_200 }), ..full() };
        assert_eq!(row(&short, "f3.ram").map(|r| r.1), Some(ink::WARN));
        assert_eq!(bars(&short), 2);
        // What was not measured is a dash or no line, never a number.
        let none = PanelData {
            processor: None,
            card: None,
            times: Vec::new(),
            vram: None,
            ram: None,
            render: None,
            making: making(Up::Own, FgRun::Off, None),
            ..full()
        };
        let said = parts(&none, 1080, keys);
        assert!(said.iter().any(|p| matches!(p, Part::Pair([a, b]) if a.1 == "\u{2013}" && b.1 == "\u{2013}")));
        assert_eq!(row(&none, "f3.low").unwrap().0, "\u{2013}");
        assert_eq!(row(&none, "setting.resolution.label").unwrap().0, "2560\u{d7}1440");
        assert_eq!(row(&none, "setting.upscaler.label").unwrap().0, "f3.own_upscaler");
        assert_eq!((row(&none, "cards.video_memory"), row(&none, "f3.ram")), (None, None));
        // Shaders being made stand in the sentence's place: the panel stays as high.
        let made = PanelData { shaders_left: 12, ..full() };
        assert_eq!(panel_height(&parts(&made, 1080, keys), 1.0), panel_height(&parts(&data, 1080, keys), 1.0));
        assert!(parts(&made, 1080, keys).contains(&Part::Text("f3.shaders".into())));
    }

    #[test]
    fn the_panel_is_as_high_as_its_parts_and_under_half_of_what_it_was() {
        let mut fonts = Type::new(Box::new(Dots));
        let c = paint_panel(&full(), 1080, keys, &mut fonts);
        assert_eq!((c.w, c.h), (panel::WIDTH as i32, panel_height(&parts(&full(), 1080, keys), 1.0) as i32));
        // (376 x 715 pixels before, on a 1080-line picture.)
        assert!(c.w * c.h * 100 <= 376 * 715 * 45, "{}x{}", c.w, c.h);
        // Rounded: the corner is clear, the ground is painted.
        assert_eq!(c.at(0, 0)[3], 0);
        assert!(c.at(c.w / 2, 3)[3] >= panel::GROUND);
        let l = layers(c, 1.0);
        assert_eq!(l.pixels.len(), (l.width * l.height * 8) as usize);
    }

    #[test]
    fn f3_stands_under_the_titles_bars_and_over_its_minimap() {
        let at = |w, h| {
            let (x, y) = corner((w, h));
            (x.round() as i32, y.round() as i32)
        };
        assert_eq!(at(1920, 1080), (33, 117));
        assert_eq!(at(2560, 1440), (44, 156));
        assert_eq!(at(3840, 2160), (66, 233));
        // The interface is in the middle of a wider picture.
        assert_eq!(at(3440, 1440), (440 + 44, 156));
        assert_eq!(at(5120, 1440), (1280 + 44, 156));
        // Or goes to its edges; a 16:9 picture is the same either way.
        assert_eq!(corner_of((3440, 1440), true), corner_of((2560, 1440), true));
        assert!([(2560, 1080), (3440, 1440), (3840, 1600), (5120, 2160)].into_iter().all(at_the_edges_by_itself));
        assert!(![(3840, 1080), (5120, 1440)].into_iter().any(at_the_edges_by_itself));
        assert_eq!(corner_of((2560, 1440), true), corner_of((2560, 1440), false));
        // The panel at its highest ends in the upper half: an online session's messages end at 0.70 of the height, the
        // title's minimap begins at 0.82.
        let most = PanelData {
            ram: Some(Ram { game: 11_300, free: 1_430, total: 16_200 }),
            making: Making { neural: Some(false), reconstruction: Some(true), ..making(four(), FgRun::Off, Some(FgOff::Paused)) },
            ..full()
        };
        for height in [720, 1080, 1440, 2160] {
            let end = corner((height * 16 / 9, height)).1 + panel_height(&parts(&most, height, keys), scale(height));
            assert!(end < height as f32 * 0.5, "{height} lines: ends at {end}");
        }
    }

    #[test]
    fn the_title_names_the_console_and_the_ps5_pros_picture() {
        assert_eq!(["Series S", "Series X", PS5_PRO].map(console), ["Series S", "Series X", "Series X \u{b7} PS5 Pro"]);
    }

    /// Every word of every language, with the widest figures: nothing is cut nor meets its neighbour, and every letter
    /// is there. (With the letters the player sees: Windows' for the scripts the built-in face lacks.)
    #[cfg(windows)]
    #[test]
    fn every_language_fits() {
        let off = [FgOff::NeedsUpscaler, FgOff::NoFocus, FgOff::Paused, FgOff::NotStarted];
        let modes = ["native", "quality", "balanced", "performance", "ultra_performance"]
            .map(|m| ["menu.choice.", m].concat())
            .map(|m| &*Box::leak(m.into_boxed_str()));
        let newer = || Up::Dlss(dlss([310, 9, 16, 0]), true);
        let mut wide = vec![
            PanelData { fps: 119.0, limit: Some(Limit::Processor), making: making(Up::Own, FgRun::Smooth, None), ..full() },
            PanelData { per: 1, limit: Some(Limit::Cap), ray_tracing: false, preset: "PS5 Pro", ..full() },
            PanelData { fps: 119.0, limit: None, shaders_left: 1234, ..full() },
            PanelData { limit: Some(Limit::NotMeasured), card: None, ..full() },
            PanelData {
                fps: 8.0,
                processor: Some(1.0),
                card: Some(1.0),
                times: vec![125.0, 1250.0],
                vram: Some((23_900, 24_000)),
                ram: Some(Ram { game: 99_900, free: 60_000, total: 130_000 }),
                render: Some([2560, 1440]),
                output: [3840, 2160],
                making: making(Up::Fsr(Some([3, 1, 5, 0])), FgRun::Fsr(fsr([3, 1, 5, 0])), None),
                ..full()
            },
            PanelData { ram: Some(Ram { game: 60_000, free: 12_700, total: 130_900 }), ..full() },
        ];
        let with_rr = Making { reconstruction: Some(true), ..full().making };
        wide.push(PanelData { making: with_rr, ..full() });
        wide.extend(off.map(|why| PanelData { making: making(newer(), FgRun::Off, Some(why)), ..full() }));
        wide.extend(modes.map(|mode| PanelData {
            making: Making { mode: Some(mode), neural: Some(false), ..making(newer(), FgRun::Off, None) },
            ..full()
        }));
        let say = leonida_core::i18n::text;
        for (tag, _) in leonida_core::i18n::languages() {
            leonida_core::i18n::set_language(Some(tag));
            let mut fonts = Type::new(Box::new(crate::embedded::Embedded::new(crate::gdi::GdiSmooth)));
            for height in [1080, 1440, 2160] {
                let s = scale(height);
                let px = |v: f32| (v * s).round() as u32;
                for data in &wide {
                    let parts = parts(data, height, say);
                    want_words(&parts, &mut fonts);
                    let [figure, text, strong] = fonts.atlases([
                        (Face::Bold, px(panel::FIGURE_PX)),
                        (Face::Body, px(panel::TEXT_PX)),
                        (Face::Bold, px(panel::TEXT_PX)),
                    ]);
                    let f = Faces { text, strong };
                    let has = |t: &str| {
                        let there = |c: &char| c.is_ascii() || text.extra.iter().any(|(e, _)| e == c);
                        assert!(t.chars().all(|c| there(&c)), "{tag}: letters of {t}");
                        assert!(!t.contains("f3."), "{tag}: no text for {t}");
                    };
                    let room = (panel::WIDTH - 2.0 * panel::PAD) * s;
                    for part in parts {
                        let wide = match &part {
                            Part::Head { shown, rendered } => {
                                let rendered = rendered.as_deref().unwrap_or_default();
                                has(rendered);
                                (figure.measure(shown) + text.measure(&format!("fps \u{b7} {rendered}"))) as f32
                                    + (AFTER + APART) * s
                                    + crate::mark::logo_width(panel::LOGO * s)
                            }
                            Part::Text(t) => {
                                has(t);
                                text.measure(t) as f32
                            }
                            Part::Row { name, short, value, after, .. } => {
                                [name, value, after].iter().for_each(|t| has(t));
                                let value = value_width(&f, s, value, after) + APART * s;
                                value + text.measure(row_name(&f, name, *short, room - value)) as f32
                            }
                            Part::Pair(both) => both.iter().fold(APART * s, |w, (name, value)| {
                                has(name);
                                w + text.measure(name) as f32 + APART * s + strong.measure(value) as f32
                            }),
                            Part::Title { engine, console } => {
                                [engine, console].iter().for_each(|t| has(t));
                                crate::mark::logo_width(panel::LOGO * s) + (6.0 + APART) * s + (strong.measure(engine) + text.measure(console)) as f32
                            }
                            // (Each has half the panel.)
                            Part::Keys(both) => both.iter().flatten().fold(0.0f32, |w, (_, name, value)| {
                                has(name);
                                w.max((text.measure(name) + strong.measure(value)) as f32 + (panel::KEY + KEY_GAP + 4.0) * s)
                            }) * 2.0 + KEYS_APART * s,
                            _ => 0.0,
                        };
                        assert!(wide <= room, "{tag}, {height} lines: {part:?} takes {wide} of {room}");
                    }
                }
            }
            // The pill at its longest stays in the corner of a 1920-pixel picture.
            let pill = PillData {
                fps: 119.0,
                per: 4,
                making: Making { neural: Some(false), ..making(newer(), FgRun::Off, Some(FgOff::NoFocus)) },
                shaders_left: 1234,
            };
            let c = paint_pill(&pill, 1080, say, &mut fonts);
            assert!(c.w < 480, "{tag}: the pill is {} wide", c.w);
        }
        leonida_core::i18n::set_language(None);
    }

    #[test]
    fn the_overlays_take_the_same_room_on_screen_whatever_the_buffer() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // A 1080-line buffer on a 2160-line screen: what a 2160-line buffer gets there, in the buffer's pixels.
        assert!(close(
            scale_shown(1080, Some(2160)) * 2.0,
            scale_shown(2160, Some(2160))
        ));
        // A 2160-line buffer in a 1080-line window: twice the 1080-line buffer's.
        assert!(close(
            scale_shown(2160, Some(1080)),
            2.0 * scale_shown(1080, None)
        ));
        // 3440x1440 shown 1440 high, from a 2160-line buffer: 1.5 times its 1440-line one.
        assert!(close(
            scale_shown(2160, Some(1440)),
            1.5 * scale_shown(1440, Some(1440))
        ));
        // The floor holds for the shown height: a 270-line buffer on a 1080-line screen is not held at it.
        assert!(close(scale_shown(270, Some(1080)), 0.25));
        // Unknown: as before.
        for h in [200, 720, 1080, 1440, 2160] {
            assert_eq!(scale_shown(h, None), (h as f32 / 1080.0).max(SMALLEST));
        }
    }
}
