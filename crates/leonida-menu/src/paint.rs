//! The trainer menu (F4) as pixels, painted on the CPU when it changes, in the launcher's colours
//! (`crate::style`): a dark card with rounded corners under a violet-to-pink banner with Mandy's wordmark, the page's
//! title and `n / N`, the rows with their signs (the selected one on a violet band with a pink edge), headings between
//! them, a bar that shows how far the page is scrolled, the keys, and a box with the selected item's help.
//!
//! Two layers are painted side by side: every row as unselected, and every
//! row as selected. The overlay shows the second inside the highlight band
//! and the first elsewhere, so the band can slide from row to row on the
//! card without painting anything again.

use crate::font::{Atlas, Face, FontSource};
use crate::i18n_trainer::tr;
use crate::icons;
use crate::model::{Right, Row, View};
use crate::style::{self, Rect, colour, mix};

/// Sizes at a 1080-line picture, in pixels.
pub const LEFT: f32 = 28.0;
pub const TOP: f32 = 28.0;
const WIDTH: f32 = 420.0;
const HEADER: f32 = 72.0;
const MARK: f32 = 32.0;
const SUBTITLE: f32 = 34.0;
const ROW: f32 = 38.0;
const SECTION: f32 = 28.0;
const ROWS_PAD: f32 = 5.0;
const FOOT: f32 = 30.0;
const GAP: f32 = 8.0;
const PAD: f32 = 18.0;
const RADIUS: f32 = 12.0;
const TITLE_PX: f32 = 17.0;
const BODY_PX: f32 = 19.0;
const CAPTION_PX: f32 = 16.0;
const SMALL_PX: f32 = 14.0;
const ICON_PX: f32 = 18.0;
const HINT_PX: f32 = 12.0;
/// Where the labels start when the page's rows have signs.
const SIGNED: f32 = 32.0;
/// Lines of help at most.
const HELP_LINES: usize = 3;

/// Straight RGBA.
pub(crate) type Colour = [u8; 4];

/// The words of the keys at the foot.
pub(crate) const HINTS: [&str; 3] = ["Navigate", "Select", "Back"];

/// The faces at one scale.
pub struct Fonts {
    pub title: Atlas,
    pub body: Atlas,
    pub bold: Atlas,
    pub small: Atlas,
    /// The signs of the rows, and the keys at the foot.
    pub icons: Atlas,
    pub hints: Atlas,
    pub scale: f32,
}

impl Fonts {
    pub fn new(source: &dyn FontSource, scale: f32) -> Fonts {
        let px = |base: f32| (base * scale).round().max(6.0) as u32;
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
            title: text(Face::Bold, px(TITLE_PX)),
            body: text(Face::Body, px(BODY_PX)),
            bold: text(Face::Bold, px(CAPTION_PX)),
            small: text(Face::Body, px(SMALL_PX)),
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
            (&mut self.bold, Face::Bold, CAPTION_PX),
            (&mut self.small, Face::Body, SMALL_PX),
        ];
        for (atlas, face, base) in faces {
            let missing: Vec<char> = new
                .iter()
                .copied()
                .filter(|c| atlas.extra.binary_search_by_key(c, |(have, _)| *have).is_err())
                .collect();
            if !missing.is_empty() {
                atlas.extra.extend(source.glyphs(face, (base * scale).round().max(6.0) as u32, &missing));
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

/// A value's colour on an unselected row: the violet lightened.
fn value_colour() -> Colour {
    mix(colour::VIOLET, colour::TEXT, 0.45)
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

/// The keys at the foot: each one's signs, then what it does.
fn hints(c: &mut style::Canvas, fonts: &Fonts, left: f32, top: f32, height: f32) {
    let px = |v: f32| (v * fonts.scale).round();
    let (mut x, middle) = (left, top + height / 2.0);
    let y = style::baseline(&fonts.small, top, height);
    let keys: [(&[char], &str); 3] =
        [(&[icons::UP, icons::DOWN], HINTS[0]), (&[icons::ENTER], HINTS[1]), (&[icons::BACK], HINTS[2])];
    for (signs, label) in keys {
        if !fonts.hints.extra.is_empty() {
            for sign in signs {
                icon(c, &fonts.hints, *sign, (x + px(7.0), middle), colour::TEXT);
                x += px(14.0);
            }
            x += px(5.0);
        }
        x = c.text(&fonts.small, x, y, &tr(label), colour::MUTED) + px(16.0);
    }
}

/// A row as an item: its sign, its label and what it shows on its right.
fn item(c: &mut style::Canvas, fonts: &Fonts, r: &Row, (left, right): (f32, f32), top: f32, selected: bool, signed: bool) {
    let px = |v: f32| (v * fonts.scale).round();
    let row = px(ROW);
    let fg = match (r.enabled, selected) {
        (true, _) => colour::TEXT,
        (false, true) => mix(colour::TEXT, colour::PRIMARY, 0.45),
        (false, false) => colour::with_alpha(colour::MUTED, 150),
    };
    let quiet = if selected || !r.enabled { fg } else { colour::MUTED };
    if let Some(sign) = r.icon {
        icon(c, &fonts.icons, sign, (left + px(10.0), top + row / 2.0), quiet);
    }
    let x = if signed { left + px(SIGNED) } else { left };
    let y = style::baseline(&fonts.body, top, row);
    let shown = match &r.right {
        Right::Value(v) if selected => format!("\u{2039} {v} \u{203a}"),
        Right::Value(v) => v.clone(),
        _ => String::new(),
    };
    let taken = match &r.right {
        Right::Nothing => 0.0,
        Right::Submenu => px(18.0),
        Right::Toggle(_) => px(46.0),
        // As wide as while selected, so the label is cut at the same place.
        Right::Value(v) => fonts.body.measure(&format!("\u{2039} {v} \u{203a}")) as f32 + px(10.0),
    };
    let room = (right - x - taken).max(px(60.0));
    c.text(&fonts.body, x, y, &style::fit(&fonts.body, &r.label, room), fg);
    match &r.right {
        Right::Nothing => {}
        Right::Submenu => {
            let (cx, cy, d) = (right - px(5.0), top + row / 2.0, px(4.0));
            c.polyline(&[(cx - d / 2.0, cy - d), (cx + d / 2.0, cy), (cx - d / 2.0, cy + d)], px(1.6), quiet);
        }
        Right::Toggle(on) => {
            let (w, h) = (px(34.0), px(18.0));
            let track = Rect::new(right - w, top + ((row - h) / 2.0).round(), w, h);
            let ground = match (*on, r.enabled) {
                (true, true) => colour::PINK,
                (true, false) => colour::with_alpha(colour::PINK, 110),
                (false, _) if selected => colour::with_alpha(colour::RAIL, 200),
                (false, _) => colour::HAIRLINE,
            };
            c.round_rect(track, h / 2.0, ground);
            let kx = if *on { track.x1 - h / 2.0 } else { track.x0 + h / 2.0 };
            c.dot(kx, track.y0 + h / 2.0, h / 2.0 - px(3.0), if r.enabled { colour::TEXT } else { colour::MUTED });
        }
        Right::Value(_) => {
            c.text_right(&fonts.body, right, y, &shown, if selected { colour::TEXT } else { value_colour() });
        }
    }
}

/// Paints `view` at `fonts.scale` (1: a 1080-line picture).
pub fn paint(view: &View, fonts: &Fonts) -> Layers {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let (width, header, subtitle, row, foot, gap, pad, radius) =
        (px(WIDTH), px(HEADER), px(SUBTITLE), px(ROW), px(FOOT), px(GAP), px(PAD), px(RADIUS));
    let line = px(1.0).max(1.0);
    let (help_left, help_pad) = (if fonts.icons.extra.is_empty() { pad } else { pad + px(26.0) }, px(11.0));
    let help_lines: Vec<String> =
        style::wrap(&fonts.small, &view.footer, width - help_left - pad).into_iter().take(HELP_LINES).collect();
    let help_line = fonts.small.height().max(1) as f32;
    let help_height =
        if help_lines.is_empty() { 0.0 } else { help_pad * 2.0 + help_lines.len() as f32 * help_line };

    let rows_top = header + subtitle + px(ROWS_PAD);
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
    let rows_bottom = end + px(ROWS_PAD);
    let card_bottom = rows_bottom + foot;
    let height = card_bottom + if help_height > 0.0 { gap + help_height } else { 0.0 };
    let signed = !fonts.icons.extra.is_empty() && view.rows.iter().any(|r| r.icon.is_some());

    let make = || style::Canvas::new(width as u32, height as u32);
    let mut layers = [make(), make()];
    for (selected, c) in layers.iter_mut().enumerate() {
        let selected = selected == 1;
        let card = Rect::new(0.0, 0.0, width, card_bottom);

        // The banner: the launcher's violet to its pink, aslant, darker towards its foot.
        c.shape_at(card, radius, (0.0, header), |x, y| {
            let t = (x as f32 + y as f32 * 0.8) / (width + header * 0.8);
            let deep = [0x4c, 0x1d, 0x95, 255];
            let across =
                if t < 0.5 { mix(deep, colour::VIOLET, t * 2.0) } else { mix(colour::VIOLET, colour::PINK, t * 2.0 - 1.0) };
            mix(across, colour::RAIL, 0.22 * y as f32 / header)
        });
        let mark = px(MARK);
        let mark_end = crate::mark::paint_tall(c, pad, ((header - mark) / 2.0).round(), mark, [255; 4]);
        let ty = style::baseline(&fonts.title, (header - mark) / 2.0 + mark * 0.42, mark * 0.6);
        let white = [255, 255, 255, 215];
        c.text(&fonts.title, mark_end + px(10.0), ty, "Trainer", white);
        c.text_right(&fonts.title, width - pad, ty, "F4", white);

        // The page's title (or what is typed on a search page), and where the cursor is.
        c.rect(Rect::new(0.0, header, width, subtitle), colour::RAIL);
        let by = style::baseline(&fonts.bold, header, subtitle);
        match &view.query {
            Some(query) => {
                let at = c.text(&fonts.bold, pad, by, &format!("{} : ", view.caption), value_colour());
                let at = c.text(&fonts.bold, at, by, query, colour::TEXT);
                let caret = Rect::new(at + px(2.0), header + px(9.0), px(2.0).max(1.0), subtitle - px(18.0));
                c.rect(caret, colour::PINK);
            }
            None => {
                c.text(&fonts.bold, pad, by, &view.caption, value_colour());
            }
        }
        c.text_right(&fonts.bold, width - pad, by, &view.counter, colour::MUTED);

        // The rows.
        c.shape(card, radius, (header + subtitle, rows_bottom), |_| colour::GROUND);
        for (r, &top) in view.rows.iter().zip(&tops) {
            if r.section {
                let y = style::baseline(&fonts.small, top + px(5.0), px(SECTION) - px(5.0));
                let at = c.text(&fonts.small, pad, y, &r.label, mix(colour::PINK, colour::TEXT, 0.35));
                let rule = Rect::new(at + px(10.0), top + px(5.0) + ((px(SECTION) - px(5.0)) / 2.0).round(), width - pad - at - px(10.0), line);
                c.rect(rule, colour::HAIRLINE);
                continue;
            }
            if selected {
                let band = Rect::new(px(8.0), top + px(1.0), width - px(16.0), row - px(2.0));
                c.round_rect(band, px(8.0), colour::PRIMARY);
                c.round_rect(Rect::new(px(8.0), top + px(9.0), px(3.0), row - px(18.0)), px(1.5), colour::PINK);
            }
            item(c, fonts, r, (pad, width - pad), top, selected, signed);
        }
        // How far the page is scrolled.
        if scrolls {
            let (track, w) = (rows_bottom - header - subtitle - px(16.0), px(3.0));
            let long = (track * view.visible as f32 / view.total as f32).max(px(18.0));
            let most = (view.total - view.visible).max(1) as f32;
            let top = header + subtitle + px(8.0) + (track - long) * (view.scroll as f32 / most).min(1.0);
            c.round_rect(Rect::new(width - px(5.0), top, w, long), w / 2.0, colour::KEY_EDGE);
        }

        // The keys.
        c.shape(card, radius, (rows_bottom, card_bottom), |_| colour::RAIL);
        hints(c, fonts, pad, rows_bottom, foot);

        // The help, or the backend's answer.
        if help_height > 0.0 {
            let top = card_bottom + gap;
            c.round_rect(Rect::new(0.0, top, width, help_height), radius, colour::GROUND);
            let (sign, ink, text) = if view.footer_warns {
                (icons::WARNING, colour::WARN, colour::WARN)
            } else {
                (icons::INFO, colour::PINK, colour::TEXT)
            };
            icon(c, &fonts.icons, sign, (pad + px(8.0), top + help_pad + help_line / 2.0), ink);
            for (i, words) in help_lines.iter().enumerate() {
                let y = style::baseline(&fonts.small, top + help_pad + i as f32 * help_line, help_line);
                c.text(&fonts.small, help_left, y, words, text);
            }
        }
    }

    let [normal, chosen] = layers;
    let (w, h) = (width as usize, height as usize);
    let row_bytes = w * 4;
    let mut pixels = Vec::with_capacity(row_bytes * 2 * h);
    for y in 0..h {
        pixels.extend_from_slice(&normal.px[y * row_bytes..][..row_bytes]);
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
            (420, 111, 38, 3)
        );
        assert_eq!((two.width, two.rows_top, two.row_height), (840, 222, 76));
        assert_eq!(one.pixels.len(), (one.width * 2 * one.height * 4) as usize);
        assert_eq!(one.band_top(), 111 + 38);
    }

    #[test]
    fn the_selected_row_is_on_a_violet_band() {
        let l = paint(&view(), &Fonts::new(&Dots, 1.0));
        // In the middle of the first row, where there is no text.
        let (x, y) = (200, l.rows_top + l.row_height / 2);
        let dark = at(&l, 0, x, y);
        let band = at(&l, 1, x, y);
        assert!(dark[2] < 70 && dark[3] > 200, "{dark:?}");
        assert!(band[2] > 180 && band[0] > 90 && band[3] == 255, "{band:?}");
        // The banner and the title's bar are the same in both layers.
        assert_eq!(at(&l, 0, 200, 30), at(&l, 1, 200, 30));
        let bar = at(&l, 0, 250, l.rows_top - 10);
        assert_eq!(bar, colour::RAIL);
        // The banner goes from violet to pink.
        let (left, right) = (at(&l, 0, 20, 6), at(&l, 0, 400, 6));
        assert!(left[0] < 120 && right[0] > 200, "{left:?} {right:?}");
    }

    #[test]
    fn the_preview_shows_the_band_on_the_selected_row() {
        let l = paint(&view(), &Fonts::new(&Dots, 1.0));
        let rgb = l.over([0, 0, 0, 255]);
        let blue = |x: u32, y: u32| rgb[((y * l.width + x) * 4 + 2) as usize];
        assert!(blue(200, l.band_top() + l.row_height / 2) > 180);
        assert!(blue(200, l.rows_top + l.row_height / 2) < 70);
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
    fn help_wraps_into_lines() {
        let f = Fonts::new(&Dots, 1.0);
        let lines = style::wrap(&f.body, &view().footer, 400.0);
        assert!(lines.len() >= 2);
        assert!(lines.iter().all(|l| f.body.measure(l) <= 400));
    }
}
