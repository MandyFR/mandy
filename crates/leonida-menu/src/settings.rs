//! Leonida: the F1 settings menu (`leonida-gpu`, `host/menu.rs`) in the
//! launcher's look ([`crate::style`]): the pages as tabs across the top
//! (Q and E, Tab, LB and RB, or a click turn them), the page's settings as
//! cards under small group headings with every choice shown as a segmented
//! control (or `‹ value ›` when the choices do not fit), each marked Live or
//! Restart, a panel on the right that tells what the picked setting does,
//! its choices and how it stands this run, and a bar along the bottom with
//! the keys (or the pad's buttons, whichever was used last) and the save
//! actions. Plain data in, pixels and where each part was drawn
//! ([`Layout`], for the mouse: [`hit`]) out: what the settings are and what
//! the keys do is `host/menu.rs`'s.

use crate::font::{Atlas, Face};
use crate::i18n::{Lang, tr_in};
use crate::style::{Canvas, Rect, Type, baseline, fit, mix, wrap, wrap_at_most};

/// Leonida: the F1 menu's colours, from the launcher's design tokens (`launcher/src/styles/tokens.css`): graphite
/// neutrals, the cream of its segmented controls and one accent, its pink. The F3 panel keeps [`crate::style::colour`].
pub mod ink {
    use crate::style::Rgba;
    /// The panel's ground (`--surface-menu`), at the menu's default opacity.
    pub const GROUND: Rgba = [0x12, 0x0f, 0x15, 242];
    /// The band of the brand and the tabs, and the tracks of the controls.
    pub const RAIL: Rgba = [0x0c, 0x0a, 0x0e, 255];
    /// A group's card, and a row lit by the mouse or picked (white at 4 and 9 % over the ground).
    pub const SURFACE: Rgba = [0x1b, 0x18, 0x1e, 255];
    pub const SURFACE_2: Rgba = [0x26, 0x23, 0x29, 255];
    /// Lines (`--line`, white at 10 %).
    pub const HAIRLINE: Rgba = [0x2a, 0x27, 0x2d, 255];
    /// Text (`--fg`), quieter text (`--mute`, 70 %) and the quietest (`--sub`, 46 %).
    pub const TEXT: Rgba = [0xfb, 0xf8, 0xf4, 255];
    pub const MUTED: Rgba = [0xb5, 0xb2, 0xb1, 255];
    pub const SUB: Rgba = [0x7d, 0x7b, 0x7c, 255];
    /// The one accent (`--pink`): the picked row's edge, a value that is not the default, the main button.
    pub const PINK: Rgba = [0xf9, 0x48, 0x8c, 255];
    pub const PRIMARY: Rgba = PINK;
    /// The chosen value of a segmented control (`--cream`) and the dark text on it and on the pink (`--ink`).
    pub const CREAM: Rgba = [0xf1, 0xec, 0xe6, 255];
    pub const INK: Rgba = [0x17, 0x13, 0x1a, 255];
    /// Focus rings (`--focus-ring`, white at 50 %).
    pub const FOCUS: Rgba = [0x88, 0x86, 0x87, 255];
    pub const OK: Rgba = [0x9f, 0xe0, 0xb5, 255];
    pub const WARN: Rgba = [0xff, 0xa7, 0x7a, 255];
    pub const BAD: Rgba = [0xff, 0x8e, 0x8e, 255];
    /// Keycaps: the top and bottom of their face, and their edge.
    pub const KEY_TOP: Rgba = [0x2b, 0x28, 0x2f, 255];
    pub const KEY_BOTTOM: Rgba = [0x22, 0x1f, 0x25, 255];
    pub const KEY_EDGE: Rgba = [0x3d, 0x39, 0x42, 255];

    /// `c` with alpha `a`.
    pub const fn with_alpha(c: Rgba, a: u8) -> Rgba {
        [c[0], c[1], c[2], a]
    }
}

/// When a change applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// At once.
    Live,
    /// At the next start.
    Restart,
    /// Nothing to change (a line that only tells).
    Info,
}

/// Leonida: how much a setting costs in frames a second, shown as a badge under its Live / Restart mark and as a
/// line of the detail panel (only on the rows where it means something; `host/menu.rs` picks it per row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impact {
    Low,
    Medium,
    High,
}

impl Impact {
    /// Its words, in English (the painter and the menu translate them).
    pub fn text(self) -> &'static str {
        match self {
            Impact::Low => "fps impact: low",
            Impact::Medium => "fps impact: medium",
            Impact::High => "fps impact: high",
        }
    }

    /// Its ink: the costly ones stand out.
    pub fn ink(self) -> crate::style::Rgba {
        match self {
            Impact::Low => ink::MUTED,
            Impact::Medium => ink::TEXT,
            Impact::High => ink::WARN,
        }
    }
}

/// A setting's card.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub label: String,
    pub help: String,
    /// The choices' names.
    pub values: Vec<String>,
    /// The choice made, or `None` for a value that is none of them (`shown` says it).
    pub chosen: Option<usize>,
    pub shown: String,
    pub mark: Mark,
    /// Changed since the start (or the last save).
    pub changed: bool,
    /// The choices this card cannot run (as long as `values`; empty: all can): drawn dimmed, stepped over by the
    /// arrows and not taken by a click (`host/menu.rs`). A value chosen earlier that is one of them stays chosen.
    pub disabled: Vec<bool>,
    /// Leonida: what it costs in frames a second (none: not shown).
    pub impact: Option<Impact>,
    /// Leonida: the choice that is the row's default, marked with a small dot (none: not marked).
    pub default: Option<usize>,
}

impl Setting {
    /// Whether choice `i` cannot be taken on this card.
    pub fn is_disabled(&self, i: usize) -> bool {
        self.disabled.get(i).copied().unwrap_or(false)
    }
}

/// The ink of a choice the card cannot run, and of the hints' quieter words.
const DIM: crate::style::Rgba = ink::with_alpha(ink::MUTED, 150);

/// A line of a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A small heading over the cards after it.
    Group(String),
    Setting(Setting),
}

/// What was used last, for the hints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Keyboard,
    Pad,
}

/// A button's look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one violet action.
    Primary,
    Ghost,
    /// Attention (reset).
    Warn,
}

/// How a status line of the detail panel is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Applies now.
    Ok,
    /// Waits, or is not used.
    Warn,
    /// Only tells.
    Info,
}

/// The panel on the right: what the picked setting is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub title: String,
    /// One or two plain sentences on what it does.
    pub text: String,
    pub choices: Vec<String>,
    pub chosen: Option<usize>,
    /// The choices the card cannot run (as [`Setting::disabled`]), drawn dimmed.
    pub disabled: Vec<bool>,
    /// Leonida: the default choice, marked with a small dot (as [`Setting::default`]).
    pub default: Option<usize>,
    /// How it stands this run (waits for a restart, set elsewhere, what runs now).
    pub status: Vec<(String, Tone)>,
}

/// A part of the menu under the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Tab(usize),
    /// An entry of the page (a setting's card).
    Entry(usize),
    Button(usize),
    /// Leonida: the detail panel's "back to default" button.
    Reset,
}

/// Leonida: what the game runs at right now, for the card at the top of the detail panel (the numbers F3 reads).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Live {
    /// Frames a second over the last second; none before the first second.
    pub fps: Option<f32>,
    /// The card's memory in use and the budget the system gives the game, in MB; none where it cannot be asked.
    pub vram: Option<(u64, u64)>,
}

/// The menu as it is to be painted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuView {
    pub pages: Vec<String>,
    pub page: usize,
    pub lead: String,
    /// A note after the lead (saved, could not save), and whether it is good news.
    pub note: Option<(String, bool)>,
    pub entries: Vec<Entry>,
    /// The entry picked, if it is a setting (else a button is).
    pub selected: Option<usize>,
    pub buttons: Vec<(String, ButtonKind)>,
    pub button: Option<usize>,
    pub device: Device,
    /// The language of the menu's own words (the view's texts come translated).
    pub lang: Lang,
    /// The panel on the right (none: the page's lead stands there).
    pub detail: Option<Detail>,
    /// What the mouse is over.
    pub hover: Option<Spot>,
    /// The first entry shown, when the wheel moved the list (else the list follows the picked one).
    pub first: Option<usize>,
    /// Leonida: the strip under the lead, on every page: what the values chosen come to (render and output size,
    /// upscaler, frame generation, estimated video memory), each part in its tone (Info: plain text).
    pub summary: Vec<(String, Tone)>,
    /// Leonida: what saving would do, over the buttons ("3 changes, 2 at the next start"), and whether some wait for
    /// the next start (then in the Warn colour).
    pub pending: Option<(String, bool)>,
    /// Leonida: the host's own keys for a value's default and for the page's reset ([`ResetKeys`]); `None`: the
    /// crate's (R recommended, D default; the pad's X and Y).
    pub reset_keys: Option<ResetKeys>,
    /// Leonida: the numbers of the card "Right now" over the detail panel (none: no such card).
    pub live: Option<Live>,
    /// Leonida: how solid the panel's ground is, in percent (none: [`OPACITY_DEFAULT`]).
    pub opacity: Option<u8>,
}

/// Leonida: the panel's ground so far, 242 of 255.
pub const OPACITY_DEFAULT: u8 = 95;

/// Leonida: a host's keys that set values back, each a key's (or pad button's) name and what it does, translated.
#[derive(Clone, Debug, PartialEq)]
pub struct ResetKeys {
    /// The row's value back to its default (also named by the detail's legend of the default's dot).
    pub default: (String, String),
    /// Every value of the page back to its default.
    pub page: (String, String),
}

/// Where the bar along the bottom put its parts: the hints' end and the
/// buttons' left edge (for the tests: they must not meet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footer {
    pub hints_end: f32,
    pub buttons_left: f32,
    /// Whether the key that closes the menu is among the hints.
    pub close_shown: bool,
}

/// Where the parts of a painted menu stand, in its pixels: what a click or the mouse is over ([`hit`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The menu's size.
    pub size: (u32, u32),
    /// Each page's tab.
    pub tabs: Vec<Rect>,
    /// The cards shown: their entry and box.
    pub cards: Vec<(usize, Rect)>,
    /// The choices of a segmented control: entry, choice, box.
    pub choices: Vec<(usize, usize, Rect)>,
    /// The arrows of a `‹ value ›`: entry, step (-1, +1), box.
    pub steps: Vec<(usize, isize, Rect)>,
    /// The buttons along the bottom, in the view's order.
    pub buttons: Vec<Rect>,
    /// The list of cards, the first entry shown and the one after the last.
    pub list: Option<Rect>,
    pub first: usize,
    pub last: usize,
    /// Leonida: the detail panel's "back to default" button, where it is drawn.
    pub reset: Option<Rect>,
}

/// What a point of the menu is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    /// A choice of a segmented control.
    Choice {
        entry: usize,
        value: usize,
    },
    /// An arrow of a `‹ value ›`.
    Step {
        entry: usize,
        step: isize,
    },
    /// A card elsewhere than its controls.
    Entry(usize),
    Button(usize),
    /// Leonida: the detail panel's "back to default" button.
    Reset,
}

fn inside(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1
}

/// What the point (`x`, `y`) of the menu laid out as `layout` is on.
pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    if let Some(i) = layout.tabs.iter().position(|r| inside(r, x, y)) {
        return Some(Hit::Tab(i));
    }
    if let Some(i) = layout.buttons.iter().position(|r| inside(r, x, y)) {
        return Some(Hit::Button(i));
    }
    if layout.reset.is_some_and(|r| inside(&r, x, y)) {
        return Some(Hit::Reset);
    }
    if let Some(&(entry, value, _)) = layout.choices.iter().find(|(_, _, r)| inside(r, x, y)) {
        return Some(Hit::Choice { entry, value });
    }
    if let Some(&(entry, step, _)) = layout.steps.iter().find(|(_, _, r)| inside(r, x, y)) {
        return Some(Hit::Step { entry, step });
    }
    layout
        .cards
        .iter()
        .find(|(_, r)| inside(r, x, y))
        .map(|&(entry, _)| Hit::Entry(entry))
}

/// What the mouse at (`x`, `y`) lights: a tab, a card or a button.
pub fn spot(layout: &Layout, x: f32, y: f32) -> Option<Spot> {
    match hit(layout, x, y)? {
        Hit::Tab(i) => Some(Spot::Tab(i)),
        Hit::Button(i) => Some(Spot::Button(i)),
        Hit::Reset => Some(Spot::Reset),
        Hit::Choice { entry, .. } | Hit::Step { entry, .. } | Hit::Entry(entry) => {
            Some(Spot::Entry(entry))
        }
    }
}

/// Sizes at a 1000-line picture (the menu is scaled with the picture's height).
pub mod size {
    pub const WIDTH: f32 = 1120.0;
    pub const HEIGHT: f32 = 790.0;
    pub const RADIUS: f32 = 16.0;
    pub const BRAND_ROW: f32 = 48.0;
    /// The tab strip: as high as a page of the old rail, its text as the rail's.
    pub const TAB: f32 = 36.0;
    pub const TAB_PX: f32 = 14.0;
    pub const TAB_PAD: f32 = 12.0;
    pub const HEADER: f32 = 92.0;
    pub const DETAIL: f32 = 300.0;
    pub const FOOTER: f32 = 56.0;
    pub const MAIN_PAD_X: f32 = 28.0;
    pub const MAIN_PAD_TOP: f32 = 18.0;
    pub const TITLE_PX: f32 = 22.0;
    pub const LEAD_PX: f32 = 13.0;
    pub const GROUP_PX: f32 = 13.0;
    /// A group's heading, with the room before it (its rows share one card).
    pub const GROUP: f32 = 34.0;
    pub const LABEL_PX: f32 = 14.0;
    pub const HELP_PX: f32 = 12.0;
    pub const ROW_PAD_Y: f32 = 11.0;
    pub const ROW_PAD_X: f32 = 16.0;
    /// The rows of a group touch, a line between them.
    pub const ROW_GAP: f32 = 0.0;
    pub const ROW_RADIUS: f32 = 10.0;
    pub const SEG_PX: f32 = 12.5;
    pub const SEG_HEIGHT: f32 = 28.0;
    pub const SEG_PAD: f32 = 10.0;
    pub const MARK: f32 = 58.0;
    pub const KEY: f32 = 24.0;
    pub const HINT_PX: f32 = 12.5;
    pub const BUTTON_PX: f32 = 13.0;
    pub const BUTTON: f32 = 30.0;
    /// Leonida: the summary strip under the lead ([`super::MenuView::summary`]).
    pub const STRIP: f32 = 28.0;
    pub const STRIP_PX: f32 = 12.5;
    /// Leonida: the line over the buttons ([`super::MenuView::pending`]).
    pub const PENDING: f32 = 20.0;
    /// Leonida: the card "Right now" over the detail panel ([`super::MenuView::live`]).
    pub const LIVE: f32 = 96.0;
    pub const LIVE_PX: f32 = 22.0;
    /// Leonida: the width of the dot column before a row's label (the pink dot of a value that is not the default).
    pub const DOT_COL: f32 = 12.0;
}

/// The scale for a picture `height` lines high.
pub fn scale(height: u32) -> f32 {
    (height.max(1) as f32 / 1000.0).clamp(0.5, 2.5)
}

/// The most of the picture the menu takes: it is a window over the game, never the whole screen.
pub const MOST_WIDE: f32 = 0.70;
pub const MOST_HIGH: f32 = 0.75;

/// The scale for a picture of `width` by `height`: by its height, and smaller when the menu would take more than
/// [`MOST_WIDE`] of its width or [`MOST_HIGH`] of its height.
pub fn scale_for(width: u32, height: u32) -> f32 {
    scale_for_shown(width, height, None)
}

/// Leonida: [`scale_for`] for a picture of `width` by `height` shown at `shown` on screen (physical pixels; `None`:
/// unknown, [`scale_for`]): the menu takes the room on screen [`scale`] gives the shown height, in the picture's pixels
/// ([`crate::shown::scale_on`]), so a 1920x1080 buffer on a 3840x2160 screen and a 3840x2160 one in a 1920x1080 window
/// show it alike. The [`MOST_WIDE`] and [`MOST_HIGH`] shares are of the shown size: the same shares of the picture,
/// which is stretched over it whole.
pub fn scale_for_shown(width: u32, height: u32, shown: Option<(u32, u32)>) -> f32 {
    let by_width = width.max(1) as f32 * MOST_WIDE / size::WIDTH;
    let by_height = height.max(1) as f32 * MOST_HIGH / size::HEIGHT;
    crate::shown::scale_on(height, shown.map(|s| s.1), scale)
        .min(by_width)
        .min(by_height)
}

/// Where the menu stands on a picture of that size: in the middle.
pub fn origin(width: u32, height: u32, menu: (u32, u32)) -> (i32, i32) {
    (
        ((width as i32 - menu.0 as i32) / 2).max(0),
        ((height as i32 - menu.1 as i32) / 2).max(0),
    )
}

/// Whether choices `widths` wide (each with its padding) fit a segmented
/// control at most `room` wide: six at most.
pub fn segmented_fits(widths: &[f32], gap: f32, room: f32) -> bool {
    !widths.is_empty()
        && widths.len() <= 6
        && widths.iter().sum::<f32>() + gap * (widths.len() as f32 + 1.0) <= room
}

/// The entries shown from `first`: the one after the last that fits `room`.
fn fits_from(heights: &[f32], first: usize, room: f32) -> usize {
    let mut used = 0.0;
    let mut end = first;
    while end < heights.len() && used + heights[end] <= room {
        used += heights[end];
        end += 1;
    }
    end
}

/// The first of `heights` (each with its gap) to show so that `selected`
/// is in a window `room` high, and the one after the last shown.
pub fn window(heights: &[f32], selected: Option<usize>, room: f32) -> (usize, usize) {
    let Some(sel) = selected.filter(|&s| s < heights.len()) else {
        return (0, fits_from(heights, 0, room));
    };
    // From the top while the picked one shows; else the first that shows it at the bottom, and a heading before it.
    if fits_from(heights, 0, room) > sel {
        return (0, fits_from(heights, 0, room));
    }
    let mut first = sel;
    let mut used = heights[sel];
    while first > 0 && used + heights[first - 1] <= room {
        first -= 1;
        used += heights[first];
    }
    (first, fits_from(heights, first, room))
}

/// The window from `first` (the wheel's), no further down than where the last entry still ends the window.
pub fn window_from(heights: &[f32], first: usize, room: f32) -> (usize, usize) {
    let mut lowest = heights.len();
    let mut used = 0.0;
    while lowest > 0 && used + heights[lowest - 1] <= room {
        lowest -= 1;
        used += heights[lowest];
    }
    let first = first.min(lowest);
    (first, fits_from(heights, first, room))
}

/// The atlases the menu is painted with.
struct Fonts<'a> {
    brand: &'a Atlas,
    title: &'a Atlas,
    lead: &'a Atlas,
    group: &'a Atlas,
    label: &'a Atlas,
    help: &'a Atlas,
    seg: &'a Atlas,
    seg_on: &'a Atlas,
    tab: &'a Atlas,
    tab_on: &'a Atlas,
    live: &'a Atlas,
    key: &'a Atlas,
    hint: &'a Atlas,
    button: &'a Atlas,
    strip: &'a Atlas,
    lang: Lang,
    /// The width of the Live / Restart column, by the longer of the two.
    mark: f32,
}

impl Fonts<'_> {
    fn tr<'s>(&self, english: &'s str) -> &'s str {
        tr_in(self.lang, english)
    }
}

/// The height of an entry (with the gap after it) for a list `width` wide.
fn entry_height(entry: &Entry, f: &Fonts, s: f32, width: f32) -> f32 {
    use size::*;
    match entry {
        Entry::Group(_) => GROUP * s,
        Entry::Setting(setting) => {
            let text_w = width * 0.5;
            let lines = if setting.help.is_empty() {
                0
            } else {
                wrap(f.help, &setting.help, text_w).len().min(2)
            };
            let text = ROW_PAD_Y * 2.0 * s
                + f.label.height() as f32
                + lines as f32 * f.help.height() as f32 * 0.95;
            text.max((SEG_HEIGHT + ROW_PAD_Y * 2.0) * s).round() + ROW_GAP * s
        }
    }
}

/// A raised key with `text` on it, from `x` in a band from `top`; where it ends.
fn keycap(c: &mut Canvas, f: &Fonts, s: f32, x: f32, top: f32, text: &str) -> f32 {
    let h = size::KEY * s;
    let w = (f.key.measure(text) as f32 + 12.0 * s).max(h);
    let b = Rect::new(x, top, w, h);
    let r = 6.0 * s;
    c.shape(b, r, (b.y0, b.y1), |_| ink::KEY_EDGE);
    // The face, with a thicker edge below.
    let face = Rect {
        x0: b.x0 + 1.0,
        y0: b.y0 + 1.0,
        x1: b.x1 - 1.0,
        y1: b.y1 - (3.0 * s).round().max(2.0),
    };
    let (t, bt) = (face.y0, face.h().max(1.0));
    for y in face.y0 as i32..face.y1 as i32 {
        let ink = mix(ink::KEY_TOP, ink::KEY_BOTTOM, (y as f32 - t) / bt);
        c.shape(face, r - 1.0, (y as f32, y as f32 + 1.0), |_| ink);
    }
    c.text(
        f.key,
        x + (w - f.key.measure(text) as f32) / 2.0,
        baseline(f.key, face.y0, face.h()),
        text,
        ink::TEXT,
    );
    x + w
}

/// A keycap's width.
fn keycap_width(f: &Fonts, s: f32, text: &str) -> f32 {
    (f.key.measure(text) as f32 + 12.0 * s).max(size::KEY * s)
}

/// A round pad button (A, B) or a pill (LB, RB) with `text`; where it ends.
fn pad_button(c: &mut Canvas, f: &Fonts, s: f32, x: f32, top: f32, text: &str) -> f32 {
    let h = size::KEY * s;
    let w = pad_button_width(f, s, text);
    let b = Rect::new(x, top, w, h);
    c.round_rect(b, h / 2.0, ink::SURFACE_2);
    c.outline(b, h / 2.0, 1.0, ink::KEY_EDGE);
    c.text(
        f.key,
        x + (w - f.key.measure(text) as f32) / 2.0,
        baseline(f.key, top, h),
        text,
        ink::TEXT,
    );
    x + w
}

fn pad_button_width(f: &Fonts, s: f32, text: &str) -> f32 {
    let h = size::KEY * s;
    if text.len() == 1 {
        h
    } else {
        f.key.measure(text) as f32 + 16.0 * s
    }
}

/// The pad's d-pad: a cross on a round key, its right arm lit when `right`; where it ends.
fn dpad(c: &mut Canvas, s: f32, x: f32, top: f32, right: bool) -> f32 {
    let h = size::KEY * s;
    let b = Rect::new(x, top, h, h);
    c.round_rect(b, 6.0 * s, ink::SURFACE_2);
    c.outline(b, 6.0 * s, 1.0, ink::KEY_EDGE);
    let (cx, cy) = (x + h / 2.0, top + h / 2.0);
    let (arm, half) = (h * 0.32, (h * 0.11).max(1.0));
    c.round_rect(
        Rect {
            x0: cx - arm,
            y0: cy - half,
            x1: cx + arm,
            y1: cy + half,
        },
        half,
        ink::TEXT,
    );
    c.round_rect(
        Rect {
            x0: cx - half,
            y0: cy - arm,
            x1: cx + half,
            y1: cy + arm,
        },
        half,
        ink::TEXT,
    );
    if right {
        c.round_rect(
            Rect {
                x0: cx + half,
                y0: cy - half,
                x1: cx + arm,
                y1: cy + half,
            },
            half,
            ink::FOCUS,
        );
    }
    x + h
}

/// A part of the bar of hints.
enum Hint<'a> {
    Key(&'a str),
    Pad(&'a str),
    Dpad(bool),
    Label(&'a str),
    Dim(&'a str),
}

/// The width of a hint's part.
fn hint_width(f: &Fonts, s: f32, part: &Hint) -> f32 {
    let h = size::KEY * s;
    match part {
        Hint::Key(t) => keycap_width(f, s, t) + 4.0 * s,
        Hint::Pad(t) => pad_button_width(f, s, t) + 4.0 * s,
        Hint::Dpad(_) => h + 4.0 * s,
        Hint::Label(t) => f.hint.measure(t) as f32 + 1.0 * s + 14.0 * s,
        Hint::Dim(t) => f.hint.measure(t) as f32 + 3.0 * s,
    }
}

/// The bar of hints: keys or pad buttons, each with what it does, as many
/// groups as fit before `limit` (the buttons' left edge); where it ends.
#[allow(clippy::too_many_arguments)]
fn hints(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    mut x: f32,
    top: f32,
    h: f32,
    device: Device,
    keys: Option<&ResetKeys>,
    limit: f32,
) -> (f32, bool) {
    let key_top = top + (h - size::KEY * s) / 2.0;
    let base = baseline(f.hint, top, h);
    let groups: Vec<Vec<Hint>> = match device {
        Device::Keyboard => vec![
            vec![
                Hint::Key("\u{2191}"),
                Hint::Key("\u{2193}"),
                Hint::Label(f.tr("Choose")),
            ],
            vec![
                Hint::Key("\u{2190}"),
                Hint::Key("\u{2192}"),
                Hint::Label(f.tr("Change")),
            ],
            vec![Hint::Key("Tab"), Hint::Label(f.tr("Page"))],
            vec![Hint::Key("Enter"), Hint::Label(f.tr("Confirm"))],
            vec![Hint::Key("Esc"), Hint::Label(f.tr("Close"))],
            match keys {
                Some(k) => vec![Hint::Key(&k.default.0), Hint::Label(&k.default.1)],
                None => vec![Hint::Key("R"), Hint::Label(f.tr("Recommended"))],
            },
            match keys {
                Some(k) => vec![Hint::Key(&k.page.0), Hint::Label(&k.page.1)],
                None => vec![Hint::Key("D"), Hint::Label(f.tr("Default"))],
            },
        ],
        Device::Pad => vec![
            vec![Hint::Dpad(false), Hint::Label(f.tr("Choose \u{b7} change"))],
            vec![Hint::Pad("LB"), Hint::Pad("RB"), Hint::Label(f.tr("Page"))],
            vec![Hint::Pad("A"), Hint::Label(f.tr("Confirm"))],
            vec![Hint::Pad("B"), Hint::Label(f.tr("Close"))],
            // The combinations that open and close it, exactly: View + Menu, LB + RB + View. The bar names the
            // pad's buttons as an Xbox pad does (LB, RB, A, B above), so these too. None uses RB with the d-pad:
            // players reported it switches the character in game.
            vec![
                Hint::Pad("View"),
                Hint::Dim("+"),
                Hint::Pad("Menu"),
                Hint::Dim("/"),
                Hint::Pad("LB"),
                Hint::Dim("+"),
                Hint::Pad("RB"),
                Hint::Dim("+"),
                Hint::Pad("View"),
                Hint::Dim(f.tr("opens")),
            ],
            match keys {
                Some(k) => vec![Hint::Pad(&k.default.0), Hint::Label(&k.default.1)],
                None => vec![Hint::Pad("X"), Hint::Label(f.tr("Recommended"))],
            },
            match keys {
                Some(k) => vec![Hint::Pad(&k.page.0), Hint::Label(&k.page.1)],
                None => vec![Hint::Pad("Y"), Hint::Label(f.tr("Default"))],
            },
        ],
    };
    let dim = DIM;
    // Short of room, the groups are kept by how much they are needed (move, page, close, change, confirm, the
    // opening combination) and shown in their order. The page key comes second: players did not find how to reach
    // the other pages when it was the first to go (OreoFR, 2026-12-05). The key that closes the menu stays third. The
    // keys that set values back come last, each on its own (Leonida: the row's default, then the page's reset).
    let need: [usize; 7] = match device {
        Device::Keyboard => [0, 2, 4, 1, 3, 5, 6],
        Device::Pad => [0, 1, 3, 2, 4, 5, 6],
    };
    let widths: Vec<f32> = groups
        .iter()
        .map(|g| g.iter().map(|p| hint_width(f, s, p)).sum())
        .collect();
    let mut kept = [false; 7];
    let mut used = x;
    for i in need {
        if i < widths.len() && used + widths[i] <= limit {
            kept[i] = true;
            used += widths[i];
        }
    }
    for (i, group) in groups.into_iter().enumerate() {
        if !kept[i] {
            continue;
        }
        for part in &group {
            let end = x + hint_width(f, s, part);
            match part {
                Hint::Key(t) => {
                    keycap(c, f, s, x, key_top, t);
                }
                Hint::Pad(t) => {
                    pad_button(c, f, s, x, key_top, t);
                }
                Hint::Dpad(right) => {
                    dpad(c, s, x, key_top, *right);
                }
                Hint::Label(t) => {
                    c.text(f.hint, x + 1.0 * s, base, t, ink::MUTED);
                }
                Hint::Dim(t) => {
                    c.text(f.hint, x, base, t, dim);
                }
            }
            x = end;
        }
    }
    let close = if device == Device::Keyboard {
        kept[4]
    } else {
        kept[3]
    };
    (x, close)
}

/// A button; `focused` gets the violet ring, `hovered` the violet edge. Its box.
#[allow(clippy::too_many_arguments)]
fn button(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    right: f32,
    top: f32,
    text: &str,
    kind: ButtonKind,
    focused: bool,
    hovered: bool,
) -> Rect {
    let h = size::BUTTON * s;
    let w = f.button.measure(text) as f32 + 24.0 * s;
    let b = Rect::new(right - w, top, w, h);
    let r = 8.0 * s;
    let (ground, edge, ink) = match kind {
        ButtonKind::Primary => (Some(ink::PRIMARY), None, ink::INK),
        ButtonKind::Ghost => (None, Some(ink::HAIRLINE), ink::MUTED),
        ButtonKind::Warn => (None, Some(ink::WARN), ink::WARN),
    };
    if let Some(g) = ground {
        c.round_rect(b, r, g);
    }
    if focused {
        c.outline(
            b.inset(-3.0 * s),
            r + 3.0 * s,
            (2.0 * s).max(1.5),
            ink::FOCUS,
        );
    }
    if let Some(e) = edge {
        c.outline(
            b,
            r,
            1.0,
            if focused || hovered {
                ink::FOCUS
            } else {
                e
            },
        );
    } else if hovered && !focused {
        c.outline(b, r, 1.0, ink::FOCUS);
    }
    let ink = if (focused || hovered) && kind == ButtonKind::Ghost {
        ink::TEXT
    } else {
        ink
    };
    c.text(
        f.button,
        b.x0 + 12.0 * s,
        baseline(f.button, top, h),
        text,
        ink,
    );
    b
}

/// Paints the menu for a picture `height` lines high.
pub fn paint(view: &MenuView, height: u32, fonts: &mut Type) -> Canvas {
    paint_laid_out(view, height, fonts).0
}

/// [`paint`], and where the bar along the bottom put its parts.
pub fn paint_laid_out(view: &MenuView, height: u32, fonts: &mut Type) -> (Canvas, Footer) {
    let (c, footer, _) = paint_scaled(view, scale(height), fonts);
    (c, footer)
}

/// The menu painted at scale `s` ([`scale_for`]), where the bar along the bottom put its parts and where every
/// part stands ([`Layout`]).
pub fn paint_scaled(view: &MenuView, s: f32, fonts: &mut Type) -> (Canvas, Footer, Layout) {
    use size::*;
    let px = |v: f32| (v * s).round().max(1.0) as u32;
    let [
        brand,
        title,
        lead,
        group,
        label,
        help,
        seg,
        seg_on,
        tab,
        key,
        hint,
        button_font,
        strip_font,
        tab_on,
        live_font,
    ] = fonts.atlases([
        (Face::Bold, px(20.0)),
        (Face::Bold, px(TITLE_PX)),
        (Face::Body, px(LEAD_PX)),
        (Face::Bold, px(GROUP_PX)),
        (Face::Body, px(LABEL_PX)),
        (Face::Body, px(HELP_PX)),
        (Face::Body, px(SEG_PX)),
        (Face::Bold, px(SEG_PX)),
        (Face::Body, px(TAB_PX)),
        (Face::Bold, px(12.0)),
        (Face::Body, px(HINT_PX)),
        (Face::Body, px(BUTTON_PX)),
        (Face::Body, px(STRIP_PX)),
        (Face::Bold, px(TAB_PX)),
        (Face::Bold, px(LIVE_PX)),
    ]);
    let lang = view.lang;
    // The mark column: as wide as the longer of Live and Restart, and of the fps impact badges when a card has one.
    let impacts = view
        .entries
        .iter()
        .any(|e| matches!(e, Entry::Setting(st) if st.impact.is_some()));
    let badges: &[Impact] = if impacts {
        &[Impact::Low, Impact::Medium, Impact::High]
    } else {
        &[]
    };
    let mark = [tr_in(lang, "Restart"), tr_in(lang, "Live")]
        .into_iter()
        .chain(badges.iter().map(|b| tr_in(lang, b.text())))
        .map(|t| help.measure(t) as f32 + 14.0 * s)
        .fold(MARK * s, f32::max);
    let f = Fonts {
        brand,
        title,
        lead,
        group,
        label,
        help,
        seg,
        seg_on,
        tab,
        tab_on,
        live: live_font,
        key,
        hint,
        button: button_font,
        strip: strip_font,
        lang,
        mark,
    };
    let (w, h) = ((WIDTH * s).round(), (HEIGHT * s).round());
    let mut c = Canvas::new(w as u32, h as u32);
    let mut layout = Layout {
        size: (w as u32, h as u32),
        ..Default::default()
    };
    let all = Rect::new(0.0, 0.0, w, h);
    let r = RADIUS * s;
    let opacity = view.opacity.unwrap_or(OPACITY_DEFAULT).clamp(50, 100);
    c.round_rect(
        all,
        r,
        ink::with_alpha(ink::GROUND, (u32::from(opacity) * 255 / 100).min(255) as u8),
    );
    let header = (HEADER * s).round();
    let footer_top = (h - FOOTER * s).round();
    // The band of the brand and the tabs, a shade darker than the ground, inside the rounded corners.
    c.shape(all, r, (0.0, header), |_| {
        ink::with_alpha(ink::RAIL, (u32::from(opacity) * 255 / 100).min(255) as u8)
    });
    c.outline(all, r, 1.0, ink::HAIRLINE);
    // (No violet-to-pink bar on top: OreoFR, 2026-12-05.)
    let x = MAIN_PAD_X * s;
    let brand_base = baseline(f.brand, 0.0, BRAND_ROW * s);
    let end = crate::mark::paint(&mut c, x, BRAND_ROW * s, s, ink::TEXT);
    c.text(
        f.brand,
        end + 14.0 * s,
        brand_base,
        f.tr("Settings \u{b7} F1"),
        ink::TEXT,
    );
    paint_tabs(
        &mut c,
        &f,
        s,
        view,
        (x, w - x),
        (BRAND_ROW * s, TAB * s),
        &mut layout,
    );
    c.rect(Rect::new(0.0, header - 1.0, w, 1.0), ink::HAIRLINE);
    // The detail panel on the right, a card as the settings are.
    // (With a line over the buttons, the panel ends above it: [`MenuView::pending`].)
    let pending_h = if view.pending.is_some() {
        PENDING * s
    } else {
        0.0
    };
    let detail = Rect {
        x0: (w - (DETAIL + MAIN_PAD_X) * s).round(),
        y0: header + MAIN_PAD_TOP * s,
        x1: w - MAIN_PAD_X * s,
        y1: footer_top - 12.0 * s - pending_h,
    };
    // The card "Right now" on top, the picked setting's card under it.
    let detail = match &view.live {
        Some(live) => {
            let card = Rect { y1: detail.y0 + LIVE * s, ..detail };
            paint_live(&mut c, &f, s, live, card);
            Rect { y0: card.y1 + 10.0 * s, ..detail }
        }
        None => detail,
    };
    paint_detail(&mut c, &f, s, view, detail, &mut layout);
    if let Some((text, waiting)) = &view.pending {
        let base = baseline(f.help, detail.y1 + 2.0 * s, pending_h + 10.0 * s);
        let text = fit(f.help, text, detail.w());
        c.text_right(
            f.help,
            detail.x1,
            base,
            &text,
            if *waiting {
                ink::WARN
            } else {
                ink::MUTED
            },
        );
    }
    // The page: its title and lead, then the cards.
    let left = MAIN_PAD_X * s;
    let right = detail.x0 - 16.0 * s;
    let mut y = header + MAIN_PAD_TOP * s;
    let page = view.pages.get(view.page).cloned().unwrap_or_default();
    c.text(
        f.title,
        left,
        y + f.title.ascent as f32,
        &fit(f.title, &page, right - left),
        ink::TEXT,
    );
    y += f.title.height() as f32 + 4.0 * s;
    let lead_base = y + f.lead.ascent as f32;
    let end = c.text(
        f.lead,
        left,
        lead_base,
        &fit(f.lead, &view.lead, right - left),
        ink::MUTED,
    );
    if let Some((note, good)) = &view.note {
        let text = format!(" \u{b7} {note}");
        c.text(
            f.lead,
            end,
            lead_base,
            &fit(f.lead, &text, (right - end).max(0.0)),
            if *good { ink::OK } else { ink::WARN },
        );
    }
    y += f.lead.height() as f32 + 6.0 * s;
    if !view.summary.is_empty() {
        y += paint_summary(
            &mut c,
            &f,
            s,
            &view.summary,
            Rect::new(left, y, right - left, STRIP * s),
        ) + 8.0 * s;
    }
    let room = footer_top - 12.0 * s - y;
    layout.list = Some(Rect {
        x0: left,
        y0: y,
        x1: right,
        y1: footer_top,
    });
    let heights: Vec<f32> = view
        .entries
        .iter()
        .map(|e| entry_height(e, &f, s, right - left))
        .collect();
    let (first, last) = match view.first {
        Some(first) => window_from(&heights, first, room),
        None => window(&heights, view.selected, room),
    };
    (layout.first, layout.last) = (first, last);
    if first > 0 {
        c.text_right(
            f.help,
            right,
            y - 2.0 * s,
            f.tr("\u{2191} more"),
            ink::MUTED,
        );
    }
    // A group's rows share one card: each run of rows shown gets its card first, the rows over it.
    let mut top = y;
    let mut run: Option<f32> = None;
    for (i, entry) in view.entries.iter().enumerate().take(last).skip(first) {
        let eh = heights[i];
        match entry {
            Entry::Group(_) => {
                if let Some(from) = run.take() {
                    group_card(&mut c, s, Rect { x0: left, y0: from, x1: right, y1: top });
                }
            }
            Entry::Setting(_) => {
                run.get_or_insert(top);
            }
        }
        top += eh;
    }
    if let Some(from) = run {
        group_card(&mut c, s, Rect { x0: left, y0: from, x1: right, y1: top });
    }
    for (i, entry) in view.entries.iter().enumerate().take(last).skip(first) {
        let eh = heights[i];
        match entry {
            Entry::Group(name) => {
                c.text(
                    f.group,
                    left + 2.0 * s,
                    y + eh - 10.0 * s,
                    &fit(f.group, name, right - left),
                    ink::TEXT,
                );
            }
            Entry::Setting(setting) => {
                let card = Rect::new(left, y, right - left, eh - ROW_GAP * s);
                let picked = view.selected == Some(i);
                let hovered = view.hover == Some(Spot::Entry(i));
                // The line over a row that follows another of its group.
                if i > first && matches!(view.entries.get(i - 1), Some(Entry::Setting(_))) {
                    c.rect(Rect::new(card.x0 + 1.0, card.y0, card.w() - 2.0, 1.0), ink::HAIRLINE);
                }
                if picked || hovered {
                    let lit = Rect {
                        x0: card.x0 + 1.0,
                        y0: card.y0 + 1.0,
                        x1: card.x1 - 1.0,
                        y1: card.y1 - 1.0,
                    };
                    c.round_rect(lit, 6.0 * s, if picked { ink::SURFACE_2 } else { ink::with_alpha(ink::SURFACE_2, 150) });
                }
                if picked {
                    // The one pink edge of the list: the row the keys act on.
                    let bar = (3.0 * s).round().max(2.0);
                    c.round_rect(
                        Rect::new(card.x0 + 1.0, card.y0 + 8.0 * s, bar, card.h() - 16.0 * s),
                        bar / 2.0,
                        ink::PINK,
                    );
                }
                layout.cards.push((i, card));
                paint_setting(&mut c, &f, s, card, setting, picked, i, &mut layout);
            }
        }
        y += eh;
    }
    if last < view.entries.len() {
        c.text_right(
            f.help,
            right,
            footer_top - 4.0 * s,
            f.tr("\u{2193} more"),
            ink::MUTED,
        );
    }
    // The bar along the bottom.
    c.rect(Rect::new(0.0, footer_top, w, 1.0), ink::HAIRLINE);
    let fh = h - footer_top;
    let mut bx = w - MAIN_PAD_X * s;
    let btop = footer_top + (fh - BUTTON * s) / 2.0;
    // The buttons share at most half the bar, the keys the rest; a longer label is cut.
    let most = (w - 2.0 * MAIN_PAD_X * s) / 2.0 / view.buttons.len().max(1) as f32 - 8.0 * s;
    let mut boxes = vec![Rect::new(0.0, 0.0, 0.0, 0.0); view.buttons.len()];
    for (i, (text, kind)) in view.buttons.iter().enumerate().rev() {
        let text = fit(f.button, text, most - 24.0 * s);
        let hovered = view.hover == Some(Spot::Button(i));
        let b = button(
            &mut c,
            &f,
            s,
            bx,
            btop,
            &text,
            *kind,
            view.button == Some(i),
            hovered,
        );
        boxes[i] = b;
        bx = b.x0 - 8.0 * s;
    }
    layout.buttons = boxes;
    let (hints_end, close_shown) = hints(
        &mut c,
        &f,
        s,
        MAIN_PAD_X * s,
        footer_top,
        fh,
        view.device,
        view.reset_keys.as_ref(),
        bx - 8.0 * s,
    );
    (
        c,
        Footer {
            hints_end,
            buttons_left: bx + 8.0 * s,
            close_shown,
        },
        layout,
    )
}

/// Leonida: the card a group's rows share, from its first row shown to its last.
fn group_card(c: &mut Canvas, s: f32, b: Rect) {
    c.round_rect(b, size::ROW_RADIUS * s, ink::SURFACE);
    c.outline(b, size::ROW_RADIUS * s, 1.0, ink::HAIRLINE);
}

/// Leonida: the summary strip in `b`: its parts one after the other with a dot between, each in its tone (Info: the
/// text colour), as many as fit (the last one shown cut to fit). Its height.
fn paint_summary(c: &mut Canvas, f: &Fonts, s: f32, parts: &[(String, Tone)], b: Rect) -> f32 {
    c.round_rect(b, 8.0 * s, ink::RAIL);
    c.outline(b, 8.0 * s, 1.0, ink::HAIRLINE);
    let base = baseline(f.strip, b.y0, b.h());
    let (mut x, end) = (b.x0 + 12.0 * s, b.x1 - 12.0 * s);
    let gap = " \u{b7} ";
    for (i, (text, tone)) in parts.iter().enumerate() {
        if i > 0 {
            if x + f.strip.measure(gap) as f32 >= end {
                break;
            }
            x = c.text(f.strip, x, base, gap, ink::MUTED);
        }
        let ink = match tone {
            Tone::Ok => ink::OK,
            Tone::Warn => ink::WARN,
            Tone::Info => ink::TEXT,
        };
        let text = fit(f.strip, text, (end - x).max(0.0));
        if text.is_empty() {
            break;
        }
        x = c.text(f.strip, x, base, &text, ink);
    }
    b.h()
}

/// The tab strip's first tab shown and the x it starts at, for tabs `widths` wide in `room`: all from the left
/// when they fit, else scrolled so that tab `page` shows whole (an arrow at each end tells there is more).
pub fn strip(widths: &[f32], page: usize, room: f32) -> (usize, f32) {
    let total: f32 = widths.iter().sum();
    if total <= room || widths.is_empty() {
        return (0, 0.0);
    }
    let page = page.min(widths.len() - 1);
    // The first tab from which `page` still ends inside the room.
    let mut first = page;
    let mut used = widths[page];
    while first > 0 && used + widths[first - 1] <= room {
        first -= 1;
        used += widths[first];
    }
    (first, -widths[..first].iter().sum::<f32>())
}

/// The tabs across `(left, right)` in a band `(top, height)`, in the look the rail's pages had: the page shown on
/// the surface colour with the pink mark, the others muted. Too many to fit: the strip scrolls to the page shown.
fn paint_tabs(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    view: &MenuView,
    (left, right): (f32, f32),
    (top, height): (f32, f32),
    layout: &mut Layout,
) {
    let pad = size::TAB_PAD * s;
    let widths: Vec<f32> = view
        .pages
        .iter()
        .map(|t| f.tab.measure(t) as f32 + 2.0 * pad)
        .collect();
    let arrow = f.help.measure("\u{203a}") as f32 + 8.0 * s;
    let total: f32 = widths.iter().sum();
    let scrolled = total > right - left;
    let (from, to) = if scrolled {
        (left + arrow, right - arrow)
    } else {
        (left, right)
    };
    let (first, shift) = strip(&widths, view.page, to - from);
    // The pills' track, under the tabs shown.
    let shown_w: f32 = {
        let mut x = from + shift;
        let mut end = from;
        for (i, tw) in widths.iter().enumerate() {
            if i >= first && x + tw <= to + 0.5 {
                end = x + tw;
            }
            x += tw;
        }
        end - from
    };
    let track = Rect::new(from - 3.0 * s, top + 2.0 * s, shown_w + 6.0 * s, height - 4.0 * s);
    c.round_rect(track, track.h() / 2.0, ink::with_alpha(ink::SURFACE, 230));
    c.outline(track, track.h() / 2.0, 1.0, ink::HAIRLINE);
    let mut x = from + shift;
    let mut shown_last = 0;
    for (i, (name, tw)) in view.pages.iter().zip(&widths).enumerate() {
        let b = Rect::new(x, top, *tw, height);
        x += tw;
        if i < first || b.x1 > to + 0.5 {
            // Off the strip: no box for the mouse.
            layout.tabs.push(Rect::new(0.0, 0.0, 0.0, 0.0));
            continue;
        }
        shown_last = i;
        let on = i == view.page;
        let hovered = view.hover == Some(Spot::Tab(i));
        // The page shown is a lighter pill; the one under the mouse a fainter one.
        let pill = Rect { x0: b.x0, y0: b.y0 + 5.0 * s, x1: b.x1, y1: b.y1 - 5.0 * s };
        if on {
            c.round_rect(pill, pill.h() / 2.0, ink::SURFACE_2);
            c.outline(pill, pill.h() / 2.0, 1.0, ink::with_alpha(ink::HAIRLINE, 255));
        } else if hovered {
            c.round_rect(pill, pill.h() / 2.0, ink::with_alpha(ink::SURFACE_2, 140));
        }
        c.text(
            if on { f.tab_on } else { f.tab },
            b.x0 + pad,
            baseline(f.tab, b.y0, b.h()),
            name,
            if on || hovered {
                ink::TEXT
            } else {
                ink::MUTED
            },
        );
        layout.tabs.push(b);
    }
    if scrolled {
        let base = baseline(f.help, top, height);
        if first > 0 {
            c.text(f.help, left, base, "\u{2039}", ink::MUTED);
        }
        if shown_last + 1 < view.pages.len() {
            c.text_right(f.help, right, base, "\u{203a}", ink::MUTED);
        }
    }
}

/// The panel on the right, a card as the settings are: the picked setting's name, what it does, its choices and
/// its status lines; with none picked (a button, the Controls page), the page's name and lead.
fn paint_detail(c: &mut Canvas, f: &Fonts, s: f32, view: &MenuView, b: Rect, layout: &mut Layout) {
    use size::*;
    c.round_rect(b, ROW_RADIUS * s, ink::SURFACE);
    c.outline(b, ROW_RADIUS * s, 1.0, ink::HAIRLINE);
    let (left, right) = (b.x0 + ROW_PAD_X * s, b.x1 - ROW_PAD_X * s);
    let width = right - left;
    let mut bottom = b.y1 - ROW_PAD_Y * s;
    // The button that sets the picked value back to its default, at the bottom (Leonida).
    if let Some(detail) = view.detail.as_ref().filter(|d| d.default.is_some()) {
        let key = match &view.reset_keys {
            Some(k) => k.default.0.as_str(),
            None if view.device == Device::Pad => "Y",
            None => "D",
        };
        let at_default = detail.chosen == detail.default;
        let hovered = view.hover == Some(Spot::Reset);
        let h = BUTTON * s;
        let top = bottom - h;
        let label = f.tr("Back to default");
        let kw = keycap_width(f, s, key);
        let bw = (f.button.measure(label) as f32 + kw + 34.0 * s).min(width);
        let r = Rect::new(left, top, bw, h);
        c.round_rect(r, 6.0 * s, if hovered && !at_default { ink::SURFACE_2 } else { ink::with_alpha(ink::SURFACE_2, 120) });
        c.outline(r, 6.0 * s, 1.0, if hovered && !at_default { ink::FOCUS } else { ink::HAIRLINE });
        let end = keycap(c, f, s, r.x0 + 6.0 * s, top + (h - KEY * s) / 2.0, key);
        c.text(
            f.button,
            end + 10.0 * s,
            baseline(f.button, top, h),
            &fit(f.button, label, (r.x1 - end - 14.0 * s).max(0.0)),
            if at_default { ink::SUB } else { ink::TEXT },
        );
        layout.reset = Some(r);
        bottom = top - 10.0 * s;
    }
    let mut y = b.y0 + ROW_PAD_Y * 1.5 * s;
    let line = |atlas: &Atlas| atlas.height() as f32 * 1.05;
    let Some(detail) = &view.detail else {
        let page = view.pages.get(view.page).cloned().unwrap_or_default();
        c.text(
            f.label,
            left,
            y + f.label.ascent as f32,
            &fit(f.label, &page, width),
            ink::TEXT,
        );
        y += line(f.label) + 4.0 * s;
        for l in &wrap_at_most(f.help, &view.lead, width, 8) {
            c.text(f.help, left, y + f.help.ascent as f32, l, ink::MUTED);
            y += line(f.help);
        }
        return;
    };
    for l in &wrap_at_most(f.label, &detail.title, width, 2) {
        c.text(f.label, left, y + f.label.ascent as f32, l, ink::TEXT);
        y += line(f.label);
    }
    y += 4.0 * s;
    for l in &wrap_at_most(f.help, &detail.text, width, 6) {
        c.text(f.help, left, y + f.help.ascent as f32, l, ink::MUTED);
        y += line(f.help);
    }
    // The status lines go at the bottom; the choices fill what is between.
    let status: Vec<(Vec<String>, Tone)> = detail
        .status
        .iter()
        .map(|(t, tone)| (wrap_at_most(f.help, t, width - 14.0 * s, 3), *tone))
        .collect();
    let status_h: f32 = status
        .iter()
        .map(|(lines, _)| lines.len().min(3) as f32 * line(f.help) + 6.0 * s)
        .sum();
    let status_top = (bottom - status_h).max(y);
    if !detail.choices.is_empty() {
        y += 12.0 * s;
        c.text(
            f.group,
            left,
            y + f.group.ascent as f32,
            &fit(f.group, f.tr("Choices"), width),
            ink::MUTED,
        );
        if detail.default.is_some() {
            // The legend of the default's dot, on the heading's right, with the key that sets it (D, the pad's Y, or the
            // host's own).
            let key = match &view.reset_keys {
                Some(k) => k.default.0.as_str(),
                None if view.device == Device::Pad => "Y",
                None => "D",
            };
            let legend = format!("{} \u{b7} {key}", f.tr("default"));
            let after = c.text_right(
                f.help,
                right,
                y + f.group.ascent as f32,
                &legend,
                ink::MUTED,
            );
            c.dot(
                after - 7.0 * s,
                y + f.group.ascent as f32 * 0.62,
                2.5 * s,
                ink::MUTED,
            );
        }
        y += line(f.group) + 4.0 * s;
        let row = line(f.seg) + 6.0 * s;
        let room = ((status_top - 8.0 * s - y) / row).floor().max(0.0) as usize;
        let many = detail.choices.len();
        // Too many to show: those around the chosen one.
        let shown = room.min(many);
        let start = detail
            .chosen
            .map_or(0, |k| k.saturating_sub(shown / 2))
            .min(many - shown);
        for (k, choice) in detail.choices.iter().enumerate().skip(start).take(shown) {
            let on = detail.chosen == Some(k);
            let arrow = more_mark(k, start, shown, many);
            if on {
                // The chosen one as a segmented control shows it.
                let seg_box = Rect::new(left - 6.0 * s, y, width + 12.0 * s, row - 2.0 * s);
                c.round_rect(seg_box, 4.0 * s, ink::CREAM);
            }
            let atlas = if on { f.seg_on } else { f.seg };
            let ink = if detail.disabled.get(k).copied().unwrap_or(false) {
                if on { ink::with_alpha(ink::INK, 150) } else { DIM }
            } else if on {
                ink::INK
            } else {
                ink::MUTED
            };
            // (Room kept on the right for the arrow, when the row has one.)
            let arrow_w = arrow.map_or(0.0, |a| f.seg.measure(a) as f32 + 4.0 * s);
            c.text(
                atlas,
                left,
                baseline(atlas, y, row - 2.0 * s),
                &fit(atlas, choice, width - 12.0 * s - arrow_w),
                ink,
            );
            if let Some(arrow) = arrow {
                c.text_right(
                    f.seg,
                    right - 12.0 * s,
                    baseline(f.seg, y, row - 2.0 * s),
                    arrow,
                    ink::MUTED,
                );
            }
            if detail.default == Some(k) {
                c.dot(
                    right - 3.0 * s,
                    y + (row - 2.0 * s) / 2.0,
                    2.5 * s,
                    if on { ink::INK } else { ink::MUTED },
                );
            }
            y += row;
        }
    }
    let mut y = status_top;
    for (lines, tone) in &status {
        let ink = match tone {
            Tone::Ok => ink::OK,
            Tone::Warn => ink::WARN,
            Tone::Info => ink::MUTED,
        };
        let first = y;
        for l in lines.iter().take(3) {
            c.text(
                f.help,
                left + 12.0 * s,
                y + f.help.ascent as f32,
                l,
                if *tone == Tone::Info {
                    ink::MUTED
                } else {
                    ink
                },
            );
            y += line(f.help);
        }
        // The dot the Live mark has.
        c.dot(
            left + 3.0 * s,
            first + f.help.ascent as f32 * 0.62,
            3.0 * s,
            ink,
        );
        y += 6.0 * s;
    }
}
/// Leonida: the card "Right now": the frame rate in large figures, the card's memory in use against its budget with
/// a bar (amber past 90 %, red past it all).
fn paint_live(c: &mut Canvas, f: &Fonts, s: f32, live: &Live, b: Rect) {
    use size::*;
    c.round_rect(b, ROW_RADIUS * s, ink::SURFACE);
    c.outline(b, ROW_RADIUS * s, 1.0, ink::HAIRLINE);
    let (left, right) = (b.x0 + ROW_PAD_X * s, b.x1 - ROW_PAD_X * s);
    let mut y = b.y0 + ROW_PAD_Y * s;
    c.text(f.group, left, y + f.group.ascent as f32, f.tr("Right now"), ink::MUTED);
    // The frame rate, on the heading's line, at the right.
    let fps = live.fps.filter(|v| *v > 0.0);
    let figure = fps.map_or_else(|| "\u{2013}".to_owned(), |v| format!("{v:.0}"));
    let unit = " fps";
    c.text_right(f.help, right, y + f.live.ascent as f32, unit, ink::MUTED);
    c.text_right(
        f.live,
        right - f.help.measure(unit) as f32,
        y + f.live.ascent as f32,
        &figure,
        ink::TEXT,
    );
    y += f.live.height() as f32 + 6.0 * s;
    // The card's memory.
    let words = f.tr("Video memory");
    let base = y + f.help.ascent as f32;
    c.text(f.help, left, base, words, ink::MUTED);
    let Some((used, budget)) = live.vram.filter(|v| v.1 > 0) else {
        c.text_right(f.help, right, base, f.tr("No figures yet"), ink::SUB);
        return;
    };
    let gb = |mb: u64| mb as f32 / 1024.0;
    c.text_right(f.help, right, base, &format!("{:.1} / {:.1} GB", gb(used), gb(budget)), ink::TEXT);
    y += f.help.height() as f32 + 6.0 * s;
    let share = used as f32 / budget as f32;
    let bar_h = (5.0 * s).round().max(3.0);
    let track = Rect::new(left, y, right - left, bar_h);
    c.round_rect(track, bar_h / 2.0, ink::RAIL);
    let fill = if share > 1.0 {
        ink::BAD
    } else if share > 0.9 {
        ink::WARN
    } else {
        ink::CREAM
    };
    let w = (track.w() * share.clamp(0.0, 1.0)).max(bar_h);
    c.round_rect(Rect::new(left, y, w, bar_h), bar_h / 2.0, fill);
}

/// Leonida: the arrow on the right of choice `k` of `many`, of which `shown` from `start` are shown: up on the first
/// row when there are more above, down on the last when there are more below.
fn more_mark(k: usize, start: usize, shown: usize, many: usize) -> Option<&'static str> {
    // One row shown: below wins (the list is read downwards).
    if shown == 1 && k == start && start + 1 < many {
        return Some("\u{2193}");
    }
    if k == start && start > 0 {
        Some("\u{2191}")
    } else if k + 1 == start + shown && start + shown < many {
        Some("\u{2193}")
    } else {
        None
    }
}

/// A setting's card: label and help on the left; the choices and the mark on the right. Where its choices or
/// arrows are goes into `layout` under entry `entry`.
#[allow(clippy::too_many_arguments)]
fn paint_setting(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    card: Rect,
    setting: &Setting,
    picked: bool,
    entry: usize,
    layout: &mut Layout,
) {
    use size::*;
    let (left, right) = (card.x0 + ROW_PAD_X * s, card.x1 - ROW_PAD_X * s);
    // The mark.
    let mark_left = right - f.mark;
    let mid = card.y0 + card.h() / 2.0;
    // With an fps impact badge, the mark goes up a little and the badge under it.
    let badge = setting.impact.filter(|_| setting.mark != Mark::Info);
    let mark_mid = if badge.is_some() { mid - 8.0 * s } else { mid };
    let mark_base = baseline(f.help, mark_mid - 10.0 * s, 20.0 * s);
    if let Some(impact) = badge {
        c.text_right(
            f.help,
            right,
            baseline(f.help, mid - 2.0 * s, 20.0 * s),
            f.tr(impact.text()),
            impact.ink(),
        );
    }
    match setting.mark {
        Mark::Live => {
            let live = f.tr("Live");
            let w = f.help.measure(live) as f32;
            c.text_right(f.help, right, mark_base, live, ink::OK);
            c.dot(right - w - 8.0 * s, mark_mid, 3.0 * s, ink::OK);
        }
        Mark::Restart => {
            let ink = if setting.changed {
                ink::WARN
            } else {
                ink::MUTED
            };
            c.text_right(f.help, right, mark_base, f.tr("Restart"), ink);
        }
        Mark::Info => {}
    }
    // The choices.
    let controls_right = if setting.mark == Mark::Info {
        right
    } else {
        mark_left - 8.0 * s
    };
    let seg_w: Vec<f32> = setting
        .values
        .iter()
        .map(|v| f.seg_on.measure(v) as f32 + 2.0 * SEG_PAD * s)
        .collect();
    let room = (controls_right - left) * 0.55;
    let controls_left = if setting.mark == Mark::Info {
        c.text_right(
            f.label,
            controls_right,
            baseline(f.label, mid - 10.0 * s, 20.0 * s),
            &setting.shown,
            ink::TEXT,
        )
    } else if setting.chosen.is_some() && segmented_fits(&seg_w, 2.0 * s, room) {
        let total = seg_w.iter().sum::<f32>() + 2.0 * s * (seg_w.len() as f32 + 1.0);
        let b = Rect::new(
            controls_right - total,
            mid - SEG_HEIGHT * s / 2.0,
            total,
            SEG_HEIGHT * s,
        )
        .snapped();
        c.round_rect(b, 6.0 * s, ink::RAIL);
        let mut x = b.x0 + 2.0 * s;
        for (i, (v, sw)) in setting.values.iter().zip(&seg_w).enumerate() {
            let on = setting.chosen == Some(i);
            let seg_box = Rect::new(x, b.y0 + 2.0 * s, *sw, b.h() - 4.0 * s);
            if on {
                // The chosen value as the launcher shows it: a cream knob, dark text.
                c.round_rect(seg_box, 4.0 * s, if picked { ink::CREAM } else { ink::with_alpha(ink::CREAM, 225) });
            }
            let atlas = if on { f.seg_on } else { f.seg };
            let tx = x + (sw - atlas.measure(v) as f32) / 2.0;
            let ink = if setting.is_disabled(i) {
                if on { ink::with_alpha(ink::INK, 150) } else { DIM }
            } else if on {
                ink::INK
            } else {
                ink::MUTED
            };
            c.text(atlas, tx, baseline(atlas, seg_box.y0, seg_box.h()), v, ink);
            if setting.default == Some(i) {
                // The default's dot, at the bottom of its segment.
                c.dot(
                    (seg_box.x0 + seg_box.x1) / 2.0,
                    seg_box.y1 - 2.5 * s,
                    1.6 * s,
                    if on { ink::INK } else { ink::MUTED },
                );
            }
            layout.choices.push((entry, i, seg_box));
            x += sw + 2.0 * s;
        }
        b.x0
    } else {
        // `‹ value ›`.
        let value = fit(
            f.label,
            &setting.shown,
            room - f.label.measure("\u{2039}  \u{203a}") as f32,
        );
        let base = baseline(f.label, mid - 10.0 * s, 20.0 * s);
        let arrows = if picked {
            ink::FOCUS
        } else {
            ink::MUTED
        };
        let after = c.text_right(f.label, controls_right, base, "\u{203a}", arrows);
        let ink = if setting.chosen.is_some_and(|k| setting.is_disabled(k)) {
            DIM
        } else {
            ink::TEXT
        };
        let x = c.text_right(f.label, after - 8.0 * s, base, &value, ink);
        if setting.chosen.is_some() && setting.chosen == setting.default {
            // The value shown is the default: its dot under it.
            c.dot(
                (x + after - 8.0 * s) / 2.0,
                mid + 13.0 * s,
                1.6 * s,
                ink::MUTED,
            );
        }
        let before = c.text_right(f.label, x - 8.0 * s, base, "\u{2039}", arrows);
        // The arrows' boxes, wider than their marks for the mouse.
        let half = SEG_HEIGHT * s / 2.0;
        layout.steps.push((
            entry,
            -1,
            Rect {
                x0: before - 8.0 * s,
                y0: mid - half,
                x1: x - 2.0 * s,
                y1: mid + half,
            },
        ));
        layout.steps.push((
            entry,
            1,
            Rect {
                x0: after - 2.0 * s,
                y0: mid - half,
                x1: controls_right + 8.0 * s,
                y1: mid + half,
            },
        ));
        before
    };
    // Label and help, after the dot column: a pink dot when the value is not the default.
    let changed = setting.default.is_some() && setting.chosen.is_some() && setting.chosen != setting.default;
    if changed {
        c.dot(left + 2.0 * s, mid, 3.0 * s, ink::PINK);
    }
    let left = left + DOT_COL * s;
    let text_w = (controls_left - 16.0 * s - left).max(40.0 * s);
    let lines = if setting.help.is_empty() {
        Vec::new()
    } else {
        wrap_at_most(f.help, &setting.help, text_w, 2)
    };
    let block = f.label.height() as f32 + lines.len().min(2) as f32 * f.help.height() as f32 * 0.95;
    let mut y = mid - block / 2.0;
    c.text(
        f.label,
        left,
        y + f.label.ascent as f32,
        &fit(f.label, &setting.label, text_w),
        ink::TEXT,
    );
    y += f.label.height() as f32;
    for line in lines.iter().take(2) {
        c.text(f.help, left, y + f.help.ascent as f32, line, ink::MUTED);
        y += f.help.height() as f32 * 0.95;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    fn setting(values: &[&str], chosen: usize, mark: Mark) -> Setting {
        Setting {
            label: "Window shape".into(),
            help: "The game draws 16:9".into(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            chosen: Some(chosen),
            shown: values[chosen].into(),
            mark,
            changed: false,
            disabled: Vec::new(),
            impact: None,
            default: None,
        }
    }

    fn view() -> MenuView {
        MenuView {
            pages: vec!["Picture".into(), "Display".into(), "Tools".into()],
            page: 1,
            lead: "Rows marked Live change the picture now".into(),
            note: Some(("1 change waiting".into(), false)),
            entries: vec![
                Entry::Group("Window".into()),
                Entry::Setting(setting(
                    &["16:9", "21:9", "32:9", "Screen"],
                    0,
                    Mark::Restart,
                )),
                Entry::Setting(setting(
                    &[
                        "Default (K)",
                        "K transformer",
                        "J transformer",
                        "M transformer",
                        "L transformer",
                        "x",
                        "y",
                    ],
                    1,
                    Mark::Live,
                )),
            ],
            selected: Some(1),
            buttons: vec![
                ("Save for next start".into(), ButtonKind::Ghost),
                ("Save and restart now".into(), ButtonKind::Primary),
            ],
            button: None,
            device: Device::Keyboard,
            lang: Lang::En,
            detail: Some(Detail {
                title: "Window shape".into(),
                text: "The shape of the game's window.".into(),
                choices: vec!["16:9".into(), "21:9".into()],
                chosen: Some(0),
                disabled: Vec::new(),
                default: Some(0),
                status: vec![("Applies at the next start".into(), Tone::Warn)],
            }),
            hover: None,
            first: None,
            summary: Vec::new(),
            pending: None,
            reset_keys: None,
            live: None,
            opacity: None,
        }
    }

    fn centre(r: &Rect) -> (f32, f32) {
        ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0)
    }

    #[test]
    fn a_cut_list_of_choices_says_there_are_more() {
        // 30 choices, 16 shown from the top: only a down arrow, on the last row shown.
        let marks: Vec<_> = (0..16).map(|k| more_mark(k, 0, 16, 30)).collect();
        assert_eq!(marks.iter().flatten().count(), 1);
        assert_eq!(marks[15], Some("\u{2193}"));
        // From the middle: up on the first, down on the last.
        assert_eq!(more_mark(7, 7, 16, 30), Some("\u{2191}"));
        assert_eq!(more_mark(22, 7, 16, 30), Some("\u{2193}"));
        // At the end, or all shown: no down arrow.
        assert_eq!(more_mark(29, 14, 16, 30), None);
        assert!((0..5).all(|k| more_mark(k, 0, 5, 5).is_none()));
        // One row shown: down while there are more below, else up.
        assert_eq!(more_mark(3, 3, 1, 9), Some("\u{2193}"));
        assert_eq!(more_mark(8, 8, 1, 9), Some("\u{2191}"));
    }

    #[test]
    fn the_hosts_reset_keys_take_the_place_of_the_crates() {
        let mut fonts = Type::new(Box::new(Dots));
        let own = view();
        let mut host = view();
        host.reset_keys = Some(ResetKeys {
            default: ("Space".into(), "Default of the row".into()),
            page: ("F".into(), "Reset the page".into()),
        });
        let (a, fa, _) = paint_scaled(&own, 1.0, &mut fonts);
        let (b, fb, _) = paint_scaled(&host, 1.0, &mut fonts);
        assert_ne!(a.px, b.px, "other keys, other words");
        assert_ne!(fa.hints_end, fb.hints_end);
        assert!(fb.hints_end <= fb.buttons_left, "still before the buttons");
    }

    #[test]
    fn segmented_controls_take_six_short_choices_at_most() {
        assert!(segmented_fits(&[40.0; 6], 2.0, 300.0));
        assert!(
            !segmented_fits(&[40.0; 7], 2.0, 1000.0),
            "seven are too many"
        );
        assert!(!segmented_fits(&[200.0, 200.0], 2.0, 300.0), "too wide");
        assert!(!segmented_fits(&[], 2.0, 300.0));
    }

    #[test]
    fn the_window_keeps_the_picked_card_in_view() {
        let h = [10.0; 20];
        assert_eq!(window(&h, None, 55.0), (0, 5));
        assert_eq!(window(&h, Some(3), 55.0), (0, 5));
        // Further down: the picked one is the last shown.
        assert_eq!(window(&h, Some(12), 55.0), (8, 13));
        assert_eq!(window(&h, Some(19), 55.0), (15, 20));
        // Mixed heights.
        let mixed = [5.0, 20.0, 20.0, 5.0, 20.0, 20.0];
        let (first, end) = window(&mixed, Some(5), 45.0);
        assert!(first <= 5 && end == 6, "{first} {end}");
    }

    #[test]
    fn the_wheel_scrolls_no_further_than_the_last_card() {
        let h = [10.0; 20];
        assert_eq!(window_from(&h, 0, 55.0), (0, 5));
        assert_eq!(window_from(&h, 7, 55.0), (7, 12));
        assert_eq!(
            window_from(&h, 99, 55.0),
            (15, 20),
            "the last card ends the window"
        );
        assert_eq!(
            window_from(&[10.0; 3], 2, 55.0),
            (0, 3),
            "all fit: from the top"
        );
    }

    #[test]
    fn the_menu_paints_at_its_size_with_its_parts() {
        let mut fonts = Type::new(Box::new(Dots));
        // At the default opacity the panel lets a little of the game through; fully opaque, the band is the rail.
        let see_through = paint(&view(), 1000, &mut fonts);
        assert!(see_through.at(600, 20)[3] < 255, "the default panel is not fully opaque");
        let view = MenuView { opacity: Some(100), ..view() };
        let c = paint(&view, 1000, &mut fonts);
        assert_eq!((c.w, c.h), (1120, 790));
        assert_eq!(c.at(0, 0)[3], 0, "rounded corner");
        assert_eq!(c.at(600, 20), ink::RAIL, "the header band");
        let pad = MenuView {
            device: Device::Pad,
            ..view
        };
        assert_eq!(paint(&pad, 1000, &mut fonts).w, 1120);
    }

    #[test]
    fn a_narrow_picture_gets_a_smaller_menu() {
        assert_eq!(
            scale_for(1920, 1000),
            1000.0 * MOST_HIGH / size::HEIGHT,
            "by the height share"
        );
        assert!(scale_for(800, 1200) * size::WIDTH <= 800.0 * MOST_WIDE);
        for (w, h) in [
            (1280, 720),
            (1920, 1080),
            (2560, 1080),
            (1024, 768),
            (3840, 2160),
        ] {
            let s = scale_for(w, h);
            assert!(
                s * size::WIDTH <= w as f32 * MOST_WIDE + 0.5
                    && s * size::HEIGHT <= h as f32 * MOST_HIGH + 0.5,
                "{w}x{h}"
            );
        }
        assert!(scale_for(3840, 2160) <= scale(2160));
    }

    /// The menu's height on screen, in physical pixels, for a picture of `size` shown at `shown`.
    fn on_screen(size: (u32, u32), shown: (u32, u32)) -> f32 {
        scale_for_shown(size.0, size.1, Some(shown)) * size::HEIGHT * shown.1 as f32 / size.1 as f32
    }

    #[test]
    fn the_menu_takes_the_same_room_on_screen_whatever_the_buffer() {
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        // A 1920x1080 buffer on a 3840x2160 screen: as a 3840x2160 buffer there.
        assert!(close(
            on_screen((1920, 1080), (3840, 2160)),
            on_screen((3840, 2160), (3840, 2160))
        ));
        assert!(close(
            scale_for_shown(1920, 1080, Some((3840, 2160))),
            scale_for(3840, 2160) / 2.0
        ));
        // A 3840x2160 buffer in a 1920x1080 window: as a 1920x1080 buffer there.
        assert!(close(
            on_screen((3840, 2160), (1920, 1080)),
            on_screen((1920, 1080), (1920, 1080))
        ));
        assert!(close(
            scale_for_shown(3840, 2160, Some((1920, 1080))),
            scale_for(1920, 1080) * 2.0
        ));
        // 2560x1440 and 3840x2160 buffers on a 3440x1440 screen: alike, held by the height share, not the width's.
        let a = on_screen((3440, 1440), (3440, 1440));
        assert!(
            close(a, on_screen((2560, 1440), (3440, 1440)))
                && close(a, on_screen((3840, 2160), (3440, 1440)))
        );
        assert!(scale_for_shown(3440, 1440, Some((3440, 1440))) * size::WIDTH < 3440.0 * MOST_WIDE);
        // The shares hold in the picture: a 2880-line buffer on a 1440-line screen is not held at the 2.5 ceiling.
        let s = scale_for_shown(5120, 2880, Some((2560, 1440)));
        assert!(close(s, 2.0 * scale_for(2560, 1440)) && s > scale(2880));
        assert!(
            s * size::HEIGHT <= 2880.0 * MOST_HIGH + 0.5
                && s * size::WIDTH <= 5120.0 * MOST_WIDE + 0.5
        );
        // Unknown: as before.
        for (w, h) in [(1280, 720), (1920, 1080), (3440, 1440), (3840, 2160)] {
            assert_eq!(scale_for_shown(w, h, None), scale_for(w, h));
        }
    }

    #[test]
    fn the_menu_stands_in_the_middle() {
        assert_eq!(origin(1920, 1080, (972, 842)), (474, 119));
        assert_eq!(origin(800, 600, (972, 842)), (0, 0));
    }

    #[test]
    fn a_click_on_a_tab_names_its_page() {
        let view = view();
        let mut fonts = Type::new(Box::new(Dots));
        for s in [0.72, 1.0, 2.16] {
            let (_, _, layout) = paint_scaled(&view, s, &mut fonts);
            assert_eq!(layout.tabs.len(), view.pages.len());
            for (i, tab) in layout.tabs.iter().enumerate() {
                let (x, y) = centre(tab);
                assert_eq!(hit(&layout, x, y), Some(Hit::Tab(i)), "scale {s}");
                assert_eq!(spot(&layout, x, y), Some(Spot::Tab(i)));
            }
            // Left to right, not overlapping, inside the menu.
            for pair in layout.tabs.windows(2) {
                assert!(pair[0].x1 <= pair[1].x0 + 0.01, "{pair:?}");
            }
            assert!(layout.tabs.last().unwrap().x1 <= layout.size.0 as f32);
            assert_eq!(hit(&layout, 2.0, 2.0), None, "the corner is nothing");
        }
    }

    #[test]
    fn too_many_tabs_scroll_to_the_page_shown() {
        // All fit: from the left.
        assert_eq!(strip(&[10.0; 5], 4, 60.0), (0, 0.0));
        // Not all: the page shown ends the strip, whole.
        assert_eq!(strip(&[10.0; 9], 0, 35.0), (0, 0.0));
        assert_eq!(strip(&[10.0; 9], 8, 35.0), (6, -60.0));
        assert_eq!(strip(&[10.0; 9], 5, 35.0), (3, -30.0));
        let mut v = view();
        v.pages = (0..9)
            .map(|i| format!("A rather long page name {i}"))
            .collect();
        let mut fonts = Type::new(Box::new(Dots));
        for page in [0, 4, 8] {
            v.page = page;
            let (_, _, layout) = paint_scaled(&v, 1.0, &mut fonts);
            assert_eq!(layout.tabs.len(), 9);
            let shown: Vec<&Rect> = layout.tabs.iter().filter(|r| r.w() > 0.0).collect();
            assert!(shown.len() < 9, "they do not all fit");
            for r in &shown {
                assert!(
                    r.x0 >= size::MAIN_PAD_X && r.x1 <= layout.size.0 as f32 - size::MAIN_PAD_X,
                    "{r:?}"
                );
            }
            let (x, y) = centre(&layout.tabs[page]);
            assert_eq!(
                hit(&layout, x, y),
                Some(Hit::Tab(page)),
                "the page shown is on the strip"
            );
        }
    }

    #[test]
    fn every_page_name_fits_one_strip_at_1080p() {
        use crate::i18n::{LANGS, tr_in};
        let pages = [
            "Picture",
            "Lighting",
            "Memory",
            "Frame generation",
            "Display",
            "Stats",
            "Controls",
            "Tools",
            "Advanced",
        ];
        for lang in LANGS {
            let mut v = view();
            v.pages = pages.iter().map(|p| tr_in(lang, p).to_owned()).collect();
            v.lang = lang;
            let mut fonts = Type::new(Box::new(Dots));
            let (_, _, layout) = paint_scaled(&v, scale_for(1920, 1080), &mut fonts);
            assert!(
                layout.tabs.iter().all(|r| r.w() > 0.0),
                "{lang:?}: every tab on one line"
            );
        }
    }
    #[test]
    fn a_click_on_a_card_its_choices_or_its_arrows_names_them() {
        let view = view();
        let mut fonts = Type::new(Box::new(Dots));
        let (_, _, layout) = paint_scaled(&view, 1.0, &mut fonts);
        // Both settings shown; the group heading is no card.
        assert_eq!(
            layout.cards.iter().map(|(e, _)| *e).collect::<Vec<_>>(),
            [1, 2]
        );
        // The first: a segmented control of four.
        let segs: Vec<_> = layout.choices.iter().filter(|(e, ..)| *e == 1).collect();
        assert_eq!(segs.len(), 4);
        for &&(entry, value, r) in &segs {
            let (x, y) = centre(&r);
            assert_eq!(hit(&layout, x, y), Some(Hit::Choice { entry, value }));
        }
        // The second has seven choices: `‹ value ›`, its arrows step back and forth.
        let steps: Vec<_> = layout.steps.iter().filter(|(e, ..)| *e == 2).collect();
        assert_eq!(
            steps.iter().map(|(_, st, _)| *st).collect::<Vec<_>>(),
            [-1, 1]
        );
        for &&(entry, step, r) in &steps {
            let (x, y) = centre(&r);
            assert_eq!(hit(&layout, x, y), Some(Hit::Step { entry, step }));
        }
        assert!(steps[0].2.x1 <= steps[1].2.x0, "back is left of on");
        // The label side of a card is the card.
        let (_, card) = layout.cards[0];
        assert_eq!(
            hit(&layout, card.x0 + 20.0, (card.y0 + card.y1) / 2.0),
            Some(Hit::Entry(1))
        );
        assert_eq!(
            spot(&layout, card.x0 + 20.0, (card.y0 + card.y1) / 2.0),
            Some(Spot::Entry(1))
        );
        // The buttons.
        assert_eq!(layout.buttons.len(), 2);
        for (i, b) in layout.buttons.iter().enumerate() {
            let (x, y) = centre(b);
            assert_eq!(hit(&layout, x, y), Some(Hit::Button(i)));
        }
    }

    #[test]
    fn every_language_fits_the_bar_and_the_cards() {
        use crate::i18n::{LANGS, tr_in};
        for lang in LANGS {
            for device in [Device::Keyboard, Device::Pad] {
                let t = |s: &str| tr_in(lang, s).to_owned();
                let card = |label: &str, help: &str, values: &[&str], mark| {
                    Entry::Setting(Setting {
                        label: t(label),
                        help: t(help),
                        values: values.iter().map(|v| t(v)).collect(),
                        chosen: Some(0),
                        shown: t(values[0]),
                        mark,
                        changed: true,
                        disabled: Vec::new(),
                        impact: Some(Impact::High),
                        default: Some(0),
                    })
                };
                let view = MenuView {
                    pages: [
                        "Picture",
                        "Lighting",
                        "Memory",
                        "Frame generation",
                        "Display",
                        "Stats",
                        "Controls",
                        "Tools",
                        "Advanced",
                    ]
                    .iter()
                    .map(|p| t(p))
                    .collect(),
                    page: 3,
                    lead: t(
                        "Rows marked Live change the picture now. The others apply at the next start.",
                    ),
                    note: Some((t("Reset. Play defaults at the next start"), true)),
                    entries: vec![
                        Entry::Group(t("DLSS frame generation")),
                        card(
                            "DLSS frame generation",
                            "3x and more: RTX 50. With ray tracing, only if asked for.",
                            &["Off", "2x", "3x", "4x", "5x", "6x"],
                            Mark::Restart,
                        ),
                        card(
                            "Fill the window",
                            "How a 16:9 picture fills a wider window.",
                            &["Auto", "Black bars", "Stretch to fill"],
                            Mark::Live,
                        ),
                        card(
                            "Texture recheck",
                            "",
                            &["Off", "Every 60 frames", "Every 15 frames"],
                            Mark::Restart,
                        ),
                    ],
                    selected: Some(1),
                    buttons: vec![
                        (t("Reset"), ButtonKind::Warn),
                        (t("Save for next start"), ButtonKind::Ghost),
                        (t("Save and restart now"), ButtonKind::Primary),
                    ],
                    button: None,
                    device,
                    lang,
                    detail: Some(Detail {
                        title: t("DLSS frame generation"),
                        text: t("3x and more: RTX 50. With ray tracing, only if asked for."),
                        choices: ["Off", "2x", "3x", "4x", "5x", "6x"]
                            .iter()
                            .map(|v| t(v))
                            .collect(),
                        chosen: Some(0),
                        disabled: Vec::new(),
                        default: Some(0),
                        status: vec![(t("Applied at the next start"), Tone::Warn)],
                    }),
                    hover: None,
                    first: None,
                    summary: vec![
                        (
                            t("Render {render} \u{2192} output {output}")
                                .replace("{render}", "1280x720")
                                .replace("{output}", "1920x1080"),
                            Tone::Info,
                        ),
                        ("DLSS \u{b7} Quality".into(), Tone::Info),
                        (t("FG {choice}").replace("{choice}", "DLSS 2x"), Tone::Info),
                        (
                            t("VRAM est. {used} / {card} GB")
                                .replace("{used}", "9.1")
                                .replace("{card}", "8"),
                            Tone::Warn,
                        ),
                    ],
                    pending: Some((
                        t("{n} changes, {k} at the next start")
                            .replace("{n}", "3")
                            .replace("{k}", "2"),
                        true,
                    )),
                    reset_keys: None,
                    live: None,
                    opacity: None,
                };
                for (width, height) in [(1280, 720), (1920, 1080), (3840, 2160), (1024, 768)] {
                    let mut fonts = Type::new(Box::new(Dots));
                    let s = scale_for(width, height);
                    let (c, footer, layout) = paint_scaled(&view, s, &mut fonts);
                    assert!(
                        footer.hints_end <= footer.buttons_left,
                        "{lang:?} {device:?} {height}: {footer:?}"
                    );
                    assert!(
                        footer.buttons_left >= size::MAIN_PAD_X * s,
                        "{lang:?} {height}: buttons off the menu"
                    );
                    assert!(
                        footer.close_shown,
                        "{lang:?} {device:?} {height}: the key that closes it is shown"
                    );
                    assert_eq!(c.w as f32, (size::WIDTH * s).round());
                    assert!(
                        c.w as u32 <= width,
                        "{lang:?} {width}x{height}: wider than the picture"
                    );
                    assert_eq!(layout.tabs.len(), 9);
                }
            }
        }
    }

    #[test]
    fn disabled_choices_are_painted_dimmed_without_a_panic() {
        let mut v = view();
        // A segmented control with its chosen value and another one disabled, and a `‹ value ›` with its chosen
        // one disabled.
        if let Entry::Setting(card) = &mut v.entries[1] {
            card.disabled = vec![true, false, true, false];
        }
        if let Entry::Setting(card) = &mut v.entries[2] {
            card.disabled = vec![false, true, false, false, false, false, false];
        }
        // Shorter and longer than the values: read as enabled past the end.
        v.detail.as_mut().unwrap().disabled = vec![false, true, true];
        let mut fonts = Type::new(Box::new(Dots));
        for s in [0.72, 1.0, 2.16] {
            let (c, _, layout) = paint_scaled(&v, s, &mut fonts);
            assert_eq!(c.w as f32, (size::WIDTH * s).round());
            // The disabled choices still have their boxes (a click on one is the menu's to ignore).
            assert_eq!(layout.choices.iter().filter(|(e, ..)| *e == 1).count(), 4);
        }
        let Entry::Setting(card) = &v.entries[1] else {
            unreachable!()
        };
        assert!(card.is_disabled(0) && !card.is_disabled(1) && !card.is_disabled(9));
    }

    #[test]
    fn the_summary_strip_the_impact_badges_and_the_pending_line_take_their_room() {
        let mut v = view();
        let mut fonts = Type::new(Box::new(Dots));
        let (_, _, plain) = paint_scaled(&v, 1.0, &mut fonts);
        v.summary = vec![
            (
                "Render 1280x720 \u{2192} output 1920x1080".into(),
                Tone::Info,
            ),
            ("VRAM est. 9.1 / 8 GB".into(), Tone::Warn),
        ];
        v.pending = Some(("Changes: 3 \u{b7} at the next start: 2".into(), true));
        for entry in &mut v.entries {
            if let Entry::Setting(card) = entry {
                card.impact = Some(Impact::High);
                card.default = Some(1);
            }
        }
        for s in [0.72, 1.0, 2.16] {
            let (c, _, layout) = paint_scaled(&v, s, &mut fonts);
            assert_eq!(c.w as f32, (size::WIDTH * s).round());
            assert_eq!(layout.cards.len(), 2, "both cards still shown");
            // Choices keep their boxes with the badge's wider mark column.
            assert_eq!(layout.choices.iter().filter(|(e, ..)| *e == 1).count(), 4);
        }
        // The strip pushes the list down.
        let (_, _, strip) = paint_scaled(&v, 1.0, &mut fonts);
        assert!(
            strip.cards[0].1.y0 > plain.cards[0].1.y0 + size::STRIP - 1.0,
            "{:?} {:?}",
            strip.cards[0],
            plain.cards[0]
        );
        // A strip with more than fits is cut, not drawn past the list.
        v.summary = (0..40)
            .map(|i| (format!("part number {i}"), Tone::Info))
            .collect();
        let _ = paint_scaled(&v, 1.0, &mut fonts);
        assert_eq!(Impact::High.text(), "fps impact: high");
    }
}
