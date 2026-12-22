//! The Modern cards' wordmark. The mask is the approved source art from #3613.
use crate::style::{Canvas, Rgba};

const SIZE: (i32, i32) = (115, 32);
const MASK: &[u8] = include_bytes!("mandy-mark-alpha.txt");

fn alpha(x: i32, y: i32, width: i32, height: i32) -> u8 {
    let source_width = SIZE.0 as usize * 2;
    let pitch = source_width + if MASK[source_width] == b'\r' { 2 } else { 1 };
    let nibble = |c: u8| if c.is_ascii_digit() { c - b'0' } else { c - b'a' + 10 };
    let at = |x: i32, y: i32| {
        let row = y.clamp(0, SIZE.1 - 1) as usize;
        let col = x.clamp(0, SIZE.0 - 1) as usize;
        let i = row * pitch + col * 2;
        f32::from(nibble(MASK[i]) * 16 + nibble(MASK[i + 1]))
    };
    let sx = (x as f32 + 0.5) * SIZE.0 as f32 / width as f32 - 0.5;
    let sy = (y as f32 + 0.5) * SIZE.1 as f32 / height as f32 - 0.5;
    let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
    let (tx, ty) = (sx - ix as f32, sy - iy as f32);
    let top = at(ix, iy) * (1.0 - tx) + at(ix + 1, iy) * tx;
    let bottom = at(ix, iy + 1) * (1.0 - tx) + at(ix + 1, iy + 1) * tx;
    (top * (1.0 - ty) + bottom * ty).round() as u8
}

/// The wordmark `height` pixels tall, its top left corner at (`x`, `top`); its right edge.
pub(crate) fn paint_tall(c: &mut Canvas, x: f32, top: f32, height: f32, ink: Rgba) -> f32 {
    let height = height.round().max(1.0) as i32;
    let width = (height * SIZE.0 + SIZE.1 / 2) / SIZE.1;
    let (left, top) = (x.round() as i32, top.round() as i32);
    // Drawn larger than its mask, an edge spreads over as many pixels: brought back to about one.
    let sharpen = (height as f32 / SIZE.1 as f32).max(1.0);
    for y in 0..height {
        for x in 0..width {
            let cover = (f32::from(alpha(x, y, width, height)) - 127.5) * sharpen + 127.5;
            c.blend(left + x, top + y, ink, cover.clamp(0.0, 255.0) as u8);
        }
    }
    (left + width) as f32
}

/// The project's logo in its colours (`launcher/src/assets/logo/mandy-logo-full.svg`, cut to its edges), as the
/// launcher shows it at the start of its bar. An RGBA PNG whose rows are kept as they are (filter 0).
const LOGO: &[u8] = include_bytes!("mandy-logo.png");

struct Picture {
    w: usize,
    h: usize,
    /// RGBA with the colour multiplied by the cover, so that averaging it leaves no dark or white edge.
    px: Vec<[f32; 4]>,
}

fn logo() -> &'static Picture {
    static READ: std::sync::OnceLock<Picture> = std::sync::OnceLock::new();
    READ.get_or_init(|| read_plain(LOGO).expect("our own picture, read by the test below"))
}

/// The pixels of an 8-bit RGBA PNG whose rows all have filter 0; `None` for any other.
fn read_plain(png: &[u8]) -> Option<Picture> {
    let word = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?) as usize);
    let (w, h) = (word(16)?, word(20)?);
    if png.get(24..29)? != [8, 6, 0, 0, 0] {
        return None;
    }
    let (mut at, mut packed) = (8, Vec::new());
    while let Some(len) = word(at) {
        if png.get(at + 4..at + 8)? == b"IDAT" {
            packed.extend_from_slice(png.get(at + 8..at + 8 + len)?);
        }
        at += len + 12;
    }
    let row = w * 4 + 1;
    let mut raw = vec![0; row * h];
    let (got, _) = zlib_rs::decompress_slice(&mut raw, &packed, zlib_rs::InflateConfig::default());
    if got.len() != row * h || got.iter().step_by(row).any(|&filter| filter != 0) {
        return None;
    }
    let px = got.chunks_exact(row).flat_map(|r| r[1..].chunks_exact(4)).map(|p| {
        let a = f32::from(p[3]) / 255.0;
        [f32::from(p[0]) * a, f32::from(p[1]) * a, f32::from(p[2]) * a, a]
    });
    Some(Picture { w, h, px: px.collect() })
}

/// How many pixels wide the logo is `high` pixels tall.
fn wide_for(high: usize) -> usize {
    (high * logo().w + logo().h / 2) / logo().h
}

/// How wide [`paint_logo`] paints the logo `height` pixels tall.
pub(crate) fn logo_width(height: f32) -> f32 {
    wide_for(height.round().max(1.0) as usize) as f32
}

/// The logo `height` pixels tall, its top left corner at (`x`, `top`); its right edge. Each pixel is the mean of what it
/// covers of the picture, which is larger than any menu shows it.
pub(crate) fn paint_logo(c: &mut Canvas, x: f32, top: f32, height: f32) -> f32 {
    let logo = logo();
    let high = height.round().max(1.0) as usize;
    let wide = wide_for(high);
    let (left, top) = (x.round() as i32, top.round() as i32);
    // How much of pixel `i` of `from` pixels lies in place `at` of `to` places.
    let share = |i: usize, at: usize, from: usize, to: usize| {
        let scale = from as f32 / to as f32;
        let (a, b) = (at as f32 * scale, (at + 1) as f32 * scale);
        ((i + 1) as f32).min(b) - (i as f32).max(a)
    };
    let span = |at: usize, from: usize, to: usize| at * from / to..((at + 1) * from).div_ceil(to).min(from);
    for y in 0..high {
        for x in 0..wide {
            let (mut sum, mut weight) = ([0.0f32; 4], 0.0);
            for sy in span(y, logo.h, high) {
                let down = share(sy, y, logo.h, high).max(0.0);
                for sx in span(x, logo.w, wide) {
                    let part = down * share(sx, x, logo.w, wide).max(0.0);
                    weight += part;
                    for (s, p) in sum.iter_mut().zip(logo.px[sy * logo.w + sx]) {
                        *s += p * part;
                    }
                }
            }
            let cover = sum[3] / weight.max(f32::EPSILON);
            if cover > 0.0 {
                let ink = [0, 1, 2].map(|i| (sum[i] / sum[3]).round().clamp(0.0, 255.0) as u8);
                c.blend(left + x as i32, top + y as i32, [ink[0], ink[1], ink[2], 255], (cover * 255.0).round() as u8);
            }
        }
    }
    (left + wide as i32) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_read_and_paints_its_colours_inside_its_box() {
        let logo = read_plain(LOGO).expect("a plain RGBA picture");
        assert_eq!(logo.px.len(), logo.w * logo.h);
        for height in [14.0, 30.0, 84.0] {
            let mut canvas = Canvas::new(160, 110);
            let edge = paint_logo(&mut canvas, 8.0, 11.0, height) as i32;
            assert!(edge > 8 && edge < canvas.w);
            let mut seen = [false; 2];
            for y in 0..canvas.h {
                for x in 0..canvas.w {
                    let [r, _, b, a] = canvas.at(x, y);
                    if x < 8 || x >= edge || !(11..11 + height as i32).contains(&y) {
                        assert_eq!(canvas.at(x, y), [0; 4]);
                    } else if a > 200 {
                        seen[0] |= b > r.saturating_add(60);
                        seen[1] |= r > b.saturating_add(60);
                    }
                }
            }
            assert_eq!(seen, [true; 2], "blue at its head and orange at its foot, {height} px tall");
        }
        assert!(read_plain(&LOGO[..40]).is_none() && read_plain(b"").is_none());
    }

    #[test]
    fn wordmark_paints_inside_the_cards_header() {
        let mut canvas = Canvas::new(130, 48);
        let edge = paint_tall(&mut canvas, 8.0, 11.0, 18.0, [255; 4]) as i32;
        assert!(edge > 8 && edge < canvas.w);
        assert!(canvas.px.chunks_exact(4).any(|p| p[3] > 128));
        for y in 0..canvas.h {
            for x in 0..canvas.w {
                if x < 8 || x >= edge || !(11..29).contains(&y) {
                    assert_eq!(canvas.at(x, y), [0; 4]);
                }
            }
        }
    }
}
