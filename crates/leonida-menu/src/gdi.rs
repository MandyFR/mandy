//! Atlases from the fonts installed with Windows, rasterised by GDI at run
//! time (`GetGlyphOutlineW`, 65 levels of grey). Nothing of a font is in
//! the repository or the build: the faces are looked up by name on the
//! player's system, and GDI's font mapper substitutes one it has if a name
//! is missing.

use std::sync::OnceLock;

use windows_sys::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_PITCH, DeleteDC, DeleteObject, FIXED, FW_BOLD, FW_LIGHT, FW_NORMAL, FW_SEMIBOLD,
    GGI_MARK_NONEXISTING_GLYPHS, GGO_GRAY8_BITMAP, GLYPHMETRICS, GetGlyphIndicesW,
    GetGlyphOutlineW, GetTextFaceW, GetTextMetricsW, HDC, HFONT, HGDIOBJ, MAT2, OUT_TT_PRECIS, SelectObject,
    TEXTMETRICW,
};

use crate::font::{Atlas, Face, FontSource, Glyph, extra_chars};

/// GDI's error return.
const GDI_ERROR: u32 = u32::MAX;

/// The faces by name: Segoe Script for the banner, Segoe UI for the rows
/// (both installed with Windows 10 and 11).
pub struct Gdi;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The face and weight of `face`.
fn named(face: Face) -> (&'static str, i32) {
    let (name, weight) = match face {
        Face::Script => ("Segoe Script", FW_BOLD),
        Face::Body => ("Segoe UI", FW_NORMAL),
        Face::Bold => ("Segoe UI Semibold", FW_SEMIBOLD),
        Face::Mono => ("Consolas", FW_NORMAL),
        Face::Icons => ("Segoe MDL2 Assets", FW_NORMAL),
        // Segoe UI Variable comes with Windows 11, Bahnschrift with Windows 10 and 11.
        Face::Light => {
            static NAME: OnceLock<&str> = OnceLock::new();
            (*NAME.get_or_init(|| installed("Segoe UI Variable Display Light", "Segoe UI Light")), FW_LIGHT)
        }
        Face::Digital => {
            static NAME: OnceLock<&str> = OnceLock::new();
            (*NAME.get_or_init(|| installed("Bahnschrift Light", "Segoe UI Light")), FW_LIGHT)
        }
    };
    (name, weight as i32)
}

/// Leonida: `name` if the system has a font of that name, else `other`.
fn installed(name: &'static str, other: &'static str) -> &'static str {
    let there = Font::new(name, FW_LIGHT as i32, 20).is_some_and(|f| f.name() == name);
    if there { name } else { other }
}

/// Leonida: how many times larger than asked [`Gdi`] rasterises `face` at `px`: the thin faces as [`GdiSmooth`] does,
/// for hinting makes their strokes a whole pixel wide; at a large size it no longer shows.
fn fineness(face: Face, px: u32) -> u32 {
    if matches!(face, Face::Light | Face::Digital) && px <= 48 { SMOOTH } else { 1 }
}

/// Leonida: the face asked for a character the named one lacks (Chinese,
/// and Cyrillic for the script face), installed with Windows 10 and 11.
const FALLBACK: &str = "Microsoft YaHei UI";

impl FontSource for Gdi {
    fn atlas(&self, face: Face, px: u32) -> Atlas {
        let (name, weight) = named(face);
        made(name, weight, px, fineness(face, px)).unwrap_or_else(|| crate::font::Dots.atlas(face, px))
    }

    fn glyphs(&self, face: Face, px: u32, chars: &[char]) -> Vec<(char, Glyph)> {
        let (name, weight) = named(face);
        glyphs_for(name, weight, px, fineness(face, px), chars)
    }
}

/// Leonida: the same faces rasterised at four times the size and averaged
/// down, for the F1 menu and F3 overlay (`crate::style`): GDI's hinting at
/// small sizes snaps some figures to two-pixel stems, so that in a line of
/// 13 pixels a 3 looked bold beside a 7.
pub struct GdiSmooth;

/// How many times larger [`GdiSmooth`] rasterises.
const SMOOTH: u32 = 4;

impl FontSource for GdiSmooth {
    fn atlas(&self, face: Face, px: u32) -> Atlas {
        let (name, weight) = named(face);
        made(name, weight, px, SMOOTH).unwrap_or_else(|| Gdi.atlas(face, px))
    }

    fn glyphs(&self, face: Face, px: u32, chars: &[char]) -> Vec<(char, Glyph)> {
        let (name, weight) = named(face);
        glyphs_for(name, weight, px, SMOOTH, chars)
    }
}

/// `g`, rasterised `k` times larger, averaged down by `k`: its bitmap moved
/// so that its origin falls on a whole pixel of the smaller one.
fn smaller(g: Glyph, k: u32) -> Glyph {
    if k == 1 {
        return g;
    }
    let k = k as i32;
    let advance = (g.advance as f32 / k as f32).round() as i32;
    if g.alpha.is_empty() {
        return Glyph {
            advance,
            left: g.left.div_euclid(k),
            top: g.top.div_euclid(k),
            ..Glyph::default()
        };
    }
    // Where the big bitmap starts inside cells of k by k pixels.
    let left = g.left.div_euclid(k);
    let pad_x = g.left - left * k;
    // `top` counts upwards from the baseline: the first row is `top` above it.
    let top = (g.top + k - 1).div_euclid(k);
    let pad_y = top * k - g.top;
    let (w, h) = (
        (pad_x + g.width as i32 + k - 1) / k,
        (pad_y + g.height as i32 + k - 1) / k,
    );
    let mut sums = vec![0u32; (w * h) as usize];
    for y in 0..g.height as i32 {
        for x in 0..g.width as i32 {
            let v = u32::from(g.alpha[(y * g.width as i32 + x) as usize]);
            let (sx, sy) = ((x + pad_x) / k, (y + pad_y) / k);
            sums[(sy * w + sx) as usize] += v;
        }
    }
    let area = (k * k) as u32;
    Glyph {
        width: w as u32,
        height: h as u32,
        left,
        top,
        advance,
        alpha: sums
            .into_iter()
            .map(|v| (v / area).min(255) as u8)
            .collect(),
    }
}

/// A font selected in a memory DC of its own, freed with it.
struct Font {
    dc: HDC,
    font: HFONT,
    old: HGDIOBJ,
}

/// The unit matrix GDI wants for glyphs as they are.
const IDENTITY: MAT2 = MAT2 {
    eM11: FIXED { fract: 0, value: 1 },
    eM12: FIXED { fract: 0, value: 0 },
    eM21: FIXED { fract: 0, value: 0 },
    eM22: FIXED { fract: 0, value: 1 },
};

impl Font {
    /// `name` at `px` pixels of em height, or `None` if GDI made nothing.
    fn new(name: &str, weight: i32, px: u32) -> Option<Font> {
        let name = wide(name);
        // SAFETY: plain GDI object creation on a memory DC of our own; both
        // are freed by `drop`, or here when the font is not made.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            // A negative height asks for the em (character) height.
            let font = CreateFontW(
                -(px as i32),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_TT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                ANTIALIASED_QUALITY as u32,
                DEFAULT_PITCH as u32,
                name.as_ptr(),
            );
            if font.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, font);
            Some(Font { dc, font, old })
        }
    }

    fn metrics(&self) -> TEXTMETRICW {
        // SAFETY: a live DC; GDI fills the plain struct.
        unsafe {
            let mut metrics: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(self.dc, &mut metrics);
            metrics
        }
    }

    /// Leonida: the name of the font GDI took, another's when there is none of the name asked for.
    fn name(&self) -> String {
        let mut name = [0u16; 64];
        // SAFETY: a live DC; GDI writes at most the length it is given.
        let len = unsafe { GetTextFaceW(self.dc, name.len() as i32, name.as_mut_ptr()) };
        let name = &name[..(len.max(0) as usize).min(name.len())];
        String::from_utf16_lossy(name).trim_end_matches('\0').to_owned()
    }

    /// Whether the font itself has `c` (not its empty box, nor a glyph GDI
    /// would take from another font).
    fn has(&self, c: char) -> bool {
        let mut unit = [0u16; 2];
        let text = c.encode_utf16(&mut unit);
        if text.len() != 1 {
            return false;
        }
        let mut index = 0u16;
        // SAFETY: a live DC, one unit in and one index out.
        unsafe {
            GetGlyphIndicesW(
                self.dc,
                text.as_ptr(),
                1,
                &mut index,
                GGI_MARK_NONEXISTING_GLYPHS,
            ) != GDI_ERROR
                && index != 0xFFFF
        }
    }

    /// The picture of character `c`, as GDI rasterises it.
    fn glyph(&self, c: u32) -> Option<Glyph> {
        // SAFETY: a live DC; every buffer is as large as GDI said.
        unsafe {
            let mut gm: GLYPHMETRICS = std::mem::zeroed();
            let size = GetGlyphOutlineW(
                self.dc,
                c,
                GGO_GRAY8_BITMAP,
                &mut gm,
                0,
                std::ptr::null_mut(),
                &IDENTITY,
            );
            if size == GDI_ERROR {
                return None;
            }
            let (w, h) = (gm.gmBlackBoxX, gm.gmBlackBoxY);
            let mut alpha = Vec::new();
            if size > 0 && w > 0 && h > 0 {
                let mut raw = vec![0u8; size as usize];
                GetGlyphOutlineW(
                    self.dc,
                    c,
                    GGO_GRAY8_BITMAP,
                    &mut gm,
                    size,
                    raw.as_mut_ptr().cast(),
                    &IDENTITY,
                );
                // Rows of one byte a pixel, 0 to 64, each padded to four bytes.
                let pitch = (w as usize).next_multiple_of(4);
                alpha = (0..h as usize)
                    .flat_map(|y| {
                        raw[y * pitch..y * pitch + w as usize]
                            .iter()
                            .map(|&v| (u32::from(v.min(64)) * 255 / 64) as u8)
                    })
                    .collect();
            }
            let blank = alpha.is_empty();
            Some(Glyph {
                width: if blank { 0 } else { w },
                height: if blank { 0 } else { h },
                left: gm.gmptGlyphOrigin.x,
                top: gm.gmptGlyphOrigin.y,
                advance: i32::from(gm.gmCellIncX),
                alpha,
            })
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: objects made by `new`, the font deselected before deletion.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.font);
            DeleteDC(self.dc);
        }
    }
}

/// `name` at `px` pixels of em height, or `None` if GDI made nothing.
fn made(name: &str, weight: i32, px: u32, k: u32) -> Option<Atlas> {
    let font = Font::new(name, weight, px * k)?;
    let metrics = font.metrics();
    let glyphs: Vec<Glyph> = (32u32..=126)
        .map(|c| smaller(font.glyph(c).unwrap_or_default(), k))
        .collect();
    // Leonida: the characters past ASCII the font really has (not its empty box).
    let mut extra: Vec<(char, Glyph)> = extra_chars()
        .filter(|&c| font.has(c))
        .filter_map(|c| font.glyph(c as u32).map(|g| (c, smaller(g, k))))
        .collect();
    extra.sort_by_key(|(c, _)| *c);
    if glyphs.iter().all(|g| g.alpha.is_empty()) {
        return None;
    }
    Some(Atlas {
        glyphs,
        ascent: (metrics.tmAscent as f32 / k as f32).round() as i32,
        descent: (metrics.tmDescent as f32 / k as f32).round() as i32,
        extra,
    })
}

/// Leonida: `chars` from `name`, or from [`FALLBACK`] for those it lacks;
/// none for a character neither has.
fn glyphs_for(name: &str, weight: i32, px: u32, k: u32, chars: &[char]) -> Vec<(char, Glyph)> {
    let Some(font) = Font::new(name, weight, px * k) else {
        return Vec::new();
    };
    let mut fallback: Option<Option<Font>> = None;
    chars
        .iter()
        .filter_map(|&c| {
            let from = if font.has(c) {
                &font
            } else {
                fallback
                    .get_or_insert_with(|| Font::new(FALLBACK, weight, px * k))
                    .as_ref()
                    .filter(|f| f.has(c))?
            };
            from.glyph(c as u32).map(|g| (c, smaller(g, k)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_fonts_give_glyphs() {
        let a = Gdi.atlas(Face::Body, 22);
        assert_eq!(a.glyphs.len(), 95);
        let g = a.glyph('W').unwrap();
        assert!(g.width > 4 && g.height > 4 && g.alpha.contains(&255));
        assert!(a.measure("Leonida") > 40);
        assert!(a.glyph(' ').unwrap().advance > 0);
        // Segoe UI has the middle dot and the arrows of the F1 menu's keys.
        assert!(a.extra.iter().any(|(c, _)| *c == '\u{b7}'));
        assert!(a.extra.iter().any(|(c, _)| *c == '\u{2192}'));
    }

    #[test]
    fn the_thin_faces_are_thinner_than_the_body_and_a_font_that_is_not_there_is_told() {
        let ink = |face, px| {
            let a = Gdi.atlas(face, px);
            a.glyph('0').unwrap().alpha.iter().map(|&v| u32::from(v)).sum::<u32>()
        };
        for px in [20, 60] {
            let body = ink(Face::Body, px);
            assert!(ink(Face::Light, px) < body && ink(Face::Digital, px) < body, "{px}");
        }
        assert_eq!(installed("No Such Font Of Mandy's", "Segoe UI Light"), "Segoe UI Light");
        assert_eq!(installed("Segoe UI", "Arial"), "Segoe UI");
    }

    #[test]
    fn letters_of_other_scripts_come_from_the_face_or_its_fallback() {
        // Cyrillic and Polish from Segoe UI, Chinese from the fallback face
        // (where it is installed: not on every trimmed Windows).
        let chinese = Font::new(FALLBACK, FW_NORMAL as i32, 22).is_some_and(|f| f.has('中'));
        let want: &[char] = if chinese {
            &['Я', 'ł', '中']
        } else {
            &['Я', 'ł']
        };
        for source in [&Gdi as &dyn FontSource, &GdiSmooth] {
            let got = source.glyphs(Face::Body, 22, &['Я', 'ł', '中', '\u{e000}']);
            let chars: Vec<char> = got.iter().map(|(c, _)| *c).collect();
            assert_eq!(chars, want, "nothing for a private-use point");
            assert!(
                got.iter()
                    .all(|(_, g)| g.advance > 0 && g.alpha.contains(&255))
            );
        }
    }

    #[test]
    fn smooth_figures_are_of_one_weight_and_the_sizes_of_plain_ones() {
        let (plain, smooth) = (Gdi.atlas(Face::Body, 14), GdiSmooth.atlas(Face::Body, 14));
        let ink = |a: &Atlas, c| {
            a.glyph(c)
                .unwrap()
                .alpha
                .iter()
                .map(|&v| u32::from(v))
                .sum::<u32>()
        };
        // Hinted, a 3 has nearly twice the ink of a 7; averaged down, much less so.
        let ratio = |a: &Atlas| ink(a, '3') as f32 / ink(a, '7') as f32;
        assert!(
            ratio(&smooth) < ratio(&plain),
            "{} {}",
            ratio(&smooth),
            ratio(&plain)
        );
        assert!((smooth.ascent - plain.ascent).abs() <= 1);
        assert!((smooth.measure("1280x720") - plain.measure("1280x720")).abs() <= 4);
    }

    #[test]
    fn a_glyph_is_averaged_down_with_its_origin_kept() {
        // A 4 by 4 square, its top left corner 2 right and 6 up from the pen: at a quarter of the size, one pixel
        // half covered over two columns... laid out in 2 by 2 cells.
        let g = Glyph {
            width: 4,
            height: 4,
            left: 2,
            top: 6,
            advance: 9,
            alpha: vec![255; 16],
        };
        let s = smaller(g, 4);
        assert_eq!((s.left, s.top, s.advance), (0, 2, 2));
        assert_eq!((s.width, s.height), (2, 2));
        // Rows: the big top is 6 up, the small top 8 up (2 rows of padding); columns: 2 of padding.
        assert_eq!(s.alpha, vec![63, 63, 63, 63]);
    }
}
