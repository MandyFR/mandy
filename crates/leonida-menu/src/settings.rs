//! Leonida: the F1 settings menu in the launcher's look: the wordmark and the pages as pills across the top (Q and E,
//! Tab, LB and RB, or a click turn them), a line that says what the game runs at, the page's settings as rows of one
//! panel (a name and one control each), a card on the right that tells of the picked one (what it does, when it
//! applies, its default), and a bar along the bottom with the few keys that matter. Plain data in, pixels and where
//! each part was drawn ([`Layout`], for the mouse: [`hit`]) out: what the settings are and what the keys do is the
//! host's.
//!
//! The look is the launcher's: every colour, radius and size below names the token of `launcher/src/styles/tokens.css`
//! (or the component) it comes from. The one control the launcher does not have is the gauge of a setting with levels
//! ([`Control::Level`]).

mod question;

use crate::font::{Atlas, Face};
use crate::i18n::{Lang, tr_in};
use crate::style::{Canvas, Rect, Rgba, Type, baseline, fit, mix, wrap_at_most};

/// Leonida: the F1 menu's colours, the launcher's own values (`tokens.css`); its whites with an alpha are kept so, laid
/// over the panel as the launcher lays them. What F3 shows takes them too ([`crate::hud`]), and so does the trainer
/// menu ([`crate::paint`]).
pub mod ink {
    use crate::style::Rgba;
    /// The window's ground (`--surface-menu`), at the menu's default opacity.
    pub const GROUND: Rgba = [18, 15, 21, 242];
    /// The panel of the rows (`--panel`).
    pub const PANEL: Rgba = [11, 8, 14, 204];
    /// A card (`--surface-card`, `--callout-bg`).
    pub const CARD: Rgba = [255, 255, 255, 13];
    /// The tint laid over the game (the dark of `--swatch-ring`).
    pub const RAIL: Rgba = [0x0c, 0x0a, 0x0e, 255];
    /// Lines (`--line`).
    pub const LINE: Rgba = [255, 255, 255, 26];
    /// The picked row, as the picked tab of the launcher's settings (`--ui-hover`), and the one under the mouse
    /// (`--ui-row-hover`).
    pub const PICKED: Rgba = [255, 255, 255, 20];
    pub const HOVER: Rgba = [255, 255, 255, 10];
    /// A field's box (`--ui-field`) and the same under the mouse (`--ui-field-hover`).
    pub const FIELD: Rgba = [255, 255, 255, 18];
    pub const FIELD_HOVER: Rgba = [255, 255, 255, 28];
    /// The track of segments and pills (`--ui-track`).
    pub const TRACK: Rgba = [255, 255, 255, 15];
    /// A switch that is off, the rest of a slider (`--ui-switch-off`), the scroll bar (`--ui-scroll-thumb`).
    pub const OFF: Rgba = [255, 255, 255, 41];
    /// The edge of a plain button (`--ui-ghost-line`).
    pub const GHOST: Rgba = [255, 255, 255, 66];
    /// Text (`--fg`), quieter text (`--mute`) and the quietest (`--sub`).
    pub const TEXT: Rgba = [251, 248, 244, 255];
    pub const MUTED: Rgba = [251, 248, 244, 179];
    pub const SUB: Rgba = [251, 248, 244, 117];
    /// The one accent (`--pink`): the dot of a changed setting and the levels of a gauge.
    pub const PINK: Rgba = [0xf9, 0x48, 0x8c, 255];
    /// What is chosen or on (`--cream`) and the dark text on it (`--ink`).
    pub const CREAM: Rgba = [0xf1, 0xec, 0xe6, 255];
    pub const INK: Rgba = [0x17, 0x13, 0x1a, 255];
    pub const WHITE: Rgba = [255, 255, 255, 255];
    /// The ring around a slider's thumb (`--range-thumb-ring`).
    pub const THUMB_RING: Rgba = [0, 0, 0, 64];
    /// Focus rings (`--focus-ring`).
    pub const FOCUS: Rgba = [255, 255, 255, 128];
    pub const OK: Rgba = [0x9f, 0xe0, 0xb5, 255];
    pub const WARN: Rgba = [0xff, 0xa7, 0x7a, 255];
    pub const BAD: Rgba = [0xff, 0x8e, 0x8e, 255];

    /// `c` with alpha `a`.
    pub const fn with_alpha(c: Rgba, a: u8) -> Rgba {
        [c[0], c[1], c[2], a]
    }

    /// The fill of a memory's bar, `share` of it in use: amber past 90 %, red past it all.
    pub fn memory(share: f32) -> Rgba {
        if share > 1.0 {
            BAD
        } else if share > 0.9 {
            WARN
        } else {
            CREAM
        }
    }

    /// `c` faded as the launcher fades what cannot be used (`--dim-opacity`).
    pub const fn dim(c: Rgba) -> Rgba {
        [c[0], c[1], c[2], (c[3] as u32 * 42 / 100) as u8]
    }
}

/// How a setting's value is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Control {
    /// Only told (set elsewhere).
    #[default]
    Info,
    /// Off or on, the values in that order.
    Switch,
    /// A number: a slider, its value beside it.
    Slider,
    /// One of a few names: segments when they fit, else `‹ value ›`.
    Choice,
    /// Levels from the lowest to the highest: `‹ value ›` over a gauge filled up to the chosen one, each level taken by
    /// a click. The values before `from` are none of the levels ("Auto").
    Level { from: usize },
    /// Something to do.
    Button,
    /// The one thing a page is for: the launcher's filled button.
    Main,
    /// More rows under this one, shown or not, with the chevron of the launcher's lists.
    Fold { open: bool },
    /// A key bound to a control.
    Key,
    /// A text that is typed or only shown (a code, an address), in a field.
    Text,
}

/// A setting's row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    pub label: String,
    /// The choices' names.
    pub values: Vec<String>,
    /// The choice made, or `None` for a value that is none of them (`shown` says it; empty: a question not answered).
    pub chosen: Option<usize>,
    pub shown: String,
    pub control: Control,
    /// Not at its default: marked with the pink dot after its name.
    pub changed: bool,
    /// The choices this card cannot run (as long as `values`; empty: all can): drawn dimmed. A value chosen earlier
    /// that is one of them stays chosen.
    pub disabled: Vec<bool>,
    /// Leonida: a few quiet words under its name, such as when a change applies; [`Tone::Warn`] where the value waits.
    pub under: Option<(String, Tone)>,
    /// Leonida: it does nothing as the other settings stand (`under` says why): its name is quieter. It can be set all
    /// the same.
    pub idle: bool,
}

impl Setting {
    /// Whether choice `i` cannot be taken on this card.
    pub fn is_disabled(&self, i: usize) -> bool {
        self.disabled.get(i).copied().unwrap_or(false)
    }
}

/// A line of a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A small heading over the rows after it, and at its right a few words that hold for all of them (empty: none).
    Group(String, String),
    Setting(Setting),
    /// A few words between the rows, wrapped; not picked.
    Text(String),
}

/// What was used last, for the hints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Keyboard,
    Pad,
}

/// A button's look (the launcher's `Button.svelte`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Ghost,
    /// Attention (reset).
    Warn,
}

/// How a status line of the detail card is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Works now.
    Ok,
    /// Waits, or is not used.
    Warn,
    /// Only tells.
    Info,
}

/// The card on the right: what the picked setting is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    pub title: String,
    /// A plain sentence or two on what it does.
    pub text: String,
    /// What is known of it, a name and a value each ("Default", "Performance").
    pub facts: Vec<(String, String)>,
    /// How it stands this run, where there is something to say.
    pub status: Vec<(String, Tone)>,
    /// While a value is picked from the list: its choices, in place of the facts.
    pub choices: Vec<String>,
    pub chosen: Option<usize>,
    /// The choices the card cannot run (as [`Setting::disabled`]), drawn dimmed.
    pub disabled: Vec<bool>,
    /// The value differs from its default: the button that sets it back is shown.
    pub reset: bool,
}

/// A part of the menu under the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Tab(usize),
    /// An entry of the page (a setting's row).
    Entry(usize),
    Button(usize),
    /// The detail card's "back to default" button.
    Reset,
    /// The button that resets the page.
    ResetPage,
    Close,
}

/// Leonida: what the game runs at right now (the numbers F3 reads).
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
    /// The line over the page, a short title and a sentence (none: the page's name and `lead`).
    pub heading: Option<(String, String)>,
    /// Leonida: the heading's sentence is something that went wrong, or that the player should not miss.
    pub heading_warn: bool,
    /// Leonida: what the way out at the top says when it does not close the menu ("Back").
    pub way_out: Option<String>,
    pub lead: String,
    /// A line in the bar along the bottom, and whether it is good news.
    pub note: Option<(String, bool)>,
    pub entries: Vec<Entry>,
    /// The entry picked, if it is a setting (else a button is).
    pub selected: Option<usize>,
    pub buttons: Vec<(String, ButtonKind)>,
    pub button: Option<usize>,
    pub device: Device,
    /// The language of the menu's own words (the view's texts come translated).
    pub lang: Lang,
    /// The card on the right (none: no such card).
    pub detail: Option<Detail>,
    /// What the mouse is over.
    pub hover: Option<Spot>,
    /// The first entry shown, while the list is held where it is (what the pointer is on does not go away under it): as
    /// long as the picked one is in view there.
    pub first: Option<usize>,
    /// Leonida: where the list is else, as near to this first entry as the picked one lets it be.
    pub from: usize,
    /// Leonida: the keys that set the row's value and the whole page back to their defaults (none: no such keys, and no
    /// button for the page).
    pub reset_keys: Option<ResetKeys>,
    /// Leonida: the numbers of the line over the page and of the memory card (none: neither).
    pub live: Option<Live>,
    /// Leonida: a card of its own over the one on the right, which stays as the rows are gone through (none: no such
    /// card).
    pub aside: Option<Aside>,
    /// Leonida: how solid the window's ground is, in percent (none: [`OPACITY_DEFAULT`]).
    pub opacity: Option<u8>,
    /// Leonida: not the menu but a question on a card of its own: the heading and the buttons alone.
    pub question: bool,
}

/// Leonida: a card that only tells: a title, and a name and a value each, whether it is something that is on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aside {
    pub title: String,
    pub facts: Vec<(String, String, bool)>,
}

/// Leonida: the window's ground so far, 242 of 255.
pub const OPACITY_DEFAULT: u8 = 95;

/// Leonida: a host's keys (or pad buttons) that set values back, by their names.
#[derive(Clone, Debug, PartialEq)]
pub struct ResetKeys {
    /// The row's value back to its default.
    pub default: String,
    /// Every value of the page back to its default.
    pub page: String,
}

/// Where the bar along the bottom put its parts: the hints' end and the
/// buttons' left edge (for the tests: they must not meet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footer {
    pub hints_end: f32,
    pub buttons_left: f32,
}

/// A slider as painted: its entry, how many values it has and its track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub entry: usize,
    pub steps: usize,
    pub track: Rect,
}

impl Slide {
    /// The value under `x`, the nearest one past either end.
    pub fn value_at(&self, x: f32) -> usize {
        let last = self.steps.saturating_sub(1);
        let share = (x - self.track.x0) / self.track.w().max(1.0);
        (share.clamp(0.0, 1.0) * last as f32).round() as usize
    }
}

/// Where the parts of a painted menu stand, in its pixels: what a click or the mouse is over ([`hit`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// The menu's size.
    pub size: (u32, u32),
    /// Each page's tab.
    pub tabs: Vec<Rect>,
    /// The rows shown: their entry and box.
    pub cards: Vec<(usize, Rect)>,
    /// The parts that take a value: entry, choice, box (a segment, a level of a gauge, a switch, a row's button).
    pub choices: Vec<(usize, usize, Rect)>,
    /// The arrows of a `‹ value ›`: entry, step (-1, +1), box.
    pub steps: Vec<(usize, isize, Rect)>,
    pub sliders: Vec<Slide>,
    /// The buttons along the bottom, in the view's order.
    pub buttons: Vec<Rect>,
    /// The list of rows, the first entry shown and the one after the last.
    pub list: Option<Rect>,
    pub first: usize,
    pub last: usize,
    /// Leonida: the detail card's "back to default" button, the page's reset button and the one that closes the menu,
    /// where they are drawn.
    pub reset: Option<Rect>,
    pub reset_page: Option<Rect>,
    pub close: Option<Rect>,
}

/// What a point of the menu is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    /// A part that takes a value: a segment, a level, a switch (its other state), a row's button (0).
    Choice {
        entry: usize,
        value: usize,
    },
    /// A slider, at the value under the point (dragged from there on).
    Slide {
        entry: usize,
        value: usize,
    },
    /// An arrow of a `‹ value ›`.
    Step {
        entry: usize,
        step: isize,
    },
    /// A row elsewhere than its control.
    Entry(usize),
    Button(usize),
    /// Leonida: the detail card's "back to default" button.
    Reset,
    /// Leonida: the button that resets the page.
    ResetPage,
    Close,
}

fn inside(r: &Rect, x: f32, y: f32) -> bool {
    x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1
}

/// What the point (`x`, `y`) of the menu laid out as `layout` is on.
pub fn hit(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    let on = |r: &Option<Rect>| r.is_some_and(|r| inside(&r, x, y));
    if let Some(i) = layout.tabs.iter().position(|r| inside(r, x, y)) {
        return Some(Hit::Tab(i));
    }
    if let Some(i) = layout.buttons.iter().position(|r| inside(r, x, y)) {
        return Some(Hit::Button(i));
    }
    if on(&layout.close) {
        return Some(Hit::Close);
    }
    if on(&layout.reset) {
        return Some(Hit::Reset);
    }
    if on(&layout.reset_page) {
        return Some(Hit::ResetPage);
    }
    if let Some(&(entry, value, _)) = layout.choices.iter().find(|(_, _, r)| inside(r, x, y)) {
        return Some(Hit::Choice { entry, value });
    }
    // Easier to catch than its four pixels: as high as a field, and a thumb's width past either end.
    let reach = size::RANGE_THUMB * layout.size.1 as f32 / size::HEIGHT;
    let caught = |t: &Rect| Rect { x0: t.x0 - reach, y0: t.y0 - reach, x1: t.x1 + reach, y1: t.y1 + reach };
    if let Some(slide) = layout.sliders.iter().find(|l| inside(&caught(&l.track), x, y)) {
        return Some(Hit::Slide { entry: slide.entry, value: slide.value_at(x) });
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

/// What the mouse at (`x`, `y`) lights: a tab, a row or a button.
pub fn spot(layout: &Layout, x: f32, y: f32) -> Option<Spot> {
    match hit(layout, x, y)? {
        Hit::Tab(i) => Some(Spot::Tab(i)),
        Hit::Button(i) => Some(Spot::Button(i)),
        Hit::Reset => Some(Spot::Reset),
        Hit::ResetPage => Some(Spot::ResetPage),
        Hit::Close => Some(Spot::Close),
        Hit::Choice { entry, .. } | Hit::Slide { entry, .. } | Hit::Step { entry, .. } | Hit::Entry(entry) => {
            Some(Spot::Entry(entry))
        }
    }
}

/// Sizes at a 1000-line picture (the menu is scaled with the picture's height): the launcher's, by their token.
pub mod size {
    pub const WIDTH: f32 = 1120.0;
    pub const HEIGHT: f32 = 790.0;
    /// `--r-win`, `--r-panel`, `--r-callout`, `--r-control`, `--r-segmented`, `--r-knob`, `--r-pills`, `--r-pill`,
    /// `--r-button`.
    pub const R_WIN: f32 = 12.0;
    pub const R_PANEL: f32 = 10.0;
    pub const R_CARD: f32 = 8.0;
    pub const R_CONTROL: f32 = 6.0;
    pub const R_KNOB: f32 = 4.0;
    pub const R_PILL: f32 = 5.0;
    pub const R_BUTTON: f32 = 5.0;
    /// `--topbar-h`.
    pub const HEADER: f32 = 58.0;
    /// The line that says what the game runs at.
    pub const STRIP: f32 = 68.0;
    pub const FOOTER: f32 = 52.0;
    pub const PAD_X: f32 = 28.0;
    /// `--spanel-pad`'s sides, shared between the panel and its rows (a picked row reaches past its text).
    pub const PANEL_PAD: f32 = 10.0;
    pub const ROW_PAD: f32 = 14.0;
    /// `--side-gap`.
    pub const GAP: f32 = 12.0;
    pub const DETAIL: f32 = 304.0;
    /// `--card-pad`.
    pub const CARD_PAD: f32 = 16.0;
    /// `--row-min-h`.
    pub const ROW: f32 = 50.0;
    /// A group's heading, with the room before it.
    pub const GROUP: f32 = 38.0;
    /// `--fs-drawer-title` (the frame rate), `--fs-card-title`, `--fs-row`, `--fs-control`, `--fs-hint`, `--fs-section`
    /// (one more: the launcher sets its headings in capitals), `--fs-button-small`, `--fs-badge`.
    pub const FIGURE_PX: f32 = 24.0;
    pub const TITLE_PX: f32 = 15.0;
    pub const LABEL_PX: f32 = 13.5;
    pub const CONTROL_PX: f32 = 12.5;
    pub const HINT_PX: f32 = 12.0;
    pub const KEY_PX: f32 = 11.0;
    /// A control's box, one width for every field: a slider with its value (`--range-w`, its gap and its number).
    pub const FIELD_W: f32 = 226.0;
    pub const FIELD_H: f32 = 34.0;
    /// `Segmented.svelte`: the room around a segment and beside its text.
    pub const SEG_H: f32 = 32.0;
    pub const SEG_GAP: f32 = 2.0;
    pub const SEG_PAD: f32 = 11.0;
    pub const SEG_MOST: f32 = 300.0;
    /// `--switch-w`, `--switch-h`, `--switch-knob`.
    pub const SWITCH_W: f32 = 40.0;
    pub const SWITCH_H: f32 = 22.0;
    pub const SWITCH_KNOB: f32 = 16.0;
    /// `--range-w`, `--range-h`, `--range-thumb`.
    pub const RANGE_W: f32 = 170.0;
    pub const RANGE_H: f32 = 4.0;
    pub const RANGE_THUMB: f32 = 16.0;
    /// `--button-h-small`, `--button-pad-small`.
    pub const BUTTON_H: f32 = 28.0;
    pub const BUTTON_PAD: f32 = 11.0;
    pub const KEY: f32 = 22.0;
    /// `--select-min-w`: a bound key's box.
    pub const KEY_BOX: f32 = 150.0;
}

/// The most levels a gauge shows apart; with more, the value and its arrows only.
pub const MOST_LEVELS: usize = 7;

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
/// is in a window `room` high, and the one after the last shown: from the entry `from` on where that shows it, else no
/// further from there than it takes.
pub fn window(heights: &[f32], from: usize, selected: Option<usize>, room: f32) -> (usize, usize) {
    let (first, last) = window_from(heights, from, room);
    let Some(sel) = selected.filter(|&s| s < heights.len()) else {
        return (first, last);
    };
    // Up: the one before it too, its heading perhaps.
    if first > 0 && sel <= first {
        let first = if sel > 0 && heights[sel - 1] + heights[sel] <= room { sel - 1 } else { sel };
        return (first, fits_from(heights, first, room));
    }
    // Down: the two after it too, as long as they leave it half of the room. What comes next is seen before the cursor is
    // there, and so is what a row that opens others has just shown.
    let mut end = sel + 1;
    let mut used = heights[sel];
    while end < heights.len() && end < sel + 3 && used + heights[end] <= room / 2.0 {
        used += heights[end];
        end += 1;
    }
    if last >= end {
        return (first, last);
    }
    // The first that shows the last of them at the bottom, and a heading before it.
    let mut first = sel;
    while first > 0 && used + heights[first - 1] <= room {
        first -= 1;
        used += heights[first];
    }
    (first, fits_from(heights, first, room))
}

/// The window from `first` on, no further down than where the last entry still ends the window.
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
    figure: &'a Atlas,
    title: &'a Atlas,
    label: &'a Atlas,
    control: &'a Atlas,
    control_on: &'a Atlas,
    hint: &'a Atlas,
    hint_on: &'a Atlas,
    key: &'a Atlas,
    lang: Lang,
}

impl Fonts<'_> {
    fn tr<'s>(&self, english: &'s str) -> &'s str {
        tr_in(self.lang, english)
    }
}

/// The height of a line of a text.
fn text_line(f: &Fonts) -> f32 {
    (f.hint.height() as f32 * 1.12).round()
}

/// The lines of a text between the rows, in a list `width` wide.
fn text_lines(f: &Fonts, s: f32, text: &str, width: f32) -> Vec<String> {
    wrap_at_most(f.hint, text, width - 2.0 * size::ROW_PAD * s, 6)
}

/// The height of an entry in a list `width` wide.
fn entry_height(entry: &Entry, f: &Fonts, s: f32, width: f32) -> f32 {
    match entry {
        Entry::Group(..) => (size::GROUP * s).round(),
        Entry::Setting(_) => (size::ROW * s).round(),
        Entry::Text(text) => (text_lines(f, s, text, width).len() as f32 * text_line(f) + 14.0 * s).round(),
    }
}

/// A chevron centred on (`x`, `y`), as the launcher's lists have one: pointing right, or left.
pub(crate) fn chevron(c: &mut Canvas, s: f32, x: f32, y: f32, right: bool, ink: Rgba) {
    let (d, h) = (if right { 2.2 * s } else { -2.2 * s }, 4.4 * s);
    c.polyline(&[(x - d, y - h), (x + d, y), (x - d, y + h)], (1.6 * s).max(1.1), ink);
}

/// A key with nothing on it, `wide` from (`x`, `top`); its box.
pub(crate) fn blank_key(c: &mut Canvas, s: f32, (x, top): (f32, f32), wide: f32, round: bool) -> Rect {
    let b = Rect::new(x, top, wide, size::KEY * s);
    let r = if round { b.h() / 2.0 } else { size::R_BUTTON * s };
    c.round_rect(b, r, ink::FIELD);
    c.outline(b, r, 1.0, ink::LINE);
    b
}

/// A key with `text` on it, from `x` in a band from `top`; where it ends.
pub(crate) fn keycap(c: &mut Canvas, key: &Atlas, s: f32, x: f32, top: f32, text: &str, round: bool) -> f32 {
    let b = blank_key(c, s, (x, top), keycap_width(key, s, text), round);
    c.text(key, x + (b.w() - key.measure(text) as f32) / 2.0, baseline(key, top, b.h()), text, ink::TEXT);
    b.x1
}

pub(crate) fn keycap_width(key: &Atlas, s: f32, text: &str) -> f32 {
    (key.measure(text) as f32 + 12.0 * s).max(size::KEY * s)
}

/// The pad's d-pad: a cross on a key.
fn dpad(c: &mut Canvas, s: f32, x: f32, top: f32) {
    let h = size::KEY * s;
    blank_key(c, s, (x, top), h, false);
    let (cx, cy) = (x + h / 2.0, top + h / 2.0);
    let (arm, half) = (h * 0.32, (h * 0.11).max(1.0));
    c.round_rect(Rect { x0: cx - arm, y0: cy - half, x1: cx + arm, y1: cy + half }, half, ink::TEXT);
    c.round_rect(Rect { x0: cx - half, y0: cy - arm, x1: cx + half, y1: cy + arm }, half, ink::TEXT);
}

/// A part of the bar of hints.
enum Hint<'a> {
    Key(&'a str),
    Pad(&'a str),
    Dpad,
    Label(&'a str),
}

fn hint_width(f: &Fonts, s: f32, part: &Hint) -> f32 {
    match part {
        Hint::Key(t) | Hint::Pad(t) => keycap_width(f.key, s, t) + 4.0 * s,
        Hint::Dpad => size::KEY * s + 4.0 * s,
        Hint::Label(t) => f.hint.measure(t) as f32 + 20.0 * s,
    }
}

/// The keys (or pad buttons) that matter, each with what it does, as many as fit before `limit`; where they end.
fn hints(c: &mut Canvas, f: &Fonts, s: f32, mut x: f32, (top, h): (f32, f32), device: Device, limit: f32) -> f32 {
    let key_top = top + (h - size::KEY * s) / 2.0;
    let base = baseline(f.hint, top, h);
    let groups: Vec<Vec<Hint>> = match device {
        Device::Keyboard => vec![
            vec![Hint::Key("\u{2191}"), Hint::Key("\u{2193}"), Hint::Label(f.tr("Choose"))],
            vec![Hint::Key("\u{2190}"), Hint::Key("\u{2192}"), Hint::Label(f.tr("Change"))],
            vec![Hint::Key("Tab"), Hint::Label(f.tr("Page"))],
        ],
        Device::Pad => vec![
            vec![Hint::Dpad, Hint::Label(f.tr("Choose \u{b7} change"))],
            vec![Hint::Pad("LB"), Hint::Pad("RB"), Hint::Label(f.tr("Page"))],
            vec![Hint::Pad("A"), Hint::Label(f.tr("Confirm"))],
        ],
    };
    for group in &groups {
        let wide: f32 = group.iter().map(|p| hint_width(f, s, p)).sum();
        if x + wide > limit {
            break;
        }
        for part in group {
            match part {
                Hint::Key(t) => {
                    keycap(c, f.key, s, x, key_top, t, false);
                }
                Hint::Pad(t) => {
                    keycap(c, f.key, s, x, key_top, t, true);
                }
                Hint::Dpad => dpad(c, s, x, key_top),
                Hint::Label(t) => {
                    c.text(f.hint, x + 3.0 * s, base, t, ink::MUTED);
                }
            }
            x += hint_width(f, s, part);
        }
    }
    x
}

/// How a button stands.
#[derive(Clone, Copy, Default)]
struct Lit {
    focused: bool,
    hovered: bool,
}

/// The launcher's small button ending at `right`, a key (round for a pad's) before its words when it has one; its box.
#[allow(clippy::too_many_arguments)]
fn button(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    right: f32,
    top: f32,
    (key, text): (Option<(&str, bool)>, &str),
    kind: ButtonKind,
    lit: Lit,
) -> Rect {
    let h = size::BUTTON_H * s;
    let pad = size::BUTTON_PAD * s;
    let left_pad = if key.is_some() { 3.0 * s } else { pad };
    let w = button_width(f, s, key.map(|k| k.0), text);
    let b = Rect::new((right - w).round(), top.round(), w, h);
    let r = size::R_BUTTON * s;
    let ink = match kind {
        ButtonKind::Primary => {
            c.round_rect(b, r, if lit.hovered { ink::WHITE } else { ink::CREAM });
            ink::INK
        }
        ButtonKind::Ghost | ButtonKind::Warn => {
            let warn = kind == ButtonKind::Warn;
            if lit.hovered {
                c.round_rect(b, r, ink::PICKED);
            }
            c.outline(b, r, 1.0, if warn { ink::BAD } else { ink::GHOST });
            if warn { ink::BAD } else { ink::TEXT }
        }
    };
    if lit.focused {
        c.outline(b.inset(-4.0 * s), r + 4.0 * s, (2.0 * s).max(1.5), ink::FOCUS);
    }
    let mut x = b.x0 + left_pad;
    if let Some((k, round)) = key {
        x = keycap(c, f.key, s, x, top + (h - size::KEY * s) / 2.0, k, round) + 8.0 * s;
    }
    c.text(f.hint_on, x, baseline(f.hint_on, b.y0, h), text, ink);
    b
}

fn button_width(f: &Fonts, s: f32, key: Option<&str>, text: &str) -> f32 {
    let pad = size::BUTTON_PAD * s;
    let before = key.map_or(pad, |k| 3.0 * s + keycap_width(f.key, s, k) + 8.0 * s);
    before + f.hint_on.measure(text) as f32 + pad
}

/// Paints the menu for a picture `height` lines high.
pub fn paint(view: &MenuView, height: u32, fonts: &mut Type) -> Canvas {
    paint_scaled(view, scale(height), fonts).0
}

/// The menu painted at scale `s` ([`scale_for`]), where the bar along the bottom put its parts and where every
/// part stands ([`Layout`]).
pub fn paint_scaled(view: &MenuView, s: f32, fonts: &mut Type) -> (Canvas, Footer, Layout) {
    if view.question {
        return question::paint(view, s, fonts);
    }
    use size::*;
    let px = |v: f32| (v * s).round().max(1.0) as u32;
    let [figure, title, label, control, control_on, hint, hint_on, key] = fonts.atlases([
        (Face::Bold, px(FIGURE_PX)),
        (Face::Bold, px(TITLE_PX)),
        (Face::Bold, px(LABEL_PX)),
        (Face::Body, px(CONTROL_PX)),
        (Face::Bold, px(CONTROL_PX)),
        (Face::Body, px(HINT_PX)),
        (Face::Bold, px(HINT_PX)),
        (Face::Bold, px(KEY_PX)),
    ]);
    let f = Fonts { figure, title, label, control, control_on, hint, hint_on, key, lang: view.lang };
    let (w, h) = ((WIDTH * s).round(), (HEIGHT * s).round());
    let mut c = Canvas::new(w as u32, h as u32);
    let mut layout = Layout { size: (w as u32, h as u32), ..Default::default() };
    let all = Rect::new(0.0, 0.0, w, h);
    let opacity = view.opacity.unwrap_or(OPACITY_DEFAULT).clamp(50, 100);
    let ground = ink::with_alpha(ink::GROUND, (u32::from(opacity) * 255 / 100).min(255) as u8);
    c.round_rect(all, R_WIN * s, ground);
    c.outline(all, R_WIN * s, 1.0, ink::LINE);
    let (left, right) = (PAD_X * s, w - PAD_X * s);
    let pad_keys = view.device == Device::Pad;

    // The bar on top: the logo, the pages, the way out.
    let header = (HEADER * s).round();
    let logo_h = 34.0 * s;
    let brand = crate::mark::paint_logo(&mut c, left, (header - logo_h) / 2.0, logo_h);
    let close_key = if pad_keys { "B" } else { "Esc" };
    let words = view.way_out.as_deref().unwrap_or_else(|| f.tr("Close"));
    let cap = keycap_width(f.key, s, close_key);
    let wide = cap + 8.0 * s + f.hint.measure(words) as f32;
    let close = Rect::new(right - wide, (header - KEY * s) / 2.0, wide, KEY * s);
    let ink = if view.hover == Some(Spot::Close) { ink::TEXT } else { ink::MUTED };
    c.text(f.hint, close.x0, baseline(f.hint, close.y0, close.h()), words, ink);
    keycap(&mut c, f.key, s, right - cap, close.y0, close_key, pad_keys);
    layout.close = Some(close);
    paint_tabs(&mut c, &f, s, view, (brand + 26.0 * s, close.x0 - 20.0 * s), header, &mut layout);

    // What the game runs at, or the page's name.
    let strip = Rect::new(left, header, right - left, (STRIP * s).round());
    let mut words_right = right;
    if let Some(live) = &view.live {
        words_right = paint_fps(&mut c, &f, s, live, &strip) - 24.0 * s;
    }
    let page = view.pages.get(view.page).cloned().unwrap_or_default();
    let (head, sub) = match &view.heading {
        Some((head, sub)) => (head.clone(), sub.clone()),
        None => (page, view.lead.clone()),
    };
    let under = if sub.is_empty() { 0.0 } else { 3.0 * s + f.hint.height() as f32 };
    let mut y = strip.y0 + (strip.h() - f.title.height() as f32 - under) / 2.0;
    c.text(f.title, left, y + f.title.ascent as f32, &fit(f.title, &head, words_right - left), ink::TEXT);
    y += f.title.height() as f32 + 3.0 * s;
    let ink = if view.heading_warn && view.heading.is_some() { ink::WARN } else { ink::MUTED };
    c.text(f.hint, left, y + f.hint.ascent as f32, &fit(f.hint, &sub, words_right - left), ink);

    // The rows on the left, what the picked one is on the right.
    let footer_top = (h - FOOTER * s).round();
    let (top, bottom) = (strip.y1, footer_top - GAP * s);
    let detail = Rect { x0: (right - DETAIL * s).round(), y0: top, x1: right, y1: bottom };
    let panel = Rect { x0: left, y0: top, x1: detail.x0 - GAP * s, y1: bottom };
    paint_list(&mut c, &f, s, view, panel, &mut layout);
    let mut card_top = detail.y0;
    if let Some(live) = &view.live {
        card_top = paint_memory(&mut c, &f, s, live, detail) + GAP * s;
    }
    if let Some(aside) = &view.aside {
        card_top = paint_aside(&mut c, &f, s, aside, Rect { y0: card_top, ..detail }) + GAP * s;
    }
    paint_detail(&mut c, &f, s, view, Rect { y0: card_top, ..detail }, &mut layout);

    // The bar along the bottom.
    c.rect(Rect::new(0.0, footer_top, w, 1.0), ink::LINE);
    let bar = (footer_top, h - footer_top);
    let button_top = bar.0 + (bar.1 - BUTTON_H * s) / 2.0;
    let mut end = right;
    if let Some(k) = view.reset_keys.as_ref().filter(|_| view.buttons.is_empty()) {
        let lit = Lit { focused: false, hovered: view.hover == Some(Spot::ResetPage) };
        let named = (Some((k.page.as_str(), pad_keys)), f.tr("Reset tab"));
        let b = button(&mut c, &f, s, end, button_top, named, ButtonKind::Ghost, lit);
        layout.reset_page = Some(b);
        end = b.x0 - 14.0 * s;
    }
    // The buttons share at most half the bar, the keys the rest; a longer label is cut.
    let most = (w - 2.0 * PAD_X * s) / 2.0 / view.buttons.len().max(1) as f32 - 12.0 * s;
    let mut boxes = vec![Rect::new(0.0, 0.0, 0.0, 0.0); view.buttons.len()];
    for (i, (text, kind)) in view.buttons.iter().enumerate().rev() {
        let text = fit(f.hint_on, text, most - 2.0 * BUTTON_PAD * s);
        let lit = Lit { focused: view.button == Some(i), hovered: view.hover == Some(Spot::Button(i)) };
        let b = button(&mut c, &f, s, end, button_top, (None, &text), *kind, lit);
        boxes[i] = b;
        end = b.x0 - 12.0 * s;
    }
    layout.buttons = boxes;
    let hints_end = hints(&mut c, &f, s, left, bar, view.device, end - 8.0 * s);
    if let Some((note, good)) = &view.note {
        let text = fit(f.hint, note, (end - hints_end - 20.0 * s).max(0.0));
        let ink = if *good { ink::OK } else { ink::WARN };
        c.text_right(f.hint, end - 4.0 * s, baseline(f.hint, bar.0, bar.1), &text, ink);
    }
    (c, Footer { hints_end, buttons_left: end }, layout)
}

/// The frame rate, at the right of the line over the page; where it starts.
fn paint_fps(c: &mut Canvas, f: &Fonts, s: f32, live: &Live, b: &Rect) -> f32 {
    let figure = live.fps.filter(|v| *v > 0.0).map_or_else(|| "\u{2013}".to_owned(), |v| format!("{v:.0}"));
    let base = baseline(f.figure, b.y0, b.h());
    let unit = c.text_right(f.hint, b.x1, base, "fps", ink::MUTED);
    c.text_right(f.figure, unit - 6.0 * s, base, &figure, ink::TEXT)
}

/// The page's rows in the panel `b`, as many as fit from the first that shows the picked one.
fn paint_list(c: &mut Canvas, f: &Fonts, s: f32, view: &MenuView, b: Rect, layout: &mut Layout) {
    use size::*;
    c.round_rect(b, R_PANEL * s, ink::PANEL);
    c.outline(b, R_PANEL * s, 1.0, ink::LINE);
    let inner = b.inset(PANEL_PAD * s);
    let heights: Vec<f32> = view.entries.iter().map(|e| entry_height(e, f, s, inner.w() - 4.0 * s)).collect();
    let held = view.first.map(|first| window_from(&heights, first, inner.h()));
    let (first, last) = held
        .filter(|&(first, last)| view.selected.is_none_or(|s| (first..last).contains(&s)))
        .unwrap_or_else(|| window(&heights, view.from, view.selected, inner.h()));
    // (No heading at the foot without a row of its own.)
    let last = match view.entries[..last].last() {
        Some(Entry::Group(..)) if last < view.entries.len() && last > first + 1 => last - 1,
        _ => last,
    };
    layout.list = Some(b);
    (layout.first, layout.last) = (first, last);
    let more = first > 0 || last < view.entries.len();
    // Room on the right for the scroll bar where there is one.
    let right = if more { inner.x1 - 4.0 * s } else { inner.x1 };
    let mut y = inner.y0;
    for (i, entry) in view.entries.iter().enumerate().take(last).skip(first) {
        let row = Rect::new(inner.x0, y, right - inner.x0, heights[i]);
        y += heights[i];
        let setting = match entry {
            Entry::Group(name, all) => {
                let (left, base) = (row.x0 + ROW_PAD * s, row.y1 - 9.0 * s);
                let end = if all.is_empty() {
                    row.x1 - ROW_PAD * s
                } else {
                    c.text_right(f.hint, row.x1 - ROW_PAD * s, base, all, ink::MUTED) - 12.0 * s
                };
                c.text(f.hint_on, left, base, &fit(f.hint_on, name, (end - left).max(0.0)), ink::SUB);
                continue;
            }
            Entry::Text(text) => {
                let mut at = row.y0 + 7.0 * s;
                for l in text_lines(f, s, text, inner.w() - 4.0 * s) {
                    c.text(f.hint, row.x0 + ROW_PAD * s, at + f.hint.ascent as f32, &l, ink::MUTED);
                    at += text_line(f);
                }
                continue;
            }
            Entry::Setting(setting) => setting,
        };
        let picked = view.selected == Some(i);
        let hovered = view.hover == Some(Spot::Entry(i));
        if i > first && matches!(view.entries.get(i - 1), Some(Entry::Setting(_))) {
            c.rect(Rect::new(row.x0 + ROW_PAD * s, row.y0, row.w() - 2.0 * ROW_PAD * s, 1.0), ink::LINE);
        }
        let lit = Rect { x0: row.x0, y0: row.y0 + 2.0, x1: row.x1, y1: row.y1 - 1.0 };
        if picked {
            // As the launcher marks the tab it shows: a lighter box and a cream edge.
            c.round_rect(lit, R_CONTROL * s, ink::PICKED);
            let bar = (2.0 * s).round().max(2.0);
            c.round_rect(Rect::new(lit.x0, lit.y0 + 9.0 * s, bar, lit.h() - 18.0 * s), bar / 2.0, ink::CREAM);
        } else if hovered {
            c.round_rect(lit, R_CONTROL * s, ink::HOVER);
        }
        layout.cards.push((i, row));
        paint_setting(c, f, s, row, setting, picked || hovered, i, layout);
    }
    if more {
        let total: f32 = heights.iter().sum::<f32>().max(1.0);
        let before: f32 = heights[..first].iter().sum();
        let shown: f32 = heights[first..last].iter().sum();
        let track = inner.h();
        let (from, tall) = (track * before / total, (track * shown / total).max(24.0 * s));
        // At the end the bar ends with the list, whatever the rows left off the last screen.
        let from = if last == view.entries.len() { track - tall } else { from.min(track - tall) };
        let wide = (4.0 * s).round().max(3.0);
        c.round_rect(Rect::new(b.x1 - 3.0 * s - wide, inner.y0 + from, wide, tall), wide / 2.0, ink::OFF);
    }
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

/// The launcher's gradient (`--stops` of its Sunset theme), `t` from 0 to 1 across what it paints.
fn sunset(t: f32) -> Rgba {
    const STOPS: [(f32, Rgba); 5] = [
        (0.0, [0x0a, 0x6e, 0xd7, 255]),
        (0.27, [0x8b, 0x54, 0xca, 255]),
        (0.55, [0xe2, 0x36, 0xaa, 255]),
        (0.73, [0xf9, 0x48, 0x8c, 255]),
        (1.0, [0xfc, 0x72, 0x4f, 255]),
    ];
    let t = t.clamp(0.0, 1.0);
    let after = STOPS.iter().position(|&(at, _)| t <= at).unwrap_or(STOPS.len() - 1).max(1);
    let ((from, a), (to, b)) = (STOPS[after - 1], STOPS[after]);
    mix(a, b, (t - from) / (to - from))
}

/// The pages across `(left, right)` in a band `height` high, as the launcher's pages (`TopBar.svelte`): the one shown
/// in full ink over a line in the logo's colours. Too many to fit: the strip scrolls to the page shown.
fn paint_tabs(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    view: &MenuView,
    (left, right): (f32, f32),
    height: f32,
    layout: &mut Layout,
) {
    // (Closer together before any of them goes off the strip.)
    let named: f32 = view.pages.iter().map(|t| f.control_on.measure(t) as f32 + 2.0 * s).sum();
    let room = (right - left - named) / (2.0 * view.pages.len().max(1) as f32);
    let pad = (size::SEG_PAD * s).min(room.max(6.0 * s));
    let widths: Vec<f32> = view.pages.iter().map(|t| f.control_on.measure(t) as f32 + 2.0 * pad + 2.0 * s).collect();
    let arrow = 14.0 * s;
    let scrolled = widths.iter().sum::<f32>() > right - left + 0.5;
    let (from, to) = if scrolled { (left + arrow, right - arrow) } else { (left, right) };
    let (first, shift) = strip(&widths, view.page, to - from);
    let pill_h = 28.0 * s;
    let top = (height - pill_h) / 2.0;
    let mut x = from + shift;
    let mut boxes = Vec::new();
    for (i, wide) in widths.iter().enumerate() {
        let b = Rect::new(x, top, *wide, pill_h);
        x += wide;
        // Off the strip: no box for the mouse.
        boxes.push((i >= first && b.x1 <= to + 0.5).then_some(b));
    }
    for (i, (name, b)) in view.pages.iter().zip(&boxes).enumerate() {
        let Some(b) = b else { continue };
        let on = i == view.page;
        if on {
            let line = Rect::new(b.x0 + pad, b.y1 + s, b.w() - 2.0 * pad, (3.0 * s).round().max(2.0)).snapped();
            c.shape(line, line.h() / 2.0, (line.y0, line.y1), |x| sunset((x as f32 + 0.5 - line.x0) / line.w().max(1.0)));
        }
        let ink = if on || view.hover == Some(Spot::Tab(i)) {
            ink::TEXT
        } else {
            ink::MUTED
        };
        c.text(f.control_on, b.x0 + pad + s, baseline(f.control_on, b.y0, b.h()), name, ink);
    }
    if scrolled {
        let mid = height / 2.0;
        if first > 0 {
            chevron(c, s, left + 2.0 * s, mid, false, ink::MUTED);
        }
        if boxes.last().is_some_and(Option::is_none) {
            chevron(c, s, right - 2.0 * s, mid, true, ink::MUTED);
        }
    }
    layout.tabs = boxes.into_iter().map(|b| b.unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))).collect();
}

/// The card of the video memory in use against its budget, at the top of `b` (its bar amber past 90 %, red past it
/// all); where it ends.
fn paint_memory(c: &mut Canvas, f: &Fonts, s: f32, live: &Live, b: Rect) -> f32 {
    use size::*;
    let b = Rect { y1: b.y0 + 64.0 * s, ..b };
    c.round_rect(b, R_CARD * s, ink::CARD);
    c.outline(b, R_CARD * s, 1.0, ink::LINE);
    let (left, right) = (b.x0 + CARD_PAD * s, b.x1 - CARD_PAD * s);
    let base = baseline(f.control_on, b.y0 + 12.0 * s, 20.0 * s);
    c.text(f.control_on, left, base, f.tr("Video memory"), ink::TEXT);
    let Some((used, budget)) = live.vram.filter(|v| v.1 > 0) else {
        c.text_right(f.hint, right, base, f.tr("No figures yet"), ink::SUB);
        return b.y1;
    };
    let gb = |mb: u64| format!("{:.1}", mb as f32 / 1024.0).replace('.', f.tr("."));
    let of = format!(" / {} {}", gb(budget), f.tr("GB"));
    let x = c.text_right(f.control, right, base, &of, ink::MUTED);
    c.text_right(f.control_on, x, base, &gb(used), ink::TEXT);
    let share = used as f32 / budget as f32;
    let tall = (RANGE_H * s).round().max(3.0);
    let track = Rect::new(left, (b.y1 - 18.0 * s).round(), right - left, tall);
    c.round_rect(track, tall / 2.0, ink::OFF);
    let filled = (track.w() * share.clamp(0.0, 1.0)).max(tall);
    c.round_rect(Rect::new(left, track.y0, filled, tall), tall / 2.0, ink::memory(share));
    b.y1
}

/// The card that only tells ([`Aside`]), at the top of `b` and as high as its lines; where it ends. What is off is
/// said in the quieter ink.
fn paint_aside(c: &mut Canvas, f: &Fonts, s: f32, aside: &Aside, b: Rect) -> f32 {
    use size::*;
    let fact_h = (26.0 * s).round();
    let title_line = f.title.height() as f32;
    let tall = 2.0 * CARD_PAD * s + title_line + 8.0 * s + aside.facts.len() as f32 * fact_h;
    let b = Rect { y1: (b.y0 + tall).min(b.y1), ..b };
    c.round_rect(b, R_CARD * s, ink::CARD);
    c.outline(b, R_CARD * s, 1.0, ink::LINE);
    let (left, right) = (b.x0 + CARD_PAD * s, b.x1 - CARD_PAD * s);
    let mut y = b.y0 + CARD_PAD * s;
    c.text(f.title, left, y + f.title.ascent as f32, &fit(f.title, &aside.title, right - left), ink::TEXT);
    y += title_line + 8.0 * s;
    for (name, value, on) in &aside.facts {
        c.rect(Rect::new(left, y, right - left, 1.0), ink::LINE);
        let base = baseline(f.hint, y, fact_h);
        let (font, ink) = if *on { (f.hint_on, ink::TEXT) } else { (f.hint, ink::SUB) };
        let x = c.text_right(font, right, base, value, ink);
        c.text(f.hint, left, base, &fit(f.hint, name, (x - left - 12.0 * s).max(0.0)), ink::MUTED);
        y += fact_h;
    }
    b.y1
}

/// The card of the picked setting, at the top of `b` and as high as what it says: its name, what it does, what is known
/// of it, how it stands, and the button back to its default when it is not at it. While a value is picked from the
/// list, the choices stand in place of the facts.
fn paint_detail(c: &mut Canvas, f: &Fonts, s: f32, view: &MenuView, b: Rect, layout: &mut Layout) {
    use size::*;
    let Some(detail) = &view.detail else { return };
    let (left, right) = (b.x0 + CARD_PAD * s, b.x1 - CARD_PAD * s);
    let width = right - left;
    let line = text_line(f);
    let title_line = f.title.height() as f32;
    let fact_h = (26.0 * s).round();
    let choosing = !detail.choices.is_empty();
    let title = wrap_at_most(f.title, &detail.title, width, 2);
    let text = wrap_at_most(f.hint, &detail.text, width, if choosing { 3 } else { 8 });
    let status: Vec<(Vec<String>, Tone)> = detail
        .status
        .iter()
        .filter(|_| !choosing)
        .map(|(t, tone)| (wrap_at_most(f.hint, t, width - 14.0 * s, 5), *tone))
        .collect();
    // Its height first: the card is no larger than what it says.
    let gap = 12.0 * s;
    let mut tall = 2.0 * CARD_PAD * s + title.len() as f32 * title_line;
    if !text.is_empty() {
        tall += 6.0 * s + text.len() as f32 * line;
    }
    let mut shown = 0;
    if choosing {
        tall += gap;
        shown = (((b.h() - tall) / fact_h).floor().max(1.0) as usize).min(detail.choices.len());
        tall += shown as f32 * fact_h;
    } else {
        if !detail.facts.is_empty() {
            tall += gap + detail.facts.len() as f32 * fact_h;
        }
        for (lines, _) in &status {
            tall += 8.0 * s + lines.len() as f32 * line;
        }
        if detail.reset {
            tall += gap + BUTTON_H * s;
        }
    }
    let b = Rect { y1: (b.y0 + tall).min(b.y1), ..b };
    c.round_rect(b, R_CARD * s, ink::CARD);
    c.outline(b, R_CARD * s, 1.0, ink::LINE);

    let mut y = b.y0 + CARD_PAD * s;
    for l in &title {
        c.text(f.title, left, y + f.title.ascent as f32, l, ink::TEXT);
        y += title_line;
    }
    if !text.is_empty() {
        y += 6.0 * s;
        for l in &text {
            c.text(f.hint, left, y + f.hint.ascent as f32, l, ink::MUTED);
            y += line;
        }
    }
    y += gap;
    if choosing {
        let list = Rect { x0: left - 6.0 * s, y0: y, x1: right + 6.0 * s, y1: b.y1 };
        paint_choices(c, f, s, detail, list, shown, fact_h);
        return;
    }
    if detail.facts.is_empty() {
        y -= gap;
    }
    for (name, value) in &detail.facts {
        c.rect(Rect::new(left, y, width, 1.0), ink::LINE);
        let base = baseline(f.hint, y, fact_h);
        let end = c.text(f.hint, left, base, name, ink::MUTED);
        let room = (right - end - 12.0 * s).max(0.0);
        c.text_right(f.hint_on, right, base, &fit(f.hint_on, value, room), ink::TEXT);
        y += fact_h;
    }
    for (lines, tone) in &status {
        y += 8.0 * s;
        let (dot, ink) = match tone {
            Tone::Ok => (ink::OK, ink::MUTED),
            Tone::Warn => (ink::WARN, ink::WARN),
            Tone::Info => (ink::SUB, ink::MUTED),
        };
        c.dot(left + 3.0 * s, y + f.hint.ascent as f32 * 0.62, 3.0 * s, dot);
        for l in lines {
            c.text(f.hint, left + 14.0 * s, y + f.hint.ascent as f32, l, ink);
            y += line;
        }
    }
    if detail.reset {
        y += gap;
        let key = view.reset_keys.as_ref().map(|k| (k.default.as_str(), view.device == Device::Pad));
        let bare = button_width(f, s, key.map(|k| k.0), "");
        let words = fit(f.hint_on, f.tr("Back to default"), width - bare);
        let wide = button_width(f, s, key.map(|k| k.0), &words);
        let lit = Lit { focused: false, hovered: view.hover == Some(Spot::Reset) };
        layout.reset = Some(button(c, f, s, left + wide, y, (key, &words), ButtonKind::Ghost, lit));
    }
}

/// The choices of the setting a value is picked for, `shown` of them around the one the cursor is on, `tall` each, as
/// the launcher's lists show theirs.
fn paint_choices(c: &mut Canvas, f: &Fonts, s: f32, detail: &Detail, b: Rect, shown: usize, tall: f32) {
    let many = detail.choices.len();
    let start = detail.chosen.map_or(0, |k| k.saturating_sub(shown / 2)).min(many - shown);
    let (left, right) = (b.x0 + 10.0 * s, b.x1 - 10.0 * s);
    let mut y = b.y0;
    for (k, choice) in detail.choices.iter().enumerate().skip(start).take(shown) {
        let on = detail.chosen == Some(k);
        let ink = if on { ink::INK } else { ink::MUTED };
        if on {
            c.round_rect(Rect::new(b.x0, y, b.w(), tall - 1.0), size::R_PILL * s, ink::CREAM);
        }
        let arrow = more_mark(k, start, shown, many);
        let room = right - left - if arrow.is_some() { 16.0 * s } else { 0.0 };
        let atlas = if on { f.control_on } else { f.control };
        let faded = detail.disabled.get(k).copied().unwrap_or(false);
        let base = baseline(atlas, y, tall - 1.0);
        c.text(atlas, left, base, &fit(atlas, choice, room), if faded { ink::dim(ink) } else { ink });
        if let Some(arrow) = arrow {
            c.text_right(f.control, right, base, arrow, ink);
        }
        y += tall;
    }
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

/// Where a control is painted: its right edge and the middle of its row, its entry, and whether its row is lit.
#[derive(Clone, Copy)]
struct At {
    right: f32,
    mid: f32,
    entry: usize,
    lit: bool,
}

/// A setting's row: its name, the dot of one that is not at its default, the words under them, and its control at the
/// right. Where the control's parts are goes into `layout` under the row's entry.
#[allow(clippy::too_many_arguments)]
fn paint_setting(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    row: Rect,
    setting: &Setting,
    lit: bool,
    entry: usize,
    layout: &mut Layout,
) {
    use size::*;
    let (left, right) = (row.x0 + ROW_PAD * s, row.x1 - ROW_PAD * s);
    let mid = (row.y0 + row.h() / 2.0 + 0.5).round();
    let at = At { right, mid, entry, lit };
    let control = match setting.control {
        Control::Info => {
            let text = fit(f.control_on, &setting.shown, (right - left) * 0.5);
            c.text_right(f.control_on, right, baseline(f.control_on, mid - 10.0 * s, 20.0 * s), &text, ink::SUB)
        }
        Control::Switch => paint_switch(c, s, at, setting, layout),
        Control::Slider => paint_slider(c, f, s, at, setting, layout),
        Control::Choice => match segments(f, s, setting) {
            Some(widths) => paint_segments(c, f, s, at, setting, &widths, layout),
            None => paint_field(c, f, s, at, setting, None, layout),
        },
        Control::Level { from } => {
            let levels = setting.values.len().saturating_sub(from);
            let gauge = (2..=MOST_LEVELS).contains(&levels).then_some(from);
            paint_field(c, f, s, at, setting, gauge, layout)
        }
        Control::Button | Control::Main => {
            let state = Lit { focused: false, hovered: lit };
            let text = fit(f.hint_on, &setting.shown, FIELD_W * s);
            let kind = if setting.control == Control::Main { ButtonKind::Primary } else { ButtonKind::Ghost };
            let b = button(c, f, s, right, mid - BUTTON_H * s / 2.0, (None, &text), kind, state);
            layout.choices.push((entry, 0, b));
            b.x0
        }
        Control::Fold { open } => {
            let ink = if lit { ink::TEXT } else { ink::MUTED };
            let x = right - 8.0 * s;
            if open {
                let (d, w) = (2.2 * s, 4.4 * s);
                c.polyline(&[(x - w, mid - d), (x, mid + d), (x + w, mid - d)], (1.6 * s).max(1.1), ink);
            } else {
                chevron(c, s, x, mid, true, ink);
            }
            right - 16.0 * s
        }
        Control::Text => {
            let b = Rect::new(right - FIELD_W * s, mid - FIELD_H * s / 2.0, FIELD_W * s, FIELD_H * s).snapped();
            c.round_rect(b, R_CONTROL * s, if lit { ink::FIELD_HOVER } else { ink::FIELD });
            c.outline(b, R_CONTROL * s, 1.0, ink::LINE);
            let text = fit(f.control_on, &setting.shown, b.w() - 24.0 * s);
            c.text(f.control_on, b.x0 + 12.0 * s, baseline(f.control_on, b.y0, b.h()), &text, ink::TEXT);
            layout.choices.push((entry, 0, b));
            b.x0
        }
        Control::Key => {
            let wide = (f.control_on.measure(&setting.shown) as f32 + 24.0 * s).clamp(KEY_BOX * s, FIELD_W * s);
            let b = Rect::new(right - wide, mid - BUTTON_H * s / 2.0, wide, BUTTON_H * s).snapped();
            c.round_rect(b, R_CONTROL * s, if lit { ink::FIELD_HOVER } else { ink::FIELD });
            c.outline(b, R_CONTROL * s, 1.0, ink::LINE);
            let text = fit(f.control_on, &setting.shown, wide - 16.0 * s);
            let x = b.x0 + (wide - f.control_on.measure(&text) as f32) / 2.0;
            c.text(f.control_on, x, baseline(f.control_on, b.y0, b.h()), &text, ink::TEXT);
            b.x0
        }
    };
    let dot = if setting.changed { 17.0 * s } else { 0.0 };
    let room = control - 18.0 * s - left;
    let label = fit(f.label, &setting.label, (room - dot).max(40.0 * s));
    let ink = if setting.idle && !lit { ink::MUTED } else { ink::TEXT };
    // (Two lines are in the middle of the row together.)
    let mid = if setting.under.is_some() { (mid - 8.0 * s).round() } else { mid };
    let end = c.text(f.label, left, baseline(f.label, mid - 10.0 * s, 20.0 * s), &label, ink);
    if setting.changed {
        c.dot(end + 11.0 * s, mid, 3.0 * s, ink::PINK);
    }
    if let Some((words, tone)) = &setting.under {
        let ink = if *tone == Tone::Warn { ink::WARN } else { ink::MUTED };
        let base = baseline(f.hint, mid + 9.0 * s, 16.0 * s);
        c.text(f.hint, left, base, &fit(f.hint, words, room.max(40.0 * s)), ink);
    }
}

/// The launcher's switch (`Switch.svelte`) ending at `right` with its middle at `mid`, faded where it cannot be used; its
/// box.
pub(crate) fn switch(c: &mut Canvas, s: f32, (right, mid): (f32, f32), on: bool, usable: bool) -> Rect {
    use size::*;
    let b = Rect::new(right - SWITCH_W * s, mid - SWITCH_H * s / 2.0, SWITCH_W * s, SWITCH_H * s).snapped();
    let faded = |ink: Rgba| if usable { ink } else { ink::dim(ink) };
    let half = b.h() / 2.0;
    c.round_rect(b, half, faded(if on { ink::CREAM } else { ink::OFF }));
    let x = if on { b.x1 - half } else { b.x0 + half };
    c.dot(x, b.y0 + half, SWITCH_KNOB * s / 2.0, faded(if on { ink::INK } else { ink::WHITE }));
    b
}

/// A setting's switch ([`switch`]); where it starts. A click takes the other state.
fn paint_switch(c: &mut Canvas, s: f32, at: At, setting: &Setting, layout: &mut Layout) -> f32 {
    let on = setting.chosen == Some(1);
    let other = usize::from(!on);
    let b = switch(c, s, (at.right, at.mid), on, !setting.is_disabled(other));
    layout.choices.push((at.entry, other, b.inset(-6.0 * s)));
    b.x0
}

/// The launcher's slider and its number (`SettingRow.svelte`, `.rng`); where it starts.
fn paint_slider(c: &mut Canvas, f: &Fonts, s: f32, at: At, setting: &Setting, layout: &mut Layout) -> f32 {
    use size::*;
    let steps = setting.values.len();
    let base = baseline(f.control_on, at.mid - 10.0 * s, 20.0 * s);
    c.text_right(f.control_on, at.right, base, &setting.shown, ink::TEXT);
    let widest = setting.values.iter().map(|v| f.control_on.measure(v)).max().unwrap_or(0) as f32;
    let number = widest.max((FIELD_W - RANGE_W - 12.0) * s);
    let tall = (RANGE_H * s).round().max(2.0);
    let x1 = at.right - number - 12.0 * s;
    let track = Rect::new(x1 - RANGE_W * s, (at.mid - tall / 2.0).round(), RANGE_W * s, tall).snapped();
    c.round_rect(track, tall / 2.0, ink::OFF);
    let share = setting.chosen.unwrap_or(0) as f32 / steps.saturating_sub(1).max(1) as f32;
    let x = track.x0 + track.w() * share;
    if share > 0.0 {
        c.round_rect(Rect { x1: x, ..track }, tall / 2.0, ink::CREAM);
    }
    let (cy, thumb) = (track.y0 + tall / 2.0, RANGE_THUMB * s / 2.0);
    c.dot(x, cy, thumb + 4.0 * s, ink::THUMB_RING);
    c.dot(x, cy, thumb, ink::WHITE);
    layout.sliders.push(Slide { entry: at.entry, steps, track });
    track.x0 - thumb
}

/// The widths of a choice's segments, when they fit side by side.
fn segments(f: &Fonts, s: f32, setting: &Setting) -> Option<Vec<f32>> {
    let widths: Vec<f32> =
        setting.values.iter().map(|v| f.control_on.measure(v) as f32 + 2.0 * size::SEG_PAD * s).collect();
    // (Neither chosen nor said: a question, its answers side by side with none lit.)
    let known = setting.chosen.is_some() || setting.shown.is_empty();
    (known && segmented_fits(&widths, size::SEG_GAP * s, size::SEG_MOST * s)).then_some(widths)
}

/// Whether choices `widths` wide (each with its padding) fit a segmented
/// control at most `room` wide: six at most.
pub fn segmented_fits(widths: &[f32], gap: f32, room: f32) -> bool {
    !widths.is_empty()
        && widths.len() <= 6
        && widths.iter().sum::<f32>() + gap * (widths.len() as f32 + 1.0) <= room
}

/// The launcher's segmented control (`Segmented.svelte`); where it starts.
fn paint_segments(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    at: At,
    setting: &Setting,
    widths: &[f32],
    layout: &mut Layout,
) -> f32 {
    use size::*;
    let gap = SEG_GAP * s;
    let total = widths.iter().sum::<f32>() + gap * (widths.len() as f32 + 1.0);
    let b = Rect::new(at.right - total, at.mid - SEG_H * s / 2.0, total, SEG_H * s).snapped();
    c.round_rect(b, R_CONTROL * s, ink::TRACK);
    let mut x = b.x0 + gap;
    for (i, (v, wide)) in setting.values.iter().zip(widths).enumerate() {
        let on = setting.chosen == Some(i);
        let seg = Rect::new(x, b.y0 + gap, *wide, b.h() - 2.0 * gap);
        if on {
            c.round_rect(seg, R_KNOB * s, ink::CREAM);
        }
        let atlas = if on { f.control_on } else { f.control };
        // (Before a question is answered, neither answer is the quiet one.)
        let ink = match setting.chosen {
            _ if on => ink::INK,
            Some(_) => ink::MUTED,
            None => ink::TEXT,
        };
        let ink = if setting.is_disabled(i) { ink::dim(ink) } else { ink };
        let text_x = x + (wide - atlas.measure(v) as f32) / 2.0;
        c.text(atlas, text_x, baseline(atlas, seg.y0, seg.h()), v, ink);
        layout.choices.push((at.entry, i, seg));
        x += wide + gap;
    }
    b.x0
}

/// `‹ value ›` in the box of the launcher's lists (`Select.svelte`), one width for all; where it starts. With `gauge`,
/// the levels from that value on stand under it, filled up to the chosen one, each taken by a click. An arrow with
/// nothing past it that can be chosen is faded.
fn paint_field(
    c: &mut Canvas,
    f: &Fonts,
    s: f32,
    at: At,
    setting: &Setting,
    gauge: Option<usize>,
    layout: &mut Layout,
) -> f32 {
    use size::*;
    let b = Rect::new(at.right - FIELD_W * s, at.mid - FIELD_H * s / 2.0, FIELD_W * s, FIELD_H * s).snapped();
    c.round_rect(b, R_CONTROL * s, if at.lit { ink::FIELD_HOVER } else { ink::FIELD });
    c.outline(b, R_CONTROL * s, 1.0, ink::LINE);
    let side = 30.0 * s;
    let many = setting.values.len();
    let cy = (b.y0 + b.y1) / 2.0;
    let arrow = |past: bool| if past { ink::MUTED } else { ink::dim(ink::SUB) };
    let open = |mut to: std::ops::Range<usize>| to.any(|i| !setting.is_disabled(i));
    chevron(c, s, b.x0 + side / 2.0, cy, false, arrow(setting.chosen.is_none_or(|k| open(0..k))));
    chevron(c, s, b.x1 - side / 2.0, cy, true, arrow(setting.chosen.is_none_or(|k| open(k + 1..many))));
    layout.steps.push((at.entry, -1, Rect { x1: b.x0 + side, ..b }));
    layout.steps.push((at.entry, 1, Rect { x0: b.x1 - side, ..b }));
    let middle = Rect { x0: b.x0 + side, x1: b.x1 - side, ..b };
    let text = fit(f.control_on, &setting.shown, middle.w());
    let x = middle.x0 + (middle.w() - f.control_on.measure(&text) as f32) / 2.0;
    let dimmed = setting.chosen.is_some_and(|k| setting.is_disabled(k));
    let ink = if dimmed { ink::dim(ink::TEXT) } else { ink::TEXT };
    let text_h = if gauge.is_some() { b.h() - 9.0 * s } else { b.h() };
    c.text(f.control_on, x, baseline(f.control_on, b.y0, text_h), &text, ink);
    if let Some(from) = gauge {
        let levels = many - from;
        let gap = 3.0 * s;
        let wide = (middle.w() + gap) / levels as f32;
        let tall = (3.0 * s).round().max(2.0);
        let y = (b.y1 - 6.0 * s).round() - tall;
        for k in 0..levels {
            let x0 = middle.x0 + k as f32 * wide;
            let filled = setting.chosen.is_some_and(|at| at >= from + k);
            let mark = Rect::new(x0, y, wide - gap, tall);
            c.round_rect(mark, tall / 2.0, if filled { ink::PINK } else { ink::OFF });
            layout.choices.push((at.entry, from + k, Rect { x0, x1: x0 + wide, ..b }));
        }
    }
    b.x0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    fn setting(values: &[&str], chosen: usize, control: Control) -> Setting {
        Setting {
            label: "Window shape".into(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            chosen: Some(chosen),
            shown: values[chosen].into(),
            control,
            ..Default::default()
        }
    }

    const LEVELS: [&str; 5] = ["Auto", "Low", "Medium", "High", "Ultra"];

    /// A page with one row of each control.
    fn view() -> MenuView {
        MenuView {
            pages: vec!["Picture".into(), "Display".into(), "Tools".into()],
            page: 1,
            lead: "How the game's picture is shown".into(),
            entries: vec![
                Entry::Group("Window".into(), String::new()),
                Entry::Setting(setting(&["16:9", "21:9", "32:9", "Screen"], 0, Control::Choice)),
                Entry::Setting(setting(
                    &["Default (K)", "K transformer", "J transformer", "M transformer", "L transformer", "x", "y"],
                    1,
                    Control::Choice,
                )),
                Entry::Setting(setting(&["Off", "On"], 1, Control::Switch)),
                Entry::Setting(setting(&["0", "1", "2", "3", "4"], 2, Control::Slider)),
                Entry::Setting(setting(&LEVELS, 3, Control::Level { from: 1 })),
                Entry::Setting(setting(&["Choose..."], 0, Control::Button)),
                Entry::Setting(setting(&["Left Ctrl"], 0, Control::Key)),
            ],
            selected: Some(1),
            buttons: vec![("No".into(), ButtonKind::Ghost), ("Apply".into(), ButtonKind::Primary)],
            detail: Some(Detail {
                title: "Window shape".into(),
                text: "The shape of the game's window.".into(),
                facts: vec![("Default".into(), "16:9".into())],
                status: vec![("Applies at the next start".into(), Tone::Warn)],
                reset: true,
                ..Default::default()
            }),
            reset_keys: Some(ResetKeys { default: "Space".into(), page: "F".into() }),
            ..Default::default()
        }
    }

    fn laid(v: &MenuView, s: f32) -> Layout {
        paint_scaled(v, s, &mut Type::new(Box::new(Dots))).2
    }

    fn centre(r: &Rect) -> (f32, f32) {
        ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0)
    }

    fn at_centre(l: &Layout, r: &Rect) -> Option<Hit> {
        let (x, y) = centre(r);
        hit(l, x, y)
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

    /// The words under a name and at a heading's right are drawn, and move nothing the mouse is on.
    #[test]
    fn quiet_words_leave_every_part_where_it_was() {
        let plain = view();
        let mut told = view();
        for entry in &mut told.entries {
            match entry {
                Entry::Group(_, all) => *all = "Live".into(),
                Entry::Setting(set) => set.under = Some(("At the next start".into(), Tone::Info)),
                Entry::Text(_) => {}
            }
        }
        for s in [0.5, 1.0, 1.6] {
            let paint = |v: &MenuView| paint_scaled(v, s, &mut Type::new(Box::new(Dots)));
            let ((a, _, before), (b, _, after)) = (paint(&plain), paint(&told));
            assert_eq!(before, after);
            assert!(a.px != b.px);
        }
    }

    /// A list that is cut under a heading leaves the heading for the next screenful.
    #[test]
    fn no_heading_is_alone_at_the_foot() {
        let mut v = view();
        let row = |name: &str| Entry::Setting(Setting { label: name.to_owned(), ..Default::default() });
        v.entries = (0..40)
            .map(|i| if i % 4 == 0 { Entry::Group(format!("Group {i}"), String::new()) } else { row("Row") })
            .collect();
        for selected in (0..40).filter(|i| i % 4 != 0) {
            v.selected = Some(selected);
            let layout = laid(&v, 1.0);
            assert!((layout.first..layout.last).contains(&selected));
            let foot = &v.entries[layout.last - 1];
            assert!(matches!(foot, Entry::Setting(_)), "{selected}: {}..{}", layout.first, layout.last);
        }
    }

    /// Held, the list stays whichever row in view is picked; one that is not in view is gone to all the same.
    #[test]
    fn a_held_list_stays_where_it_is() {
        let mut v = view();
        v.entries = (0..40).map(|i| Entry::Setting(Setting { label: format!("Row {i}"), ..Default::default() })).collect();
        (v.first, v.selected) = (Some(12), Some(12));
        let layout = laid(&v, 1.0);
        assert_eq!(layout.first, 12);
        for picked in layout.first..layout.last {
            v.selected = Some(picked);
            assert_eq!(laid(&v, 1.0).cards, layout.cards, "{picked}");
        }
        v.selected = Some(35);
        let layout = laid(&v, 1.0);
        assert!((layout.first..layout.last).contains(&35));
    }

    /// The name of a row that does nothing for now is quieter, and nothing else of it moves.
    #[test]
    fn an_idle_row_is_quieter_and_stays_where_it_was() {
        let mut v = view();
        v.selected = None;
        let mut fonts = Type::new(Box::new(Dots));
        let (before, _, there) = paint_scaled(&v, 1.0, &mut fonts);
        for entry in &mut v.entries {
            if let Entry::Setting(setting) = entry {
                setting.idle = true;
            }
        }
        let (after, _, still) = paint_scaled(&v, 1.0, &mut fonts);
        assert_eq!(there, still);
        assert_ne!(before.px, after.px);
    }

    #[test]
    fn segmented_controls_take_six_short_choices_at_most() {
        assert!(segmented_fits(&[40.0; 6], 2.0, 300.0));
        assert!(!segmented_fits(&[40.0; 7], 2.0, 1000.0), "seven are too many");
        assert!(!segmented_fits(&[200.0, 200.0], 2.0, 300.0), "too wide");
        assert!(!segmented_fits(&[], 2.0, 300.0));
    }

    #[test]
    fn the_window_keeps_the_picked_row_in_view() {
        let h = [10.0; 20];
        let top = |h: &[f32], selected, room| window(h, 0, selected, room);
        assert_eq!(top(&h, None, 55.0), (0, 5));
        assert_eq!(top(&h, Some(3), 55.0), (0, 5));
        // Further down: the picked one, and what comes after it.
        assert_eq!(top(&h, Some(4), 55.0), (1, 6));
        assert_eq!(top(&h, Some(12), 55.0), (9, 14));
        assert_eq!(top(&h, Some(19), 55.0), (15, 20));
        assert_eq!(top(&h, Some(12), 105.0), (5, 15), "two of them where there is room");
        // From where the list is: not moved for one in view, and no more than it takes for another.
        assert_eq!(window(&h, 7, Some(9), 55.0), (7, 12));
        assert_eq!(window(&h, 7, Some(12), 55.0), (9, 14));
        assert_eq!(window(&h, 7, Some(4), 55.0), (3, 8), "up, with the one before it");
        assert_eq!(window(&h, 7, None, 55.0), (7, 12));
        // Down and up again, it is in view at every step, and the list goes with it row by row.
        for from in 0..20 {
            for room in [15.0, 25.0, 55.0, 105.0] {
                let mut was: Option<usize> = None;
                for sel in 0..20 {
                    let (first, end) = window(&h, from, Some(sel), room);
                    assert!((first..end).contains(&sel), "{from} {sel} {room}: {first} {end}");
                    assert!(was.is_none_or(|was| was.abs_diff(first) <= 1), "{from} {sel} {room}: {was:?} {first}");
                    was = Some(first);
                }
            }
        }
        // Mixed heights.
        let mixed = [5.0, 20.0, 20.0, 5.0, 20.0, 20.0];
        let (first, end) = window(&mixed, 0, Some(5), 45.0);
        assert!(first <= 5 && end == 6, "{first} {end}");
    }

    #[test]
    fn the_wheel_scrolls_no_further_than_the_last_row() {
        let h = [10.0; 20];
        assert_eq!(window_from(&h, 0, 55.0), (0, 5));
        assert_eq!(window_from(&h, 7, 55.0), (7, 12));
        assert_eq!(window_from(&h, 99, 55.0), (15, 20), "the last row ends the window");
        assert_eq!(window_from(&[10.0; 3], 2, 55.0), (0, 3), "all fit: from the top");
    }

    #[test]
    fn the_menu_paints_at_its_size_with_its_parts() {
        let mut fonts = Type::new(Box::new(Dots));
        // At the default opacity the window lets a little of the game through; fully opaque, it is its ground.
        let see_through = paint(&view(), 1000, &mut fonts);
        assert!(see_through.at(560, 5)[3] < 255, "not fully opaque by default");
        let view = MenuView { opacity: Some(100), ..view() };
        let c = paint(&view, 1000, &mut fonts);
        assert_eq!((c.w, c.h), (1120, 790));
        assert_eq!(c.at(0, 0)[3], 0, "rounded corner");
        assert_eq!(c.at(560, 5), [18, 15, 21, 255], "the launcher's menu surface");
        let pad = MenuView { device: Device::Pad, ..view };
        assert_eq!(paint(&pad, 1000, &mut fonts).w, 1120);
    }

    #[test]
    fn a_narrow_picture_gets_a_smaller_menu() {
        assert_eq!(scale_for(1920, 1000), 1000.0 * MOST_HIGH / size::HEIGHT, "by the height share");
        assert!(scale_for(800, 1200) * size::WIDTH <= 800.0 * MOST_WIDE);
        for (w, h) in [(1280, 720), (1920, 1080), (2560, 1080), (1024, 768), (3840, 2160)] {
            let s = scale_for(w, h);
            assert!(
                s * size::WIDTH <= w as f32 * MOST_WIDE + 0.5 && s * size::HEIGHT <= h as f32 * MOST_HIGH + 0.5,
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
        assert!(close(on_screen((1920, 1080), (3840, 2160)), on_screen((3840, 2160), (3840, 2160))));
        assert!(close(scale_for_shown(1920, 1080, Some((3840, 2160))), scale_for(3840, 2160) / 2.0));
        // A 3840x2160 buffer in a 1920x1080 window: as a 1920x1080 buffer there.
        assert!(close(on_screen((3840, 2160), (1920, 1080)), on_screen((1920, 1080), (1920, 1080))));
        assert!(close(scale_for_shown(3840, 2160, Some((1920, 1080))), scale_for(1920, 1080) * 2.0));
        // 2560x1440 and 3840x2160 buffers on a 3440x1440 screen: alike, held by the height share, not the width's.
        let a = on_screen((3440, 1440), (3440, 1440));
        assert!(close(a, on_screen((2560, 1440), (3440, 1440))) && close(a, on_screen((3840, 2160), (3440, 1440))));
        assert!(scale_for_shown(3440, 1440, Some((3440, 1440))) * size::WIDTH < 3440.0 * MOST_WIDE);
        // The shares hold in the picture: a 2880-line buffer on a 1440-line screen is not held at the 2.5 ceiling.
        let s = scale_for_shown(5120, 2880, Some((2560, 1440)));
        assert!(close(s, 2.0 * scale_for(2560, 1440)) && s > scale(2880));
        assert!(s * size::HEIGHT <= 2880.0 * MOST_HIGH + 0.5 && s * size::WIDTH <= 5120.0 * MOST_WIDE + 0.5);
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
    fn a_click_on_a_tab_names_its_page_and_one_on_close_closes() {
        let view = view();
        for s in [0.72, 1.0, 2.16] {
            let layout = laid(&view, s);
            assert_eq!(layout.tabs.len(), view.pages.len());
            for (i, tab) in layout.tabs.iter().enumerate() {
                let (x, y) = centre(tab);
                assert_eq!(hit(&layout, x, y), Some(Hit::Tab(i)), "scale {s}");
                assert_eq!(spot(&layout, x, y), Some(Spot::Tab(i)));
            }
            // Left to right, not overlapping, clear of the way out.
            for pair in layout.tabs.windows(2) {
                assert!(pair[0].x1 <= pair[1].x0 + 0.01, "{pair:?}");
            }
            let close = layout.close.expect("the way out");
            assert!(layout.tabs.last().unwrap().x1 <= close.x0);
            assert_eq!(at_centre(&layout, &close), Some(Hit::Close));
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
        v.pages = (0..9).map(|i| format!("A rather long page name {i}")).collect();
        for page in [0, 4, 8] {
            v.page = page;
            let layout = laid(&v, 1.0);
            assert_eq!(layout.tabs.len(), 9);
            let shown: Vec<&Rect> = layout.tabs.iter().filter(|r| r.w() > 0.0).collect();
            assert!(shown.len() < 9, "they do not all fit");
            for r in &shown {
                assert!(r.x0 >= size::PAD_X && r.x1 <= layout.close.unwrap().x0, "{r:?}");
            }
            assert_eq!(at_centre(&layout, &layout.tabs[page]), Some(Hit::Tab(page)), "the page shown is on the strip");
        }
    }

    #[test]
    fn a_click_on_each_control_takes_its_value() {
        let view = view();
        for s in [0.72, 1.0, 2.16] {
            let layout = laid(&view, s);
            assert_eq!(layout.cards.iter().map(|(e, _)| *e).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7]);
            let parts = |entry: usize| -> Vec<(usize, Rect)> {
                layout.choices.iter().filter(|(e, ..)| *e == entry).map(|&(_, v, r)| (v, r)).collect()
            };
            // Segments, a level each of the gauge ("Auto" is none), the switch's other state, the button.
            for (entry, values) in [(1, vec![0, 1, 2, 3]), (3, vec![0]), (5, vec![1, 2, 3, 4]), (6, vec![0])] {
                let got = parts(entry);
                assert_eq!(got.iter().map(|p| p.0).collect::<Vec<_>>(), values, "entry {entry}");
                for (value, r) in got {
                    assert_eq!(at_centre(&layout, &r), Some(Hit::Choice { entry, value }));
                }
            }
            // `‹ value ›`: too many choices for segments, and the gauge's own arrows.
            for entry in [2, 5] {
                let steps: Vec<_> = layout.steps.iter().filter(|(e, ..)| *e == entry).collect();
                assert_eq!(steps.iter().map(|(_, st, _)| *st).collect::<Vec<_>>(), [-1, 1]);
                for &&(entry, step, r) in &steps {
                    assert_eq!(at_centre(&layout, &r), Some(Hit::Step { entry, step }));
                }
                assert!(steps[0].2.x1 <= steps[1].2.x0, "back is left of on");
            }
            assert!(parts(2).is_empty());
            // The name's side of a row is the row.
            let (_, row) = layout.cards[0];
            let (x, y) = (row.x0 + 20.0, (row.y0 + row.y1) / 2.0);
            assert_eq!(hit(&layout, x, y), Some(Hit::Entry(1)));
            assert_eq!(spot(&layout, x, y), Some(Spot::Entry(1)));
            for (i, b) in layout.buttons.iter().enumerate() {
                assert_eq!(at_centre(&layout, b), Some(Hit::Button(i)));
            }
            assert_eq!(at_centre(&layout, &layout.reset.expect("back to the default")), Some(Hit::Reset));
        }
    }

    /// A question's answers stand side by side with none lit, each taken by a click; the button a page is for is filled;
    /// a click on a fold is one on its row.
    #[test]
    fn a_question_a_filled_button_and_a_fold_are_painted_and_clicked() {
        let row = |values: &[&str], shown: &str, control| {
            Entry::Setting(Setting {
                label: "Play?".into(),
                values: values.iter().map(|v| (*v).to_owned()).collect(),
                shown: shown.into(),
                control,
                ..Default::default()
            })
        };
        let mut v = MenuView {
            pages: vec!["Online".into()],
            entries: vec![
                row(&["Yes", "No"], "", Control::Choice),
                row(&["Create"], "Create", Control::Main),
                row(&[""], "", Control::Fold { open: false }),
                row(&["Leave"], "Leave", Control::Button),
            ],
            heading: Some(("Friends".into(), "No answer".into())),
            ..Default::default()
        };
        let mut fonts = Type::new(Box::new(Dots));
        let (c, _, l) = paint_scaled(&v, 1.0, &mut fonts);
        let answers: Vec<Rect> = l.choices.iter().filter(|x| x.0 == 0).map(|x| x.2).collect();
        assert_eq!(answers.len(), 2);
        for (value, b) in answers.iter().enumerate() {
            let (x, y) = centre(b);
            assert_eq!(hit(&l, x, y), Some(Hit::Choice { entry: 0, value }));
        }
        let pixel = |c: &Canvas, x: f32, y: f32| {
            let i = ((y as i32 * c.w + x as i32) * 4) as usize;
            [c.px[i], c.px[i + 1], c.px[i + 2]]
        };
        let cream = [ink::CREAM[0], ink::CREAM[1], ink::CREAM[2]];
        // (Beside the words, inside the box.)
        let ground = |c: &Canvas, b: &Rect| pixel(c, b.x0 + 5.0, (b.y0 + b.y1) / 2.0);
        assert!(answers.iter().all(|b| ground(&c, b) != cream), "none is lit");
        let button = |entry| l.choices.iter().find(|x| x.0 == entry).map(|x| x.2).expect("its button");
        assert_eq!(ground(&c, &button(1)), cream);
        assert_ne!(ground(&c, &button(3)), cream);
        assert!(l.choices.iter().all(|x| x.0 != 2));
        let fold = l.cards.iter().find(|x| x.0 == 2).expect("its row").1;
        for x in [fold.x0 + 4.0, fold.x1 - 20.0] {
            assert_eq!(hit(&l, x, centre(&fold).1), Some(Hit::Entry(2)));
        }
        // Open, warned and with another way out, it is another picture with its parts where they were.
        let Entry::Setting(set) = &mut v.entries[2] else { unreachable!() };
        set.control = Control::Fold { open: true };
        v.heading_warn = true;
        v.way_out = Some("Back to it".into());
        let (after, _, moved) = paint_scaled(&v, 1.0, &mut fonts);
        assert_ne!(after.px, c.px);
        assert_eq!((moved.cards, moved.choices), (l.cards, l.choices));
        assert!(moved.close.expect("the way out").w() > l.close.expect("the way out").w());
    }

    #[test]
    fn a_slider_gives_the_nearest_value_past_its_ends_too() {
        let layout = laid(&view(), 1.0);
        let slide = layout.sliders[0];
        assert_eq!((slide.entry, slide.steps, slide.track.w()), (4, 5, 170.0));
        let (x, y) = centre(&slide.track);
        assert_eq!(hit(&layout, x, y), Some(Hit::Slide { entry: 4, value: 2 }));
        assert_eq!(hit(&layout, x, y + 12.0), Some(Hit::Slide { entry: 4, value: 2 }), "caught beside its line");
        assert_eq!(slide.value_at(slide.track.x0 - 500.0), 0);
        assert_eq!(slide.value_at(slide.track.x1 + 500.0), 4);
        assert_eq!(slide.value_at(slide.track.x0 + 170.0 * 0.3), 1);
    }

    #[test]
    fn every_field_has_one_width_and_one_right_edge() {
        let layout = laid(&view(), 1.0);
        let ends = |entry: usize| {
            let of: Vec<Rect> = layout.steps.iter().filter(|(e, ..)| *e == entry).map(|&(_, _, r)| r).collect();
            (of[0].x0, of[1].x1)
        };
        assert_eq!(ends(2), ends(5));
        assert_eq!(ends(2).1 - ends(2).0, size::FIELD_W);
    }

    #[test]
    fn a_gauge_fills_up_to_the_level_chosen() {
        let mut fonts = Type::new(Box::new(Dots));
        for (chosen, filled) in [(0, 0), (1, 1), (3, 3), (4, 4)] {
            let mut v = view();
            v.entries[5] = Entry::Setting(setting(&LEVELS, chosen, Control::Level { from: 1 }));
            let (c, _, layout) = paint_scaled(&v, 1.0, &mut fonts);
            let pink = layout
                .choices
                .iter()
                .filter(|(e, ..)| *e == 5)
                .filter(|(_, _, r)| c.at(((r.x0 + r.x1) / 2.0) as i32, r.y1 as i32 - 8) == ink::PINK)
                .count();
            assert_eq!(pink, filled, "level {chosen}");
        }
        // Too many levels to tell apart: the value and its arrows only.
        let many: Vec<String> = (0..9).map(|i| i.to_string()).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut v = view();
        v.entries[5] = Entry::Setting(setting(&many, 2, Control::Level { from: 0 }));
        let layout = laid(&v, 1.0);
        assert!(layout.choices.iter().all(|(e, ..)| *e != 5));
        assert_eq!(layout.steps.iter().filter(|(e, ..)| *e == 5).count(), 2);
    }

    #[test]
    fn what_is_on_is_cream_and_a_changed_setting_has_its_pink_dot() {
        let mut fonts = Type::new(Box::new(Dots));
        let mut v = view();
        let (c, _, layout) = paint_scaled(&v, 1.0, &mut fonts);
        let switch = layout.choices.iter().find(|(e, ..)| *e == 3).unwrap().2;
        let y = ((switch.y0 + switch.y1) / 2.0) as i32;
        assert_eq!(c.at(switch.x0 as i32 + 12, y), ink::CREAM, "the launcher's switch");
        let (_, row) = layout.cards[0];
        let pink = |c: &Canvas| {
            let y = ((row.y0 + row.y1) / 2.0) as i32;
            (row.x0 as i32..row.x1 as i32).any(|x| c.at(x, y) == ink::PINK)
        };
        assert!(!pink(&c));
        if let Entry::Setting(set) = &mut v.entries[1] {
            set.changed = true;
        }
        assert!(pink(&paint_scaled(&v, 1.0, &mut fonts).0));
    }

    #[test]
    fn the_page_has_its_reset_button_unless_other_buttons_ask() {
        let mut v = view();
        assert_eq!(laid(&v, 1.0).reset_page, None, "asked something: only the answers");
        v.buttons.clear();
        let layout = laid(&v, 1.0);
        assert_eq!(at_centre(&layout, &layout.reset_page.expect("the button")), Some(Hit::ResetPage));
        v.reset_keys = None;
        assert_eq!(laid(&v, 1.0).reset_page, None);
        // At its default, the setting has no button back to it.
        v.detail.as_mut().unwrap().reset = false;
        assert_eq!(laid(&v, 1.0).reset, None);
    }

    #[test]
    fn a_text_takes_its_lines_and_a_shown_field_is_as_wide_as_the_others() {
        let mut v = view();
        let short = laid(&v, 1.0);
        v.entries.insert(1, Entry::Text("A few words on what the page is for. ".repeat(6)));
        v.entries.insert(2, Entry::Setting(setting(&["AB12-CD34"], 0, Control::Text)));
        v.selected = Some(2);
        let layout = laid(&v, 1.0);
        assert!(layout.cards.iter().all(|(e, _)| *e != 1), "the words are no row");
        assert!(layout.cards[0].1.y0 > short.cards[0].1.y0 + 20.0, "they take their lines");
        let field = layout.choices.iter().find(|(e, ..)| *e == 2).unwrap().2;
        assert_eq!(field.w(), size::FIELD_W);
    }

    #[test]
    fn every_language_fits_the_bar_and_the_rows() {
        use crate::i18n::{LANGS, tr_in};
        for lang in LANGS {
            for device in [Device::Keyboard, Device::Pad] {
                let t = |s: &str| tr_in(lang, s).to_owned();
                let mut v = view();
                v.lang = lang;
                v.device = device;
                // Seven pages (the host has a test of its own names).
                v.pages = ["Picture", "Lighting", "Display", "Controls", "Tools", "Memory", "Advanced"].map(t).to_vec();
                v.page = 6;
                v.live = Some(Live { fps: Some(62.0), vram: Some((5_870, 7_680)) });
                v.note = Some((t("Reset. Play defaults at the next start"), true));
                v.buttons = vec![
                    (t("Reset"), ButtonKind::Warn),
                    (t("Save for next start"), ButtonKind::Ghost),
                    (t("Save and restart now"), ButtonKind::Primary),
                ];
                for (width, height) in [(1280, 720), (1920, 1080), (3840, 2160), (1024, 768)] {
                    let mut fonts = Type::new(Box::new(Dots));
                    let s = scale_for(width, height);
                    let (c, footer, layout) = paint_scaled(&v, s, &mut fonts);
                    assert!(footer.hints_end <= footer.buttons_left, "{lang:?} {device:?} {height}: {footer:?}");
                    assert!(footer.buttons_left >= size::PAD_X * s, "{lang:?} {height}: buttons off the menu");
                    assert_eq!(c.w as f32, (size::WIDTH * s).round());
                    assert!(c.w as u32 <= width, "{lang:?} {width}x{height}: wider than the picture");
                    assert!(layout.tabs.iter().all(|r| r.w() > 0.0), "{lang:?} {width}x{height}: every page on one line");
                }
            }
        }
    }

    #[test]
    fn the_rows_and_the_cards_stay_inside_the_menu_at_every_size() {
        // The menus' sizes, 80 to 140 %, and the smallest output.
        for (w, h) in [(1280, 720), (1920, 1080)] {
            for size in [0.8, 1.0, 1.4] {
                let layout = laid(&view(), scale_for(w, h) * size);
                let (mw, mh) = (layout.size.0 as f32, layout.size.1 as f32);
                let parts = layout.cards.iter().map(|c| c.1);
                let parts = parts.chain(layout.choices.iter().map(|c| c.2)).chain(layout.steps.iter().map(|c| c.2));
                for r in parts.chain(layout.sliders.iter().map(|l| l.track)).chain(layout.reset).chain(layout.close) {
                    assert!(r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= mw && r.y1 <= mh, "{w}x{h} {size}: {r:?}");
                }
                assert_eq!(layout.last, view().entries.len(), "all eight lines fit");
            }
        }
    }

    #[test]
    fn disabled_choices_are_painted_dimmed_without_a_panic() {
        let mut v = view();
        for entry in &mut v.entries {
            if let Entry::Setting(set) = entry {
                set.disabled = vec![true, false, true];
            }
        }
        let detail = v.detail.as_mut().unwrap();
        // Shorter and longer than the values: read as enabled past the end.
        detail.choices = vec!["16:9".into(), "21:9".into()];
        detail.chosen = Some(0);
        detail.disabled = vec![false, true, true];
        for s in [0.72, 1.0, 2.16] {
            let layout = laid(&v, s);
            // The disabled choices still have their boxes (a click on one is the menu's to ignore).
            assert_eq!(layout.choices.iter().filter(|(e, ..)| *e == 1).count(), 4);
            assert_eq!(layout.reset, None, "a value is being picked");
        }
        let Entry::Setting(set) = &v.entries[1] else { unreachable!() };
        assert!(set.is_disabled(0) && !set.is_disabled(1) && !set.is_disabled(9));
    }
}
