//! Leonida: the launcher's look for the renderer's own overlays, the F3
//! stats panel and the F1 settings menu (`leonida-gpu`, `host/hud.rs` and
//! `host/menu.rs`): its colours, rounded boxes, the violet-to-pink bar and
//! text in Segoe UI from the system's fonts ([`crate::gdi`]; the dot font
//! where there are none), painted on the CPU into premultiplied RGBA that
//! the GPU side lays over the picture as it does the trainer menu.
//!
//! `LEONIDA_PANEL_STYLE=classic` keeps the old white-on-black dot-letter
//! panel and menu (read by `leonida-gpu`'s `host/hud.rs`).

use std::collections::HashMap;

use crate::font::{Atlas, Face, FontSource, Glyph};

/// Straight RGBA.
pub type Rgba = [u8; 4];

/// The launcher's colours.
pub mod colour {
    use super::Rgba;
    /// The panel's and the menu's ground, at about 92 % opacity.
    pub const GROUND: Rgba = [0x15, 0x12, 0x2b, 235];
    pub const RAIL: Rgba = [0x10, 0x0d, 0x22, 255];
    pub const SURFACE: Rgba = [0x1f, 0x1a, 0x3d, 255];
    pub const SURFACE_2: Rgba = [0x26, 0x20, 0x49, 255];
    pub const HAIRLINE: Rgba = [0x35, 0x2d, 0x63, 255];
    pub const TEXT: Rgba = [0xec, 0xe9, 0xff, 255];
    pub const MUTED: Rgba = [0xa5, 0x9f, 0xcf, 255];
    pub const VIOLET: Rgba = [0x8b, 0x5c, 0xf6, 255];
    pub const PRIMARY: Rgba = [0x7c, 0x3a, 0xed, 255];
    /// Only for the DLSS value, and the bar's end.
    pub const PINK: Rgba = [0xec, 0x48, 0x99, 255];
    pub const OK: Rgba = [0x34, 0xd3, 0x99, 255];
    pub const WARN: Rgba = [0xfb, 0xbf, 0x24, 255];
    pub const BAD: Rgba = [0xf8, 0x71, 0x71, 255];
    /// A grey line of the history graphs.
    pub const GRAPH: Rgba = [0x8f, 0x89, 0xb8, 255];
    /// Keycaps: top and bottom of their face, and their edge.
    pub const KEY_TOP: Rgba = [0x2e, 0x27, 0x57, 255];
    pub const KEY_BOTTOM: Rgba = [0x24, 0x1e, 0x48, 255];
    pub const KEY_EDGE: Rgba = [0x4a, 0x3f, 0x86, 255];

    /// `c` with alpha `a`.
    pub const fn with_alpha(c: Rgba, a: u8) -> Rgba {
        [c[0], c[1], c[2], a]
    }
}

/// Straight `a` to `b` by `t` (0 to 1).
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    let mut out = [0u8; 4];
    for i in 0..4 {
        out[i] = (f32::from(a[i]) * (1.0 - t) + f32::from(b[i]) * t).round() as u8;
    }
    out
}

/// Atlases by face and size, made once each.
pub struct Type {
    source: Box<dyn FontSource + Send>,
    made: HashMap<(Face, u32), Atlas>,
    /// Leonida: the characters past an atlas's own a text needs ([`Type::want`]), in order.
    wanted: Vec<char>,
}

impl Type {
    pub fn new(source: Box<dyn FontSource + Send>) -> Type {
        Type {
            source,
            made: HashMap::new(),
            wanted: Vec::new(),
        }
    }

    /// `face` at `px` pixels of em height.
    pub fn atlas(&mut self, face: Face, px: u32) -> &Atlas {
        let px = px.max(6);
        let (source, wanted) = (&self.source, &self.wanted);
        self.made.entry((face, px)).or_insert_with(|| {
            let mut atlas = source.atlas(face, px);
            let lacking = lacking(&atlas, wanted);
            add(&mut atlas, source.glyphs(face, px, &lacking));
            atlas
        })
    }

    /// Leonida: makes the characters of `text` an atlas lacks (Cyrillic,
    /// Chinese, Latin past Latin-1, a sign its face does not have) part of
    /// every atlas, made and to be made, where the source has them
    /// ([`FontSource::glyphs`]); the others keep their stand-ins. Call it with
    /// the texts before painting them.
    pub fn want(&mut self, text: &str) {
        let mut new: Vec<char> = text
            .chars()
            .filter(|&c| !c.is_ascii() && !c.is_control() && self.wanted.binary_search(&c).is_err())
            .collect();
        new.sort_unstable();
        new.dedup();
        if new.is_empty() {
            return;
        }
        for (&(face, px), atlas) in &mut self.made {
            let lacking = lacking(atlas, &new);
            add(atlas, self.source.glyphs(face, px, &lacking));
        }
        self.wanted.extend(new);
        self.wanted.sort_unstable();
    }

    /// Forgets every atlas when `most` are made and `face` at `px` is not one
    /// of them, for a painter that may meet any size.
    pub(crate) fn make_room(&mut self, most: usize, face: Face, px: u32) {
        if self.made.len() >= most && !self.made.contains_key(&(face, px.max(6))) {
            self.made.clear();
        }
    }

    /// Several faces at once, for painters that hold them together.
    pub fn atlases<const N: usize>(&mut self, wanted: [(Face, u32); N]) -> [&Atlas; N] {
        for (face, px) in wanted {
            let _ = self.atlas(face, px);
        }
        wanted.map(|(face, px)| &self.made[&(face, px.max(6))])
    }
}

/// Leonida: of `chars`, those the atlas has no glyph of.
fn lacking(atlas: &Atlas, chars: &[char]) -> Vec<char> {
    chars
        .iter()
        .copied()
        .filter(|&c| atlas.extra.binary_search_by_key(&c, |(e, _)| *e).is_err())
        .collect()
}

/// Leonida: `glyphs` added to the atlas's characters past ASCII, kept in order.
fn add(atlas: &mut Atlas, glyphs: Vec<(char, Glyph)>) {
    if glyphs.is_empty() {
        return;
    }
    atlas.extra.extend(glyphs);
    atlas.extra.sort_by_key(|(c, _)| *c);
    atlas.extra.dedup_by_key(|(c, _)| *c);
}

/// A premultiplied RGBA picture.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// A box in pixels: left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect {
            x0: x,
            y0: y,
            x1: x + w,
            y1: y + h,
        }
    }
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    /// Smaller by `d` on every side.
    pub fn inset(&self, d: f32) -> Rect {
        Rect {
            x0: self.x0 + d,
            y0: self.y0 + d,
            x1: self.x1 - d,
            y1: self.y1 - d,
        }
    }
    /// Snapped to whole pixels, so that straight edges are sharp.
    pub fn snapped(&self) -> Rect {
        Rect {
            x0: self.x0.round(),
            y0: self.y0.round(),
            x1: self.x1.round(),
            y1: self.y1.round(),
        }
    }
}

/// The signed distance of the pixel centre (`x`, `y`) from a box with
/// corners of radius `r` (negative inside).
fn distance(b: &Rect, r: f32, x: f32, y: f32) -> f32 {
    let (cx, cy) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    let (hx, hy) = (b.w() / 2.0 - r, b.h() / 2.0 - r);
    let (qx, qy) = ((x - cx).abs() - hx, (y - cy).abs() - hy);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        Canvas {
            w: w as i32,
            h: h as i32,
            px: vec![0; (w * h * 4) as usize],
        }
    }

    /// Lays `colour` with coverage `cover` (0 to 255) over pixel (x, y).
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, colour: Rgba, cover: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || cover == 0 {
            return;
        }
        let a = u32::from(colour[3]) * u32::from(cover) / 255;
        if a == 0 {
            return;
        }
        let at = ((y * self.w + x) * 4) as usize;
        let p = &mut self.px[at..at + 4];
        if a == 255 {
            p.copy_from_slice(&colour);
            return;
        }
        for c in 0..3 {
            let src = u32::from(colour[c]) * a / 255;
            p[c] = (src + u32::from(p[c]) * (255 - a) / 255).min(255) as u8;
        }
        p[3] = (a + u32::from(p[3]) * (255 - a) / 255).min(255) as u8;
    }

    /// The straight colour of pixel (x, y) over black, for tests.
    pub fn at(&self, x: i32, y: i32) -> Rgba {
        let at = ((y * self.w + x) * 4) as usize;
        [
            self.px[at],
            self.px[at + 1],
            self.px[at + 2],
            self.px[at + 3],
        ]
    }

    /// A box with corners of radius `r`, its colour by column (`paint(x)`),
    /// only rows `rows` of it (all: `f32::MIN..f32::MAX`).
    pub fn shape(&mut self, b: Rect, r: f32, rows: (f32, f32), paint: impl Fn(i32) -> Rgba) {
        self.shape_at(b, r, rows, |x, _| paint(x));
    }

    /// [`Canvas::shape`] with a colour by column and row.
    pub fn shape_at(&mut self, b: Rect, r: f32, rows: (f32, f32), paint: impl Fn(i32, i32) -> Rgba) {
        let b = b.snapped();
        let r = r.min(b.w() / 2.0).min(b.h() / 2.0).max(0.0);
        let (y0, y1) = (
            b.y0.max(rows.0.round()) as i32,
            b.y1.min(rows.1.round()) as i32,
        );
        for y in y0.max(0)..y1.min(self.h) {
            let cy = y as f32 + 0.5;
            let corner_row = cy < b.y0 + r || cy > b.y1 - r;
            for x in (b.x0 as i32).max(0)..(b.x1 as i32).min(self.w) {
                let cx = x as f32 + 0.5;
                let cover = if corner_row && (cx < b.x0 + r || cx > b.x1 - r) {
                    (0.5 - distance(&b, r, cx, cy)).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                self.blend(x, y, paint(x, y), (cover * 255.0) as u8);
            }
        }
    }

    /// A filled box with corners of radius `r`.
    pub fn round_rect(&mut self, b: Rect, r: f32, colour: Rgba) {
        self.shape(b, r, (f32::MIN, f32::MAX), |_| colour);
    }

    /// A plain filled box.
    pub fn rect(&mut self, b: Rect, colour: Rgba) {
        self.round_rect(b, 0.0, colour);
    }

    /// The edge of a box with corners of radius `r`, `t` pixels wide, inside it.
    pub fn outline(&mut self, b: Rect, r: f32, t: f32, colour: Rgba) {
        let b = b.snapped();
        let r = r.min(b.w() / 2.0).min(b.h() / 2.0).max(0.0);
        let inner = b.inset(t);
        let ri = (r - t).max(0.0);
        for y in (b.y0 as i32).max(0)..(b.y1 as i32).min(self.h) {
            let cy = y as f32 + 0.5;
            let near_y = cy < b.y0 + r.max(t) + 1.0 || cy > b.y1 - r.max(t) - 1.0;
            for x in (b.x0 as i32).max(0)..(b.x1 as i32).min(self.w) {
                let cx = x as f32 + 0.5;
                let near_x = cx < b.x0 + r.max(t) + 1.0 || cx > b.x1 - r.max(t) - 1.0;
                if !near_x && !near_y {
                    continue;
                }
                let outer = (0.5 - distance(&b, r, cx, cy)).clamp(0.0, 1.0);
                let inside = if inner.w() > 0.0 && inner.h() > 0.0 {
                    (0.5 - distance(&inner, ri, cx, cy)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                self.blend(x, y, colour, ((outer - inside).max(0.0) * 255.0) as u8);
            }
        }
    }

    /// The launcher's signature: a bar from violet to pink across `b`, cut
    /// to the corners of a box `outer` with radius `r` it lies in.
    pub fn signature(&mut self, outer: Rect, r: f32, height: f32) {
        let (x0, w) = (outer.x0, outer.w().max(1.0));
        let rows = (outer.y0, outer.y0 + height.max(1.0));
        self.shape(outer, r, rows, |x| {
            mix(colour::VIOLET, colour::PINK, (x as f32 + 0.5 - x0) / w)
        });
    }

    /// A line through `points`, `width` pixels wide.
    pub fn polyline(&mut self, points: &[(f32, f32)], width: f32, colour: Rgba) {
        let half = width / 2.0;
        for pair in points.windows(2) {
            let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
            let (x0, x1) = (
                (ax.min(bx) - half - 1.0) as i32,
                (ax.max(bx) + half + 1.0).ceil() as i32,
            );
            let (y0, y1) = (
                (ay.min(by) - half - 1.0) as i32,
                (ay.max(by) + half + 1.0).ceil() as i32,
            );
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = (dx * dx + dy * dy).max(1e-6);
            for y in y0..y1 {
                for x in x0..x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let t = (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0);
                    let (qx, qy) = (ax + t * dx - px, ay + t * dy - py);
                    let d = (qx * qx + qy * qy).sqrt() - half;
                    let cover = (0.5 - d).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        self.blend(x, y, colour, (cover * 255.0) as u8);
                    }
                }
            }
        }
    }

    /// A filled circle.
    pub fn dot(&mut self, cx: f32, cy: f32, radius: f32, colour: Rgba) {
        let b = Rect {
            x0: cx - radius,
            y0: cy - radius,
            x1: cx + radius,
            y1: cy + radius,
        };
        for y in (b.y0.floor() as i32)..(b.y1.ceil() as i32) {
            for x in (b.x0.floor() as i32)..(b.x1.ceil() as i32) {
                let d =
                    ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt() - radius;
                self.blend(x, y, colour, ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u8);
            }
        }
    }

    /// `text` with its pen at `x` on baseline `y`; the pen's end.
    pub fn text(&mut self, atlas: &Atlas, x: f32, y: f32, text: &str, colour: Rgba) -> f32 {
        let (mut pen, y) = (x.round() as i32, y.round() as i32);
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
        pen as f32
    }

    /// `text` ending at `right` on baseline `y`; where it starts.
    pub fn text_right(
        &mut self,
        atlas: &Atlas,
        right: f32,
        y: f32,
        text: &str,
        colour: Rgba,
    ) -> f32 {
        let x = right - atlas.measure(text) as f32;
        self.text(atlas, x, y, text, colour);
        x
    }

    /// Runs of text of their own colours, ending at `right`; where they start.
    pub fn runs_right(&mut self, atlas: &Atlas, right: f32, y: f32, runs: &[(&str, Rgba)]) -> f32 {
        let width: i32 = runs.iter().map(|(t, _)| atlas.measure(t)).sum();
        let mut x = right - width as f32;
        let start = x;
        for (t, c) in runs {
            x = self.text(atlas, x, y, t, *c);
        }
        start
    }
}

/// The baseline that centres `atlas`'s capitals and figures in a band from
/// `top`, `height` high.
pub fn baseline(atlas: &Atlas, top: f32, height: f32) -> f32 {
    // Capitals are about seven tenths of the ascent.
    let cap = atlas.ascent as f32 * 0.72;
    (top + (height + cap) / 2.0).round()
}

/// `text` cut with an ellipsis to fit `width`.
pub fn fit(atlas: &Atlas, text: &str, width: f32) -> String {
    if atlas.measure(text) as f32 <= width {
        return text.to_owned();
    }
    let mut out: String = text.to_owned();
    while !out.is_empty() && atlas.measure(&format!("{out}\u{2026}")) as f32 > width {
        out.pop();
    }
    format!("{}\u{2026}", out.trim_end())
}

/// Leonida: [`wrap`], at most `n` lines; when some are left out, the last one shown ends with an ellipsis.
pub fn wrap_at_most(atlas: &Atlas, text: &str, width: f32, n: usize) -> Vec<String> {
    let mut lines = wrap(atlas, text, width);
    if lines.len() > n {
        lines.truncate(n);
        if let Some(last) = lines.last_mut() {
            let mut out = last.clone();
            while !out.is_empty() && atlas.measure(&format!("{out}\u{2026}")) as f32 > width {
                out.pop();
            }
            *last = format!("{}\u{2026}", out.trim_end());
        }
    }
    lines
}

/// Leonida: `word` as it is when it fits `width`, else in pieces that do (one character at least each).
fn pieces(atlas: &Atlas, word: &str, width: f32) -> Vec<String> {
    if atlas.measure(word) as f32 <= width {
        return vec![word.to_owned()];
    }
    let mut out = Vec::new();
    let mut piece = String::new();
    for ch in word.chars() {
        piece.push(ch);
        if atlas.measure(&piece) as f32 > width && piece.chars().count() > 1 {
            piece.pop();
            out.push(std::mem::replace(&mut piece, ch.to_string()));
        }
    }
    if !piece.is_empty() {
        out.push(piece);
    }
    out
}

/// `text` broken into lines no wider than `width`.
pub fn wrap(atlas: &Atlas, text: &str, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    // Leonida: a word wider than the line (Chinese has no spaces) is broken between its characters.
    // (Not at a no-break space: French sets one inside its quotes and before a colon.)
    let words = text
        .split(|c: char| c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}'))
        .filter(|word| !word.is_empty())
        .flat_map(|word| pieces(atlas, word, width));
    for word in words {
        let candidate = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if atlas.measure(&candidate) as f32 > width && !line.is_empty() {
            lines.push(std::mem::replace(&mut line, word.to_owned()));
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_does_not_end_at_a_no_break_space() {
        let mut fonts = Type::new(Box::new(crate::font::Dots));
        let [atlas] = fonts.atlases([(Face::Body, 12)]);
        let width = atlas.measure("use \u{ab} Not") as f32;
        assert_eq!(wrap(atlas, "use \u{ab} Not", width), ["use \u{ab} Not"]);
        assert_eq!(wrap(atlas, "use  \u{ab}\u{a0}Nothing", width), ["use", "\u{ab}\u{a0}Nothing"]);
    }

    #[test]
    fn a_word_wider_than_the_line_is_broken_between_its_characters() {
        let atlas = crate::font::Dots.atlas(Face::Body, 10);
        let width = atlas.measure("abcdefgh") as f32;
        let text = "short 菜单性能面板与诊断提示的显示语言修改后立即生效 end";
        let lines = wrap(&atlas, text, width);
        assert!(
            lines.iter().all(|l| atlas.measure(l) as f32 <= width),
            "{lines:?}"
        );
        assert_eq!(
            lines.concat().replace(' ', ""),
            text.replace(' ', ""),
            "nothing lost"
        );
        assert!(lines.len() > 3);
        // A word that fits stays whole.
        assert_eq!(wrap(&atlas, "a bb ccc", width), ["a bb ccc"]);
    }

    #[test]
    fn lines_left_out_end_the_last_one_shown_with_an_ellipsis() {
        let atlas = crate::font::Dots.atlas(Face::Body, 10);
        let width = atlas.measure("abcdefgh") as f32;
        let text = "one two three four five six seven";
        let all = wrap(&atlas, text, width);
        assert!(all.len() > 2);
        let two = wrap_at_most(&atlas, text, width, 2);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0], all[0]);
        assert!(two[1].ends_with('\u{2026}'), "{two:?}");
        assert!(atlas.measure(&two[1]) as f32 <= width);
        assert_eq!(
            wrap_at_most(&atlas, text, width, 99),
            all,
            "all shown: as they are"
        );
    }

    /// Dots, and one glyph for any character it is asked for, counting the asks.
    struct Every(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl FontSource for Every {
        fn atlas(&self, face: Face, px: u32) -> Atlas {
            crate::font::Dots.atlas(face, px)
        }
        fn glyphs(&self, _: Face, _: u32, chars: &[char]) -> Vec<(char, Glyph)> {
            self.0
                .fetch_add(chars.len(), std::sync::atomic::Ordering::Relaxed);
            chars
                .iter()
                .map(|&c| {
                    (
                        c,
                        Glyph {
                            advance: 7,
                            ..Glyph::default()
                        },
                    )
                })
                .collect()
        }
    }

    #[test]
    fn wanted_characters_join_every_atlas_made_before_and_after() {
        let asked = std::sync::Arc::default();
        let mut fonts = Type::new(Box::new(Every(std::sync::Arc::clone(&asked))));
        let before = fonts.atlas(Face::Body, 12).measure("Сразу");
        fonts.want("Сразу, 中文 · é");
        let has = |a: &Atlas, c: char| a.extra.binary_search_by_key(&c, |(e, _)| *e).is_ok();
        let a = fonts.atlas(Face::Body, 12);
        assert!(has(a, 'С') && has(a, '中'), "made before");
        assert_eq!(a.measure("Сразу"), 5 * 7);
        assert_ne!(before, 5 * 7, "stand-ins before");
        let b = fonts.atlas(Face::Bold, 20);
        assert!(has(b, 'у') && has(b, '文'), "made after");
        assert!(b.extra.windows(2).all(|w| w[0].0 < w[1].0), "kept in order");
        // Nine new characters (С р а з у 中 文 · é: the dot font has no sign past ASCII), asked once for the
        // first atlas and once for the second.
        assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 18);
        fonts.want("Сразу");
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::Relaxed),
            18,
            "not asked again"
        );
    }

    #[test]
    fn rounded_corners_leave_the_corner_out_and_fill_the_middle() {
        let mut c = Canvas::new(40, 30);
        c.round_rect(Rect::new(0.0, 0.0, 40.0, 30.0), 10.0, colour::SURFACE);
        assert_eq!(c.at(0, 0)[3], 0, "the corner is outside");
        assert_eq!(c.at(20, 15), colour::SURFACE, "the middle is filled");
        assert_eq!(
            c.at(20, 0),
            colour::SURFACE,
            "the top edge's middle is filled"
        );
        let edge = c.at(3, 2)[3];
        assert!(edge > 0 && edge < 255, "the curve is smoothed: {edge}");
    }

    #[test]
    fn an_outline_leaves_the_inside_alone() {
        let mut c = Canvas::new(40, 30);
        c.outline(Rect::new(0.0, 0.0, 40.0, 30.0), 6.0, 1.0, colour::HAIRLINE);
        assert_eq!(c.at(20, 0), colour::HAIRLINE);
        assert_eq!(c.at(20, 15)[3], 0);
        assert_eq!(c.at(39, 15), colour::HAIRLINE);
    }

    #[test]
    fn the_signature_bar_runs_from_violet_to_pink() {
        let mut c = Canvas::new(100, 10);
        c.signature(Rect::new(0.0, 0.0, 100.0, 10.0), 0.0, 3.0);
        let (left, right) = (c.at(0, 1), c.at(99, 1));
        assert!(left[2] > left[0], "violet: more blue than red");
        assert!(right[0] > right[2], "pink: more red than blue");
        assert_eq!(c.at(50, 5)[3], 0, "three rows only");
    }

    #[test]
    fn premultiplied_blending_keeps_alpha_and_colour_together() {
        let mut c = Canvas::new(1, 1);
        c.blend(0, 0, colour::GROUND, 255);
        let p = c.at(0, 0);
        assert_eq!(p[3], 235);
        assert!(
            p.iter().take(3).all(|&v| v <= p[3]),
            "premultiplied: no channel above alpha"
        );
    }

    #[test]
    fn text_is_cut_to_fit() {
        let a = crate::font::Dots.atlas(Face::Body, 10);
        let cut = fit(&a, "a long line of text", 40.0);
        assert!(a.measure(&cut) <= 40);
        assert!(cut.ends_with('\u{2026}'));
        assert_eq!(fit(&a, "ok", 40.0), "ok");
    }
}
