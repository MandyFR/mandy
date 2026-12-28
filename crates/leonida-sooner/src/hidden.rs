//! What stands in front of what: the title draws simple stand-ins of its large objects on the
//! processor and asks that picture later what they hide. It is made of twelve tiles, four across
//! and three down, each 32 by 24 fields of four samples.
//!
//! [`put_in_tiles`] turns the triangles of a mesh to the screen and enters each in the lists of
//! the tiles it touches. The title does it one by one, most to find that they face away; here
//! eight are looked at at once, and those that are seen are worked out by eight again.
//!
//! What draws those lists (`title+0x5283bf0`, `0x52836e0`) stays the title's: it asks every
//! sample of a part at once, without a branch, and five ways to do the same were no more than a few
//! percent faster for some sizes of triangles and slower for others.
//!
//! All of it wants AVX2 and FMA ([`crate::usable`]).

use std::arch::x86_64::*;
use std::mem::MaybeUninit;

/// A triangle on the screen. An edge's number at a sample is `c + a y - b x`, and the sample is
/// inside where all three are above nought; the fourth is how near it is there.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(crate) struct Triangle {
    pub c: [f32; 4],
    pub a: [f32; 4],
    pub b: [f32; 4],
    /// From where to where across, and down.
    pub bounds: [f32; 4],
}

const _: () = assert!(size_of::<Triangle>() == 64);

#[inline]
#[target_feature(enable = "avx2,fma")]
fn twice(v: __m128) -> __m256 {
    _mm256_set_m128(v, v)
}

/// Tiles in the picture, and triangles in a list.
const TILES: usize = 12;
const LIST: usize = 0x700;

/// The title's picture while triangles are put in it.
#[repr(C, align(16))]
pub(crate) struct Picture {
    /// How many larger ones each tile's list has, from its beginning on.
    large: [i32; TILES],
    /// Where the next smaller one goes, from the list's end back.
    small: [i32; TILES],
    /// To the screen, by columns.
    turn: [[f32; 4]; 4],
    _more: [f32; 11],
    /// What nearness is multiplied by.
    nearness: f32,
    _other: [f32; 8],
    /// Past which a tiny one is left out, if `leave_out` says so.
    too_far: f32,
    /// Tiny ones: 1: that are too far; 2: whose corners are at one sample; 4: with no sample.
    leave_out: u32,
    count: i32,
    lists: [[u16; LIST]; TILES],
    _between: [u8; 4],
    triangles: [Triangle; LIST],
    /// Where the title cuts triangles off that go behind the viewer.
    _cutting: [*mut [f32; 4]; 2],
    _by: [f32; 4],
}

const _: () = {
    assert!(std::mem::offset_of!(Picture, _cutting) == 0x2_6900);
    assert!(std::mem::offset_of!(Picture, turn) == 0x60);
    assert!(std::mem::offset_of!(Picture, nearness) == 0xCC);
    assert!(std::mem::offset_of!(Picture, too_far) == 0xF0);
    assert!(std::mem::offset_of!(Picture, count) == 0xF8);
    assert!(std::mem::offset_of!(Picture, lists) == 0xFC);
    assert!(std::mem::offset_of!(Picture, triangles) == 0xA900);
};

/// A mesh has no more corners than a byte can name.
const CORNERS: usize = 256;

/// One over `v`, as near as the title takes it.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn over(v: __m256) -> __m256 {
    let one = _mm256_set1_ps(1.0);
    let near = _mm256_rcp_ps(v);
    let near = _mm256_fnmadd_ps(_mm256_fmsub_ps(v, near, one), near, near);
    _mm256_fnmadd_ps(_mm256_fmsub_ps(v, near, one), near, near)
}

/// Eight corners on the screen (`title+0x4dea0f0`, which does one after the other).
///
/// # Safety
/// Eight are at `from`, and there is room for eight at `to`.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn turn_eight(
    turn: &[__m256; 4],
    nearness: __m256,
    from: *const [f32; 4],
    to: *mut [f32; 4],
) {
    let turned = for_each!(two in [0, 2, 4, 6] => {
        // SAFETY: by contract.
        let v = unsafe { _mm256_loadu_ps(from.add(two).cast()) };
        let x = _mm256_fmadd_ps(_mm256_permute_ps::<0x00>(v), turn[0], turn[3]);
        let y = _mm256_fmadd_ps(_mm256_permute_ps::<0x55>(v), turn[1], x);
        _mm256_fmadd_ps(_mm256_permute_ps::<0xAA>(v), turn[2], y)
    });
    let depth = _mm256_shuffle_ps::<0x88>(
        _mm256_shuffle_ps::<0xFF>(turned[0], turned[1]),
        _mm256_shuffle_ps::<0xFF>(turned[2], turned[3]),
    );
    let depth = over(depth);
    let by = [
        _mm256_permute_ps::<0x00>(depth),
        _mm256_permute_ps::<0x55>(depth),
        _mm256_permute_ps::<0xAA>(depth),
        _mm256_permute_ps::<0xFF>(depth),
    ];
    for (two, (v, by)) in turned.into_iter().zip(by).enumerate() {
        let v = _mm256_blend_ps::<0x44>(_mm256_mul_ps(by, v), _mm256_mul_ps(v, nearness));
        // SAFETY: by contract.
        unsafe { _mm256_storeu_ps(to.add(two * 2).cast(), v) };
    }
}

/// The first three numbers of eight corners, a register for each.
///
/// # Safety
/// `corners` has all that `which` names.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn corners_of(corners: *const [f32; 4], which: [u8; 8]) -> [__m256; 3] {
    let [a, b, c, d] = for_each!(i in [0, 1, 2, 3] => {
        let (low, high) = (usize::from(which[i]), usize::from(which[i + 4]));
        // SAFETY: by contract.
        unsafe {
            _mm256_loadu2_m128(corners.add(high).cast(), corners.add(low).cast())
        }
    });
    let (ab, cd) = (_mm256_unpacklo_ps(a, b), _mm256_unpacklo_ps(c, d));
    let (ab_z, cd_z) = (_mm256_unpackhi_ps(a, b), _mm256_unpackhi_ps(c, d));
    [
        _mm256_shuffle_ps::<0x44>(ab, cd),
        _mm256_shuffle_ps::<0xEE>(ab, cd),
        _mm256_shuffle_ps::<0x44>(ab_z, cd_z),
    ]
}

/// Rows for columns.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn turned(r: [__m256; 8]) -> [__m256; 8] {
    let pairs = |a, b| (_mm256_unpacklo_ps(a, b), _mm256_unpackhi_ps(a, b));
    let ((a0, a1), (b0, b1)) = (pairs(r[0], r[1]), pairs(r[2], r[3]));
    let ((c0, c1), (d0, d1)) = (pairs(r[4], r[5]), pairs(r[6], r[7]));
    let fours = |a, b| {
        (
            _mm256_shuffle_ps::<0x44>(a, b),
            _mm256_shuffle_ps::<0xEE>(a, b),
        )
    };
    let ((e0, e1), (e2, e3)) = (fours(a0, b0), fours(a1, b1));
    let ((f0, f1), (f2, f3)) = (fours(c0, d0), fours(c1, d1));
    let both = |a, b| {
        (
            _mm256_permute2f128_ps::<0x20>(a, b),
            _mm256_permute2f128_ps::<0x31>(a, b),
        )
    };
    let ((r0, r4), (r1, r5)) = (both(e0, f0), both(e1, f1));
    let ((r2, r6), (r3, r7)) = (both(e2, f2), both(e3, f3));
    [r0, r1, r2, r3, r4, r5, r6, r7]
}

/// Whether a tiny triangle has any sample inside (`title+0x4de9f00`): two fields across and four
/// rows from its bounds on are looked at, and what is wider has one.
#[target_feature(enable = "avx2,fma")]
fn has_a_sample(t: &Triangle) -> bool {
    // SAFETY: its own numbers.
    let [c, a, b, bounds] = unsafe {
        let of = |v: &[f32; 4]| _mm_loadu_ps(v.as_ptr());
        [of(&t.c), of(&t.a), of(&t.b), of(&t.bounds)]
    };
    // (Which numbers the title takes from which is as it is there.)
    let wide = _mm_sub_ps(_mm_shuffle_ps::<0xFE>(bounds, bounds), bounds);
    if _mm_movemask_ps(_mm_cmp_ps::<_CMP_LE_OS>(wide, _mm_set1_ps(2.0))) & 3 != 3 {
        return true;
    }
    let sign = _mm_set1_ps(-0.0);
    let (x, y) = (
        _mm_permute_ps::<0x00>(bounds),
        _mm_permute_ps::<0xAA>(bounds),
    );
    let start = twice(_mm_fnmadd_ps(b, x, _mm_fmadd_ps(y, a, c)));
    let number = _mm256_setr_ps(0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0);
    let at = _mm256_fmadd_ps(twice(_mm_xor_ps(b, sign)), number, start);
    let at = [
        _mm256_permute_ps::<0x00>(at),
        _mm256_permute_ps::<0x55>(at),
        _mm256_permute_ps::<0xAA>(at),
    ];
    let of = |v| {
        [
            _mm_permute_ps::<0x00>(v),
            _mm_permute_ps::<0x55>(v),
            _mm_permute_ps::<0xAA>(v),
        ]
    };
    let (across, down) = (
        _mm_setr_ps(0.0, 0.5, 0.0, 0.5),
        _mm_setr_ps(0.0, 0.0, 0.5, 0.5),
    );
    let (a, b) = (of(a), of(b));
    let mut row = for_each!(i in [0, 1, 2] => {
        let less = _mm_fnmadd_ps(across, b[i], _mm_mul_ps(a[i], down));
        twice(_mm_xor_ps(sign, less))
    });
    let step = for_each!(i in [0, 1, 2] => twice(_mm_xor_ps(a[i], sign)));
    for n in 0..4 {
        if n > 0 {
            row = for_each!(i in [0, 1, 2] => _mm256_add_ps(row[i], step[i]));
        }
        let below = |i: usize| _mm256_cmp_ps::<_CMP_LT_OS>(row[i], at[i]);
        if _mm256_testz_ps(_mm256_and_ps(below(0), below(1)), below(2)) == 0 {
            return true;
        }
    }
    false
}

type Clipped = unsafe extern "win64" fn(
    *mut Picture,
    *const [f32; 4],
    *const u8,
    u32,
    i32,
    *mut Triangle,
    i32,
) -> i32;

/// Puts the triangles of a mesh in the lists of the tiles they touch (`title+0x4de9760`). A mesh
/// that has a part behind the viewer is left to the title's own function for those.
///
/// Where a list goes on, past what it has, the title leaves the number of the last triangle even
/// if that is not in the tile. Nobody reads it, and it is not left here.
///
/// # Safety
/// As the title calls its own: `corners` are at `from`, 256 at the most, of which `which` names
/// three for each triangle.
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn put_in_tiles(
    picture: *mut Picture,
    from: *const [f32; 4],
    which: *const u8,
    names: u32,
    corners: i32,
    behind: u8,
) {
    // SAFETY: by contract.
    let before = unsafe { (*picture).count };
    if before > LIST as i32 - 3 {
        return;
    }
    if behind != 0 {
        // SAFETY: the title's function, called as it does.
        unsafe {
            let clipped = std::mem::transmute::<usize, Clipped>(crate::title() + 0x4DE_A190);
            let into = (&raw mut (*picture).triangles)
                .cast::<Triangle>()
                .offset(before as isize);
            let more = clipped(picture, from, which, names, corners, into, before);
            (*picture).count = (*picture).count.wrapping_add(more);
        }
        return;
    }
    if (names as i32) < 1 {
        return;
    }
    // SAFETY: by contract; nobody else has the picture meanwhile.
    unsafe {
        let mut on_screen = MaybeUninit::<[[f32; 4]; CORNERS + 8]>::uninit();
        let on_screen = on_screen.as_mut_ptr().cast::<[f32; 4]>();
        to_the_screen(
            &*picture,
            from,
            corners.clamp(0, CORNERS as i32) as usize,
            on_screen,
        );
        (*picture).put(on_screen, which, names.div_ceil(3) as usize);
    }
}

/// # Safety
/// `count` corners are at `from`, and at `to` there is room for as many and seven more.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn to_the_screen(picture: &Picture, from: *const [f32; 4], count: usize, to: *mut [f32; 4]) {
    // SAFETY: the picture's own numbers.
    let turn = for_each!(i in [0, 1, 2, 3] => {
        twice(unsafe { _mm_loadu_ps(picture.turn[i].as_ptr()) })
    });
    let nearness = _mm256_set1_ps(picture.nearness);
    let whole = count & !7;
    // SAFETY: by contract; what is left over is copied to where eight are.
    unsafe {
        for at in (0..whole).step_by(8) {
            turn_eight(&turn, nearness, from.add(at), to.add(at));
        }
        if whole < count {
            let mut last = [[0.0; 4]; 8];
            last.as_mut_ptr()
                .copy_from_nonoverlapping(from.add(whole), count - whole);
            turn_eight(&turn, nearness, last.as_ptr(), to.add(whole));
        }
    }
}

/// Eight triangles, their nearness aside.
struct Flat {
    /// From each corner to the next, back the way.
    dx: [__m256; 3],
    dy: [__m256; 3],
    /// Above nought where it faces the viewer.
    area: __m256,
    left: __m256,
    right: __m256,
    top: __m256,
    bottom: __m256,
}

impl Flat {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn of([[x0, y0], [x1, y1], [x2, y2]]: [[__m256; 2]; 3]) -> Self {
        let dx = [
            _mm256_sub_ps(x0, x1),
            _mm256_sub_ps(x1, x2),
            _mm256_sub_ps(x2, x0),
        ];
        let dy = [
            _mm256_sub_ps(y0, y1),
            _mm256_sub_ps(y1, y2),
            _mm256_sub_ps(y2, y0),
        ];
        let least = |a, b, c| _mm256_floor_ps(_mm256_min_ps(_mm256_min_ps(a, b), c));
        let most = |a, b, c| _mm256_max_ps(_mm256_max_ps(a, b), c);
        Self {
            dx,
            dy,
            area: _mm256_fmsub_ps(dx[0], dy[2], _mm256_mul_ps(dy[0], dx[2])),
            left: least(x0, x1, x2),
            right: most(x0, x1, x2),
            top: least(y0, y1, y2),
            bottom: most(y0, y1, y2),
        }
    }
}

/// Which of eight triangles face the viewer and are on the picture.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn seen(v: [[__m256; 3]; 3]) -> u32 {
    let t = Flat::of(for_each!(i in [0, 1, 2] => [v[i][0], v[i][1]]));
    let below = |a, b| _mm256_cmp_ps::<_CMP_LT_OS>(a, b);
    let zero = _mm256_setzero_ps();
    let across = _mm256_and_ps(below(zero, t.right), below(t.left, _mm256_set1_ps(128.0)));
    let down = _mm256_and_ps(below(zero, t.bottom), below(t.top, _mm256_set1_ps(72.0)));
    let on = _mm256_and_ps(across, down);
    _mm256_movemask_ps(_mm256_and_ps(on, below(zero, t.area))) as u32
}

impl Picture {
    /// Puts `triangles` in, as long as there is room.
    ///
    /// # Safety
    /// `which` has three names of `corners` for each.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn put(&mut self, corners: *const [f32; 4], which: *const u8, triangles: usize) {
        // The names of those that are seen, until eight are together.
        let mut waiting = [[0u8; 16]; 3];
        let mut many = 0;
        for first in (0..triangles).step_by(8) {
            let here = (triangles - first).min(8);
            // (Of fewer than eight the others are the first corner thrice.)
            let mut names = [[0u8; 8]; 3];
            for n in 0..here {
                for (corner, names) in names.iter_mut().enumerate() {
                    // SAFETY: by contract.
                    names[n] = unsafe { which.add((first + n) * 3 + corner).read() };
                }
            }
            // SAFETY: by contract.
            let v = for_each!(i in [0, 1, 2] => unsafe { corners_of(corners, names[i]) });
            let mut lanes = seen(v) & ((1 << here) - 1);
            while lanes != 0 {
                let lane = lanes.trailing_zeros() as usize;
                lanes &= lanes - 1;
                (0..3).for_each(|i| waiting[i][many & 15] = names[i][lane]);
                many += 1;
            }
            if many >= 8 {
                // SAFETY: by contract.
                unsafe { self.put_seen(corners, &waiting, 8) };
                if self.count >= LIST as i32 {
                    return;
                }
                many -= 8;
                waiting
                    .iter_mut()
                    .for_each(|names| names.copy_within(8.., 0));
            }
        }
        if many > 0 {
            // SAFETY: by contract.
            unsafe { self.put_seen(corners, &waiting, many) };
        }
    }

    /// Puts the first `many` of eight triangles that are [`seen`] in.
    ///
    /// # Safety
    /// `corners` has all that `names` names.
    #[inline(never)]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn put_seen(&mut self, corners: *const [f32; 4], names: &[[u8; 16]; 3], many: usize) {
        let v = names
            .each_ref()
            .map(|n| *n.first_chunk::<8>().unwrap_or(&[0; 8]));
        // SAFETY: by contract.
        let [[x0, y0, z0], [x1, y1, z1], [x2, y2, z2]] =
            for_each!(i in [0, 1, 2] => unsafe { corners_of(corners, v[i]) });
        let mut lanes = (1u32 << many) - 1;
        let zero = _mm256_setzero_ps();
        let all = |v| _mm256_set1_ps(v);
        let bits = |v: __m256| _mm256_movemask_ps(v) as u32;
        let both = |a, b| _mm256_and_ps(a, b);
        let below = |a, b| _mm256_cmp_ps::<_CMP_LT_OS>(a, b);
        let Flat {
            dx,
            dy,
            area,
            left,
            right,
            top,
            bottom,
        } = Flat::of([[x0, y0], [x1, y1], [x2, y2]]);

        let size = _mm256_max_ps(_mm256_sub_ps(right, left), _mm256_sub_ps(bottom, top));
        let small = bits(_mm256_cmp_ps::<_CMP_LE_OS>(size, all(4.0)));
        let tiny = bits(_mm256_cmp_ps::<_CMP_LE_OS>(size, all(2.0)));
        if tiny & lanes != 0 {
            if self.leave_out & 1 != 0 {
                let from = all(self.too_far);
                let far = both(both(below(from, z0), below(from, z1)), below(from, z2));
                lanes &= !(tiny & bits(far));
            }
            if self.leave_out & 2 != 0 {
                let near = |v| {
                    const DOWN: i32 = _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC;
                    _mm256_round_ps::<DOWN>(_mm256_add_ps(v, all(0.5)))
                };
                let same = |a, b, c| {
                    let b = near(b);
                    let first = _mm256_cmp_ps::<_CMP_EQ_OQ>(near(a), b);
                    both(first, _mm256_cmp_ps::<_CMP_EQ_OQ>(near(c), b))
                };
                lanes &= !(tiny & bits(both(same(x0, x1, x2), same(y0, y1, y2))));
            }
            if lanes == 0 {
                return;
            }
        }

        // The edges, and which tiles are not all outside of one, by the corner most inside.
        let edge = |x, y, dx, dy| _mm256_fnmadd_ps(y, dx, _mm256_mul_ps(dy, x));
        let c = [
            edge(x0, y0, dx[0], dy[0]),
            edge(x1, y1, dx[1], dy[1]),
            edge(x2, y2, dx[2], dy[2]),
        ];
        let high = all(24.0);
        let mut corner = [zero; 3];
        for i in 0..3 {
            let by_x = both(below(dy[i], zero), all(32.0));
            let by_y = both(_mm256_cmp_ps::<_CMP_NLT_US>(dx[i], zero), high);
            corner[i] = _mm256_fmsub_ps(dy[i], by_x, _mm256_mul_ps(dx[i], by_y));
        }
        let mut against = [[zero; 3]; 4];
        let mut columns = [0; 4];
        for n in 0..4 {
            let from = n as f32 * 32.0;
            columns[n] = lanes & bits(both(below(all(from), right), below(left, all(from + 32.0))));
            for i in 0..3 {
                against[n][i] = _mm256_fnmadd_ps(all(from), dy[i], c[i]);
            }
        }
        let mut tiles = [0u32; TILES];
        let mut hit = 0;
        for row in 0..3 {
            let from = row as f32 * 24.0;
            if row > 0 {
                for i in 0..3 {
                    corner[i] = _mm256_sub_ps(corner[i], _mm256_mul_ps(dx[i], high));
                }
            }
            let rows = bits(both(below(top, all(from + 24.0)), below(all(from), bottom)));
            if rows & lanes == 0 {
                continue;
            }
            for n in 0..4 {
                let inside = both(
                    both(
                        below(corner[0], against[n][0]),
                        below(corner[1], against[n][1]),
                    ),
                    below(corner[2], against[n][2]),
                );
                let tile = bits(inside) & rows & columns[n];
                tiles[row * 4 + n] = tile;
                hit |= tile;
            }
        }
        if hit == 0 {
            return;
        }

        // How near they are, and how that changes across and down.
        let (n0, n1, n2) = (over(z0), over(z1), over(z2));
        let (d0, d2) = (_mm256_sub_ps(n0, n1), _mm256_sub_ps(n2, n0));
        let by = over(area);
        let across = _mm256_mul_ps(by, _mm256_fmsub_ps(dy[0], d2, _mm256_mul_ps(dy[2], d0)));
        let down = _mm256_mul_ps(by, _mm256_fmsub_ps(dx[2], d0, _mm256_mul_ps(d2, dx[0])));
        let start = _mm256_fmadd_ps(down, y0, _mm256_fmadd_ps(across, x0, n0));
        let less_down = _mm256_xor_ps(down, all(-0.0));
        let first = turned([c[0], c[1], c[2], start, dx[0], dx[1], dx[2], less_down]);
        let second = turned([dy[0], dy[1], dy[2], across, left, right, top, bottom]);

        let mut numbers = [0u16; 8];
        let mut out = 0;
        while hit != 0 {
            let lane = hit.trailing_zeros() as usize;
            let Some(into) = self.triangles.get_mut(self.count as usize) else {
                break;
            };
            hit &= hit - 1;
            // SAFETY: a triangle is two registers long.
            unsafe {
                let into = (&raw mut *into).cast::<f32>();
                _mm256_storeu_ps(into, first[lane]);
                _mm256_storeu_ps(into.add(8), second[lane]);
            }
            if self.leave_out & 4 != 0 && tiny >> lane & 1 != 0 && !has_a_sample(into) {
                out |= 1 << lane;
                continue;
            }
            numbers[lane] = self.count as u16;
            self.count += 1;
        }
        // (Those there was no room for are in no list either.)
        out |= hit;
        for tile in 0..TILES {
            let mut lanes = tiles[tile] & !out;
            while lanes != 0 {
                let lane = lanes.trailing_zeros() as usize;
                lanes &= lanes - 1;
                let (next, by) = match small >> lane & 1 {
                    0 => (&mut self.large[tile], 1),
                    _ => (&mut self.small[tile], -1),
                };
                if let Some(to) = self.lists[tile].get_mut(*next as usize) {
                    *to = numbers[lane];
                }
                *next += by;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Four, Random, in_both_modes, ns_of, same, title};

    type Put = unsafe extern "win64" fn(*mut Picture, *const [f32; 4], *const u8, u32, i32, u8);

    fn title_puts() -> Option<Put> {
        let base = title()?;
        crate::TITLE.store(base, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: the title's function, which has these arguments.
        Some(unsafe { std::mem::transmute::<usize, Put>(base + 0x4DE_9760) })
    }

    /// An empty one, that takes corners as they are but for a depth of one.
    fn picture() -> Box<Picture> {
        // SAFETY: numbers, all nought.
        let mut p: Box<Picture> = unsafe { Box::new_zeroed().assume_init() };
        p.small = [LIST as i32 - 1; TILES];
        p.turn = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        p.nearness = 1.0;
        // (Never given back.)
        p._cutting = [(); 2].map(|()| vec![Four([0.0; 4]); 4096].leak().as_mut_ptr().cast());
        p
    }

    struct Mesh {
        corners: Vec<Four>,
        names: Vec<u8>,
    }

    /// Triangles about `size` large, here and there on the picture and beside it.
    fn mesh(random: &mut Random, triangles: usize, size: f32, odd: bool) -> Mesh {
        let corners = match random.below(4) {
            0 => 3 + random.below(CORNERS - 2),
            // (As many as a mesh without holes has.)
            _ => 3 + triangles / 2,
        };
        let middle = [random.between(-10.0, 138.0), random.between(-10.0, 82.0)];
        let corners: Vec<_> = (0..corners)
            .map(|_| {
                let mut c = [
                    middle[0] + random.between(-size, size),
                    middle[1] + random.between(-size, size),
                    random.between(0.5, 60.0),
                    1.0,
                ];
                match random.below(12) {
                    0 => c[random.below(2)] = random.below(9) as f32 * 8.0,
                    1 if odd => c[random.below(3)] = random.odd(),
                    _ => {}
                }
                Four(c)
            })
            .collect();
        let mut names: Vec<_> = (0..triangles * 3)
            .map(|_| random.below(corners.len()) as u8)
            .collect();
        names.truncate(names.len() - random.below(3).min(names.len().saturating_sub(1)));
        // (The title reads the names of a triangle that is cut short, too.)
        names.reserve(3);
        Mesh { corners, names }
    }

    impl Mesh {
        fn put(&self, f: Put, into: &mut Picture, behind: bool) {
            let mut names = self.names.clone();
            names.extend([0; 3]);
            let (count, corners) = (self.names.len() as u32, self.corners.len() as i32);
            // SAFETY: all of it is ours.
            unsafe {
                f(
                    into,
                    self.corners.as_ptr().cast(),
                    names.as_ptr(),
                    count,
                    corners,
                    behind.into(),
                );
            }
        }
    }

    fn numbers(t: &Triangle) -> [f32; 16] {
        // SAFETY: that is what it is.
        unsafe { std::mem::transmute(*t) }
    }

    /// Whether both have the same triangles, bit by bit, and the same lists of them.
    fn the_same(a: &Picture, b: &Picture) -> bool {
        let count = a.count.max(0) as usize;
        (a.count, a.large, a.small) == (b.count, b.large, b.small)
            && (0..count).all(|n| same(&numbers(&a.triangles[n]), &numbers(&b.triangles[n])))
            && (0..TILES).all(|t| {
                let (large, small) = (a.large[t] as usize, (a.small[t] + 1) as usize);
                a.lists[t][..large] == b.lists[t][..large]
                    && a.lists[t][small..] == b.lists[t][small..]
            })
    }

    #[test]
    fn meshes_go_in_the_titles_tiles() {
        let Some(put) = title_puts() else { return };
        in_both_modes(|| {
            let mut random = Random(5);
            let (mut in_all, mut full, mut small) = (0, 0, 0);
            for round in 0..2000 {
                let mut theirs = picture();
                theirs.leave_out = round % 8;
                theirs.too_far = random.between(0.0, 50.0);
                if round % 3 == 0 {
                    theirs.turn = [(); 4].map(|()| [(); 4].map(|()| random.between(-1.0, 1.0)));
                    theirs.turn[3] = [
                        random.between(0.0, 90.0),
                        30.0,
                        5.0,
                        random.between(0.5, 3.0),
                    ];
                    theirs.nearness = random.between(0.1, 2.0);
                }
                // (Some begin nearly full.)
                if round % 10 == 0 {
                    theirs.count = (LIST - random.below(40)) as i32;
                }
                let mut ours = picture();
                *ours = Picture {
                    _cutting: ours._cutting,
                    ..*theirs
                };
                for _ in 0..1 + random.below(5) {
                    let size = [1.0, 2.5, 6.0, 20.0, 90.0][random.below(5)];
                    let triangles = 1 + random.below(60);
                    let mesh = mesh(&mut random, triangles, size, round % 4 == 1);
                    let behind = round % 4 != 1 && random.below(9) == 0;
                    mesh.put(put, &mut theirs, behind);
                    mesh.put(put_in_tiles, &mut ours, behind);
                }
                assert!(
                    the_same(&theirs, &ours),
                    "{round}: {} {}",
                    theirs.count,
                    ours.count
                );
                in_all += theirs.count as usize;
                full += usize::from(theirs.count == LIST as i32);
                small += theirs
                    .small
                    .iter()
                    .map(|s| LIST - 1 - *s as usize)
                    .sum::<usize>();
            }
            assert!(
                in_all > 10_000 && full > 5 && small > 10_000,
                "{in_all} {full} {small}"
            );
        });
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_hidden() {
        let Some(put) = title_puts() else { return };
        let mut random = Random(7);
        for size in [2.0, 6.0, 20.0, 60.0] {
            for triangles in [12, 40] {
                let meshes: Vec<_> =
                    std::iter::repeat_with(|| mesh(&mut random, triangles, size, false))
                        .filter(|m| m.corners.len() == 3 + triangles / 2)
                        .take(512)
                        .collect();
                let mut p = picture();
                p.leave_out = 7;
                p.too_far = 1e9;
                let mut run = |f: Put| {
                    for mesh in &meshes {
                        (p.count, p.large, p.small) = (0, [0; TILES], [LIST as i32 - 1; TILES]);
                        let (count, corners) = (mesh.names.len() as u32, mesh.corners.len() as i32);
                        // SAFETY: all of it is ours.
                        unsafe {
                            let from = mesh.corners.as_ptr().cast();
                            f(&mut *p, from, mesh.names.as_ptr(), count, corners, 0);
                        }
                    }
                };
                let run = std::cell::RefCell::new(&mut run);
                let what = format!("a mesh of {triangles}, {size} large");
                ns_of(
                    &what,
                    512,
                    || run.borrow_mut()(put),
                    || run.borrow_mut()(put_in_tiles),
                );
            }
        }
    }
}
