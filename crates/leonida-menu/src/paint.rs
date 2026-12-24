//! The trainer menu (F4) as pixels, painted on the CPU when it changes, in the F1 menu's look ([`crate::settings`]): its
//! letters, its near-black ground, its thin lines, one accent. From the top: the logo, the page's title under the way to
//! it, the key that closes the menu and `n / N`; the rows with their signs (the selected one in full ink on a lighter
//! box with a pink edge), small headings between them, a bar that shows how far the page is scrolled; the keys; and a
//! card with the selected item's help.
//!
//! Two layers are painted side by side: every row as unselected, and every
//! row as selected. The overlay shows the second inside the highlight band
//! and the first elsewhere, so the band can slide from row to row on the
//! card without painting anything again.

use crate::font::{Atlas, Face, FontSource};
use crate::i18n_trainer::tr;
use crate::icons;
use crate::model::{Right, Row, View};
use crate::settings::{self, ink, size};
use crate::style::{self, Rect};

/// Sizes at a 1080-line picture, in pixels.
pub const LEFT: f32 = 28.0;
pub const TOP: f32 = 28.0;
const WIDTH: f32 = 400.0;
const HEADER: f32 = 64.0;
const LOGO: f32 = 36.0;
const ROW: f32 = 36.0;
const SECTION: f32 = 28.0;
const ROWS_PAD: f32 = 5.0;
const FOOT: f32 = 36.0;
const GAP: f32 = 8.0;
const PAD: f32 = 16.0;
const RADIUS: f32 = size::R_PANEL;
/// The room around the lighter box of the selected row, at either side.
const BAND_GAP: f32 = 6.0;
const BODY_PX: f32 = 17.0;
const VALUE_PX: f32 = 15.0;
const SMALL_PX: f32 = 14.0;
const KEY_PX: f32 = 12.0;
const ICON_PX: f32 = 18.0;
const HINT_PX: f32 = 11.0;
/// Where the labels start when the page's rows have signs.
const SIGNED: f32 = 30.0;
/// The F1 menu's switch, chevrons and keys, as large as these rows want them.
const PARTS: f32 = 0.86;
/// The room of a chevron beside a value, and between a label and what stands on its right.
const CHEVRON: f32 = 14.0;
const APART: f32 = 12.0;
/// Lines of help at most.
const HELP_LINES: usize = 4;

/// The selected row's box: the F1 menu's picked row, lighter, as this one is found at a glance while the game runs.
const BAND: Colour = ink::with_alpha(ink::WHITE, 44);

/// Straight RGBA.
pub(crate) type Colour = [u8; 4];

/// The words of the keys at the foot.
pub(crate) const HINTS: [&str; 3] = ["Navigate", "Select", "Back"];
/// Where every way to a page starts.
const ROOT: &str = "Trainer";

/// The faces at one scale.
pub struct Fonts {
    pub body: Atlas,
    /// The selected row's, and the page's title.
    pub bold: Atlas,
    /// What a row shows on its right.
    pub value: Atlas,
    pub small: Atlas,
    /// Headings, and the letters on a key.
    pub key: Atlas,
    /// The signs of the rows, and the keys at the foot.
    pub icons: Atlas,
    pub hints: Atlas,
    pub scale: f32,
}

/// `base` pixels of a 1080-line picture at `scale`, for letters.
fn letters(base: f32, scale: f32) -> u32 {
    (base * scale).round().max(6.0) as u32
}

impl Fonts {
    pub fn new(source: &dyn FontSource, scale: f32) -> Fonts {
        let px = |base: f32| letters(base, scale);
        // French's ligatures are past the letters every atlas has.
        let text = |face, size| {
            let mut atlas = source.atlas(face, size);
            atlas.extra.extend(source.glyphs(face, size, &['Œ', 'œ']));
            atlas.extra.sort_by_key(|(c, _)| *c);
            atlas
        };
        // Only the signs: the font has no letters.
        let signs = |size| Atlas { extra: source.glyphs(Face::Icons, size, &icons::all()), ..Atlas::default() };
        Fonts {
            body: text(Face::Body, px(BODY_PX)),
            bold: text(Face::Bold, px(BODY_PX)),
            value: text(Face::Bold, px(VALUE_PX)),
            small: text(Face::Body, px(SMALL_PX)),
            key: text(Face::Bold, px(KEY_PX)),
            icons: {
                let mut atlas = signs(px(ICON_PX));
                // Without the system's font there are no signs at all: the rows keep their place.
                if !atlas.extra.is_empty() {
                    atlas.extra.extend(crate::vehicle_signs::glyphs(px(ICON_PX)));
                    atlas.extra.sort_by_key(|(c, _)| *c);
                }
                atlas
            },
            hints: signs(px(HINT_PX)),
            scale,
        }
    }

    /// Adds the characters of `texts` that the atlases were not made with (Polish, Turkish, Cyrillic, Chinese).
    pub fn learn<'a>(&mut self, source: &dyn FontSource, texts: impl IntoIterator<Item = &'a str>) {
        let mut new: Vec<char> = texts.into_iter().flat_map(str::chars).filter(|c| *c as u32 > 0xFF).collect();
        new.sort_unstable();
        new.dedup();
        let scale = self.scale;
        let faces = [
            (&mut self.body, Face::Body, BODY_PX),
            (&mut self.bold, Face::Bold, BODY_PX),
            (&mut self.value, Face::Bold, VALUE_PX),
            (&mut self.small, Face::Body, SMALL_PX),
            (&mut self.key, Face::Bold, KEY_PX),
        ];
        for (atlas, face, base) in faces {
            let missing: Vec<char> = new
                .iter()
                .copied()
                .filter(|c| atlas.extra.binary_search_by_key(c, |(have, _)| *have).is_err())
                .collect();
            if !missing.is_empty() {
                atlas.extra.extend(source.glyphs(face, letters(base, scale), &missing));
                atlas.extra.sort_by_key(|(c, _)| *c);
            }
        }
    }
}

/// The painted menu.
#[derive(Clone, Debug, Default)]
pub struct Layers {
    /// One layer's size.
    pub width: u32,
    pub height: u32,
    /// `height` rows of `2 * width` premultiplied RGBA pixels: the
    /// unselected layer, then the selected one.
    pub pixels: Vec<u8>,
    /// The rows' place: the first one's top, an item's height (a heading is less tall), how many.
    pub rows_top: u32,
    pub row_height: u32,
    pub rows: usize,
    /// The selected row among them, and its top.
    pub highlight: usize,
    pub band: u32,
    /// Page and scroll of the view: when either changes the band jumps.
    pub page: usize,
    pub scroll: usize,
    pub depth: usize,
    /// The scale it was painted at.
    pub scale: f32,
}

impl Layers {
    /// Where the highlight band's top is.
    pub fn band_top(&self) -> u32 {
        self.band
    }

    /// The final picture as straight RGBA over `under` (for previews and
    /// tests): the band on row `highlight`.
    pub fn over(&self, under: Colour) -> Vec<u8> {
        let (w, h) = (self.width as usize, self.height as usize);
        let band = self.band_top() as usize..(self.band_top() + self.row_height) as usize;
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let layer = usize::from(band.contains(&y) && self.rows > 0);
            for x in 0..w {
                let p = &self.pixels[(y * 2 * w + layer * w + x) * 4..][..4];
                let a = u32::from(p[3]);
                for c in 0..3 {
                    out.push(
                        (u32::from(p[c]) + u32::from(under[c]) * (255 - a) / 255).min(255) as u8,
                    );
                }
                out.push(255);
            }
        }
        out
    }
}

/// A premultiplied RGBA picture (the overlay's notices draw on it).
pub(crate) struct Canvas {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) px: Vec<u8>,
}

impl Canvas {
    pub(crate) fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w: w as i32,
            h: h as i32,
            px: vec![0; (w * h * 4) as usize],
        }
    }

    /// Lays `colour` with coverage `cover` (0 to 255) over pixel (x, y).
    fn blend(&mut self, x: i32, y: i32, colour: Colour, cover: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || cover == 0 {
            return;
        }
        let a = u32::from(colour[3]) * u32::from(cover) / 255;
        let at = ((y * self.w + x) * 4) as usize;
        let p = &mut self.px[at..at + 4];
        for c in 0..3 {
            let src = u32::from(colour[c]) * a / 255;
            p[c] = (src + u32::from(p[c]) * (255 - a) / 255).min(255) as u8;
        }
        p[3] = (a + u32::from(p[3]) * (255 - a) / 255).min(255) as u8;
    }

    pub(crate) fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, colour: Colour) {
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                self.blend(x, y, colour, 255);
            }
        }
    }

    /// `text` with its pen at `x` on baseline `y`.
    pub(crate) fn text(&mut self, atlas: &Atlas, x: i32, y: i32, text: &str, colour: Colour) {
        let mut pen = x;
        for c in text.chars() {
            let Some(g) = atlas.glyph(c) else { continue };
            for gy in 0..g.height as i32 {
                for gx in 0..g.width as i32 {
                    let cover = g.alpha[(gy * g.width as i32 + gx) as usize];
                    self.blend(pen + g.left + gx, y - g.top + gy, colour, cover);
                }
            }
            pen += g.advance;
        }
    }
}

/// `sign` with its middle at (`cx`, `cy`), where the system has the icon font.
fn icon(c: &mut style::Canvas, atlas: &Atlas, sign: char, (cx, cy): (f32, f32), ink: Colour) {
    let Ok(i) = atlas.extra.binary_search_by_key(&sign, |(e, _)| *e) else { return };
    let g = &atlas.extra[i].1;
    let (left, top) = ((cx - g.width as f32 / 2.0).round() as i32, (cy - g.height as f32 / 2.0).round() as i32);
    for y in 0..g.height as i32 {
        for x in 0..g.width as i32 {
            c.blend(left + x, top + y, ink, g.alpha[(y * g.width as i32 + x) as usize]);
        }
    }
}

/// The way to a page through the pages `above` it, at most `room` wide: the first of them give way to an ellipsis where
/// there is no room for all.
fn way(atlas: &Atlas, above: &[String], room: f32) -> String {
    let from = |first: usize| {
        let skipped = (first > 0).then_some("\u{2026}");
        let steps = [ROOT].into_iter().chain(skipped).chain(above[first..].iter().map(String::as_str));
        steps.collect::<Vec<_>>().join(" \u{203a} ")
    };
    let fitting = (0..=above.len()).map(from).find(|way| atlas.measure(way) as f32 <= room);
    fitting.unwrap_or_else(|| style::fit(atlas, ROOT, room))
}

/// The end of `typed` that fits `room`: what is being typed stays in sight.
fn typed_end(atlas: &Atlas, typed: &str, room: f32) -> String {
    let mut from = typed.char_indices().map(|(at, _)| at);
    let fits = |at: &usize| atlas.measure(&typed[*at..]) as f32 <= room;
    from.find(fits).map_or_else(String::new, |at| typed[at..].to_owned())
}

/// Where the header's words start: after the logo.
fn after_logo(s: f32) -> f32 {
    (PAD * s).round() + crate::mark::logo_width(LOGO * s) + (12.0 * s).round()
}

/// The room for the page's title before `counter`.
fn title_room(fonts: &Fonts, counter: &str) -> f32 {
    (WIDTH - PAD - APART) * fonts.scale - fonts.small.measure(counter) as f32 - after_logo(fonts.scale)
}

/// The bar on top, `height` high: the logo; the way to the page over its title (on a search page a field with what is
/// typed); the key that opens and closes the menu over where the cursor is.
fn header(c: &mut style::Canvas, fonts: &Fonts, view: &View, (left, right): (f32, f32), height: f32) {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let logo = px(LOGO);
    crate::mark::paint_logo(c, left, ((height - logo) / 2.0).round(), logo);
    let left = after_logo(s);
    let (first, under) = ((px(10.0), px(18.0)), (px(30.0), px(24.0)));
    let parts = s * PARTS;

    let mut cap = right;
    if let Some(key) = crate::input::toggle_name() {
        cap -= settings::keycap_width(&fonts.key, parts, &key);
        settings::keycap(c, &fonts.key, parts, cap, first.0 + (first.1 - size::KEY * parts) / 2.0, &key, false);
    }
    let base = style::baseline(&fonts.bold, under.0, under.1);
    c.text_right(&fonts.small, right, base, &view.counter, ink::MUTED);
    let under_room = title_room(fonts, &view.counter);

    let line = style::baseline(&fonts.small, first.0, first.1);
    let room = cap - px(APART) - left;
    match &view.query {
        None => {
            c.text(&fonts.small, left, line, &way(&fonts.small, &view.path, room), ink::SUB);
            let title = style::fit(&fonts.bold, &view.caption, under_room);
            c.text(&fonts.bold, left, base, &title, ink::TEXT);
        }
        Some(query) => {
            let mut path = view.path.clone();
            path.push(view.caption.clone());
            c.text(&fonts.small, left, line, &way(&fonts.small, &path, room), ink::SUB);
            let field = Rect::new(left, under.0, under_room, under.1).snapped();
            c.round_rect(field, size::R_CONTROL * s, ink::FIELD);
            c.outline(field, size::R_CONTROL * s, 1.0, ink::LINE);
            let from = field.x0 + px(8.0);
            let base = style::baseline(&fonts.bold, field.y0, field.h());
            let typed = typed_end(&fonts.bold, query, field.x1 - px(12.0) - from);
            let at = c.text(&fonts.bold, from, base, &typed, ink::TEXT);
            c.rect(Rect::new(at + px(1.0), field.y0 + px(5.0), px(2.0).max(1.0), field.h() - px(10.0)), ink::PINK);
        }
    }
}

/// The keys at the foot: each one's signs, then what it does.
fn hints(c: &mut style::Canvas, fonts: &Fonts, left: f32, (top, height): (f32, f32)) {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let parts = s * PARTS;
    let side = (size::KEY * parts).round();
    let key_top = top + ((height - side) / 2.0).round();
    let base = style::baseline(&fonts.small, top, height);
    let keys: [(&[char], &str); 3] =
        [(&[icons::UP, icons::DOWN], HINTS[0]), (&[icons::ENTER], HINTS[1]), (&[icons::BACK], HINTS[2])];
    let mut x = left;
    for (signs, label) in keys {
        if !fonts.hints.extra.is_empty() {
            for sign in signs {
                let b = settings::blank_key(c, parts, (x, key_top), side, false);
                icon(c, &fonts.hints, *sign, ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0), ink::TEXT);
                x = b.x1 + px(3.0);
            }
            x += px(3.0);
        }
        x = c.text(&fonts.small, x, base, &tr(label), ink::MUTED) + px(14.0);
    }
}

/// The room for a row's label before what stands on its right, on a page whose rows have signs or not.
fn label_room(fonts: &Fonts, right: &Right, signed: bool) -> f32 {
    let taken = match right {
        Right::Nothing => 0.0,
        Right::Submenu => CHEVRON + APART,
        Right::Toggle(_) => size::SWITCH_W * PARTS + APART,
        // With its chevrons, whether they are shown or not, so the label is cut at the same place.
        Right::Value(v) => fonts.value.measure(v) as f32 / fonts.scale + 2.0 * CHEVRON + APART,
    };
    let before = if signed { SIGNED } else { 0.0 };
    (WIDTH - 2.0 * PAD - before - taken).max(60.0) * fonts.scale
}

/// A row as an item: its sign, its label and what it shows on its right.
fn item(c: &mut style::Canvas, fonts: &Fonts, r: &Row, (left, right): (f32, f32), top: f32, selected: bool, signed: bool) {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let row = px(ROW);
    let usable = |ink: Colour| if r.enabled { ink } else { ink::dim(ink) };
    let (face, quiet) = if selected { (&fonts.bold, ink::TEXT) } else { (&fonts.body, ink::MUTED) };
    if let Some(sign) = r.icon {
        icon(c, &fonts.icons, sign, (left + px(9.0), top + row / 2.0), usable(quiet));
    }
    let x = if signed { left + px(SIGNED) } else { left };
    let base = style::baseline(face, top, row);
    let label = style::fit(face, &r.label, label_room(fonts, &r.right, signed));
    c.text(face, x, base, &label, usable(ink::TEXT));
    let (mid, parts) = ((top + row / 2.0).round(), s * PARTS);
    let chevron = |c: &mut style::Canvas, x: f32, on: bool| settings::chevron(c, parts, x, mid, on, usable(quiet));
    match &r.right {
        Right::Nothing => {}
        Right::Submenu => chevron(c, right - px(4.0), true),
        Right::Toggle(on) => {
            settings::switch(c, parts, (right, mid), *on, r.enabled);
        }
        Right::Value(v) => {
            let end = if selected { right - px(CHEVRON) } else { right };
            let at = c.text_right(&fonts.value, end, base, v, usable(quiet));
            if selected {
                chevron(c, right - px(4.0), true);
                chevron(c, at - px(CHEVRON - 4.0), false);
            }
        }
    }
}

/// The ground of the menu and of its help: the F1 menu's window.
fn ground(c: &mut style::Canvas, b: Rect, radius: f32) {
    c.round_rect(b, radius, ink::GROUND);
    c.outline(b, radius, 1.0, ink::LINE);
}

/// Paints `view` at `fonts.scale` (1: a 1080-line picture).
pub fn paint(view: &View, fonts: &Fonts) -> Layers {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let (width, head, row, foot, pad, radius) = (px(WIDTH), px(HEADER), px(ROW), px(FOOT), px(PAD), px(RADIUS));
    let (help_left, help_pad) = (if fonts.icons.extra.is_empty() { pad } else { pad + px(24.0) }, px(11.0));
    let help = style::wrap_at_most(&fonts.small, &view.footer, width - help_left - pad, HELP_LINES);
    let help_line = (fonts.small.height().max(1) as f32 * 1.12).round();
    let help_height = if help.is_empty() { 0.0 } else { help_pad * 2.0 + help.len() as f32 * help_line };

    let rows_top = head + px(ROWS_PAD);
    let mut tops = Vec::with_capacity(view.rows.len());
    let mut end = rows_top;
    for r in &view.rows {
        tops.push(end);
        end += if r.section { px(SECTION) } else { row };
    }
    // A page that scrolls keeps one height, whatever headings are in view.
    let scrolls = view.total > view.visible;
    if scrolls {
        end = end.max(rows_top + row * view.visible as f32);
    }
    // (A search with nothing found yet: the keys right under the header.)
    let rows_bottom = if view.rows.is_empty() { head } else { end + px(ROWS_PAD) };
    let card_bottom = rows_bottom + foot;
    let height = card_bottom + if help_height > 0.0 { px(GAP) + help_height } else { 0.0 };
    let signed = !fonts.icons.extra.is_empty() && view.rows.iter().any(|r| r.icon.is_some());

    // What both layers have.
    let mut plain = style::Canvas::new(width as u32, height as u32);
    let c = &mut plain;
    ground(c, Rect::new(0.0, 0.0, width, card_bottom), radius);
    header(c, fonts, view, (pad, width - pad), head);
    for y in [Some(head), (rows_bottom > head).then_some(rows_bottom)].into_iter().flatten() {
        c.rect(Rect::new(1.0, y, width - 2.0, 1.0), ink::LINE);
    }
    for (r, &top) in view.rows.iter().zip(&tops).filter(|(r, _)| r.section) {
        let base = top + px(SECTION) - px(8.0);
        c.text(&fonts.key, pad, base, &style::fit(&fonts.key, &r.label, width - 2.0 * pad), ink::SUB);
    }
    // How far the page is scrolled.
    if scrolls {
        let (track, wide) = (rows_bottom - head - px(12.0), px(4.0 * PARTS).max(2.0));
        let long = (track * view.visible as f32 / view.total as f32).max(px(24.0));
        let most = (view.total - view.visible).max(1) as f32;
        let top = head + px(6.0) + (track - long) * (view.scroll as f32 / most).min(1.0);
        c.round_rect(Rect::new(width - 1.0 - wide, top, wide, long), wide / 2.0, ink::OFF);
    }
    hints(c, fonts, pad, (rows_bottom, foot));
    // The help, or the backend's answer.
    if help_height > 0.0 {
        let top = card_bottom + px(GAP);
        ground(c, Rect::new(0.0, top, width, help_height), radius);
        let (sign, mark, text) = if view.footer_warns {
            (icons::WARNING, ink::WARN, ink::WARN)
        } else {
            (icons::INFO, ink::SUB, ink::MUTED)
        };
        icon(c, &fonts.icons, sign, (pad + px(8.0), top + help_pad + help_line / 2.0), mark);
        for (i, words) in help.iter().enumerate() {
            let base = style::baseline(&fonts.small, top + help_pad + i as f32 * help_line, help_line);
            c.text(&fonts.small, help_left, base, words, text);
        }
    }

    // The rows, as unselected and as selected.
    let mut chosen = style::Canvas { w: plain.w, h: plain.h, px: plain.px.clone() };
    for (selected, c) in [(false, &mut plain), (true, &mut chosen)] {
        for (r, &top) in view.rows.iter().zip(&tops).filter(|(r, _)| !r.section) {
            if selected {
                let band = Rect::new(px(BAND_GAP), top + px(1.0), width - 2.0 * px(BAND_GAP), row - px(2.0));
                c.round_rect(band, size::R_CONTROL * s, BAND);
                let edge = px(3.0).max(2.0);
                c.round_rect(Rect::new(band.x0, band.y0 + px(7.0), edge, band.h() - px(14.0)), edge / 2.0, ink::PINK);
            }
            item(c, fonts, r, (pad, width - pad), top, selected, signed);
        }
    }

    let (w, h) = (width as usize, height as usize);
    let row_bytes = w * 4;
    let mut pixels = Vec::with_capacity(row_bytes * 2 * h);
    for y in 0..h {
        pixels.extend_from_slice(&plain.px[y * row_bytes..][..row_bytes]);
        pixels.extend_from_slice(&chosen.px[y * row_bytes..][..row_bytes]);
    }
    Layers {
        width: w as u32,
        height: h as u32,
        pixels,
        rows_top: rows_top as u32,
        row_height: row as u32,
        rows: view.rows.len(),
        highlight: view.highlight,
        band: tops.get(view.highlight).map_or(rows_top, |t| *t) as u32,
        page: view.page,
        scroll: view.scroll,
        depth: view.depth,
        scale: s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;
    use crate::model::Row;

    fn view() -> View {
        View {
            caption: "Main menu".into(),
            path: Vec::new(),
            query: None,
            counter: "2 / 3".into(),
            rows: vec![
                Row {
                    icon: None,
                    section: false,
                    label: "Player".into(),
                    right: Right::Submenu,
                    enabled: true,
                },
                Row {
                    icon: None,
                    section: false,
                    label: "God mode".into(),
                    right: Right::Toggle(true),
                    enabled: false,
                },
                Row {
                    icon: None,
                    section: false,
                    label: "Speed".into(),
                    right: Right::Value("1.0x".into()),
                    enabled: true,
                },
            ],
            highlight: 1,
            more_above: false,
            more_below: false,
            footer: "Some help that is long enough to be wrapped onto a second line of the box"
                .into(),
            footer_warns: false,
            depth: 0,
            page: 0,
            scroll: 0,
            total: 3,
            visible: 11,
        }
    }

    fn at(l: &Layers, layer: usize, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * 2 * l.width + layer as u32 * l.width + x) * 4) as usize;
        l.pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn layout_scales_with_the_picture() {
        let v = view();
        let one = paint(&v, &Fonts::new(&Dots, 1.0));
        let two = paint(&v, &Fonts::new(&Dots, 2.0));
        assert_eq!(
            (one.width, one.rows_top, one.row_height, one.rows),
            (400, 69, 36, 3)
        );
        assert_eq!((two.width, two.rows_top, two.row_height), (800, 138, 72));
        assert_eq!(one.pixels.len(), (one.width * 2 * one.height * 4) as usize);
        assert_eq!(one.band_top(), 69 + 36);
    }

    #[test]
    fn the_selected_row_is_on_a_lighter_box_with_the_accents_edge() {
        let l = paint(&view(), &Fonts::new(&Dots, 1.0));
        // In the middle of the first row, where there is no text.
        let (x, y) = (200, l.rows_top + l.row_height / 2);
        let (plain, band) = (at(&l, 0, x, y), at(&l, 1, x, y));
        assert!(plain[3] == ink::GROUND[3] && plain[..3].iter().all(|&v| v < 30), "{plain:?}");
        assert!(band[3] >= plain[3] && band[..3].iter().zip(plain).all(|(b, p)| *b > p + 25), "{band:?}");
        let edge = |layer| at(&l, layer, BAND_GAP as u32 + 1, y);
        assert_eq!((edge(0), edge(1)), (plain, ink::PINK));
        // The bar on top is the same in both layers.
        assert!((0..l.rows_top).all(|y| (0..l.width).all(|x| at(&l, 0, x, y) == at(&l, 1, x, y))));
    }

    #[test]
    fn the_header_has_the_logo_in_its_colours_and_no_colour_elsewhere() {
        let l = paint(&view(), &Fonts::new(&Dots, 1.0));
        let coloured = |x: u32, y: u32| {
            let p = at(&l, 0, x, y);
            p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap() > 60
        };
        let end = after_logo(1.0) as u32 - 12;
        let logo = (0..end).flat_map(|x| (0..HEADER as u32).map(move |y| (x, y)));
        assert!(logo.filter(|&(x, y)| coloured(x, y)).count() > 100);
        assert!(!(end..l.width).any(|x| (0..HEADER as u32).any(|y| coloured(x, y))));
    }

    #[test]
    fn the_way_to_a_page_gives_up_its_first_steps_when_it_is_too_long() {
        let atlas = Dots.atlas(Face::Body, 10);
        let above = ["Vehicles".to_owned(), "Spawn".to_owned()];
        let whole = way(&atlas, &above, 1000.0);
        assert_eq!(whole, "Trainer \u{203a} Vehicles \u{203a} Spawn");
        assert_eq!(way(&atlas, &[], 1000.0), "Trainer");
        let less = atlas.measure(&whole) as f32 - 1.0;
        assert_eq!(way(&atlas, &above, less), "Trainer \u{203a} \u{2026} \u{203a} Spawn");
        for room in [10.0, 60.0, 90.0, less] {
            assert!(atlas.measure(&way(&atlas, &above, room)) as f32 <= room.max(12.0), "{room}");
        }
    }

    #[test]
    fn what_is_typed_stays_in_sight_and_the_page_is_in_the_way_to_it() {
        let atlas = Dots.atlas(Face::Bold, 10);
        assert_eq!(typed_end(&atlas, "ABCDEF", 1000.0), "ABCDEF");
        assert_eq!(typed_end(&atlas, "ABCDEF", atlas.measure("DEF") as f32), "DEF");
        assert_eq!(typed_end(&atlas, "", 5.0), "");
        // The caret, the only pink of the header, moves with what is typed.
        let caret = |query: &str| {
            let l = paint(&View { query: Some(query.into()), ..view() }, &Fonts::new(&Dots, 1.0));
            (0..l.width).find(|&x| at(&l, 0, x, 42) == ink::PINK).expect("a caret")
        };
        assert!(caret("") < caret("AB") && caret("AB") < caret("ABCD"));
        assert!(caret(&"W".repeat(24)) < 400 - PAD as u32);
    }

    #[test]
    fn the_preview_shows_the_band_on_the_selected_row() {
        let l = paint(&view(), &Fonts::new(&Dots, 1.0));
        let rgb = l.over([0, 0, 0, 255]);
        let blue = |x: u32, y: u32| rgb[((y * l.width + x) * 4 + 2) as usize];
        assert!(blue(200, l.band_top() + l.row_height / 2) > 45);
        assert!(blue(200, l.rows_top + l.row_height / 2) < 30);
    }

    #[test]
    fn a_heading_is_less_tall_and_the_band_stands_under_it() {
        let mut v = view();
        v.rows[0].section = true;
        let l = paint(&v, &Fonts::new(&Dots, 1.0));
        assert_eq!(l.band_top(), l.rows_top + 28);
        // A page that scrolls keeps its height whatever is in view.
        (v.total, v.visible) = (20, 3);
        let headed = paint(&v, &Fonts::new(&Dots, 1.0));
        v.rows[0].section = false;
        assert_eq!(paint(&v, &Fonts::new(&Dots, 1.0)).height, headed.height);
    }

    #[test]
    fn a_page_with_no_line_is_the_header_and_the_keys() {
        let v = View { rows: Vec::new(), highlight: 0, total: 0, footer: String::new(), ..view() };
        assert_eq!(paint(&v, &Fonts::new(&Dots, 1.0)).height, (HEADER + FOOT) as u32);
    }

    #[test]
    fn help_wraps_into_lines() {
        let f = Fonts::new(&Dots, 1.0);
        let lines = style::wrap(&f.body, &view().footer, 400.0);
        assert!(lines.len() >= 2);
        assert!(lines.iter().all(|l| f.body.measure(l) <= 400));
    }
    /// The two stand at either side of the picture, whatever its shape and the menu's size.
    #[test]
    fn the_menu_never_covers_what_f3_shows() {
        for (w, h) in [(1024, 768), (1280, 720), (1280, 800), (1920, 1080), (3440, 1440), (3840, 2160)] {
            for size in [0.6, 1.0, 1.6] {
                let scale = h as f32 / 1080.0 * size;
                let menu = w as f32 - (WIDTH + LEFT) * scale;
                let f3 = crate::hud::corner((w, h)).0 + crate::hud::panel::WIDTH * crate::hud::scale_shown(h, None);
                assert!(menu > f3, "{w}x{h}, size {size}: from {menu}, F3 ends at {f3}");
            }
        }
    }

    /// The page of the speedometer, a mod of the executable's own, in the words of its script.
    #[cfg(windows)]
    fn speedometer() -> crate::model::Page {
        use crate::model::{Item, Kind, Page};
        let script = include_str!("../../../mods/speedometer/main.lua");
        let styles = script.split_once("local STYLES = {").and_then(|(_, rest)| rest.split_once("\n}")).expect("the styles").0;
        let names: Vec<&str> = styles.split("{ \"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        assert_eq!(names.len(), 10, "{names:?}");
        let size = Kind::Number { min: 60.0, max: 160.0, step: 10.0, decimals: 0, suffix: " %" };
        let items = [
            ("Speedometer", "A dash with the speed, the gear and the revs, shown only while you are in a vehicle.", Kind::Toggle),
            ("Style", "What the dash looks like.", Kind::Choice(names.leak())),
            ("Unit", "Kilometres or miles an hour.", Kind::Choice(&["km/h", "mph"])),
            ("Position", "Where the dash sits on the screen.", Kind::Choice(&["Bottom right", "Bottom centre", "Right, middle"])),
            ("Size", "How big the dash is.", size),
        ];
        let said = |text: &str| assert!(script.contains(&format!("\"{text}\"")), "{text}");
        for (label, help, kind) in &items {
            [*label, *help].into_iter().for_each(said);
            if let Kind::Choice(options) = kind {
                options.iter().for_each(|o| said(o));
            }
        }
        Page { title: "Speedometer", items: items.into_iter().map(|(label, help, kind)| Item::new("mod.0.0", label, help, kind)).collect() }
    }

    /// Every text of the menu in every language, with the letters it is shown with: none is cut, no help is longer than
    /// its card, no letter is missing.
    #[cfg(windows)]
    #[test]
    fn every_language_fits() {
        use crate::i18n_trainer::tr_in;
        use crate::model::Kind;
        /// The menu's letters; its signs take no part here and are long to draw.
        struct Letters(crate::embedded::Embedded<crate::gdi::GdiSmooth>);
        impl FontSource for Letters {
            fn atlas(&self, face: Face, px: u32) -> Atlas {
                self.0.atlas(face, px)
            }
            fn glyphs(&self, face: Face, px: u32, chars: &[char]) -> Vec<(char, crate::font::Glyph)> {
                if face == Face::Icons { Vec::new() } else { self.0.glyphs(face, px, chars) }
            }
        }
        let source = Letters(crate::embedded::Embedded::new(crate::gdi::GdiSmooth));
        let check = &|tag: &'static str| {
            let (mut cut, mut long) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
            let mut pages = crate::tree::pages();
            pages.push(speedometer());
            let mut texts: Vec<String> = HINTS.iter().map(|t| tr_in(tag, t)).collect();
            for page in &pages {
                texts.push(tr_in(tag, page.title));
                for item in &page.items {
                    texts.extend([tr_in(tag, item.label), tr_in(tag, item.help)]);
                    if let Kind::Choice(options) = item.kind {
                        texts.extend(options.iter().map(|o| tr_in(tag, o)));
                    }
                }
            }
            for scale in [2.0 / 3.0, 1.0, 4.0 / 3.0, 2.0] {
                let mut fonts = Fonts::new(&source, scale);
                fonts.learn(&source, texts.iter().map(String::as_str));
                let mut fits = |atlas: &Atlas, text: &str, room: f32| {
                    let there = |c: char| c.is_ascii() || atlas.extra.binary_search_by_key(&c, |(e, _)| *e).is_ok();
                    assert!(text.chars().all(there), "{tag}: letters of {text}");
                    if atlas.measure(text) as f32 > room {
                        cut.insert(format!("{tag} {scale:.2}: {text} ({} of {room:.0})", atlas.measure(text)));
                    }
                };
                let mut keys = (4.0 * (size::KEY * PARTS + 3.0) + 9.0 + 28.0) * scale;
                for hint in HINTS {
                    keys += fonts.small.measure(&tr_in(tag, hint)) as f32;
                }
                assert!(keys <= (WIDTH - 2.0 * PAD) * scale, "{tag}: the keys take {keys}");
                for page in &pages {
                    fits(&fonts.bold, &tr_in(tag, page.title), title_room(&fonts, "88 / 88"));
                    let signed = page.items.iter().any(|i| icons::of(i.id).is_some());
                    for item in &page.items {
                        let label = tr_in(tag, item.label);
                        let rights = match item.kind {
                            Kind::Section => {
                                fits(&fonts.key, &label, (WIDTH - 2.0 * PAD) * scale);
                                continue;
                            }
                            Kind::Submenu(_) => vec![Right::Submenu],
                            Kind::Toggle => vec![Right::Toggle(true)],
                            Kind::Action => vec![Right::Nothing],
                            Kind::Choice(options) => options.iter().map(|o| Right::Value(tr_in(tag, o))).collect(),
                            Kind::Number { max, decimals, suffix, .. } => {
                                vec![Right::Value(format!("{max:.0$}{suffix}", usize::from(decimals)))]
                            }
                        };
                        for right in rights {
                            if let Right::Value(value) = &right {
                                fits(&fonts.value, value, WIDTH * scale);
                            }
                            // (Its page's own name is whole in the header: the weather's, beside its longest values.)
                            if item.label != page.title {
                                fits(&fonts.bold, &label, label_room(&fonts, &right, signed));
                            }
                        }
                        let room = (WIDTH - 2.0 * PAD - 24.0) * scale;
                        let lines = style::wrap(&fonts.small, &tr_in(tag, item.help), room);
                        if lines.len() > HELP_LINES {
                            long.insert(format!("{tag} {scale:.2}: {} lines: {}", lines.len(), item.help));
                        }
                    }
                }
            }
            assert!(cut.is_empty() && long.is_empty(), "{} cut: {cut:#?}\n{} too long: {long:#?}", cut.len(), long.len());
        };
        std::thread::scope(|all| {
            for tag in ["en", "fr", "es", "pt-BR", "de", "it", "pl", "tr", "ru", "zh-CN", "zh-TW"] {
                all.spawn(move || check(tag));
            }
        });
    }
}
