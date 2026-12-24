//! Glyphs as coverage bitmaps, and where they come from: a system font
//! rasterised at run time (`crate::gdi` on Windows; nothing of a font is
//! shipped), or the built-in 5x7 dot font, which needs nothing and is what
//! tests and other platforms get.

/// The faces the menu uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    /// The banner's title: a large script face.
    Script,
    /// Row text.
    Body,
    /// The caption bar: a heavier body face.
    Bold,
    /// Leonida: build ids and other fixed-width text (the F3 panel's header).
    Mono,
    /// The signs before the trainer's items (`crate::icons`).
    Icons,
    /// Leonida: thin strokes, for the large figures of a mod's dash.
    Light,
    /// Leonida: thin strokes in the squarer shapes of a road sign's letters.
    Digital,
}

/// Characters past ASCII the styled F1 menu and F3 panel use (separators,
/// arrows, keycaps, quotes), rasterised with the ASCII ones; with them the
/// Latin-1 letters of the translations (`crate::i18n`).
pub const EXTRA: [char; 18] = [
    '\u{b7}', '\u{2192}', '\u{d7}', '\u{2039}', '\u{203a}', '\u{2190}', '\u{2191}', '\u{2193}',
    '\u{2026}', '\u{2264}', '\u{2715}', '\u{25cf}', '\u{271a}', '\u{2018}', '\u{2019}', '\u{201c}',
    '\u{201d}', '\u{201e}',
];

/// Every character past ASCII an atlas holds: [`EXTRA`] and Latin-1's
/// printable half (accented letters, guillemets, `ß`).
pub fn extra_chars() -> impl Iterator<Item = char> {
    EXTRA
        .into_iter()
        .chain((0xA1u32..=0xFF).filter_map(char::from_u32))
}

/// Latin-1's letters without their accents, from U+00C0.
const PLAIN: &str = "AAAAAAACEEEEIIIIDNOOOOOxOUUUUYTsaaaaaaaceeeeiiiidnooooo/ouuuuyty";

/// The ASCII stand-in of a character past ASCII, for a font that lacks it
/// (the dot font): the letter without its accent, the nearest sign.
pub fn stand_in(c: char) -> char {
    match c {
        '\u{b7}' | '\u{25cf}' | '\u{2026}' => '.',
        '\u{2192}' | '\u{203a}' | '\u{bb}' => '>',
        '\u{2190}' | '\u{2039}' | '\u{2264}' | '\u{ab}' => '<',
        '\u{d7}' | '\u{2715}' => 'x',
        '\u{2191}' => '^',
        '\u{2193}' => 'v',
        '\u{271a}' => '+',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' | '\u{201e}' => '"',
        '\u{c0}'..='\u{ff}' => PLAIN.as_bytes()[c as usize - 0xC0] as char,
        c => c,
    }
}

/// One character's picture: `alpha` is `width * height` coverage bytes
/// (0 to 255); `left` and `top` place its top-left corner from the pen
/// position on the baseline (`top` upwards).
#[derive(Clone, Debug, Default)]
pub struct Glyph {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub advance: i32,
    pub alpha: Vec<u8>,
}

/// A face at one size: the printable ASCII characters.
#[derive(Clone, Debug, Default)]
pub struct Atlas {
    /// Characters 32 to 126.
    pub glyphs: Vec<Glyph>,
    /// Above and below the baseline, in pixels.
    pub ascent: i32,
    pub descent: i32,
    /// Leonida: the characters past ASCII the font has ([`extra_chars`]), by character.
    pub extra: Vec<(char, Glyph)>,
}

impl Atlas {
    /// The glyph of `c`; its ASCII stand-in, or `?`, for one it does not have.
    pub fn glyph(&self, c: char) -> Option<&Glyph> {
        let at = |c: u32| c.checked_sub(32).and_then(|i| self.glyphs.get(i as usize));
        if (c as u32) > 126 {
            if let Ok(i) = self.extra.binary_search_by_key(&c, |(e, _)| *e) {
                return Some(&self.extra[i].1);
            }
            return at(stand_in(c) as u32).or_else(|| at(u32::from(b'?')));
        }
        at(c as u32).or_else(|| at(u32::from(b'?')))
    }

    /// How wide `text` is.
    pub fn measure(&self, text: &str) -> i32 {
        text.chars()
            .filter_map(|c| self.glyph(c))
            .map(|g| g.advance)
            .sum()
    }

    /// The height of a line: ascent and descent.
    pub fn height(&self) -> i32 {
        self.ascent + self.descent
    }
}

/// Makes atlases.
pub trait FontSource {
    /// `face` with `px` pixels from the top of the tallest letters to the
    /// bottom of the lowest (the em height).
    fn atlas(&self, face: Face, px: u32) -> Atlas;

    /// Leonida: the glyphs of `chars` (past ASCII and [`extra_chars`]: the
    /// letters of other scripts) for `face` at `px`, for a text that needs
    /// them ([`crate::style::Type::want`]); none for those it cannot make.
    /// None by default: the atlas's stand-ins are drawn.
    fn glyphs(&self, _face: Face, _px: u32, _chars: &[char]) -> Vec<(char, Glyph)> {
        Vec::new()
    }
}

/// The built-in dot font, scaled to whole dots; the script face is the bold
/// one, larger.
pub struct Dots;

impl FontSource for Dots {
    fn atlas(&self, face: Face, px: u32) -> Atlas {
        // Seven dots of letter and two below, in an em of ten.
        let dot = (px / 10).max(1);
        let bold = !matches!(face, Face::Body | Face::Light | Face::Digital);
        let glyphs = (32u8..=126)
            .map(|c| {
                let rows = dots(c);
                let extra = u32::from(bold);
                let (w, h) = ((5 + extra) * dot, 7 * dot);
                let mut alpha = vec![0u8; (w * h) as usize];
                for (y, row) in rows.iter().enumerate() {
                    for x in 0..5u32 {
                        if row >> (4 - x) & 1 == 0 {
                            continue;
                        }
                        for bx in 0..=extra {
                            for dy in 0..dot {
                                for dx in 0..dot {
                                    let px = (x + bx) * dot + dx;
                                    let py = y as u32 * dot + dy;
                                    alpha[(py * w + px) as usize] = 255;
                                }
                            }
                        }
                    }
                }
                Glyph {
                    width: w,
                    height: h,
                    left: 0,
                    top: 7 * dot as i32,
                    advance: ((6 + extra) * dot) as i32,
                    alpha,
                }
            })
            .collect();
        Atlas {
            glyphs,
            ascent: 8 * dot as i32,
            descent: 2 * dot as i32,
            extra: Vec::new(),
        }
    }
}

/// Seven rows of five dots, the leftmost the highest bit; small letters
/// are drawn as capitals.
#[rustfmt::skip]
fn dots(c: u8) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'A' => [0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
        b'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        b',' => [0, 0, 0, 0, 0b01100, 0b00100, 0b01000],
        b':' => [0, 0b01100, 0b01100, 0, 0b01100, 0b01100, 0],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'-' => [0, 0, 0, 0b11111, 0, 0, 0],
        b'+' => [0, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0],
        b'<' => [0b00010, 0b00100, 0b01000, 0b10000, 0b01000, 0b00100, 0b00010],
        b'>' => [0b01000, 0b00100, 0b00010, 0b00001, 0b00010, 0b00100, 0b01000],
        b'(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        b')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
        b'%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        b'\'' => [0b00100, 0b00100, 0b01000, 0, 0, 0, 0],
        b'!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0, 0b00100],
        b'?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0, 0b00100],
        b'_' => [0, 0, 0, 0, 0, 0, 0b11111],
        b'=' => [0, 0, 0b11111, 0, 0b11111, 0, 0],
        b'"' => [0b01010, 0b01010, 0, 0, 0, 0, 0],
        b' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

/// [`Dots`] that can make any other character too, as a full box, and notes
/// which it was asked for.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct Asked(pub std::sync::Arc<std::sync::Mutex<String>>);

#[cfg(test)]
impl FontSource for Asked {
    fn atlas(&self, face: Face, px: u32) -> Atlas {
        Dots.atlas(face, px)
    }

    fn glyphs(&self, _face: Face, px: u32, chars: &[char]) -> Vec<(char, Glyph)> {
        self.0.lock().unwrap().extend(chars);
        let full = Glyph {
            width: px,
            height: px,
            left: 0,
            top: px as i32,
            advance: px as i32,
            alpha: vec![255; (px * px) as usize],
        };
        chars.iter().map(|&c| (c, full.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_cover_ascii_and_measure() {
        let a = Dots.atlas(Face::Body, 20);
        assert_eq!(a.glyphs.len(), 95);
        assert_eq!(a.measure("AB"), 2 * 12);
        assert_eq!(a.height(), 20);
        // A character it has no glyph for is drawn as `?`.
        assert_eq!(
            a.glyph('\u{4e00}').unwrap().alpha,
            a.glyph('?').unwrap().alpha
        );
        // Bold is wider.
        assert!(Dots.atlas(Face::Bold, 20).measure("A") > a.measure("A"));
    }

    #[test]
    fn extra_characters_fall_back_to_their_stand_ins() {
        let a = Dots.atlas(Face::Body, 20);
        assert_eq!(
            a.glyph('\u{2192}').unwrap().alpha,
            a.glyph('>').unwrap().alpha
        );
        assert_eq!(
            a.glyph('\u{b7}').unwrap().alpha,
            a.glyph('.').unwrap().alpha
        );
        for c in extra_chars().filter(|&c| c >= '\u{c0}') {
            assert!(stand_in(c).is_ascii(), "{c} has a stand-in");
        }
        assert_eq!(
            (stand_in('\u{e9}'), stand_in('\u{df}'), stand_in('\u{c7}')),
            ('e', 's', 'C')
        );
        assert_eq!(a.measure("\u{e9}t\u{e9}"), a.measure("ete"));
    }
}
