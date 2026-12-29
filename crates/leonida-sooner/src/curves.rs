//! The curve through points (Catmull and Rom's), which roads and paths are made of: how long a
//! part of it is, where on it is nearest to a place, and what lies so far along it; and where on
//! one of Bezier's is nearest to a place.
//!
//! The title walks the curve in pieces, as many as the curve says, and works each out by itself,
//! the next once the last is done. Here eight pieces are worked out at once, an axis to a
//! register. Every rounding is the title's: the same operations on the same numbers in the same
//! order, and what it adds up from piece to piece is added up one by one here too.
//!
//! All of it wants AVX2 and FMA ([`crate::usable`]).

use std::arch::x86_64::*;

/// As the title has it: the curve goes from the second of the points to the third.
#[repr(C, align(16))]
pub(crate) struct Curve {
    pub points: [[f32; 4]; 4],
    pub other: [f32; 4],
    pub pieces: i32,
}

const _: () = assert!(std::mem::offset_of!(Curve, pieces) == 0x50);

/// The kinds of curves: through its second and third point, or by Bezier, from the first to the
/// last of three points or of four. (The title names the latter so.)
const THROUGH: i32 = 0;
const BY_THREE: i32 = 3;
const BY_FOUR: i32 = 4;

/// What a curve is worked out from. Of one [`THROUGH`] its points twice its place at `t` is
/// `((a t + b) t + c) t + d`; of the others these are the points.
#[derive(Clone, Copy)]
struct Cubic<const KIND: i32> {
    a: __m128,
    b: __m128,
    c: __m128,
    d: __m128,
}

/// The place at `$t` of a `$KIND` from `$of`'s four, for four or eight of them.
macro_rules! place_at {
    ($KIND:ident, $of:ident, $t:ident, $all:ident, $mul:ident, $sub:ident, $fmadd:ident) => {{
        let rest = $sub($all(1.0), $t);
        match $KIND {
            BY_FOUR => {
                let last = $fmadd($t, $of.d, $mul($mul(rest, $all(3.0)), $of.c));
                let first = $fmadd($mul($t, $all(3.0)), $of.b, $mul(rest, $of.a));
                $fmadd($mul($t, $t), last, $mul($mul(rest, rest), first))
            }
            BY_THREE => {
                let last = $fmadd($mul(rest, $all(2.0)), $of.b, $mul($t, $of.c));
                $fmadd($t, last, $mul($mul(rest, rest), $of.a))
            }
            _ => {
                let two = $fmadd($t, $fmadd($t, $of.a, $of.b), $of.c);
                $mul($fmadd($t, two, $of.d), $all(0.5))
            }
        }
    }};
}

impl<const KIND: i32> Cubic<KIND> {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn new([p0, p1, p2, p3]: [__m128; 4]) -> Self {
        if KIND != THROUGH {
            return Self {
                a: p0,
                b: p1,
                c: p2,
                d: p3,
            };
        }
        let less_three = _mm_set1_ps(-3.0);
        let far = _mm_fnmadd_ps(p2, _mm_set1_ps(4.0), p3);
        let end = _mm_sub_ps(_mm_fmadd_ps(p2, less_three, p3), p0);
        Self {
            a: _mm_fnmadd_ps(p1, less_three, end),
            b: _mm_fmadd_ps(
                p0,
                _mm_set1_ps(2.0),
                _mm_fmsub_ps(p1, _mm_set1_ps(-5.0), far),
            ),
            c: _mm_sub_ps(p2, p0),
            d: _mm_add_ps(p1, p1),
        }
    }

    /// Where the curve is at `t`, which each axis has its own of.
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn at(&self, t: __m128) -> __m128 {
        place_at!(
            KIND,
            self,
            t,
            _mm_set1_ps,
            _mm_mul_ps,
            _mm_sub_ps,
            _mm_fmadd_ps
        )
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn axis<const LANE: i32>(&self) -> Axis<KIND> {
        let all = |v| _mm256_broadcastss_ps(_mm_permute_ps::<LANE>(v));
        Axis {
            a: all(self.a),
            b: all(self.b),
            c: all(self.c),
            d: all(self.d),
        }
    }

    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn axes(&self) -> [Axis<KIND>; 3] {
        [
            self.axis::<0x00>(),
            self.axis::<0x55>(),
            self.axis::<0xAA>(),
        ]
    }
}

/// One axis of a [`Cubic`], for eight `t` at once.
#[derive(Clone, Copy)]
struct Axis<const KIND: i32> {
    a: __m256,
    b: __m256,
    c: __m256,
    d: __m256,
}

impl<const KIND: i32> Axis<KIND> {
    #[inline]
    #[target_feature(enable = "avx2,fma")]
    fn at(&self, t: __m256) -> __m256 {
        place_at!(
            KIND,
            self,
            t,
            _mm256_set1_ps,
            _mm256_mul_ps,
            _mm256_sub_ps,
            _mm256_fmadd_ps
        )
    }
}

/// The eight before each of `these`, of which the first is the last of `before`; and `these`, to
/// be `before` the next time.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn behind(these: __m256, before: __m256) -> (__m256, __m256) {
    let turned = _mm256_permutevar8x32_ps(these, _mm256_setr_epi32(7, 0, 1, 2, 3, 4, 5, 6));
    (_mm256_blend_ps::<1>(turned, before), turned)
}

/// `t` with `step` added once, twice, .. eight times, one by one.
#[inline]
fn steps(t: f32, step: f32) -> [f32; 8] {
    let mut t = t;
    [(); 8].map(|()| {
        t += step;
        t
    })
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn eight(t: [f32; 8]) -> __m256 {
    _mm256_setr_ps(t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7])
}

/// `a . b` without the fourth numbers, in every lane.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn dot(a: __m128, b: __m128) -> __m128 {
    let by = _mm_blend_ps::<8>(_mm_mul_ps(a, b), _mm_setzero_ps());
    let half = _mm_hadd_ps(by, by);
    _mm_hadd_ps(half, half)
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn dots(a: [__m256; 3], b: [__m256; 3]) -> __m256 {
    let [x, y, z] = [
        _mm256_mul_ps(a[0], b[0]),
        _mm256_mul_ps(a[1], b[1]),
        _mm256_mul_ps(a[2], b[2]),
    ];
    _mm256_add_ps(_mm256_add_ps(x, y), z)
}

/// One over the root of `square`, as near as the title takes it.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn over_root(square: __m128) -> __m128 {
    let less_half = _mm_set1_ps(-0.5);
    let near = _mm_rsqrt_ps(square);
    let off = _mm_mul_ps(_mm_mul_ps(near, near), square);
    _mm_fmadd_ps(_mm_fmsub_ps(less_half, off, less_half), near, near)
}

/// The root of `square`: nought for what is too small to have one over it.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn root(square: __m128) -> __m128 {
    let has = _mm_cmp_ps::<_CMP_LE_OS>(_mm_set1_ps(f32::MIN_POSITIVE), square);
    _mm_and_ps(has, _mm_mul_ps(over_root(square), square))
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn roots(square: __m256) -> __m256 {
    let less_half = _mm256_set1_ps(-0.5);
    let near = _mm256_rsqrt_ps(square);
    let off = _mm256_mul_ps(_mm256_mul_ps(near, near), square);
    let over = _mm256_fmadd_ps(_mm256_fmsub_ps(less_half, off, less_half), near, near);
    let has = _mm256_cmp_ps::<_CMP_LE_OS>(_mm256_set1_ps(f32::MIN_POSITIVE), square);
    _mm256_and_ps(has, _mm256_mul_ps(over, square))
}

/// Whether the first three of `v` are the same number.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn one_number(v: __m128) -> bool {
    let v = _mm_castps_si128(v);
    let same = _mm_cmpeq_epi32(v, _mm_shuffle_epi32::<0>(v));
    _mm_movemask_ps(_mm_castsi128_ps(same)) & 7 == 7
}

/// The points of the title's curve.
///
/// # Safety
/// `curve` is one.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn points(curve: *const Curve) -> [__m128; 4] {
    // SAFETY: by contract.
    unsafe { for_each!(n in [0, 1, 2, 3] => _mm_loadu_ps((*curve).points[n].as_ptr())) }
}

/// The length of the curve between two places on it (`title+0x51bcb40`): the sum of its pieces'.
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn length(
    curve: *const Curve,
    out: *mut [f32; 4],
    from: *const [f32; 4],
    to: *const [f32; 4],
) {
    // SAFETY: by contract.
    let (points, pieces, from, to) = unsafe {
        let ends = (_mm_loadu_ps(from.cast()), _mm_loadu_ps(to.cast()));
        (points(curve), (*curve).pieces, ends.0, ends.1)
    };
    let mut sum = 0.0;
    if pieces > 0 {
        let cubic = Cubic::<THROUGH>::new(points);
        let count = _mm_set1_ps(pieces as f32);
        let near = _mm_rcp_ps(count);
        let less = _mm_fmsub_ps(_mm_fmsub_ps(near, count, _mm_set1_ps(1.0)), near, near);
        let step = _mm_mul_ps(less, _mm_sub_ps(from, to));
        let mut last = cubic.at(from);
        if one_number(from) && one_number(to) {
            let [x, y, z] = cubic.axes();
            let mut before = [
                _mm256_broadcastss_ps(last),
                _mm256_broadcastss_ps(_mm_permute_ps::<0x55>(last)),
                _mm256_broadcastss_ps(_mm_permute_ps::<0xAA>(last)),
            ];
            let (mut t, step) = (_mm_cvtss_f32(from), _mm_cvtss_f32(step));
            let mut left = pieces as usize;
            while left > 0 {
                let ts = steps(t, step);
                t = ts[7];
                let ts = eight(ts);
                let these = [x.at(ts), y.at(ts), z.at(ts)];
                let mut way = these;
                for i in 0..3 {
                    let (from, next) = behind(these[i], before[i]);
                    before[i] = next;
                    way[i] = _mm256_sub_ps(from, these[i]);
                }
                let mut long = [0f32; 8];
                // SAFETY: eight numbers of ours.
                unsafe { _mm256_storeu_ps(long.as_mut_ptr(), roots(dots(way, way))) };
                let these = left.min(8);
                left -= these;
                long[..these].iter().for_each(|long| sum += long);
            }
        } else {
            // (Nobody was seen to ask for a place of its own on each axis.)
            let mut t = from;
            for _ in 0..pieces {
                t = _mm_add_ps(t, step);
                let here = cubic.at(t);
                let way = _mm_sub_ps(last, here);
                sum += _mm_cvtss_f32(root(dot(way, way)));
                last = here;
            }
        }
    }
    // SAFETY: by contract.
    unsafe { _mm_storeu_ps(out.cast(), _mm_set1_ps(sum)) };
}

/// Where on the curve through `p0` to `p3` is nearest to `place`, from 0 to 1, by its `pieces`
/// taken as straight (`title+0x51bd050`); at `nearest`, if it is asked for, that place itself.
///
/// # Safety
/// As the title calls its own; nothing lies where `nearest` is.
#[allow(clippy::too_many_arguments)]
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn nearest(
    out: *mut [f32; 4],
    p0: *const [f32; 4],
    p1: *const [f32; 4],
    p2: *const [f32; 4],
    p3: *const [f32; 4],
    pieces: i32,
    place: *const [f32; 4],
    nearest: *mut [f32; 4],
) {
    // SAFETY: by contract.
    unsafe {
        let from = [p0, p1, p2, p3];
        let points = for_each!(n in [0, 1, 2, 3] => _mm_loadu_ps(from[n].cast()));
        let cubic = Cubic::<THROUGH>::new(points);
        nearest_on(out, &cubic, points[1], pieces, place, nearest);
    }
}

/// The same for a Bezier curve of `kind` points (`title+0x51bcd80`).
///
/// # Safety
/// As the title calls its own; nothing lies where `nearest` is.
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn nearest_by_points(
    out: *mut [f32; 4],
    points: *const [f32; 4],
    kind: i32,
    pieces: i32,
    place: *const [f32; 4],
    nearest: *mut [f32; 4],
) {
    let start = _mm_setzero_ps();
    // SAFETY (all): by contract.
    unsafe {
        let point = |n: usize| _mm_loadu_ps(points.add(n).cast());
        match kind {
            BY_FOUR => {
                let cubic = Cubic::<BY_FOUR>::new([point(0), point(1), point(2), point(3)]);
                nearest_on(out, &cubic, cubic.at(start), pieces, place, nearest);
            }
            BY_THREE => {
                let cubic = Cubic::<BY_THREE>::new([point(0), point(1), point(2), start]);
                nearest_on(out, &cubic, cubic.at(start), pieces, place, nearest);
            }
            // (Any other is all in one place for the title: the middle of the world.)
            _ => {
                let cubic = Cubic::<BY_THREE>::new([start; 4]);
                nearest_on(out, &cubic, start, pieces, place, nearest);
            }
        }
    }
}

/// See [`nearest`]; the curve begins at `start`.
///
/// # Safety
/// As there.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn nearest_on<const KIND: i32>(
    out: *mut [f32; 4],
    cubic: &Cubic<KIND>,
    start: __m128,
    pieces: i32,
    place: *const [f32; 4],
    nearest: *mut [f32; 4],
) {
    let mut best_t = _mm_setzero_ps();
    if pieces > 0 {
        // SAFETY: by contract.
        let place = unsafe { _mm_loadu_ps(place.cast()) };
        let [x, y, z] = cubic.axes();
        let spread = |v: __m128| {
            [
                _mm256_broadcastss_ps(v),
                _mm256_broadcastss_ps(_mm_permute_ps::<0x55>(v)),
                _mm256_broadcastss_ps(_mm_permute_ps::<0xAA>(v)),
            ]
        };
        let (places, mut before) = (spread(place), spread(start));
        let (zero, one) = (_mm256_setzero_ps(), _mm256_set1_ps(1.0));
        let step = 1.0 / pieces as f32;
        let steps_wide = _mm256_set1_ps(step);
        let count = _mm256_set1_epi32(pieces);
        let mut numbers = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        // Of each lane's pieces: how far the nearest is, squared, which it is, and where on the
        // curve and on the piece.
        let mut far = _mm256_set1_ps(f32::MAX);
        let mut which = _mm256_set1_epi32(-1);
        let (mut on_curve, mut on_piece) = (zero, zero);
        let (mut t, mut t_before) = (0.0, zero);
        let mut left = pieces;
        loop {
            let ts = steps(t, step);
            t = ts[7];
            let ts = eight(ts);
            let (t_from, t_next) = behind(ts, t_before);
            t_before = t_next;
            let these = [x.at(ts), y.at(ts), z.at(ts)];
            let (mut from, mut way, mut to_place) = (these, these, these);
            for i in 0..3 {
                (from[i], before[i]) = behind(these[i], before[i]);
                way[i] = _mm256_sub_ps(these[i], from[i]);
                to_place[i] = _mm256_sub_ps(places[i], from[i]);
            }
            let square = dots(way, way);
            let near = _mm256_rcp_ps(square);
            let over = _mm256_fnmadd_ps(_mm256_fmsub_ps(square, near, one), near, near);
            let part = _mm256_mul_ps(over, dots(way, to_place));
            let part = _mm256_min_ps(_mm256_max_ps(part, zero), one);
            let long = _mm256_cmp_ps::<_CMP_LT_OS>(_mm256_set1_ps(1e-12), square);
            let part = _mm256_and_ps(long, part);
            let mut off = way;
            for i in 0..3 {
                off[i] = _mm256_sub_ps(_mm256_fmadd_ps(part, way[i], from[i]), places[i]);
            }
            let square = dots(off, off);
            // (Of two as near the later one. The pieces past the last are none.)
            let nearer = _mm256_and_ps(
                _mm256_cmp_ps::<_CMP_LE_OS>(square, far),
                _mm256_castsi256_ps(_mm256_cmpgt_epi32(count, numbers)),
            );
            far = _mm256_blendv_ps(far, square, nearer);
            let (a, b) = (_mm256_castsi256_ps(which), _mm256_castsi256_ps(numbers));
            which = _mm256_castps_si256(_mm256_blendv_ps(a, b, nearer));
            on_piece = _mm256_blendv_ps(on_piece, part, nearer);
            // (Of the one kind the title goes on from a piece's beginning, of the others back from
            // its end.)
            let here = match KIND {
                THROUGH => _mm256_fmadd_ps(steps_wide, part, t_from),
                _ => _mm256_fnmadd_ps(steps_wide, _mm256_sub_ps(one, part), ts),
            };
            on_curve = _mm256_blendv_ps(on_curve, here, nearer);
            left = left.wrapping_sub(8);
            if left <= 0 {
                break;
            }
            numbers = _mm256_add_epi32(numbers, _mm256_set1_epi32(8));
        }
        // The nearest of the eight, the latest of those as near.
        let half = _mm_min_ps(_mm256_castps256_ps128(far), _mm256_extractf128_ps::<1>(far));
        let half = _mm_min_ps(half, _mm_movehl_ps(half, half));
        let least = _mm256_broadcastss_ps(_mm_min_ss(half, _mm_movehdup_ps(half)));
        let is = _mm256_castps_si256(_mm256_cmp_ps::<_CMP_EQ_OQ>(far, least));
        let named = _mm256_or_si256(which, _mm256_xor_si256(is, _mm256_set1_epi32(-1)));
        let half = _mm_max_epi32(
            _mm256_castsi256_si128(named),
            _mm256_extracti128_si256::<1>(named),
        );
        let half = _mm_max_epi32(half, _mm_unpackhi_epi64(half, half));
        let last = _mm_max_epi32(half, _mm_shuffle_epi32::<1>(half));
        let number = _mm_cvtsi128_si32(last);
        if number >= 0 {
            let lane = _mm256_castsi128_si256(_mm_cvtsi32_si128(number & 7));
            let of =
                |v| _mm_broadcastss_ps(_mm256_castps256_ps128(_mm256_permutevar8x32_ps(v, lane)));
            best_t = of(on_curve);
            if !nearest.is_null() {
                let (mut t, mut from) = (0.0, start);
                (0..number).for_each(|_| t += step);
                if number > 0 {
                    from = cubic.at(_mm_set1_ps(t));
                }
                let way = _mm_sub_ps(cubic.at(_mm_set1_ps(t + step)), from);
                // SAFETY: by contract.
                unsafe { _mm_storeu_ps(nearest.cast(), _mm_fmadd_ps(of(on_piece), way, from)) };
            }
        }
    }
    let inside = _mm_min_ps(_mm_max_ps(best_t, _mm_setzero_ps()), _mm_set1_ps(1.0));
    // SAFETY: by contract.
    unsafe { _mm_storeu_ps(out.cast(), inside) };
}

/// The place so far along the curve (`title+0x54a27d0`), and at `t`, if it is asked for, where on
/// the curve that is; the curve's end, and `false`, if the curve is shorter.
///
/// # Safety
/// As the title calls its own.
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn along(
    curve: *const Curve,
    far: *const [f32; 4],
    out: *mut [f32; 4],
    t: *mut [f32; 4],
) -> u32 {
    // SAFETY: by contract.
    let (points, pieces) = unsafe { (points(curve), (*curve).pieces) };
    if pieces > 0 {
        // SAFETY: by contract.
        let far = unsafe { _mm_loadu_ps(far.cast()) };
        let cubic = Cubic::<THROUGH>::new(points);
        let step = 1.0 / pieces as f32;
        if let Some(on) = piece(&cubic, points[1], pieces, step, far) {
            let from = if on.number > 0 {
                cubic.at(_mm_set1_ps(on.t))
            } else {
                points[1]
            };
            let way = _mm_sub_ps(cubic.at(_mm_set1_ps(on.t + step)), from);
            let more = _mm_sub_ps(far, _mm_set1_ps(on.before));
            let square = dot(way, way);
            let long = _mm_cmp_ps::<_CMP_LT_OS>(_mm_set1_ps(1e-5), square);
            let along = _mm_and_ps(long, _mm_mul_ps(over_root(square), way));
            let here = _mm_fmadd_ps(more, along, from);
            let (before, long) = (_mm_set1_ps(on.t), _mm_set1_ps(on.long));
            // SAFETY: by contract.
            unsafe { _mm_storeu_ps(out.cast(), here) };
            if !t.is_null() {
                let mut at = before;
                if on.long != 0.0 {
                    let one = _mm_set1_ps(1.0);
                    let near = _mm_rcp_ps(long);
                    let over = _mm_fnmadd_ps(_mm_fmsub_ps(near, long, one), near, near);
                    at = _mm_fmadd_ps(over, _mm_mul_ps(more, _mm_set1_ps(step)), before);
                    at = _mm_min_ps(_mm_max_ps(at, _mm_setzero_ps()), one);
                }
                // SAFETY: by contract.
                unsafe { _mm_storeu_ps(t.cast(), at) };
            }
            return 1;
        }
    }
    // SAFETY: by contract.
    unsafe {
        _mm_storeu_ps(out.cast(), points[2]);
        if !t.is_null() {
            _mm_storeu_ps(t.cast(), _mm_set1_ps(1.0));
        }
    }
    0
}

/// A piece of a curve: which it is, where it begins, how long it is, and all before it together.
struct Piece {
    number: i32,
    t: f32,
    long: f32,
    before: f32,
}

/// The first piece that `far` ends on.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn piece(
    cubic: &Cubic<THROUGH>,
    start: __m128,
    pieces: i32,
    step: f32,
    far: __m128,
) -> Option<Piece> {
    let axes = cubic.axes();
    let mut before = [
        _mm256_broadcastss_ps(start),
        _mm256_broadcastss_ps(_mm_permute_ps::<0x55>(start)),
        _mm256_broadcastss_ps(_mm_permute_ps::<0xAA>(start)),
    ];
    let (mut t, mut sum, mut number) = (0.0, 0.0, 0);
    // (All four numbers have to be reached. One that is none never is.)
    let most = {
        let high = _mm_max_ps(far, _mm_movehl_ps(far, far));
        let none = _mm_movemask_ps(_mm_cmp_ps::<_CMP_UNORD_Q>(far, far)) != 0;
        if none {
            f32::NAN
        } else {
            _mm_cvtss_f32(_mm_max_ss(high, _mm_movehdup_ps(high)))
        }
    };
    loop {
        let ends = steps(t, step);
        let ts = eight(ends);
        let mut way = [ts; 3];
        for i in 0..3 {
            let these = axes[i].at(ts);
            let (from, next) = behind(these, before[i]);
            before[i] = next;
            way[i] = _mm256_sub_ps(from, these);
        }
        let mut long = [0f32; 8];
        // SAFETY: eight numbers of ours.
        unsafe { _mm256_storeu_ps(long.as_mut_ptr(), roots(dots(way, way))) };
        for (long, end) in long.into_iter().zip(ends) {
            let so_far = sum + long;
            if most <= so_far {
                return Some(Piece {
                    number,
                    t,
                    long,
                    before: sum,
                });
            }
            (sum, t) = (so_far, end);
            number += 1;
            if number == pieces {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Four, Random, in_both_modes, ns_of, same, title};

    type Place = [f32; 4];
    type Length = unsafe extern "win64" fn(*const Curve, *mut Place, *const Place, *const Place);
    type Nearest = unsafe extern "win64" fn(
        *mut Place,
        *const Place,
        *const Place,
        *const Place,
        *const Place,
        i32,
        *const Place,
        *mut Place,
    );
    type Along =
        unsafe extern "win64" fn(*const Curve, *const Place, *mut Place, *mut Place) -> u32;

    type ByPoints =
        unsafe extern "win64" fn(*mut Place, *const Place, i32, i32, *const Place, *mut Place);

    struct Titles {
        by_points: ByPoints,
        length: Length,
        nearest: Nearest,
        along: Along,
    }

    fn titles() -> Option<Titles> {
        let base = title()?;
        // SAFETY: the title's functions, which have these arguments.
        unsafe {
            Some(Titles {
                by_points: std::mem::transmute::<usize, ByPoints>(base + 0x51B_CD80),
                length: std::mem::transmute::<usize, Length>(base + 0x51B_CB40),
                nearest: std::mem::transmute::<usize, Nearest>(base + 0x51B_D050),
                along: std::mem::transmute::<usize, Along>(base + 0x54A_27D0),
            })
        }
    }

    /// A curve as a road has them, or with an odd number in it, or all of odd ones.
    fn curve(random: &mut Random, kind: usize) -> Curve {
        let mut at = [(); 4].map(|()| random.between(-4000.0, 4000.0));
        let mut points = [(); 4].map(|()| {
            at = at.map(|v| v + random.between(-40.0, 40.0));
            at
        });
        match kind {
            1 => points[random.below(4)][random.below(4)] = random.odd(),
            2 => points = points.map(|p| p.map(|_| random.odd())),
            // All in one place.
            3 => points = [points[0]; 4],
            4 => points = points.map(|p| p.map(|v| v * 1e-21)),
            _ => {}
        }
        Curve {
            points,
            other: [0.0; 4],
            pieces: random.below(45) as i32 - 2,
        }
    }

    #[test]
    fn a_length_is_the_titles() {
        let Some(titles) = titles() else { return };
        in_both_modes(|| {
            let mut random = Random(1);
            for round in 0..200_000 {
                let curve = curve(&mut random, round % 8);
                let mut ends = [(); 2].map(|()| match round % 11 {
                    0 => [(); 4].map(|()| random.between(-0.5, 1.5)),
                    1 => [random.odd(); 4],
                    2 => [(); 4].map(|()| random.odd()),
                    _ => [random.between(0.0, 1.0); 4],
                });
                if round % 3 == 0 {
                    ends = [[0.0; 4], [1.0; 4]];
                }
                let ends = ends.map(Four);
                let (mut theirs, mut ours) = (Four([7.0; 4]), Four([9.0; 4]));
                // SAFETY: all of it is ours.
                unsafe {
                    (titles.length)(&curve, &mut theirs.0, &ends[0].0, &ends[1].0);
                    length(&curve, &mut ours.0, &ends[0].0, &ends[1].0);
                }
                assert!(
                    same(&theirs.0, &ours.0),
                    "{round}: {theirs:?} {ours:?} {}",
                    curve.pieces
                );
            }
        });
    }

    #[test]
    fn the_nearest_place_is_the_titles() {
        let Some(titles) = titles() else { return };
        in_both_modes(|| {
            let mut random = Random(2);
            for round in 0..200_000 {
                let curve = curve(&mut random, round % 8);
                let [p0, p1, p2, p3] = &curve.points;
                let mut place = p1.map(|v| v + random.between(-60.0, 60.0));
                match round % 13 {
                    0 => place[random.below(4)] = random.odd(),
                    1 => place = *p1,
                    2 => place = *p2,
                    _ => {}
                }
                let place = Four(place);
                let asked = round % 2 == 0;
                let run = |f: Nearest| {
                    let (mut out, mut at) = (Four([7.0; 4]), Four([8.0; 4]));
                    let nearest = if asked {
                        &raw mut at.0
                    } else {
                        std::ptr::null_mut()
                    };
                    // SAFETY: all of it is ours.
                    unsafe { f(&mut out.0, p0, p1, p2, p3, curve.pieces, &place.0, nearest) };
                    [out.0, at.0].concat()
                };
                let (theirs, ours) = (run(titles.nearest), run(nearest));
                assert!(
                    same(&theirs, &ours),
                    "{round}: {theirs:?} {ours:?} {}",
                    curve.pieces
                );
            }
        });
    }

    #[test]
    fn the_nearest_place_by_points_is_the_titles() {
        let Some(titles) = titles() else { return };
        in_both_modes(|| {
            let mut random = Random(12);
            for round in 0..200_000 {
                let curve = curve(&mut random, round % 8);
                let kind = [3, 4, 4, 3, 5][round % 5];
                let mut place = curve.points[random.below(4)];
                if round % 7 != 0 {
                    place = place.map(|v| v + random.between(-60.0, 60.0));
                }
                if round % 13 == 0 {
                    place[random.below(4)] = random.odd();
                }
                let place = Four(place);
                let asked = round % 2 == 0;
                let run = |f: ByPoints| {
                    let (mut out, mut at) = (Four([7.0; 4]), Four([8.0; 4]));
                    let nearest = if asked {
                        &raw mut at.0
                    } else {
                        std::ptr::null_mut()
                    };
                    let points = curve.points.as_ptr();
                    // SAFETY: all of it is ours.
                    unsafe { f(&mut out.0, points, kind, curve.pieces, &place.0, nearest) };
                    [out.0, at.0].concat()
                };
                let (theirs, ours) = (run(titles.by_points), run(nearest_by_points));
                assert!(
                    same(&theirs, &ours),
                    "{round}: {theirs:?} {ours:?} {}",
                    curve.pieces
                );
            }
        });
    }

    #[test]
    fn a_place_along_is_the_titles() {
        let Some(titles) = titles() else { return };
        in_both_modes(|| {
            let mut random = Random(3);
            for round in 0..200_000 {
                let curve = curve(&mut random, round % 8);
                let mut far = [random.between(-2.0, 90.0); 4];
                match round % 13 {
                    0 => far = [random.odd(); 4],
                    1 => far[random.below(4)] = random.odd(),
                    2 => far = far.map(|v| v + random.between(0.0, 3.0)),
                    _ => {}
                }
                let far = Four(far);
                let asked = round % 2 == 0;
                let run = |f: Along| {
                    let (mut out, mut t) = (Four([7.0; 4]), Four([8.0; 4]));
                    let at = if asked {
                        &raw mut t.0
                    } else {
                        std::ptr::null_mut()
                    };
                    // SAFETY: all of it is ours. (The answer is a byte.)
                    let found = unsafe { f(&curve, &far.0, &mut out.0, at) } as u8;
                    [out.0, t.0, [f32::from(found); 4]].concat()
                };
                let (theirs, ours) = (run(titles.along), run(along));
                assert!(
                    same(&theirs, &ours),
                    "{round}: {theirs:?} {ours:?} {}",
                    curve.pieces
                );
            }
        });
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_curves() {
        let Some(titles) = titles() else { return };
        static ALL: [Four; 2] = [Four([0.0; 4]), Four([1.0; 4])];
        let mut random = Random(4);
        for pieces in [4, 8, 10, 16, 20, 32] {
            let curves: Vec<_> = (0..256)
                .map(|_| Curve {
                    pieces,
                    ..curve(&mut random, 0)
                })
                .collect();
            let places: Vec<_> = curves
                .iter()
                .map(|c| Four(c.points[1].map(|v| v + random.between(-30.0, 30.0))))
                .collect();
            let fars: Vec<_> = curves
                .iter()
                .map(|_| Four([random.between(0.0, 40.0); 4]))
                .collect();
            let mut out = Four([0.0; 4]);
            let out = &raw mut out.0;
            let lengths = |f: Length| {
                move |curves: &[Curve]| {
                    // SAFETY (the three): all of it is ours.
                    curves
                        .iter()
                        .for_each(|c| unsafe { f(c, out, &ALL[0].0, &ALL[1].0) });
                }
            };
            let (a, b) = (lengths(titles.length), lengths(length));
            ns_of(
                &format!("length, {pieces} pieces"),
                256,
                || a(&curves),
                || b(&curves),
            );
            let nearests = |f: Nearest| {
                for (c, place) in curves.iter().zip(&places) {
                    let [p0, p1, p2, p3] = &c.points;
                    unsafe { f(out, p0, p1, p2, p3, pieces, &place.0, std::ptr::null_mut()) };
                }
            };
            let what = format!("nearest, {pieces} pieces");
            ns_of(
                &what,
                256,
                || nearests(titles.nearest),
                || nearests(nearest),
            );
            for kind in [3, 4] {
                let nearests = |f: ByPoints| {
                    for (c, place) in curves.iter().zip(&places) {
                        let points = c.points.as_ptr();
                        // SAFETY: all of it is ours.
                        unsafe { f(out, points, kind, pieces, &place.0, std::ptr::null_mut()) };
                    }
                };
                let what = format!("nearest by {kind} points, {pieces} pieces");
                ns_of(
                    &what,
                    256,
                    || nearests(titles.by_points),
                    || nearests(nearest_by_points),
                );
            }
            let alongs = |f: Along| {
                for (c, far) in curves.iter().zip(&fars) {
                    unsafe { f(c, &far.0, out, std::ptr::null_mut()) };
                }
            };
            ns_of(
                &format!("along, {pieces} pieces"),
                256,
                || alongs(titles.along),
                || alongs(along),
            );
        }
    }
}
