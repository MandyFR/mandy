//! The trainer menu (F4) as pixels, painted on the CPU when it changes, in the launcher's look
//! that the F1 menu and the F3 panel share (`crate::style`): a dark violet card with rounded
//! corners, a header that says MANDY TRAINER, a bar with the page's caption
//! and `n / N`, the rows (the selected one on a violet band), a foot with the scroll marks, and a box with the selected item's help.
//!
//! Two layers are painted side by side: every row as unselected, and every
//! row as selected. The overlay shows the second inside the highlight band
//! and the first elsewhere, so the band can slide from row to row on the
//! card without painting anything again.

use crate::font::{Atlas, Face, FontSource};
use crate::model::{Right, View};
use crate::style::{self, Rect, colour, mix};

/// Sizes at a 1080-line picture, in pixels.
pub const LEFT: f32 = 28.0;
pub const TOP: f32 = 28.0;
const WIDTH: f32 = 432.0;
const HEADER: f32 = 60.0;
const SUBTITLE: f32 = 32.0;
const ROW: f32 = 36.0;
const FOOT: f32 = 22.0;
const GAP: f32 = 6.0;
const PAD: f32 = 14.0;
const RADIUS: f32 = 10.0;
const TITLE_PX: f32 = 26.0;
const BODY_PX: f32 = 20.0;
const CAPTION_PX: f32 = 15.0;
const SMALL_PX: f32 = 15.0;
/// Lines of help at most.
const HELP_LINES: usize = 3;

/// Straight RGBA.
pub(crate) type Colour = [u8; 4];

/// The faces at one scale.
pub struct Fonts {
    pub title: Atlas,
    pub body: Atlas,
    pub bold: Atlas,
    pub small: Atlas,
    pub scale: f32,
}

impl Fonts {
    pub fn new(source: &dyn FontSource, scale: f32) -> Fonts {
        let px = |base: f32| (base * scale).round().max(6.0) as u32;
        Fonts {
            title: source.atlas(Face::Bold, px(TITLE_PX)),
            body: source.atlas(Face::Body, px(BODY_PX)),
            bold: source.atlas(Face::Bold, px(CAPTION_PX)),
            small: source.atlas(Face::Body, px(SMALL_PX)),
            scale,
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
    /// The rows' place: the first one's top, a row's height, how many.
    pub rows_top: u32,
    pub row_height: u32,
    pub rows: usize,
    /// The selected row among them.
    pub highlight: usize,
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
        self.rows_top + self.highlight as u32 * self.row_height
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

/// Paints `view` at `fonts.scale` (1: a 1080-line picture).
pub fn paint(view: &View, fonts: &Fonts) -> Layers {
    let s = fonts.scale;
    let px = |v: f32| (v * s).round();
    let (width, header, subtitle, row, foot, gap, pad, radius) =
        (px(WIDTH), px(HEADER), px(SUBTITLE), px(ROW), px(FOOT), px(GAP), px(PAD), px(RADIUS));
    let help_lines: Vec<String> = style::wrap(&fonts.body, &view.footer, width - 2.0 * pad)
        .into_iter()
        .take(HELP_LINES)
        .collect();
    let help_line = fonts.body.height().max(1) as f32;
    let help_height = if help_lines.is_empty() {
        0.0
    } else {
        px(3.0) + pad * 0.6 * 2.0 + help_lines.len() as f32 * help_line
    };
    let rows_top = header + subtitle;
    let rows_bottom = rows_top + row * view.rows.len() as f32;
    let card_bottom = rows_bottom + foot;
    let mut height = card_bottom;
    if help_height > 0.0 {
        height += gap + help_height;
    }

    let make = || style::Canvas::new(width as u32, height as u32);
    let mut layers = [make(), make()];
    for (selected, c) in layers.iter_mut().enumerate() {
        let selected = selected == 1;
        let card = Rect::new(0.0, 0.0, width, card_bottom);

        // The header: MANDY TRAINER under the launcher's bar, the key on the right.
        c.shape(card, radius, (0.0, header), |_| colour::RAIL);
        let ty = style::baseline(&fonts.title, px(4.0), header - px(4.0));
        c.text(&fonts.title, pad, ty, "MANDY TRAINER", colour::TEXT);
        let sy = style::baseline(&fonts.small, px(4.0), header - px(4.0));
        c.text_right(&fonts.small, width - pad, sy, "F4", colour::MUTED);

        // The page's caption and where the cursor is.
        c.rect(Rect::new(0.0, header, width, subtitle), colour::SURFACE);
        c.rect(Rect::new(0.0, header + subtitle - px(1.0).max(1.0), width, px(1.0).max(1.0)), colour::HAIRLINE);
        let by = style::baseline(&fonts.bold, header, subtitle);
        c.text(&fonts.bold, pad, by, &view.caption, mix(colour::VIOLET, colour::TEXT, 0.35));
        c.text_right(&fonts.bold, width - pad, by, &view.counter, colour::MUTED);

        // The rows.
        c.shape(card, radius, (rows_top, rows_bottom), |_| colour::GROUND);
        for (i, r) in view.rows.iter().enumerate() {
            let top = rows_top + i as f32 * row;
            if selected {
                let band = Rect::new(px(5.0), top + px(3.0), width - px(10.0), row - px(6.0));
                c.shape(band, px(7.0), (f32::MIN, f32::MAX), |x| {
                    mix(colour::PRIMARY, colour::VIOLET, x as f32 / width)
                });
            }
            let fg = if r.enabled {
                colour::TEXT
            } else if selected {
                mix(colour::TEXT, colour::PRIMARY, 0.45)
            } else {
                colour::with_alpha(colour::MUTED, 150)
            };
            let y = style::baseline(&fonts.body, top, row);
            let right = width - pad;
            let room = match &r.right {
                Right::Nothing => right - pad,
                Right::Submenu => right - pad - px(18.0),
                Right::Toggle(_) => right - pad - px(44.0),
                Right::Value(v) => right - pad - fonts.body.measure(&format!("\u{2039} {v} \u{203a}")) as f32 - px(10.0),
            };
            c.text(&fonts.body, pad, y, &style::fit(&fonts.body, &r.label, room.max(px(60.0))), fg);
            match &r.right {
                Right::Nothing => {}
                Right::Submenu => {
                    let mark = if selected { colour::TEXT } else { colour::MUTED };
                    c.text_right(&fonts.body, right, y, "\u{203a}", mark);
                }
                Right::Toggle(on) => {
                    let (w, h) = (px(32.0), px(18.0));
                    let track = Rect::new(right - w, top + (row - h) / 2.0, w, h);
                    let ground = match (*on, r.enabled) {
                        (true, true) => colour::OK,
                        (true, false) => colour::with_alpha(colour::OK, 110),
                        (false, _) if selected => colour::with_alpha(colour::RAIL, 200),
                        (false, _) => colour::SURFACE_2,
                    };
                    c.round_rect(track, h / 2.0, ground);
                    let knob = h / 2.0 - px(3.0);
                    let kx = if *on { track.x1 - h / 2.0 } else { track.x0 + h / 2.0 };
                    let kc = if r.enabled { colour::TEXT } else { colour::MUTED };
                    c.dot(kx, track.y0 + h / 2.0, knob, kc);
                }
                Right::Value(v) => {
                    if selected {
                        c.text_right(&fonts.body, right, y, &format!("\u{2039} {v} \u{203a}"), colour::TEXT);
                    } else {
                        c.text_right(&fonts.body, right, y, v, value_colour());
                    }
                }
            }
        }

        // The foot, with the scroll marks lit where there is more.
        c.shape(card, radius, (rows_bottom, card_bottom), |_| colour::RAIL);
        let (mid, fy, size) = (width / 2.0, rows_bottom + foot / 2.0, px(5.0));
        let lit = |more: bool| if more { colour::TEXT } else { colour::with_alpha(colour::MUTED, 80) };
        let up = [(mid - px(14.0) - size, fy + size / 2.0), (mid - px(14.0), fy - size / 2.0), (mid - px(14.0) + size, fy + size / 2.0)];
        let down = [(mid + px(14.0) - size, fy - size / 2.0), (mid + px(14.0), fy + size / 2.0), (mid + px(14.0) + size, fy - size / 2.0)];
        c.polyline(&up, px(2.0), lit(view.more_above));
        c.polyline(&down, px(2.0), lit(view.more_below));

        let mut top = card_bottom;
        // The help, or the backend's answer.
        if help_height > 0.0 {
            top += gap;
            let b = Rect::new(0.0, top, width, help_height);
            c.round_rect(b, radius, colour::GROUND);
            let text = if view.footer_warns { colour::WARN } else { colour::TEXT };
            for (i, line) in help_lines.iter().enumerate() {
                let y = top + px(3.0) + pad * 0.6 + i as f32 * help_line;
                c.text(&fonts.body, pad, style::baseline(&fonts.body, y, help_line), line, text);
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
            caption: "MAIN MENU".into(),
            counter: "2 / 3".into(),
            rows: vec![
                Row {
                    label: "Player".into(),
                    right: Right::Submenu,
                    enabled: true,
                },
                Row {
                    label: "God mode".into(),
                    right: Right::Toggle(true),
                    enabled: false,
                },
                Row {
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
            (432, 92, 36, 3)
        );
        assert_eq!((two.width, two.rows_top, two.row_height), (864, 184, 72));
        assert_eq!(one.pixels.len(), (one.width * 2 * one.height * 4) as usize);
        assert_eq!(one.band_top(), 92 + 36);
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
        // The header and the caption bar are the same in both layers, dark violet.
        assert_eq!(at(&l, 0, 200, 30), at(&l, 1, 200, 30));
        let bar = at(&l, 0, 200, l.rows_top - 6);
        assert_eq!(bar, colour::SURFACE);
        // No coloured bar across the top: the header's own colour.
        assert_eq!(at(&l, 0, 20, 2), at(&l, 0, 410, 2));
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
    fn help_wraps_into_lines() {
        let f = Fonts::new(&Dots, 1.0);
        let lines = style::wrap(&f.body, &view().footer, 400.0);
        assert!(lines.len() >= 2);
        assert!(lines.iter().all(|l| f.body.measure(l) <= 400));
    }
}
