//! Leonida: the F1 settings menu (`leonida-gpu`, `host/menu.rs`) in the
//! launcher's look ([`crate::style`]): a rail of pages on the left, the
//! page's settings as cards with every choice shown as a segmented control
//! (or `‹ value ›` when the choices do not fit), each marked Live or
//! Restart, and a bar along the bottom with the keys (or the pad's
//! buttons, whichever was used last) and the save actions. Plain data in,
//! pixels out: what the settings are and what the keys do is `host/menu.rs`'s.

use crate::font::{Atlas, Face};
use crate::i18n::{Lang, tr_in};
use crate::style::{Canvas, Rect, Type, baseline, colour, fit, mix, wrap};

/// When a change applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// At once.
    Live,
    /// At the next start.
    Restart,
    /// Nothing to change (a line that only tells).
    Info,
    /// Greyed: the setting cannot work in this run (its help line says why); it can still be set for later.
    Unavailable,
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
}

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

/// The menu as it is to be painted.
#[derive(Clone, Debug, PartialEq)]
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

/// Sizes at a 1000-line picture (the menu is scaled with the picture's height).
pub mod size {
    pub const WIDTH: f32 = 900.0;
    pub const HEIGHT: f32 = 780.0;
    pub const RADIUS: f32 = 16.0;
    pub const BAR: f32 = 3.0;
    pub const RAIL: f32 = 200.0;
    pub const FOOTER: f32 = 56.0;
    pub const MAIN_PAD_X: f32 = 28.0;
    pub const MAIN_PAD_TOP: f32 = 22.0;
    pub const TITLE_PX: f32 = 22.0;
    pub const LEAD_PX: f32 = 13.0;
    pub const GROUP_PX: f32 = 12.0;
    pub const GROUP: f32 = 30.0;
    pub const LABEL_PX: f32 = 14.0;
    pub const HELP_PX: f32 = 12.0;
    pub const ROW_PAD_Y: f32 = 11.0;
    pub const ROW_PAD_X: f32 = 16.0;
    pub const ROW_GAP: f32 = 6.0;
    pub const ROW_RADIUS: f32 = 10.0;
    pub const SEG_PX: f32 = 12.5;
    pub const SEG_HEIGHT: f32 = 28.0;
    pub const SEG_PAD: f32 = 10.0;
    pub const MARK: f32 = 58.0;
    pub const RAIL_PX: f32 = 14.0;
    pub const RAIL_ROW: f32 = 38.0;
    pub const KEY: f32 = 24.0;
    pub const HINT_PX: f32 = 12.5;
    pub const BUTTON_PX: f32 = 13.0;
    pub const BUTTON: f32 = 30.0;
}

/// The scale for a picture `height` lines high.
pub fn scale(height: u32) -> f32 {
    (height.max(1) as f32 / 1000.0).clamp(0.5, 2.5)
}

/// Where the menu stands on a picture of that size: in the middle.
pub fn origin(width: u32, height: u32, menu: (u32, u32)) -> (i32, i32) {
    (((width as i32 - menu.0 as i32) / 2).max(0), ((height as i32 - menu.1 as i32) / 2).max(0))
}

/// Whether choices `widths` wide (each with its padding) fit a segmented
/// control at most `room` wide: six at most.
pub fn segmented_fits(widths: &[f32], gap: f32, room: f32) -> bool {
    !widths.is_empty() && widths.len() <= 6 && widths.iter().sum::<f32>() + gap * (widths.len() as f32 + 1.0) <= room
}

/// The first of `heights` (each with its gap) to show so that `selected`
/// is in a window `room` high, and the one after the last shown.
pub fn window(heights: &[f32], selected: Option<usize>, room: f32) -> (usize, usize) {
    let fits_from = |first: usize| {
        let mut used = 0.0;
        let mut end = first;
        while end < heights.len() && used + heights[end] <= room {
            used += heights[end];
            end += 1;
        }
        end
    };
    let Some(sel) = selected.filter(|&s| s < heights.len()) else {
        return (0, fits_from(0));
    };
    // From the top while the picked one shows; else the first that shows it at the bottom, and a heading before it.
    if fits_from(0) > sel {
        return (0, fits_from(0));
    }
    let mut first = sel;
    let mut used = heights[sel];
    while first > 0 && used + heights[first - 1] <= room {
        first -= 1;
        used += heights[first];
    }
    (first, fits_from(first))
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
    rail: &'a Atlas,
    key: &'a Atlas,
    hint: &'a Atlas,
    button: &'a Atlas,
    lang: Lang,
    /// The width of the Live / Restart column, by the longer of the two.
    mark: f32,
}

impl Fonts<'_> {
    fn tr<'s>(&self, english: &'s str) -> &'s str {
        tr_in(self.lang, english)
    }
}

/// The height of an entry (with the gap after it) for a main column `width` wide.
fn entry_height(entry: &Entry, f: &Fonts, s: f32, width: f32) -> f32 {
    use size::*;
    match entry {
        Entry::Group(_) => GROUP * s,
        Entry::Setting(setting) => {
            let text_w = width * 0.5;
            let lines = if setting.help.is_empty() { 0 } else { wrap(f.help, &setting.help, text_w).len().min(2) };
            let text = ROW_PAD_Y * 2.0 * s + f.label.height() as f32 + lines as f32 * f.help.height() as f32 * 0.95;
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
    c.shape(b, r, (b.y0, b.y1), |_| colour::KEY_EDGE);
    // The face, with a thicker edge below.
    let face = Rect { x0: b.x0 + 1.0, y0: b.y0 + 1.0, x1: b.x1 - 1.0, y1: b.y1 - (3.0 * s).round().max(2.0) };
    let (t, bt) = (face.y0, face.h().max(1.0));
    for y in face.y0 as i32..face.y1 as i32 {
        let ink = mix(colour::KEY_TOP, colour::KEY_BOTTOM, (y as f32 - t) / bt);
        c.shape(face, r - 1.0, (y as f32, y as f32 + 1.0), |_| ink);
    }
    c.text(f.key, x + (w - f.key.measure(text) as f32) / 2.0, baseline(f.key, face.y0, face.h()), text, colour::TEXT);
    x + w
}

/// A round pad button (A, B) or a pill (LB, RB) with `text`; where it ends.
fn pad_button(c: &mut Canvas, f: &Fonts, s: f32, x: f32, top: f32, text: &str) -> f32 {
    let h = size::KEY * s;
    let w = if text.len() == 1 { h } else { f.key.measure(text) as f32 + 16.0 * s };
    let b = Rect::new(x, top, w, h);
    c.round_rect(b, h / 2.0, colour::SURFACE_2);
    c.outline(b, h / 2.0, 1.0, colour::KEY_EDGE);
    c.text(f.key, x + (w - f.key.measure(text) as f32) / 2.0, baseline(f.key, top, h), text, colour::TEXT);
    x + w
}

/// The pad's d-pad: a cross on a round key, its right arm lit when `right`; where it ends.
fn dpad(c: &mut Canvas, s: f32, x: f32, top: f32, right: bool) -> f32 {
    let h = size::KEY * s;
    let b = Rect::new(x, top, h, h);
    c.round_rect(b, 6.0 * s, colour::SURFACE_2);
    c.outline(b, 6.0 * s, 1.0, colour::KEY_EDGE);
    let (cx, cy) = (x + h / 2.0, top + h / 2.0);
    let (arm, half) = (h * 0.32, (h * 0.11).max(1.0));
    c.round_rect(Rect { x0: cx - arm, y0: cy - half, x1: cx + arm, y1: cy + half }, half, colour::TEXT);
    c.round_rect(Rect { x0: cx - half, y0: cy - arm, x1: cx + half, y1: cy + arm }, half, colour::TEXT);
    if right {
        c.round_rect(Rect { x0: cx + half, y0: cy - half, x1: cx + arm, y1: cy + half }, half, colour::VIOLET);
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
        Hint::Key(t) => (f.key.measure(t) as f32 + 12.0 * s).max(h) + 4.0 * s,
        Hint::Pad(t) if t.len() == 1 => h + 4.0 * s,
        Hint::Pad(t) => f.key.measure(t) as f32 + 16.0 * s + 4.0 * s,
        Hint::Dpad(_) => h + 4.0 * s,
        Hint::Label(t) => f.hint.measure(t) as f32 + 1.0 * s + 14.0 * s,
        Hint::Dim(t) => f.hint.measure(t) as f32 + 3.0 * s,
    }
}

/// The bar of hints: keys or pad buttons, each with what it does, as many
/// groups as fit before `limit` (the buttons' left edge); where it ends.
#[allow(clippy::too_many_arguments)]
fn hints(c: &mut Canvas, f: &Fonts, s: f32, mut x: f32, top: f32, h: f32, device: Device, limit: f32) -> (f32, bool) {
    let key_top = top + (h - size::KEY * s) / 2.0;
    let base = baseline(f.hint, top, h);
    let groups: Vec<Vec<Hint>> = match device {
        Device::Keyboard => vec![
            vec![Hint::Key("\u{2191}"), Hint::Key("\u{2193}"), Hint::Label(f.tr("Choose"))],
            vec![Hint::Key("\u{2190}"), Hint::Key("\u{2192}"), Hint::Label(f.tr("Change"))],
            vec![Hint::Key("Tab"), Hint::Label(f.tr("Page"))],
            vec![Hint::Key("Enter"), Hint::Label(f.tr("Confirm"))],
            vec![Hint::Key("Esc"), Hint::Label(f.tr("Close"))],
        ],
        Device::Pad => vec![
            vec![Hint::Dpad(false), Hint::Label(f.tr("Choose \u{b7} change"))],
            vec![Hint::Pad("LB"), Hint::Pad("RB"), Hint::Label(f.tr("Page"))],
            vec![Hint::Pad("A"), Hint::Label(f.tr("Confirm"))],
            vec![Hint::Pad("B"), Hint::Label(f.tr("Close"))],
            vec![Hint::Dim("RB +"), Hint::Dpad(true), Hint::Dim(f.tr("opens"))],
        ],
    };
    let dim = colour::with_alpha(colour::MUTED, 150);
    // Short of room, the groups are kept by how much they are needed (move, page, close, change, confirm, the
    // opening combination) and shown in their order. The page key comes second: players did not find how to reach
    // the other pages when it was the first to go (OreoFR, 2026-12-05). The key that closes the menu stays third.
    let need: [usize; 5] = match device {
        Device::Keyboard => [0, 2, 4, 1, 3],
        Device::Pad => [0, 1, 3, 2, 4],
    };
    let widths: Vec<f32> = groups.iter().map(|g| g.iter().map(|p| hint_width(f, s, p)).sum()).collect();
    let mut kept = [false; 5];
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
                    c.text(f.hint, x + 1.0 * s, base, t, colour::MUTED);
                }
                Hint::Dim(t) => {
                    c.text(f.hint, x, base, t, dim);
                }
            }
            x = end;
        }
    }
    let close = if device == Device::Keyboard { kept[4] } else { kept[3] };
    (x, close)
}

/// A button; `focused` gets the violet ring.
#[allow(clippy::too_many_arguments)]
fn button(c: &mut Canvas, f: &Fonts, s: f32, right: f32, top: f32, text: &str, kind: ButtonKind, focused: bool) -> f32 {
    let h = size::BUTTON * s;
    let w = f.button.measure(text) as f32 + 24.0 * s;
    let b = Rect::new(right - w, top, w, h);
    let r = 8.0 * s;
    let (ground, edge, ink) = match kind {
        ButtonKind::Primary => (Some(colour::PRIMARY), None, [0xff, 0xff, 0xff, 0xff]),
        ButtonKind::Ghost => (None, Some(colour::HAIRLINE), colour::MUTED),
        ButtonKind::Warn => (None, Some(colour::WARN), colour::WARN),
    };
    if let Some(g) = ground {
        c.round_rect(b, r, g);
    }
    if focused {
        c.outline(b.inset(-3.0 * s), r + 3.0 * s, (2.0 * s).max(1.5), colour::VIOLET);
    }
    if let Some(e) = edge {
        c.outline(b, r, 1.0, if focused { colour::VIOLET } else { e });
    }
    let ink = if focused && kind == ButtonKind::Ghost { colour::TEXT } else { ink };
    c.text(f.button, b.x0 + 12.0 * s, baseline(f.button, top, h), text, ink);
    b.x0
}

/// Paints the menu for a picture `height` lines high.
pub fn paint(view: &MenuView, height: u32, fonts: &mut Type) -> Canvas {
    paint_laid_out(view, height, fonts).0
}

/// [`paint`], and where the bar along the bottom put its parts.
pub fn paint_laid_out(view: &MenuView, height: u32, fonts: &mut Type) -> (Canvas, Footer) {
    use size::*;
    let s = scale(height);
    let px = |v: f32| (v * s).round() as u32;
    let [brand, title, lead, group, label, help, seg, seg_on, rail, key, hint, button_font] = fonts.atlases([
        (Face::Bold, px(20.0)),
        (Face::Bold, px(TITLE_PX)),
        (Face::Body, px(LEAD_PX)),
        (Face::Bold, px(GROUP_PX)),
        (Face::Body, px(LABEL_PX)),
        (Face::Body, px(HELP_PX)),
        (Face::Body, px(SEG_PX)),
        (Face::Bold, px(SEG_PX)),
        (Face::Body, px(RAIL_PX)),
        (Face::Bold, px(12.0)),
        (Face::Body, px(HINT_PX)),
        (Face::Body, px(BUTTON_PX)),
    ]);
    let lang = view.lang;
    let mark = [tr_in(lang, "Restart"), tr_in(lang, "Live")]
        .iter()
        .map(|t| help.measure(t) as f32 + 14.0 * s)
        .fold(MARK * s, f32::max);
    let f = Fonts { brand, title, lead, group, label, help, seg, seg_on, rail, key, hint, button: button_font, lang, mark };
    let (w, h) = ((WIDTH * s).round(), (HEIGHT * s).round());
    let mut c = Canvas::new(w as u32, h as u32);
    let all = Rect::new(0.0, 0.0, w, h);
    let r = RADIUS * s;
    c.round_rect(all, r, colour::with_alpha(colour::GROUND, 242));
    // The rail, inside the menu's rounded corners.
    let rail_w = (RAIL * s).round();
    let footer_top = (h - FOOTER * s).round();
    c.shape(all, r, (0.0, footer_top), |x| if (x as f32) < rail_w { colour::RAIL } else { [0, 0, 0, 0] });
    c.outline(all, r, 1.0, colour::HAIRLINE);
    // (No violet-to-pink bar on top: OreoFR, 2026-12-05.)
    // Brand and pages.
    let x = 20.0 * s;
    c.text(f.brand, x, (BAR + 40.0) * s, "Mandy", colour::TEXT);
    c.text(f.help, x, (BAR + 58.0) * s, &fit(f.help, f.tr("Settings \u{b7} F1"), rail_w - x - 8.0 * s), colour::MUTED);
    let mut y = (BAR + 82.0) * s;
    for (i, name) in view.pages.iter().enumerate() {
        let row = Rect::new(0.0, y, rail_w, (RAIL_ROW - 2.0) * s);
        let on = i == view.page;
        if on {
            c.rect(row, colour::SURFACE);
            c.rect(Rect::new(0.0, row.y0, (3.0 * s).round().max(2.0), row.h()), colour::PINK);
        }
        let name = fit(f.rail, name, rail_w - x - 12.0 * s);
        c.text(f.rail, x + 3.0 * s, baseline(f.rail, row.y0, row.h()), &name, if on { colour::TEXT } else { colour::MUTED });
        y += RAIL_ROW * s;
    }
    // Under the pages, the key that turns them, so it shows even when the bar of hints is short of room.
    let turn = match view.device {
        Device::Keyboard => format!("Tab \u{b7} {}", f.tr("Page")),
        Device::Pad => format!("LB / RB \u{b7} {}", f.tr("Page")),
    };
    if y + 18.0 * s < footer_top {
        c.text(f.help, x + 3.0 * s, y + 14.0 * s, &fit(f.help, &turn, rail_w - x - 12.0 * s), colour::MUTED);
    }
    // The page.
    let left = rail_w + MAIN_PAD_X * s;
    let right = w - MAIN_PAD_X * s;
    let mut y = (BAR + MAIN_PAD_TOP) * s;
    let page = view.pages.get(view.page).cloned().unwrap_or_default();
    c.text(f.title, left, y + f.title.ascent as f32, &fit(f.title, &page, right - left), colour::TEXT);
    y += f.title.height() as f32 + 4.0 * s;
    let lead_base = y + f.lead.ascent as f32;
    let end = c.text(f.lead, left, lead_base, &fit(f.lead, &view.lead, right - left), colour::MUTED);
    if let Some((note, good)) = &view.note {
        let text = format!(" \u{b7} {note}");
        c.text(f.lead, end, lead_base, &fit(f.lead, &text, (right - end).max(0.0)), if *good { colour::OK } else { colour::WARN });
    }
    y += f.lead.height() as f32 + 6.0 * s;
    // The cards that fit, the picked one among them.
    let room = footer_top - 12.0 * s - y;
    let heights: Vec<f32> = view.entries.iter().map(|e| entry_height(e, &f, s, right - left)).collect();
    let (first, last) = window(&heights, view.selected, room);
    if first > 0 {
        c.text_right(f.help, right, y - 2.0 * s, f.tr("\u{2191} more"), colour::MUTED);
    }
    for (i, entry) in view.entries.iter().enumerate().take(last).skip(first) {
        let eh = heights[i];
        match entry {
            Entry::Group(name) => {
                c.text(f.group, left, y + eh - 9.0 * s, &fit(f.group, name, right - left), colour::MUTED);
            }
            Entry::Setting(setting) => {
                let card = Rect::new(left, y, right - left, eh - ROW_GAP * s);
                let picked = view.selected == Some(i);
                c.round_rect(card, ROW_RADIUS * s, if picked { colour::SURFACE_2 } else { colour::SURFACE });
                c.outline(card, ROW_RADIUS * s, 1.0, if picked { colour::VIOLET } else { colour::HAIRLINE });
                paint_setting(&mut c, &f, s, card, setting, picked);
            }
        }
        y += eh;
    }
    if last < view.entries.len() {
        c.text_right(f.help, right, footer_top - 4.0 * s, f.tr("\u{2193} more"), colour::MUTED);
    }
    // The bar along the bottom.
    c.rect(Rect::new(0.0, footer_top, w, 1.0), colour::HAIRLINE);
    let fh = h - footer_top;
    let mut bx = w - MAIN_PAD_X * s;
    let btop = footer_top + (fh - BUTTON * s) / 2.0;
    // The buttons share at most half the bar, the keys the rest; a longer label is cut.
    let most = (w - 2.0 * MAIN_PAD_X * s) / 2.0 / view.buttons.len().max(1) as f32 - 8.0 * s;
    for (i, (text, kind)) in view.buttons.iter().enumerate().rev() {
        let text = fit(f.button, text, most - 24.0 * s);
        bx = button(&mut c, &f, s, bx, btop, &text, *kind, view.button == Some(i)) - 8.0 * s;
    }
    let (hints_end, close_shown) = hints(&mut c, &f, s, MAIN_PAD_X * s, footer_top, fh, view.device, bx - 8.0 * s);
    (c, Footer { hints_end, buttons_left: bx + 8.0 * s, close_shown })
}

/// A setting's card: label and help on the left; the choices and the mark on the right.
fn paint_setting(c: &mut Canvas, f: &Fonts, s: f32, card: Rect, setting: &Setting, picked: bool) {
    use size::*;
    let (left, right) = (card.x0 + ROW_PAD_X * s, card.x1 - ROW_PAD_X * s);
    // The mark.
    let mark_left = right - f.mark;
    let mid = card.y0 + card.h() / 2.0;
    let mark_base = baseline(f.help, mid - 10.0 * s, 20.0 * s);
    match setting.mark {
        Mark::Live => {
            let live = f.tr("Live");
            let w = f.help.measure(live) as f32;
            c.text_right(f.help, right, mark_base, live, colour::OK);
            c.dot(right - w - 8.0 * s, mid, 3.0 * s, colour::OK);
        }
        Mark::Restart => {
            let ink = if setting.changed { colour::WARN } else { colour::MUTED };
            c.text_right(f.help, right, mark_base, f.tr("Restart"), ink);
        }
        Mark::Info => {}
        Mark::Unavailable => {
            c.text_right(f.help, right, mark_base, f.tr("Unavailable"), colour::MUTED);
        }
    }
    // The choices.
    let controls_right = if setting.mark == Mark::Info { right } else { mark_left - 8.0 * s };
    let seg_w: Vec<f32> = setting.values.iter().map(|v| f.seg_on.measure(v) as f32 + 2.0 * SEG_PAD * s).collect();
    let room = (controls_right - left) * 0.55;
    let controls_left = if setting.mark == Mark::Info {
        c.text_right(f.label, controls_right, baseline(f.label, mid - 10.0 * s, 20.0 * s), &setting.shown, colour::TEXT)
    } else if setting.chosen.is_some() && segmented_fits(&seg_w, 2.0 * s, room) {
        let total = seg_w.iter().sum::<f32>() + 2.0 * s * (seg_w.len() as f32 + 1.0);
        let b = Rect::new(controls_right - total, mid - SEG_HEIGHT * s / 2.0, total, SEG_HEIGHT * s).snapped();
        c.round_rect(b, 8.0 * s, colour::RAIL);
        c.outline(b, 8.0 * s, 1.0, colour::HAIRLINE);
        let mut x = b.x0 + 2.0 * s;
        for (i, (v, sw)) in setting.values.iter().zip(&seg_w).enumerate() {
            let on = setting.chosen == Some(i);
            let seg_box = Rect::new(x, b.y0 + 2.0 * s, *sw, b.h() - 4.0 * s);
            if on {
                c.round_rect(seg_box, 6.0 * s, colour::SURFACE_2);
                c.outline(seg_box, 6.0 * s, 1.0, colour::VIOLET);
            }
            let atlas = if on { f.seg_on } else { f.seg };
            let tx = x + (sw - atlas.measure(v) as f32) / 2.0;
            c.text(atlas, tx, baseline(atlas, seg_box.y0, seg_box.h()), v, if on { colour::TEXT } else { colour::MUTED });
            x += sw + 2.0 * s;
        }
        b.x0
    } else {
        // `‹ value ›`.
        let value = fit(f.label, &setting.shown, room - f.label.measure("\u{2039}  \u{203a}") as f32);
        let base = baseline(f.label, mid - 10.0 * s, 20.0 * s);
        let arrows = if picked { colour::VIOLET } else { colour::MUTED };
        let x = c.text_right(f.label, controls_right, base, "\u{203a}", arrows);
        let x = c.text_right(f.label, x - 8.0 * s, base, &value, colour::TEXT);
        c.text_right(f.label, x - 8.0 * s, base, "\u{2039}", arrows)
    };
    // Label and help.
    let text_w = (controls_left - 16.0 * s - left).max(40.0 * s);
    let lines = if setting.help.is_empty() { Vec::new() } else { wrap(f.help, &setting.help, text_w) };
    let block = f.label.height() as f32 + lines.len().min(2) as f32 * f.help.height() as f32 * 0.95;
    let mut y = mid - block / 2.0;
    let ink = if setting.mark == Mark::Unavailable { colour::MUTED } else { colour::TEXT };
    let label_end = c.text(f.label, left, y + f.label.ascent as f32, &fit(f.label, &setting.label, text_w), ink);
    if setting.changed {
        c.dot(label_end + 8.0 * s, y + f.label.ascent as f32 * 0.62, 3.0 * s, colour::VIOLET);
    }
    y += f.label.height() as f32;
    for line in lines.iter().take(2) {
        c.text(f.help, left, y + f.help.ascent as f32, line, colour::MUTED);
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
        }
    }

    #[test]
    fn segmented_controls_take_six_short_choices_at_most() {
        assert!(segmented_fits(&[40.0; 6], 2.0, 300.0));
        assert!(!segmented_fits(&[40.0; 7], 2.0, 1000.0), "seven are too many");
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
    fn the_menu_paints_at_its_size_with_its_parts() {
        let view = MenuView {
            pages: vec!["Picture".into(), "Display".into()],
            page: 1,
            lead: "Rows marked Live change the picture now".into(),
            note: Some(("1 change waiting".into(), false)),
            entries: vec![
                Entry::Group("Window".into()),
                Entry::Setting(setting(&["16:9", "21:9", "32:9", "Screen"], 0, Mark::Restart)),
                Entry::Setting(setting(&["Default (K)", "K transformer", "J transformer", "M transformer", "L transformer"], 1, Mark::Live)),
            ],
            selected: Some(1),
            buttons: vec![("Save for next start".into(), ButtonKind::Ghost), ("Save and restart now".into(), ButtonKind::Primary)],
            button: None,
            device: Device::Keyboard,
            lang: Lang::En,
        };
        let mut fonts = Type::new(Box::new(Dots));
        let c = paint(&view, 1000, &mut fonts);
        assert_eq!((c.w, c.h), (900, 780));
        assert_eq!(c.at(0, 0)[3], 0, "rounded corner");
        assert_eq!(c.at(100, 400), colour::RAIL, "the rail");
        let pad = MenuView { device: Device::Pad, ..view };
        assert_eq!(paint(&pad, 1000, &mut fonts).w, 900);
    }

    #[test]
    fn the_menu_stands_in_the_middle() {
        assert_eq!(origin(1920, 1080, (972, 842)), (474, 119));
        assert_eq!(origin(800, 600, (972, 842)), (0, 0));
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
                    })
                };
                let view = MenuView {
                    pages: ["Picture", "Lighting", "Memory", "Frame generation", "Display", "Stats panel", "Controls", "Tools", "Advanced"]
                        .iter()
                        .map(|p| t(p))
                        .collect(),
                    page: 3,
                    lead: t("Rows marked Live change the picture now. The others apply at the next start."),
                    note: Some((t("Reset. Play defaults at the next start"), true)),
                    entries: vec![
                        Entry::Group(t("DLSS frame generation")),
                        card("Frame gen (not with ray tr.)", "Live between 2x and 6x once it runs; turning it on needs a restart", &["Off", "2x", "3x", "4x", "5x", "6x"], Mark::Restart),
                        card("Picture in another shape", "How the 16:9 picture fills a wider window", &["Auto", "Bars", "Stretch"], Mark::Live),
                        card("Texture recheck (oil test)", "", &["Off", "Every 60 frames", "Every 15 frames"], Mark::Restart),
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
                };
                for height in [720, 1080, 2160] {
                    let mut fonts = Type::new(Box::new(Dots));
                    let (c, footer) = paint_laid_out(&view, height, &mut fonts);
                    let s = scale(height);
                    assert!(footer.hints_end <= footer.buttons_left, "{lang:?} {device:?} {height}: {footer:?}");
                    assert!(footer.buttons_left >= size::MAIN_PAD_X * s, "{lang:?} {height}: buttons off the menu");
                    assert!(footer.close_shown, "{lang:?} {device:?} {height}: the key that closes it is shown");
                    assert_eq!(c.w as f32, (size::WIDTH * s).round());
                }
            }
        }
    }
}
