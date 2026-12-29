//! Which of many balls a place is in (`title+0x54c03e0`): their numbers one after the other, and
//! how far each one's middle is, squared.
//!
//! The title asks eight at once and packs those that hold the place together, whether there are
//! any or not. So does this, without what it puts behind them for nobody.
//!
//! It wants AVX2, FMA and POPCNT ([`crate::usable`]).

use std::arch::x86_64::*;

/// As the title has them: an array for each axis.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Balls {
    count: i32,
    middle: [*const f32; 3],
    /// How large each is, squared.
    size: *const f32,
}

#[repr(align(32))]
struct Places([[u32; 8]; 256]);

/// For each eight bits the places of those that are set, in order.
static SET: Places = {
    let mut rows = [[0; 8]; 256];
    let mut bits = 0;
    while bits < 256 {
        let (mut left, mut n) = (bits, 0);
        while left != 0 {
            rows[bits][n] = left.trailing_zeros();
            left &= left - 1;
            n += 1;
        }
        bits += 1;
    }
    Places(rows)
};

/// Of the balls in the eights from `first` to `end` those that hold `place`: their numbers at
/// `numbers` and how far they are at `far`, from the `have`th on. How many there are then.
///
/// # Safety
/// As the title calls its own: at both there is room for eight more than there are.
#[target_feature(enable = "avx2,fma,popcnt")]
pub(crate) unsafe extern "win64" fn holding(
    numbers: *mut u32,
    far: *mut f32,
    mut have: u32,
    balls: *const Balls,
    first: u32,
    end: u32,
    place: *const f32,
) -> u32 {
    if first >= end {
        return have;
    }
    // SAFETY (all): by contract.
    unsafe {
        let Balls {
            count,
            middle: [xs, ys, zs],
            size,
        } = balls.read();
        let x = _mm256_broadcast_ss(&*place);
        let y = _mm256_broadcast_ss(&*place.add(1));
        let z = _mm256_broadcast_ss(&*place.add(2));
        let count = _mm256_set1_epi32(count);
        let lanes = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let mut names = _mm256_or_si256(_mm256_set1_epi32(first.wrapping_mul(8) as i32), lanes);
        let (mut at, end) = (first as usize * 8, end as usize * 8);
        while at < end {
            let x = _mm256_sub_ps(_mm256_loadu_ps(xs.add(at)), x);
            let y = _mm256_sub_ps(_mm256_loadu_ps(ys.add(at)), y);
            let z = _mm256_sub_ps(_mm256_loadu_ps(zs.add(at)), z);
            let away = _mm256_fmadd_ps(z, z, _mm256_fmadd_ps(y, y, _mm256_mul_ps(x, x)));
            let inside = _mm256_cmp_ps::<_CMP_LE_OS>(away, _mm256_loadu_ps(size.add(at)));
            let real = _mm256_castsi256_ps(_mm256_cmpgt_epi32(count, names));
            let which = _mm256_movemask_ps(_mm256_and_ps(inside, real)) as u32;
            // (What is past those that hold the place is written over or nobody's.)
            let order = _mm256_loadu_si256(SET.0[which as usize & 255].as_ptr().cast());
            let to = have as usize;
            _mm256_storeu_si256(
                numbers.add(to).cast(),
                _mm256_permutevar8x32_epi32(names, order),
            );
            _mm256_storeu_ps(far.add(to), _mm256_permutevar8x32_ps(away, order));
            have = have.wrapping_add(which.count_ones());
            names = _mm256_add_epi32(names, _mm256_set1_epi32(8));
            at += 8;
        }
    }
    have
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Random, in_both_modes, ns_of, same, title};

    type Holding = unsafe extern "win64" fn(
        *mut u32,
        *mut f32,
        u32,
        *const Balls,
        u32,
        u32,
        *const f32,
    ) -> u32;

    fn title_holding() -> Option<Holding> {
        let base = title()?;
        // SAFETY: the title's function, which has these arguments.
        Some(unsafe { std::mem::transmute::<usize, Holding>(base + 0x54C_03E0) })
    }

    #[repr(C, align(32))]
    #[derive(Clone, Copy)]
    struct Eight([f32; 8]);

    /// `eights` times eight balls of a size that makes about `part` of them hold a place.
    struct Many([Vec<Eight>; 4]);

    impl Many {
        fn new(random: &mut Random, eights: usize, part: f32, odd: bool) -> Self {
            let size = 100.0 * (part * 6.0 / std::f32::consts::PI).cbrt() / 2.0;
            let mut some = |low, high| {
                let mut one = |_| match random.below(40) {
                    0 if odd => random.odd(),
                    _ => random.between(low, high),
                };
                (0..eights)
                    .map(|_| Eight([0; 8].map(&mut one)))
                    .collect::<Vec<_>>()
            };
            let middles = [(); 3].map(|()| some(0.0, 100.0));
            let sizes = some(0.0, 2.0 * size * size);
            let [x, y, z] = middles;
            Self([x, y, z, sizes])
        }

        fn balls(&self, count: i32) -> Balls {
            let [x, y, z, size] = self.0.each_ref().map(|v| v.as_ptr().cast());
            Balls {
                count,
                middle: [x, y, z],
                size,
            }
        }
    }

    #[test]
    fn the_titles_balls_hold_a_place() {
        let Some(title_holding) = title_holding() else {
            return;
        };
        in_both_modes(|| {
            let mut random = Random(10);
            for round in 0..20_000 {
                let eights = 1 + random.below(12);
                let part = [0.0, 0.02, 0.3, 1.0][round % 4];
                let some = Many::new(&mut random, eights, part, round % 5 == 0);
                let balls = some.balls(random.below(eights * 8 + 8) as i32 - 3);
                let first = random.below(eights + 1) as u32;
                let end = random.below(eights + 1) as u32;
                let have = random.below(5) as u32;
                let place = [(); 3].map(|()| random.between(0.0, 100.0));
                let run = |f: Holding| {
                    let (mut names, mut far) = ([7u32; 128], [7f32; 128]);
                    let (a, b) = (names.as_mut_ptr(), far.as_mut_ptr());
                    // SAFETY: all of it is ours.
                    let have = unsafe { f(a, b, have, &balls, first, end, place.as_ptr()) };
                    (have, names, far)
                };
                let (theirs, ours) = (run(title_holding), run(holding));
                assert_eq!(theirs.0, ours.0, "{round}");
                // (What is behind them is nobody's.)
                let have = theirs.0 as usize;
                assert_eq!(theirs.1[..have], ours.1[..have], "{round}");
                assert!(same(&theirs.2[..have], &ours.2[..have]), "{round}");
            }
        });
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_balls() {
        let Some(title_holding) = title_holding() else {
            return;
        };
        let mut random = Random(11);
        for eights in [1, 2, 4, 16, 64] {
            for part in [0.0, 0.01, 0.1, 0.5] {
                let some = Many::new(&mut random, eights, part, false);
                let balls = some.balls(eights as i32 * 8);
                let places: Vec<_> = (0..512)
                    .map(|_| [(); 3].map(|()| random.between(0.0, 100.0)))
                    .collect();
                let (mut names, mut far) = (vec![0u32; 1024], vec![0f32; 1024]);
                let (names, far) = (names.as_mut_ptr(), far.as_mut_ptr());
                let run = |f: Holding| {
                    for place in &places {
                        // SAFETY: all of it is ours.
                        unsafe { f(names, far, 0, &balls, 0, eights as u32, place.as_ptr()) };
                    }
                };
                let what = format!("{eights} eights, {part} of them");
                ns_of(&what, places.len(), || run(title_holding), || run(holding));
            }
        }
    }
}
