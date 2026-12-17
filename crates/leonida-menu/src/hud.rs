//! Leonida: the F3 stats overlay in the launcher's look ([`crate::style`]):
//! what F3 cycles through, the badge that names the upscaler and frame
//! generation with the version really loaded, and the two pictures, the
//! one-line fps pill (level 1) and the full panel (level 2). The renderer
//! (`leonida-gpu`, `host/hud.rs` and `host/panel.rs`) gathers the numbers
//! and lays the pictures over the frame; everything here is plain data in,
//! pixels out.

use crate::font::Face;
use crate::i18n::{Lang, letters, tr_in};
use crate::paint::Layers;
use crate::style::{Canvas, Rect, Rgba, Type, baseline, colour, fit};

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

/// The colour of a frame rate: green, yellow under 30, red under 20.
pub fn fps_colour(fps: f64) -> Rgba {
    if fps < 20.0 {
        colour::BAD
    } else if fps < 30.0 {
        colour::WARN
    } else {
        colour::OK
    }
}

/// The colour of memory in use against its budget: plain up to 80 %,
/// yellow above, red over the budget.
pub fn budget_colour(used: f64, budget: f64) -> Rgba {
    if budget <= 0.0 {
        colour::TEXT
    } else if used > budget {
        colour::BAD
    } else if used > 0.8 * budget {
        colour::WARN
    } else {
        colour::TEXT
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
    /// The title's own FidelityFX upscaler, FSR 3.1.
    GameFsr,
    /// The title's own upscaler, not FidelityFX's (Series X without it).
    Own,
    /// A plain stretch of the picture.
    Simple,
    /// Another upscaler in the title's place, by its name (`DittoSR`).
    Other(&'static str),
}

impl Up {
    /// `DLSS 4`, `DLSS 4.5`, `FSR 4`, `FSR 3.1 (game's own)`, `Simple resize` (`short`: `FSR 3.1`, `Simple`).
    pub fn name(&self, short: bool, lang: Lang) -> String {
        match self {
            Up::Dlss(tech, newer) => {
                let four = tech
                    .version
                    .is_none_or(|v| generation(tech.family, v) == Some(4));
                if *newer && four {
                    "DLSS 4.5".to_owned()
                } else {
                    tech.badge()
                }
            }
            Up::Fsr(v) => format!("FSR {}", v.map_or_else(|| "4".to_owned(), fsr_number)),
            Up::GameFsr if short => "FSR 3.1".to_owned(),
            Up::GameFsr => tr_in(lang, "FSR 3.1 (game's own)").to_owned(),
            Up::Own => tr_in(lang, "Game's own").to_owned(),
            Up::Simple => tr_in(lang, if short { "Simple" } else { "Simple resize" }).to_owned(),
            Up::Other(name) => (*name).to_owned(),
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
}

/// Frame generation: what runs, and why not when it was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fg {
    pub running: FgRun,
    /// Asked for but not running: the short reason (`RT`, `not started`).
    pub off_reason: Option<String>,
}

/// The kind of a badge, for its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    /// The upscaler alone.
    Plain,
    /// Frame generation running.
    Fg,
    /// Something asked for that is not running.
    Warn,
}

/// The badges after the frame rate: the upscaler (`DLSS 4`, `FSR 4`, `Simple`; none for the title's own), then frame generation
/// (`FSR FG 4`, `DLSS FG 2x`, `Smooth Motion`; DLSS's with the DLSS upscaler in one badge: `DLSS 4 · FG 2x`), or
/// why it is off. The words in `lang` ("FG off", the reason, "Simple"); the technical ones as they are.
pub fn badges(upscaler: Option<&Up>, fg: &Fg, lang: Lang) -> Vec<(String, Chip)> {
    let mut out = Vec::new();
    let up = upscaler.map(|u| u.name(true, lang));
    if let (FgRun::Dlss(per, _), Some(Up::Dlss(..)), Some(up)) = (&fg.running, upscaler, &up) {
        out.push((format!("{up} \u{b7} FG {per}x"), Chip::Fg));
        return out;
    }
    // The title's own upscale has no badge: the pill names only what we put in its place.
    if let Some(up) = up.filter(|_| !matches!(upscaler, Some(Up::GameFsr | Up::Own))) {
        out.push((up, Chip::Plain));
    }
    if let Some(name) = fg.running.name() {
        out.push((name, Chip::Fg));
    } else if let Some(reason) = &fg.off_reason {
        out.push((
            tr_in(lang, "FG off: {reason}").replace("{reason}", tr_in(lang, reason)),
            Chip::Warn,
        ));
    }
    out
}

/// The frame-rate text: frames shown and, with frame generation, those
/// rendered (`64 fps`, `· 32 real`).
pub fn fps_text(rendered: f64, per: u32, lang: Lang) -> (String, Option<String>) {
    if per > 1 {
        (
            format!("{:.0}", rendered * f64::from(per)),
            Some(format!(
                "\u{b7} {}",
                tr_in(lang, "{n} real").replace("{n}", &format!("{rendered:.0}"))
            )),
        )
    } else {
        (format!("{rendered:.0}"), None)
    }
}

/// The pill's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct PillData {
    /// Frames rendered a second.
    pub fps: f64,
    /// Frames shown per frame rendered (1 without frame generation).
    pub per: u32,
    pub badges: Vec<(String, Chip)>,
    /// Host pipelines still being made (0: none).
    pub shaders_left: u64,
    pub lang: Lang,
}

/// Sizes at a 1080-line picture.
const PILL_MARGIN: f32 = 12.0;
const PILL_HEIGHT: f32 = 30.0;
const PILL_PAD: f32 = 11.0;
const PILL_GAP: f32 = 6.0;
const PILL_RADIUS: f32 = 11.0;
const PILL_NUMBER_PX: f32 = 19.0;
const PILL_TEXT_PX: f32 = 17.0;
const CHIP_PX: f32 = 15.0;
const CHIP_HEIGHT: f32 = 21.0;
const CHIP_PAD: f32 = 6.0;

/// Where the pill stands on a picture `height` lines high (its top left corner).
pub fn pill_origin(height: u32) -> (i32, i32) {
    let m = (PILL_MARGIN * scale(height)).round() as i32;
    (m, m)
}

/// The scale of the overlays for a picture `height` lines high (1 at 1080 shown on screen): for the height it is shown
/// at, as the renderer gave it ([`crate::shown`]), in the picture's pixels; the picture's own height when unknown.
pub fn scale(height: u32) -> f32 {
    scale_shown(height, crate::shown::get().map(|s| s.1))
}

/// [`scale`] for a picture `height` lines high shown `shown` lines high on screen (`None`: unknown).
pub fn scale_shown(height: u32, shown: Option<u32>) -> f32 {
    crate::shown::scale_on(height, shown, |h| (h.max(1) as f32 / 1080.0).max(0.5))
}

/// The badge colours: ground and text.
fn chip_colours(kind: Chip) -> (Rgba, Rgba) {
    match kind {
        Chip::Plain => ([0xa5, 0x9f, 0xcf, 46], [0xd8, 0xd3, 0xef, 255]),
        Chip::Fg => ([0x8b, 0x5c, 0xf6, 61], [0xd6, 0xcc, 0xff, 255]),
        Chip::Warn => ([0xfb, 0xbf, 0x24, 51], colour::WARN),
    }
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

/// Paints the pill for a picture `height` lines high.
pub fn paint_pill(data: &PillData, height: u32, fonts: &mut Type) -> Canvas {
    let s = scale(height);
    let px = |v: f32| (v * s).round() as u32;
    fonts.want(letters(data.lang));
    let [number, text, chip] = fonts.atlases([
        (Face::Bold, px(PILL_NUMBER_PX)),
        (Face::Body, px(PILL_TEXT_PX)),
        (Face::Bold, px(CHIP_PX)),
    ]);
    let (shown, real) = fps_text(data.fps, data.per, data.lang);
    let mut badges = data.badges.clone();
    if data.shaders_left > 0 {
        badges.push((
            tr_in(data.lang, "{n} compiling").replace("{n}", &data.shaders_left.to_string()),
            Chip::Warn,
        ));
    }
    // Widths first.
    let gap = PILL_GAP * s;
    let space = text.measure(" ") as f32;
    let mut width =
        PILL_PAD * s + number.measure(&shown) as f32 + space + text.measure("fps") as f32;
    if let Some(r) = &real {
        width += space + text.measure(r) as f32;
    }
    for (b, _) in &badges {
        width += gap + chip.measure(b) as f32 + 2.0 * CHIP_PAD * s;
    }
    width += PILL_PAD * s;
    let (w, h) = (width.ceil() as u32, (PILL_HEIGHT * s).round() as u32);
    let mut c = Canvas::new(w, h);
    let all = Rect::new(0.0, 0.0, w as f32, h as f32);
    c.round_rect(
        all,
        PILL_RADIUS * s,
        colour::with_alpha(colour::GROUND, 214),
    );
    c.outline(
        all,
        PILL_RADIUS * s,
        1.0,
        colour::with_alpha(colour::HAIRLINE, 230),
    );
    let base = baseline(text, 0.0, h as f32);
    let mut x = PILL_PAD * s;
    x = c.text(number, x, base, &shown, fps_colour(data.fps));
    x = c.text(text, x + space, base, "fps", colour::MUTED);
    if let Some(r) = &real {
        x = c.text(text, x + space, base, r, colour::MUTED);
    }
    let chip_h = CHIP_HEIGHT * s;
    let chip_top = ((h as f32 - chip_h) / 2.0).round();
    for (b, kind) in &badges {
        x += gap;
        let bw = chip.measure(b) as f32 + 2.0 * CHIP_PAD * s;
        let (ground, ink) = chip_colours(*kind);
        c.round_rect(Rect::new(x, chip_top, bw, chip_h), 5.0 * s, ground);
        c.text(
            chip,
            x + CHIP_PAD * s,
            baseline(chip, chip_top, chip_h),
            b,
            ink,
        );
        x += bw;
    }
    c
}

/// The diagnostic banner's words (English; [`paint_diag_banner`] shows them
/// in the player's language).
pub const DIAG_TEXT: &str = "Diagnostic mode: the game runs slower";

/// The banner's sizes at a 1080-line picture (as high as the fps pill), and
/// its colours: a softened red taken toward the overlays' violet ground, a
/// little see-through, with a lighter hairline and a white dot.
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
    let m = (PILL_MARGIN * scale(size.1)).round() as i32;
    ((size.0.saturating_sub(banner_width) / 2) as i32, m)
}

/// A tile of the panel's top row: a big number, its unit and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub value: String,
    pub unit: String,
    pub label: String,
    pub colour: Rgba,
}

/// A line of a section.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    /// A muted label on the left; runs of text of their own colours on the right.
    Row(String, Vec<(String, Rgba)>),
    /// A bar filled `fraction` of its length.
    Bar(f32, Rgba),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: String,
    pub lines: Vec<Line>,
}

/// A history graph: the last values, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub label: String,
    pub values: Vec<f32>,
    pub colour: Rgba,
    /// The values' range drawn (`None`: from the values).
    pub range: Option<(f32, f32)>,
}

/// The full panel's content.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelData {
    pub title: String,
    /// The small fixed-width text right of the title (key and build).
    pub build: String,
    pub tiles: Vec<Tile>,
    pub sections: Vec<Section>,
    pub graphs: Vec<Graph>,
    pub hardware: Vec<String>,
    /// Every number of the classic panel, as label and value.
    pub details: Vec<(String, String)>,
    /// The language of the panel's own words (the data comes translated).
    pub lang: Lang,
}

/// Panel sizes at a 1080-line picture.
pub mod panel {
    pub const MARGIN: f32 = 28.0;
    pub const WIDTH: f32 = 470.0;
    pub const RADIUS: f32 = 14.0;
    pub const BAR: f32 = 3.0;
    pub const PAD: f32 = 18.0;
    pub const TITLE_PX: f32 = 19.0;
    pub const MONO_PX: f32 = 13.0;
    pub const TILE_HEIGHT: f32 = 64.0;
    pub const TILE_GAP: f32 = 8.0;
    pub const TILE_RADIUS: f32 = 10.0;
    pub const TILE_VALUE_PX: f32 = 29.0;
    pub const TILE_UNIT_PX: f32 = 14.0;
    pub const SMALL_PX: f32 = 13.0;
    pub const ROW_PX: f32 = 15.0;
    pub const ROW: f32 = 22.0;
    pub const HEAD_ROW: f32 = 22.0;
    pub const SECTION_PAD: f32 = 9.0;
    pub const BAR_HEIGHT: f32 = 6.0;
    pub const GRAPH_ROW: f32 = 26.0;
    pub const GRAPH_LABEL: f32 = 48.0;
    pub const DETAIL_PX: f32 = 12.0;
    pub const DETAIL_ROW: f32 = 17.0;
}

/// The panel's height for `data` at scale `s`, in pixels (layout only).
pub fn panel_height(data: &PanelData, s: f32) -> f32 {
    use panel::*;
    let mut h = BAR + PAD * 0.7 + HEAD_ROW + 8.0 + TILE_HEIGHT + 12.0;
    for section in &data.sections {
        h += 1.0 + SECTION_PAD * 2.0 + HEAD_ROW;
        for line in &section.lines {
            h += match line {
                Line::Row(..) => ROW,
                Line::Bar(..) => BAR_HEIGHT + 8.0,
            };
        }
    }
    if !data.graphs.is_empty() {
        h += 1.0 + SECTION_PAD * 2.0 + GRAPH_ROW * data.graphs.len() as f32;
    }
    if !data.hardware.is_empty() {
        h += 1.0 + SECTION_PAD * 2.0 + DETAIL_ROW * data.hardware.len() as f32;
    }
    if !data.details.is_empty() {
        h +=
            1.0 + SECTION_PAD * 2.0 + HEAD_ROW + DETAIL_ROW * data.details.len().div_ceil(2) as f32;
    }
    (h * s).ceil()
}

/// The points of a graph of `values` in a box: `x0` to `x1` across, `top`
/// to `bottom` (the range's low end at the bottom).
pub fn graph_points(
    values: &[f32],
    range: Option<(f32, f32)>,
    (x0, x1): (f32, f32),
    (top, bottom): (f32, f32),
) -> Vec<(f32, f32)> {
    if values.is_empty() {
        return Vec::new();
    }
    let (lo, hi) = range.unwrap_or_else(|| {
        let lo = values.iter().copied().fold(f32::MAX, f32::min);
        let hi = values.iter().copied().fold(f32::MIN, f32::max);
        // A flat line in the middle, not at an edge; some room above and below.
        let pad = ((hi - lo) * 0.15).max(hi.abs() * 0.05).max(1e-3);
        (lo - pad, hi + pad)
    });
    let span = (hi - lo).max(1e-6);
    let n = values.len().max(2) - 1;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = x0 + (x1 - x0) * i as f32 / n as f32;
            let t = ((v - lo) / span).clamp(0.0, 1.0);
            (x, bottom - (bottom - top) * t)
        })
        .collect()
}

/// The full panel's size against the other overlays: a fifth smaller (OreoFR, 2026-12-06). Not the pill's.
pub const PANEL_SIZE: f32 = 0.8;

/// The panel's scale on a picture `height` lines high: [`PANEL_SIZE`] of the
/// picture's, smaller when it would not fit between its margins (those at the
/// picture's own scale).
pub fn panel_scale(data: &PanelData, height: u32) -> f32 {
    let s = scale(height);
    let room = height as f32 - 2.0 * panel::MARGIN * s;
    let tall = panel_height(data, 1.0);
    let s = s * PANEL_SIZE;
    if tall * s > room {
        (room / tall).max(0.3)
    } else {
        s
    }
}

/// Paints the full panel for a picture `height` lines high.
pub fn paint_panel(data: &PanelData, height: u32, fonts: &mut Type) -> Canvas {
    use panel::*;
    let s = panel_scale(data, height);
    let px = |v: f32| (v * s).round() as u32;
    fonts.want(letters(data.lang));
    let [title, mono, value, unit, small, row, detail, head] = fonts.atlases([
        (Face::Bold, px(TITLE_PX)),
        (Face::Mono, px(MONO_PX)),
        (Face::Bold, px(TILE_VALUE_PX)),
        (Face::Body, px(TILE_UNIT_PX)),
        (Face::Body, px(SMALL_PX)),
        (Face::Body, px(ROW_PX)),
        (Face::Body, px(DETAIL_PX)),
        (Face::Bold, px(SMALL_PX)),
    ]);
    let (w, h) = ((WIDTH * s).round() as u32, panel_height(data, s) as u32);
    let mut c = Canvas::new(w, h);
    let all = Rect::new(0.0, 0.0, w as f32, h as f32);
    c.round_rect(all, RADIUS * s, colour::GROUND);
    c.outline(all, RADIUS * s, 1.0, colour::HAIRLINE);
    // (No violet-to-pink bar on top: OreoFR, 2026-12-05.)
    let (left, right) = (PAD * s, w as f32 - PAD * s);
    let mut y = (BAR + PAD * 0.7) * s;
    // The header.
    let base = baseline(title, y, HEAD_ROW * s);
    c.text(title, left, base, &data.title, colour::TEXT);
    c.text_right(
        mono,
        right,
        base,
        &fit(mono, &data.build, (right - left) * 0.7),
        colour::MUTED,
    );
    y += (HEAD_ROW + 8.0) * s;
    // The tiles, the first wider.
    if !data.tiles.is_empty() {
        let n = data.tiles.len() as f32;
        let gap = TILE_GAP * s;
        let unit_w = (right - left - gap * (n - 1.0)) / (n + 0.2);
        let mut x = left;
        for (i, tile) in data.tiles.iter().enumerate() {
            let tw = if i == 0 { unit_w * 1.2 } else { unit_w };
            let b = Rect::new(x, y, tw, TILE_HEIGHT * s);
            c.round_rect(b, TILE_RADIUS * s, colour::SURFACE);
            c.outline(b, TILE_RADIUS * s, 1.0, colour::HAIRLINE);
            let vx = x + 11.0 * s;
            let vbase = y + (8.0 * s) + value.ascent as f32 * 0.78;
            let end = c.text(value, vx, vbase.round(), &tile.value, tile.colour);
            c.text(
                unit,
                end + 3.0 * s,
                vbase.round(),
                &tile.unit,
                colour::MUTED,
            );
            let lbase = y + TILE_HEIGHT * s - 9.0 * s;
            c.text(
                small,
                vx,
                lbase.round(),
                &fit(small, &tile.label, tw - 18.0 * s),
                colour::MUTED,
            );
            x += tw + gap;
        }
        y += (TILE_HEIGHT + 12.0) * s;
    }
    let rule =
        |c: &mut Canvas, y: f32| c.rect(Rect::new(0.0, y.round(), w as f32, 1.0), colour::HAIRLINE);
    for section in &data.sections {
        rule(&mut c, y);
        y += (1.0 + SECTION_PAD) * s;
        c.text(
            head,
            left,
            baseline(head, y, HEAD_ROW * s),
            &section.title,
            colour::MUTED,
        );
        y += HEAD_ROW * s;
        for line in &section.lines {
            match line {
                Line::Row(label, runs) => {
                    let base = baseline(row, y, ROW * s);
                    let runs: Vec<(&str, Rgba)> =
                        runs.iter().map(|(t, c)| (t.as_str(), *c)).collect();
                    let start = c.runs_right(row, right, base, &runs);
                    c.text(
                        row,
                        left,
                        base,
                        &fit(row, label, start - left - 8.0 * s),
                        colour::MUTED,
                    );
                    y += ROW * s;
                }
                Line::Bar(fraction, ink) => {
                    let b = Rect::new(left, y + 2.0 * s, right - left, BAR_HEIGHT * s);
                    c.round_rect(b, 3.0 * s, colour::SURFACE_2);
                    let filled = (right - left) * fraction.clamp(0.0, 1.0);
                    if filled >= 1.0 {
                        c.round_rect(Rect::new(left, b.y0, filled, b.h()), 3.0 * s, *ink);
                    }
                    y += (BAR_HEIGHT + 8.0) * s;
                }
            }
        }
        y += SECTION_PAD * s;
    }
    if !data.graphs.is_empty() {
        rule(&mut c, y);
        y += (1.0 + SECTION_PAD) * s;
        for g in &data.graphs {
            let band = (y + 4.0 * s, y + GRAPH_ROW * s - 4.0 * s);
            c.text(
                small,
                left,
                baseline(small, y, GRAPH_ROW * s),
                &g.label,
                colour::MUTED,
            );
            let points = graph_points(&g.values, g.range, (left + GRAPH_LABEL * s, right), band);
            c.polyline(&points, 1.6 * s, g.colour);
            y += GRAPH_ROW * s;
        }
        y += SECTION_PAD * s;
    }
    if !data.hardware.is_empty() {
        rule(&mut c, y);
        y += (1.0 + SECTION_PAD) * s;
        for line in &data.hardware {
            c.text(
                detail,
                left,
                baseline(detail, y, DETAIL_ROW * s),
                &fit(detail, line, right - left),
                colour::MUTED,
            );
            y += DETAIL_ROW * s;
        }
        y += SECTION_PAD * s;
    }
    if !data.details.is_empty() {
        rule(&mut c, y);
        y += (1.0 + SECTION_PAD) * s;
        c.text(
            head,
            left,
            baseline(head, y, HEAD_ROW * s),
            tr_in(data.lang, "Details"),
            colour::MUTED,
        );
        y += HEAD_ROW * s;
        let half = (right - left - 16.0 * s) / 2.0;
        for pair in data.details.chunks(2) {
            let base = baseline(detail, y, DETAIL_ROW * s);
            for (i, (label, v)) in pair.iter().enumerate() {
                let x = left + i as f32 * (half + 16.0 * s);
                let start = c.text_right(detail, x + half, base, v, colour::TEXT);
                c.text(
                    detail,
                    x,
                    base,
                    &fit(detail, label, start - x - 6.0 * s),
                    colour::MUTED,
                );
            }
            y += DETAIL_ROW * s;
        }
    }
    c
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
    fn frame_rates_are_green_yellow_under_30_red_under_20() {
        assert_eq!(fps_colour(64.0), colour::OK);
        assert_eq!(fps_colour(30.0), colour::OK);
        assert_eq!(fps_colour(29.9), colour::WARN);
        assert_eq!(fps_colour(20.0), colour::WARN);
        assert_eq!(fps_colour(19.9), colour::BAD);
        assert_eq!(fps_colour(0.0), colour::BAD);
    }

    #[test]
    fn memory_is_yellow_over_80_percent_and_red_over_budget() {
        assert_eq!(budget_colour(8.0, 13.0), colour::TEXT);
        assert_eq!(budget_colour(11.1, 13.1), colour::WARN);
        assert_eq!(budget_colour(13.2, 13.1), colour::BAD);
        assert_eq!(budget_colour(1.0, 0.0), colour::TEXT);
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
    fn the_badges_say_what_runs() {
        let up = Up::Dlss(dlss([310, 9, 16, 0]), false);
        let off = Fg {
            running: FgRun::Off,
            off_reason: None,
        };
        let text = |u: Option<&Up>, fg: &Fg| {
            badges(u, fg, Lang::En)
                .into_iter()
                .map(|(t, _)| t)
                .collect::<Vec<_>>()
                .join(" | ")
        };
        assert_eq!(
            badges(Some(&up), &off, Lang::En),
            [("DLSS 4".to_owned(), Chip::Plain)]
        );
        assert!(badges(None, &off, Lang::En).is_empty());
        // DLSS frame generation with the DLSS upscaler: one badge; a 4.5 model says so.
        let two = Fg {
            running: FgRun::Dlss(2, dlss([310, 9, 16, 0])),
            off_reason: None,
        };
        assert_eq!(
            badges(Some(&up), &two, Lang::En),
            [("DLSS 4 \u{b7} FG 2x".to_owned(), Chip::Fg)]
        );
        let m = Up::Dlss(dlss([310, 5, 0, 0]), true);
        let three = Fg {
            running: FgRun::Dlss(3, dlss([310, 5, 0, 0])),
            off_reason: None,
        };
        assert_eq!(text(Some(&m), &three), "DLSS 4.5 \u{b7} FG 3x");
        assert_eq!(text(Some(&m), &off), "DLSS 4.5");
        // An unknown DLSS version stays itself, model or not.
        assert_eq!(
            text(Some(&Up::Dlss(dlss([320, 1, 0, 0]), true)), &off),
            "DLSS 320.1"
        );
        // DLSS frame generation over another upscaler: both, named apart.
        assert_eq!(text(Some(&Up::Simple), &two), "Simple | DLSS FG 2x");
        // FSR frame generation by the generator's version.
        let f3 = Fg {
            running: FgRun::Fsr(fsr([3, 1, 5, 0])),
            off_reason: None,
        };
        let f4 = Fg {
            running: FgRun::Fsr(fsr([4, 0, 2, 0])),
            off_reason: None,
        };
        assert_eq!(
            badges(Some(&up), &f3, Lang::En),
            [
                ("DLSS 4".to_owned(), Chip::Plain),
                ("FSR FG 3.1".to_owned(), Chip::Fg)
            ]
        );
        assert_eq!(text(None, &f3), "FSR FG 3.1");
        assert_eq!(
            text(Some(&Up::Fsr(Some([4, 1, 2, 0]))), &f4),
            "FSR 4 | FSR FG 4"
        );
        assert_eq!(text(Some(&Up::Fsr(None)), &off), "FSR 4");
        // AMD's DLL fell back to an FSR 3.1 provider: what ran.
        assert_eq!(text(Some(&Up::Fsr(Some([3, 1, 6, 0]))), &off), "FSR 3.1");
        // The title's own upscale: no upscaler badge, only frame generation's.
        assert_eq!(text(Some(&Up::GameFsr), &f3), "FSR FG 3.1");
        assert!(badges(Some(&Up::GameFsr), &off, Lang::En).is_empty());
        assert!(badges(Some(&Up::Own), &off, Lang::En).is_empty());
        assert_eq!(text(Some(&Up::GameFsr), &two), "DLSS FG 2x");
        assert_eq!(text(Some(&Up::Simple), &off), "Simple");
        // Another upscaler and another generator, by their names.
        let mvfg = Fg {
            running: FgRun::Other("MVFG", 2),
            off_reason: None,
        };
        assert_eq!(
            badges(Some(&Up::Other("DittoSR")), &mvfg, Lang::En),
            [
                ("DittoSR".to_owned(), Chip::Plain),
                ("MVFG FG 2x".to_owned(), Chip::Fg)
            ]
        );
        assert_eq!(text(Some(&Up::Own), &mvfg), "MVFG FG 2x");
        assert_eq!(
            badges(Some(&Up::Simple), &off, Lang::Fr)[0].0,
            tr_in(Lang::Fr, "Simple")
        );
        assert_eq!(
            text(
                Some(&Up::Simple),
                &Fg {
                    running: FgRun::Fsr(Tech {
                        family: "FSR",
                        version: None
                    }),
                    off_reason: None
                }
            ),
            "Simple | FSR FG"
        );
        // Smooth Motion, the driver's.
        let smooth = Fg {
            running: FgRun::Smooth,
            off_reason: None,
        };
        assert_eq!(
            badges(Some(&up), &smooth, Lang::En),
            [
                ("DLSS 4".to_owned(), Chip::Plain),
                ("Smooth Motion".to_owned(), Chip::Fg)
            ]
        );
        // The panel's long names.
        assert_eq!(Up::Simple.name(false, Lang::En), "Simple resize");
        assert_eq!(Up::GameFsr.name(false, Lang::En), "FSR 3.1 (game's own)");
        assert_eq!(Up::Own.name(false, Lang::En), "Game's own");
        // Asked for and not running.
        let rt = Fg {
            running: FgRun::Off,
            off_reason: Some("RT".into()),
        };
        assert_eq!(
            badges(Some(&up), &rt, Lang::En),
            [
                ("DLSS 4".to_owned(), Chip::Plain),
                ("FG off: RT".to_owned(), Chip::Warn)
            ]
        );
        for t in [
            "Simple",
            "Simple resize",
            "Game's own",
            "FSR 3.1 (game's own)",
        ] {
            assert!(crate::i18n::known(t), "{t}");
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
        // As high as the fps pill; its corners see-through, its middle red.
        assert_eq!(c.h, 30);
        assert_eq!(c.at(0, 0)[3], 0);
        assert!(c.at(c.w / 2, 2)[3] > 200);
        assert_eq!(paint_diag_banner(Lang::Fr, 2160, &mut fonts).h, 60);
    }

    #[test]
    fn russian_letters_are_made_before_the_overlays_are_painted() {
        let pill = PillData {
            fps: 32.0,
            per: 2,
            badges: Vec::new(),
            shaders_left: 3,
            lang: Lang::Ru,
        };
        let panel = PanelData {
            lang: Lang::Ru,
            ..Default::default()
        };
        type Paint<'a> = &'a dyn Fn(&mut Type);
        let painters: [Paint; 3] = [
            &|f| drop(paint_pill(&pill, 1080, f)),
            &|f| drop(paint_panel(&panel, 1080, f)),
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
    fn the_rate_shows_frames_shown_then_rendered() {
        assert_eq!(
            fps_text(32.0, 2, Lang::En),
            ("64".to_owned(), Some("\u{b7} 32 real".to_owned()))
        );
        assert_eq!(fps_text(32.4, 1, Lang::En), ("32".to_owned(), None));
        assert_eq!(
            fps_text(32.0, 2, Lang::Fr).1.as_deref(),
            Some("\u{b7} 32 r\u{e9}elles")
        );
        let rt = Fg {
            running: FgRun::Off,
            off_reason: Some("not started".into()),
        };
        assert_eq!(badges(None, &rt, Lang::De)[0].0, "FG aus: nicht gestartet");
    }

    #[test]
    fn the_pill_is_small_and_grows_with_its_badges() {
        let mut fonts = Type::new(Box::new(Dots));
        let plain = PillData {
            fps: 32.0,
            per: 1,
            badges: Vec::new(),
            shaders_left: 0,
            lang: Lang::En,
        };
        let a = paint_pill(&plain, 1080, &mut fonts);
        let with = PillData {
            badges: vec![("DLSS 4 \u{b7} FG 2x".into(), Chip::Fg)],
            per: 2,
            ..plain.clone()
        };
        let b = paint_pill(&with, 1080, &mut fonts);
        assert!(a.w < 200 && a.h == 30, "{}x{}", a.w, a.h);
        assert!(b.w > a.w);
        // At 720 lines it is two thirds as high.
        assert_eq!(paint_pill(&plain, 720, &mut fonts).h, 20);
    }

    #[test]
    fn graph_points_span_the_box_and_keep_the_range() {
        let p = graph_points(
            &[0.0, 5.0, 10.0],
            Some((0.0, 10.0)),
            (10.0, 110.0),
            (0.0, 20.0),
        );
        assert_eq!(p, [(10.0, 20.0), (60.0, 10.0), (110.0, 0.0)]);
        // A flat line stands in the middle.
        let flat = graph_points(&[3.0, 3.0], None, (0.0, 10.0), (0.0, 20.0));
        assert!((flat[0].1 - 10.0).abs() < 0.01);
        assert!(graph_points(&[], None, (0.0, 1.0), (0.0, 1.0)).is_empty());
    }

    #[test]
    fn the_panel_is_as_high_as_its_layout_says() {
        let mut fonts = Type::new(Box::new(Dots));
        let data = PanelData {
            title: "Mandy".into(),
            build: "F3 \u{b7} main 30c6830".into(),
            tiles: vec![Tile {
                value: "32.4".into(),
                unit: "fps".into(),
                label: "30.8 ms".into(),
                colour: colour::OK,
            }],
            sections: vec![Section {
                title: "Memory".into(),
                lines: vec![
                    Line::Row("VRAM".into(), vec![("1 / 2 GB".into(), colour::TEXT)]),
                    Line::Bar(0.5, colour::OK),
                ],
            }],
            graphs: vec![Graph {
                label: "FPS".into(),
                values: vec![1.0, 2.0],
                colour: colour::OK,
                range: None,
            }],
            hardware: vec!["A card".into()],
            details: vec![("SUBMIT BUSY".into(), "1.0".into()); 3],
            lang: Lang::En,
        };
        let c = paint_panel(&data, 1080, &mut fonts);
        assert_eq!(c.h, panel_height(&data, PANEL_SIZE) as i32);
        assert_eq!(
            c.w,
            (panel::WIDTH * PANEL_SIZE).round() as i32,
            "a fifth smaller than the overlays' scale"
        );
        // Too tall for a short picture: smaller, between the margins.
        let small = panel_scale(&data, 200);
        assert!(
            small < scale(200)
                && panel_height(&data, 1.0) * small
                    <= 200.0 - 2.0 * panel::MARGIN * scale(200) + 1.0
        );
        // Rounded: the corner is clear, the ground under the bar is painted.
        assert_eq!(c.at(0, 0)[3], 0);
        assert!(c.at(c.w / 2, c.h / 2)[3] >= colour::GROUND[3]);
        let l = layers(c, 1.0);
        assert_eq!(l.pixels.len(), (l.width * l.height * 8) as usize);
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
        // The floor holds for the shown height: a 270-line buffer on a 1080-line screen is not held at 0.5.
        assert!(close(scale_shown(270, Some(1080)), 0.25));
        // Unknown: as before.
        for h in [200, 720, 1080, 1440, 2160] {
            assert_eq!(scale_shown(h, None), (h as f32 / 1080.0).max(0.5));
        }
    }
}
