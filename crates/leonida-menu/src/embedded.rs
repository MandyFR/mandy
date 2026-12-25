//! Leonida: a face built into the runtime, so that the F1 menu reads the same on every PC whatever fonts Windows
//! has. Which face is one constant, [`FACE_FILE`]: a font file (WOFF2, read back to TrueType once by
//! [`crate::woff2`], or TrueType itself) under a licence that lets it ship with the runtime (SIL Open Font License or
//! the like; its licence goes into `licenses/` and `THIRD-PARTY-NOTICES.txt` with it). It is rasterised with
//! `ab_glyph` (Apache-2.0); a variable face is drawn at the two weights below, a static one at its own weight.
//!
//! The characters the face lacks (another script, a sign) and the faces it is not used for ([`Face::Script`],
//! [`Face::Mono`], [`Face::Icons`]...) come from the fallback source (the system's fonts on Windows, the dot font
//! elsewhere). With no face built in ([`FACE_FILE`] is `None`), everything is the fallback's.

use std::sync::OnceLock;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont, VariableFont, point};

use crate::font::{Atlas, Face, FontSource, Glyph, extra_chars};

/// The built-in face's file, the one line to change to swap it (`None`: no face is built in). Now the launcher's
/// Archivo (`launcher/src/assets/fonts/archivo-latin.woff2`, unchanged, its origin in `SOURCES.md` there; SIL Open
/// Font License 1.1, `licenses/OFL-Archivo.txt`), a variable Latin subset.
pub const FACE_FILE: Option<&[u8]> = Some(include_bytes!("../../../launcher/src/assets/fonts/archivo-latin.woff2"));

/// The weights of the two faces drawn with a variable built-in face (its body text and its labels).
const BODY_WEIGHT: f32 = 450.0;
const BOLD_WEIGHT: f32 = 650.0;

/// A face at the menu's two weights.
pub struct Faces {
    body: FontVec,
    bold: FontVec,
}

/// `file` (WOFF2 or TrueType) at the menu's two weights; none if it cannot be read.
fn load(file: &[u8]) -> Option<Faces> {
    let ttf = if file.starts_with(b"wOF2") { crate::woff2::decode(file).ok()? } else { file.to_vec() };
    let at = |weight: f32| {
        let mut f = FontVec::try_from_vec(ttf.clone()).ok()?;
        // A static face has no weight axis: it is drawn at its own.
        f.set_variation(b"wght", weight);
        Some(f)
    };
    Some(Faces { body: at(BODY_WEIGHT)?, bold: at(BOLD_WEIGHT)? })
}

/// The built-in face, read once; none without one, or if its file could not be read.
fn built_in() -> Option<&'static Faces> {
    static FACES: OnceLock<Option<Faces>> = OnceLock::new();
    FACES.get_or_init(|| FACE_FILE.and_then(load)).as_ref()
}

/// Whether a face is built in and could be read.
pub fn available() -> bool {
    built_in().is_some()
}

/// The built-in face for the body and bold faces, `fallback` for the rest.
pub struct Embedded<F: FontSource> {
    faces: Option<&'static Faces>,
    pub fallback: F,
}

impl<F: FontSource> Embedded<F> {
    /// The built-in face ([`FACE_FILE`]) over `fallback`.
    pub fn new(fallback: F) -> Self {
        Embedded { faces: built_in(), fallback }
    }

    /// The face of `file` over `fallback` (none if it cannot be read: all is the fallback's); it is kept for the
    /// rest of the run.
    pub fn from_file(file: &[u8], fallback: F) -> Self {
        let faces = load(file).map(|f| &*Box::leak(Box::new(f)));
        Embedded { faces, fallback }
    }

    fn font(&self, face: Face) -> Option<&'static FontVec> {
        let faces = self.faces?;
        match face {
            Face::Body => Some(&faces.body),
            Face::Bold => Some(&faces.bold),
            Face::Script | Face::Mono | Face::Icons | Face::Light | Face::Digital => None,
        }
    }
}

/// `font` scaled so that its em is `px` pixels high (as the other sources count it).
fn scale_of(font: &FontVec, px: u32) -> PxScale {
    let em = font.units_per_em().unwrap_or(1000.0);
    PxScale::from(px as f32 * font.height_unscaled() / em)
}

/// The glyph of `c`, if the face has it.
fn glyph(font: &FontVec, scale: PxScale, c: char) -> Option<Glyph> {
    let id = font.glyph_id(c);
    if id.0 == 0 && c != ' ' {
        return None;
    }
    let scaled = font.as_scaled(scale);
    let advance = scaled.h_advance(id).round() as i32;
    let Some(outlined) = font.outline_glyph(id.with_scale_and_position(scale, point(0.0, 0.0))) else {
        // Nothing to draw (a space).
        return Some(Glyph { advance, ..Glyph::default() });
    };
    let b = outlined.px_bounds();
    let (w, h) = ((b.max.x - b.min.x) as u32, (b.max.y - b.min.y) as u32);
    let mut alpha = vec![0u8; (w * h) as usize];
    outlined.draw(|x, y, v| {
        if x < w && y < h {
            alpha[(y * w + x) as usize] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    Some(Glyph { width: w, height: h, left: b.min.x as i32, top: -(b.min.y as i32), advance, alpha })
}

impl<F: FontSource> FontSource for Embedded<F> {
    fn atlas(&self, face: Face, px: u32) -> Atlas {
        let Some(font) = self.font(face) else {
            return self.fallback.atlas(face, px);
        };
        let scale = scale_of(font, px);
        let scaled = font.as_scaled(scale);
        let glyphs: Option<Vec<Glyph>> = (32u8..=126).map(|c| glyph(font, scale, char::from(c))).collect();
        let Some(glyphs) = glyphs else {
            return self.fallback.atlas(face, px);
        };
        let wanted: Vec<char> = extra_chars().collect();
        let mut extra: Vec<(char, Glyph)> =
            wanted.iter().filter_map(|&c| glyph(font, scale, c).map(|g| (c, g))).collect();
        let lacking: Vec<char> = wanted.into_iter().filter(|c| !extra.iter().any(|(e, _)| e == c)).collect();
        extra.extend(self.fallback.glyphs(face, px, &lacking));
        extra.sort_by_key(|(c, _)| *c);
        Atlas {
            glyphs,
            ascent: scaled.ascent().ceil() as i32,
            descent: (-scaled.descent()).ceil() as i32,
            extra,
        }
    }

    fn glyphs(&self, face: Face, px: u32, chars: &[char]) -> Vec<(char, Glyph)> {
        let Some(font) = self.font(face) else {
            return self.fallback.glyphs(face, px, chars);
        };
        let scale = scale_of(font, px);
        let mut out = Vec::with_capacity(chars.len());
        let mut lacking = Vec::new();
        for &c in chars {
            match glyph(font, scale, c) {
                Some(g) => out.push((c, g)),
                None => lacking.push(c),
            }
        }
        out.extend(self.fallback.glyphs(face, px, &lacking));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::Dots;

    /// The launcher's WOFF2 file, read here as a file of its own whatever [`FACE_FILE`] is.
    const SAMPLE: &[u8] = include_bytes!("../../../launcher/src/assets/fonts/archivo-latin.woff2");

    #[test]
    fn a_woff2_face_is_read_and_drawn() {
        let source = Embedded::from_file(SAMPLE, Dots);
        assert!(source.faces.is_some(), "the WOFF2 file reads back to a font");
        let body = source.atlas(Face::Body, 28);
        let bold = source.atlas(Face::Bold, 28);
        // Its letters, not the dot font's: proportional widths, real coverage.
        assert!(body.measure("i") < body.measure("W"));
        let a = body.glyph('a').expect("a");
        assert!(a.alpha.iter().any(|&v| v > 0 && v < 255), "smooth edges");
        assert!(body.ascent > 0 && body.descent > 0);
        // A variable face's bold is heavier.
        let ink = |g: &Glyph| g.alpha.iter().map(|&v| u32::from(v)).sum::<u32>();
        assert!(ink(bold.glyph('H').unwrap()) > ink(body.glyph('H').unwrap()));
        assert!(body.extra.iter().any(|(c, _)| *c == '\u{e9}'));
    }

    #[test]
    fn what_the_face_lacks_comes_from_the_fallback() {
        let source = Embedded::from_file(SAMPLE, Dots);
        // Cyrillic is not in that Latin subset; the dot font makes nothing of it either.
        assert!(source.glyphs(Face::Body, 20, &['\u{42f}']).is_empty());
        assert_eq!(source.glyphs(Face::Body, 20, &['\u{153}']).len(), 1);
        // The faces it is not used for are the fallback's.
        assert_eq!(source.atlas(Face::Mono, 20).measure("AB"), Dots.atlas(Face::Mono, 20).measure("AB"));
    }

    #[test]
    fn without_a_face_all_is_the_fallbacks() {
        let none = Embedded::from_file(b"not a font", Dots);
        assert_eq!(none.atlas(Face::Body, 20).measure("AB"), Dots.atlas(Face::Body, 20).measure("AB"));
        assert_eq!(available(), FACE_FILE.is_some());
    }
}
