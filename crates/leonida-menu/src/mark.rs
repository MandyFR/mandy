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

pub(crate) fn paint(c: &mut Canvas, x: f32, row: f32, scale: f32, ink: Rgba) -> f32 {
    let height = (18.0 * scale).round().max(1.0);
    paint_tall(c, x, ((row - height) / 2.0).round(), height, ink)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wordmark_paints_inside_the_cards_header() {
        let mut canvas = Canvas::new(130, 48);
        let edge = paint(&mut canvas, 8.0, 40.0, 1.0, [255; 4]) as i32;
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
