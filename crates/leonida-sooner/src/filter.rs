//! A filter of the sound mixer's (`title+0x4dcd7d0`): 256 samples a call, four at a time, each of
//! which needs the two that came in and the two that went out before it.
//!
//! So four samples need the four before them, and the title's loop waits for itself. It keeps both
//! halves of a sum in one register of eight, and moves values from one half to the other twice in
//! each turn, at three cycles a move. Here the halves are two registers, and the table it begins
//! with is turned from rows to columns with eight shuffles. The operations on the samples and their
//! order are the title's, for another order rounds differently.
//!
//! The mixer has a worker of its own, which no frame waits for: this leaves the processor to others
//! sooner, and makes no frame shorter by itself.
//!
//! It wants AVX2 and FMA ([`crate::usable`]).

use std::arch::x86_64::*;

/// What a call is given.
const SAMPLES: usize = 256;

/// Filters the `samples`: `in0` to `in2` is what it takes of the last three that came in, `out1` and
/// `out2` what it takes back of the last two that went out. `last` are those: two out, two in.
///
/// Four samples that go out are a sum of eight products: the four that came in, the two in and the
/// two out before them, each times a column of a table.
///
/// # Safety
/// As the title calls its own: `samples` are 256 and `last` four, on 16 bytes each, and nobody else
/// has them now.
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe extern "win64" fn filtered(
    samples: *mut f32,
    in0: f32,
    in1: f32,
    in2: f32,
    out1: f32,
    out2: f32,
    last: *mut f32,
) {
    // (The sign is turned, not the number taken from nought, which differs for nought.)
    let (out1, out2) = (-out1, -out2);
    let (by1, by2) = (_mm256_set1_ps(out1), _mm256_set1_ps(out2));
    // A row a sample. Each begins with what a sample takes itself, and puts the rows of the two
    // before it in place of those samples.
    let row0 = _mm256_setr_ps(0.0, 0.0, 0.0, in0, in1, in2, out1, out2);
    let own = _mm256_setr_ps(0.0, 0.0, in0, in1, in2, 0.0, out2, 0.0);
    let row1 = _mm256_fmadd_ps(row0, by1, own);
    let own = _mm256_setr_ps(0.0, in0, in1, in2, 0.0, 0.0, 0.0, 0.0);
    let row2 = _mm256_fmadd_ps(row0, by2, _mm256_fmadd_ps(row1, by1, own));
    let own = _mm256_setr_ps(in0, in1, in2, 0.0, 0.0, 0.0, 0.0, 0.0);
    let row3 = _mm256_fmadd_ps(row1, by2, _mm256_fmadd_ps(row2, by1, own));
    // Rows to columns: the first four in the lower halves, the others in the upper ones.
    let pd = |v| _mm256_castps_pd(v);
    let low01 = pd(_mm256_unpacklo_ps(row0, row1));
    let high01 = pd(_mm256_unpackhi_ps(row0, row1));
    let low23 = pd(_mm256_unpacklo_ps(row2, row3));
    let high23 = pd(_mm256_unpackhi_ps(row2, row3));
    let halves = |v| {
        let v = _mm256_castpd_ps(v);
        (_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v))
    };
    let (new3, old_in1) = halves(_mm256_unpacklo_pd(low01, low23));
    let (new2, old_in2) = halves(_mm256_unpackhi_pd(low01, low23));
    let (new1, old_out1) = halves(_mm256_unpacklo_pd(high01, high23));
    let (new0, old_out2) = halves(_mm256_unpackhi_pd(high01, high23));
    // SAFETY (all): by contract.
    unsafe {
        let v = _mm_load_ps(last);
        let mut y1 = _mm_shuffle_ps::<0x00>(v, v);
        let mut y2 = _mm_shuffle_ps::<0x55>(v, v);
        let mut x1 = _mm_shuffle_ps::<0xAA>(v, v);
        let mut x2 = _mm_shuffle_ps::<0xFF>(v, v);
        for four in 0..SAMPLES / 4 {
            let at = samples.add(four * 4);
            let one = _mm_fmadd_ps(old_out1, y1, _mm_mul_ps(x1, old_in1));
            let two = _mm_fmadd_ps(old_out2, y2, _mm_mul_ps(x2, old_in2));
            let x = _mm_load_ps(at);
            x1 = _mm_shuffle_ps::<0xFF>(x, x);
            x2 = _mm_shuffle_ps::<0xAA>(x, x);
            let one = _mm_fmadd_ps(x1, new3, one);
            let one = _mm_fmadd_ps(new1, _mm_shuffle_ps::<0x55>(x, x), one);
            let two = _mm_fmadd_ps(x2, new2, two);
            let two = _mm_fmadd_ps(new0, _mm_shuffle_ps::<0x00>(x, x), two);
            let y = _mm_add_ps(two, one);
            _mm_store_ps(at, y);
            y1 = _mm_shuffle_ps::<0xFF>(y, y);
            y2 = _mm_shuffle_ps::<0xAA>(y, y);
        }
        let (out, came) = (_mm_unpacklo_ps(y1, y2), _mm_unpacklo_ps(x1, x2));
        _mm_store_ps(last, _mm_movelh_ps(out, came));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Random, in_both_modes, ns_of, same, title};

    type Filter = unsafe extern "win64" fn(*mut f32, f32, f32, f32, f32, f32, *mut f32);

    fn title_filter() -> Option<Filter> {
        let base = title()?;
        // SAFETY: the title's function, which has these arguments and calls nothing.
        Some(unsafe { std::mem::transmute::<usize, Filter>(base + 0x4DC_D7D0) })
    }

    #[repr(C, align(32))]
    #[derive(Clone)]
    struct Block {
        samples: [f32; SAMPLES],
        last: [f32; 4],
    }

    impl Block {
        fn new(random: &mut Random) -> Self {
            Self {
                samples: [(); SAMPLES].map(|()| random.between(-1.0, 1.0)),
                last: [(); 4].map(|()| random.between(-1.0, 1.0)),
            }
        }

        fn run(&mut self, filter: Filter, by: [f32; 5]) {
            let (samples, last) = (self.samples.as_mut_ptr(), self.last.as_mut_ptr());
            // SAFETY: as many as the filter takes, on 32 bytes.
            unsafe { filter(samples, by[0], by[1], by[2], by[3], by[4], last) }
        }

        fn is(&self, other: &Self) -> bool {
            same(&self.samples, &other.samples) && same(&self.last, &other.last)
        }
    }

    /// A low-pass, a high-pass, or anything that does not grow without end (a sum that does hides
    /// what went into it).
    fn numbers(random: &mut Random) -> [f32; 5] {
        let turn = std::f32::consts::PI * 10f32.powf(random.between(-3.0, -0.1));
        let (sin, cos) = turn.sin_cos();
        let a = sin / random.between(0.6, 8.6);
        let side = match random.below(5) {
            0 | 1 => 1.0 - cos,
            2 | 3 => -1.0 - cos,
            _ => return [3.0, 3.0, 3.0, 0.5, 0.5].map(|most| random.between(-most, most)),
        };
        let (half, back) = (side.abs() / 2.0, -2.0 * cos);
        [half, side, half, back, 1.0 - a].map(|x| x / (1.0 + a))
    }

    /// The filter written down plainly: the same operations, one number at a time.
    fn plainly(block: &mut Block, [in0, in1, in2, out1, out2]: [f32; 5]) {
        let (o1, o2) = (-out1, -out2);
        let rows = |row: &[f32; 8], by: f32, to: [f32; 8]| -> [f32; 8] {
            std::array::from_fn(|n| row[n].mul_add(by, to[n]))
        };
        let row0 = [0.0, 0.0, 0.0, in0, in1, in2, o1, o2];
        let row1 = rows(&row0, o1, [0.0, 0.0, in0, in1, in2, 0.0, o2, 0.0]);
        let row2 = rows(&row1, o1, [0.0, in0, in1, in2, 0.0, 0.0, 0.0, 0.0]);
        let row2 = rows(&row0, o2, row2);
        let row3 = rows(&row2, o1, [in0, in1, in2, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let row3 = rows(&row1, o2, row3);
        let [mut y1, mut y2, mut x1, mut x2] = block.last;
        for four in block.samples.chunks_exact_mut(4) {
            let x = [four[0], four[1], four[2], four[3]];
            for (out, row) in four.iter_mut().zip([&row0, &row1, &row2, &row3]) {
                let one = x[3].mul_add(row[0], row[6].mul_add(y1, x1 * row[4]));
                let two = x[2].mul_add(row[1], row[7].mul_add(y2, x2 * row[5]));
                *out = x[0].mul_add(row[3], two) + x[1].mul_add(row[2], one);
            }
            (y1, y2, x1, x2) = (four[3], four[2], x[3], x[2]);
        }
        block.last = [y1, y2, x1, x2];
    }

    #[test]
    fn the_filter_is_the_one_written_down_plainly() {
        if !crate::usable() {
            return;
        }
        let mut random = Random(13);
        for _ in 0..400 {
            let (mut ours, by) = (Block::new(&mut random), numbers(&mut random));
            let mut plain = ours.clone();
            ours.run(filtered, by);
            plainly(&mut plain, by);
            assert!(ours.is(&plain), "{by:?}");
            assert_ne!(ours.samples[SAMPLES - 1], 0.0);
        }
    }

    #[test]
    fn the_titles_filter_makes_the_same() {
        let Some(title_filter) = title_filter() else {
            return;
        };
        let (mut seen, mut whole) = (0, 0);
        in_both_modes(|| {
            let mut random = Random(14);
            for round in 0..20_000 {
                let (mut theirs, mut by) = (Block::new(&mut random), numbers(&mut random));
                let spoiled = round % 3 == 2;
                for _ in 0..if spoiled { 1 + random.below(6) } else { 0 } {
                    let odd = random.odd();
                    match random.below(3) {
                        0 => by[random.below(5)] = odd,
                        1 => theirs.last[random.below(4)] = odd,
                        _ => theirs.samples[random.below(SAMPLES)] = odd,
                    }
                }
                let (mut ours, mut other) = (theirs.clone(), theirs.clone());
                theirs.run(title_filter, by);
                ours.run(filtered, by);
                assert!(theirs.is(&ours), "{round}: {by:?}");
                // (The comparison has to see one bit. Behind a number that is none it cannot.)
                if !spoiled {
                    let at = random.below(SAMPLES);
                    other.samples[at] = f32::from_bits(other.samples[at].to_bits() ^ 1 << 22);
                    other.run(filtered, by);
                    (seen, whole) = (seen + u32::from(!theirs.is(&other)), whole + 1);
                }
            }
        });
        assert!(seen * 100 > whole * 95, "{seen} of {whole}");
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_filter() {
        let Some(title_filter) = title_filter() else {
            return;
        };
        in_both_modes(|| {
            let from = Block::new(&mut Random(15));
            let by = [0.02, 0.04, 0.02, -1.56, 0.64];
            let run = |f: Filter| {
                let mut block = from.clone();
                for _ in 0..256 {
                    block.samples = from.samples;
                    block.run(f, by);
                }
                std::hint::black_box(&block);
            };
            ns_of("a block", 256, || run(title_filter), || run(filtered));
        });
    }
}
