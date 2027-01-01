//! Whole standard tiles written past the processor's caches straight into the rows the card copies from: the lines of the destination are not fetched
//! only to be overwritten and handed on. Origins: `native/NOTICE.md`.

use leonida_native_formats::texture::{Dimension, Swizzle};

use super::files_tiles::{Read, Rows, place};

/// Small levels don't repay streaming stores. From 8 MiB on a level stays with `Layout::detile`, which shares the large ones between threads.
const MIN_BYTES: usize = 256 << 10;
const END_BYTES: usize = 8 << 20;

/// Level `mip` of slice `slice` of `read.image` into `to`. `false`: this is not a piece for this walk (partial tiles, the mip tail, other layouts,
/// a destination off a line, a processor without AVX2), and `to` is untouched.
pub(super) fn lay(read: &Read<'_>, mip: u32, slice: u32, rows: Rows, to: &mut [u8]) -> bool {
    if !(MIN_BYTES..END_BYTES).contains(&to.len()) || to.as_ptr().align_offset(64) != 0 {
        return false;
    }
    let layout = read.image;
    let d = &layout.desc;
    let Some(m) = layout.mips.get(mip as usize) else { return false };
    if d.dimension != Dimension::Tex2d
        || d.samples != 1
        || slice >= layout.slices
        || m.tail.is_some()
        || m.width != m.pitch
        || m.height != m.rows
        || rows.pitch != m.width * d.element_bytes
        || rows.rows != m.height
        || rows.depth != 1
        || !std::arch::is_x86_feature_detected!("avx2")
    {
        return false;
    }
    // The piece's own place, in a read of all of the bytes as in one of a part.
    let (from, end) = place(layout, mip, slice);
    let (Some(start), Some(end)) = (from.checked_sub(read.offset), end.checked_sub(read.offset)) else { return false };
    let Some(src) = read.bytes.get(start as usize..end as usize) else { return false };
    if src.len() != to.len() {
        return false;
    }
    let pitch = rows.pitch as usize;
    // SAFETY: AVX2 and the destination's alignment were checked above, and the piece is whole tiles that fill exactly the rows.
    unsafe {
        match (d.swizzle, d.element_bytes) {
            (Swizzle::SW_4KB_S, 8 | 16) => bands::<4, 256>(src, to, pitch),
            (Swizzle::SW_64KB_S, 8 | 16) => bands::<16, 256>(src, to, pitch),
            (Swizzle::SW_4KB_S, 2 | 4) => bands::<2, 1024>(src, to, pitch),
            (Swizzle::SW_64KB_S, 2 | 4) => bands::<8, 1024>(src, to, pitch),
            _ => return false,
        }
    }
    true
}

/// The standard thin pattern interleaves Y and X above the 256-byte microtile: every other bit of `i` is one axis.
fn even_bits(i: usize) -> usize {
    (i & 1) | ((i >> 1) & 2) | ((i >> 2) & 4) | ((i >> 3) & 8)
}

/// Reads in the file's order, in groups of just enough microtiles to write whole 64-byte lines: with elements of 8 or 16 bytes one microtile gives
/// four lines, with elements of 2 or 4 bytes a 2x2 of them gives sixteen. A tile is `SIDE` by `SIDE` groups; a band is one row of tiles.
///
/// # Safety
/// The processor has AVX2, `to` begins on a multiple of 64 bytes, and `src` and `to` are the same whole tiles, as [`lay`] checks.
#[target_feature(enable = "avx2")]
unsafe fn bands<const SIDE: usize, const GROUP: usize>(src: &[u8], to: &mut [u8], pitch: usize) {
    use std::arch::x86_64::{_mm_loadu_si128, _mm_sfence, _mm256_set_m128i, _mm256_stream_si256};

    let groups = src.as_chunks::<GROUP>().0;
    let lines = to.as_chunks_mut::<64>().0;
    let width = pitch / 64;
    let height = GROUP / 64;
    for (tiles, band) in groups.chunks_exact(width * SIDE).zip(lines.chunks_exact_mut(width * height * SIDE)) {
        for (i, tile) in tiles.chunks_exact(SIDE * SIDE).enumerate() {
            for (j, group) in tile.iter().enumerate() {
                let base = i * SIDE + even_bits(j >> 1) + height * even_bits(j) * width;
                for row in 0..height {
                    let line = &mut band[base + row * width];
                    // Where the row's first 16 bytes are in the group, how far on the next 16 are, and how far the line's second half is.
                    // (In a group of four microtiles, bit 8 of the place is the lower one, bit 9 the right one.)
                    let (start, step, half) = if GROUP == 256 { (row * 16, 64, 128) } else { ((row & 7) * 16 + (row >> 3) * 256, 128, 512) };
                    for x in 0..2 {
                        // SAFETY: the last 16-byte load ends at the group's end at the most (256 or 1024). The line is this loop's alone
                        // and on a multiple of 64, so each of its two 32-byte stores is inside it and aligned.
                        unsafe {
                            let a = group.as_ptr().add(start + x * half);
                            let pair = _mm256_set_m128i(_mm_loadu_si128(a.add(step).cast()), _mm_loadu_si128(a.cast()));
                            _mm256_stream_si256(line.as_mut_ptr().add(x * 32).cast(), pair);
                        }
                    }
                }
            }
        }
    }
    // The writes that went past the caches are ordered before the caller hands the bytes on.
    _mm_sfence();
}
