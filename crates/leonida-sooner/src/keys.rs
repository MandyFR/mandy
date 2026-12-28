//! Values that change with time, as the title keeps them packed (`title+0x4f3c8c0`): one for each
//! track, at a moment between two of its keys.
//!
//! A track's keys go by 64. Of each such part it says what the first is, and of eight keys at a
//! time in how many bits it has, for each, how much the step to the next one differs from the
//! step before. So a key is a sum of sums of what is packed.
//!
//! The title works out every step of the eight, for each eight, and adds them up. But only the
//! sum is asked for, and how often a difference is in it is known without the steps: here the
//! differences are added up as they are, and weighed once, at the end.
//!
//! It wants AVX2, FMA, BMI1 and BMI2 ([`crate::usable`]).

use std::arch::x86_64::*;

/// Bits before what the parts have.
const HEAD: u32 = 0x80;

/// What a track begins with.
#[repr(C)]
struct Track {
    /// Words from here to the next.
    long: u32,
    /// Bits that say where a part's keys begin, and bits of its first.
    begin_bits: u8,
    first_bits: u8,
    /// Rows of eight words at its end, which are the keys.
    rows: u16,
    scale: f32,
    low: f32,
}

/// The `bits` bits from bit `at` of `words` on.
///
/// # Safety
/// They are there, and as far as eight bytes from their first word go.
#[inline]
#[target_feature(enable = "bmi1,bmi2")]
unsafe fn bits_at(words: *const u32, at: u32, bits: u32) -> u32 {
    // SAFETY: by contract.
    let two = unsafe { words.add(at as usize >> 5).cast::<u64>().read_unaligned() };
    _bzhi_u32((two >> (at & 31)) as u32, bits)
}

#[inline]
#[target_feature(enable = "avx2")]
fn sum(v: __m256i) -> i32 {
    let v = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
    let v = _mm_add_epi32(v, _mm_shuffle_epi32::<0b1110>(v));
    _mm_cvtsi128_si32(_mm_add_epi32(v, _mm_shuffle_epi32::<1>(v)))
}

/// The values of `count` tracks at `part` of the way from the key `key` to the next. `names` has
/// where each goes: which of `places`, which say where in `out` four begin, and which of the four.
/// What goes to the four 16 before `leave_out` is not worked out.
///
/// # Safety
/// As the title calls its own.
#[expect(clippy::too_many_arguments)]
#[target_feature(enable = "avx2,fma,bmi1,bmi2")]
pub(crate) unsafe extern "win64" fn at_time(
    count: i32,
    mut track: *const u32,
    names: *const u16,
    key: u32,
    part: f32,
    out: *mut f32,
    places: *const u16,
    keys: i32,
    leave_out: i32,
) {
    let one = _mm256_set1_epi32(1);
    let zero = _mm256_setzero_si256();
    let (nth, eights) = (key >> 6, (key & 63) >> 3);
    let parts = (keys as u32).wrapping_add(63) >> 6;
    // How often each difference of the last eight is in the sum up to the key; of eights before it.
    let within = (key & 7) as i32;
    let lanes = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
    let often = _mm256_max_epi32(_mm256_sub_epi32(_mm256_set1_epi32(within), lanes), zero);
    let of_eight = _mm256_sub_epi32(_mm256_set1_epi32(8), lanes);
    // (In the step from the key to the next are those up to it.)
    let up_to = _mm256_cmpgt_epi32(_mm256_set1_epi32(within + 1), lanes);
    for n in 0..count as u32 as usize {
        // SAFETY (all): by contract.
        unsafe {
            let Track {
                long,
                begin_bits,
                first_bits,
                rows,
                scale,
                low,
            } = track.cast::<Track>().read();
            let name = usize::from(names.add(n).read());
            let place = places.add(name >> 2).read();
            if leave_out.wrapping_sub(16) as u32 != u32::from(place) {
                let (begin_bits, first_bits) = (u32::from(begin_bits), u32::from(first_bits));
                let at = HEAD + begin_bits * nth;
                let begin = bits_at(track, at, begin_bits);
                let first = bits_at(
                    track,
                    HEAD + begin_bits * parts + first_bits * nth,
                    first_bits,
                );
                let (mut value, mut step) = (first as i32, 0);
                let ends = bits_at(track, at + begin_bits, begin_bits);
                if ends != begin || nth == parts.wrapping_sub(1) {
                    let row = track
                        .add(long as usize)
                        .cast::<__m256i>()
                        .sub(usize::from(rows));
                    let mut from = begin;
                    let mut wide = HEAD + (begin_bits + first_bits) * parts + nth * 8 + begin;
                    // The differences so far, and what those were before each eight, added up.
                    let (mut all, mut before) = (zero, zero);
                    let mut eight = 0;
                    let last = loop {
                        // As many noughts as it has bits, and a one.
                        let two = track.add(wide as usize >> 5).cast::<u64>().read_unaligned();
                        let bits = _tzcnt_u32((two >> (wide & 31)) as u32);
                        wide += bits + 1;
                        let at = row.add(from as usize >> 5);
                        let low = _mm_cvtsi32_si128((from & 31) as i32);
                        let high = _mm_cvtsi32_si128(32 - (from & 31) as i32);
                        let unused = _mm_cvtsi32_si128(32 - bits as i32);
                        from += bits;
                        let packed = _mm256_or_si256(
                            _mm256_srl_epi32(_mm256_loadu_si256(at), low),
                            _mm256_sll_epi32(_mm256_loadu_si256(at.add(1)), high),
                        );
                        let ones = _mm256_srl_epi32(_mm256_set1_epi32(-1), unused);
                        let packed = _mm256_and_si256(packed, ones);
                        // (The lowest bit says whether it is below nought.)
                        let differs = _mm256_xor_si256(
                            _mm256_srli_epi32::<1>(packed),
                            _mm256_sub_epi32(zero, _mm256_and_si256(packed, one)),
                        );
                        if eight == eights {
                            break differs;
                        }
                        before = _mm256_add_epi32(before, all);
                        all = _mm256_add_epi32(all, differs);
                        eight += 1;
                    };
                    let sums = _mm256_add_epi32(
                        _mm256_add_epi32(
                            _mm256_slli_epi32::<3>(before),
                            _mm256_mullo_epi32(
                                all,
                                _mm256_add_epi32(of_eight, _mm256_set1_epi32(within)),
                            ),
                        ),
                        _mm256_mullo_epi32(last, often),
                    );
                    value = value.wrapping_add(sum(sums));
                    step = sum(_mm256_add_epi32(all, _mm256_and_si256(last, up_to)));
                }
                let (here, next) = (value as f32, value.wrapping_add(step) as f32);
                let between = part.mul_add(next - here, here);
                out.add(usize::from(place) + (name & 3))
                    .write(scale.mul_add(between, low));
            }
            track = track.add(long as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Four, Random, in_both_modes, ns_of, same, title};

    type AtTime = unsafe extern "win64" fn(
        i32,
        *const u32,
        *const u16,
        u32,
        f32,
        *mut f32,
        *const u16,
        i32,
        i32,
    );

    fn title_at_time() -> Option<AtTime> {
        let base = title()?;
        // SAFETY: the title's function, which has these arguments.
        Some(unsafe { std::mem::transmute::<usize, AtTime>(base + 0x4F3_C8C0) })
    }

    /// Puts the lowest `bits` of `value` at bit `at`.
    fn put(words: &mut [u32], at: usize, bits: usize, value: u32) {
        for bit in 0..bits {
            words[(at + bit) >> 5] |= (value >> bit & 1) << ((at + bit) & 31);
        }
    }

    /// Adds a track of `keys` keys, whose differences have up to `most` bits.
    fn track(random: &mut Random, words: &mut Vec<u32>, keys: usize, most: usize) {
        let parts = keys.div_ceil(64);
        let first_bits = random.below(33);
        let mut widths = Vec::new();
        let mut begins = vec![0];
        for _ in 0..parts {
            // (A part of which nothing differs is one the title passes by.)
            let most = if random.below(6) == 0 { 0 } else { most };
            widths.push([(); 8].map(|()| random.below(most + 1)));
            begins.push(begins.last().unwrap() + widths.last().unwrap().iter().sum::<usize>());
        }
        let all = begins[parts];
        let begin_bits = 32 - (all as u32).leading_zeros() as usize + random.below(3);
        let head = 128 + parts * (begin_bits + first_bits + 8) + all;
        let rows = all / 32 + 2;
        let mut one = vec![0u32; head / 32 + 3];
        for part in 0..parts {
            put(
                &mut one,
                128 + part * begin_bits,
                begin_bits,
                begins[part] as u32,
            );
            let at = 128 + parts * begin_bits + part * first_bits;
            put(&mut one, at, first_bits, random.next() as u32);
            let mut at = 128 + parts * (begin_bits + first_bits) + part * 8 + begins[part];
            for width in widths[part] {
                at += width;
                put(&mut one, at, 1, 1);
                at += 1;
            }
        }
        one.extend((0..rows * 8).map(|_| random.next() as u32));
        one[0] = one.len() as u32;
        one[1] = (begin_bits | first_bits << 8 | rows << 16) as u32;
        one[2] = random.between(-0.01, 0.01).to_bits();
        one[3] = random.between(-3.0, 3.0).to_bits();
        words.extend(one);
    }

    struct Tracks {
        count: usize,
        keys: usize,
        words: Vec<u32>,
        names: Vec<u16>,
        places: Vec<u16>,
    }

    impl Tracks {
        fn new(random: &mut Random, count: usize, keys: usize, most: usize) -> Self {
            let mut words = Vec::new();
            (0..count).for_each(|_| track(random, &mut words, keys, most));
            // (What the title reads ahead is of nobody.)
            words.extend([0; 16]);
            let names = (0..count).map(|_| random.below(count * 4) as u16).collect();
            let places = (0..count).map(|_| random.below(count) as u16 * 4).collect();
            Self {
                count,
                keys,
                words,
                names,
                places,
            }
        }

        fn at(&self, f: AtTime, key: u32, part: f32, out: &mut [Four], leave_out: i32) {
            let (words, names, places) = (
                self.words.as_ptr(),
                self.names.as_ptr(),
                self.places.as_ptr(),
            );
            let (count, keys) = (self.count as i32, self.keys as i32);
            let out = out.as_mut_ptr().cast();
            // SAFETY: all of it is ours.
            unsafe { f(count, words, names, key, part, out, places, keys, leave_out) };
        }
    }

    #[test]
    fn values_are_the_titles_at_any_time() {
        let Some(title_at_time) = title_at_time() else {
            return;
        };
        in_both_modes(|| {
            let mut random = Random(14);
            for round in 0..4_000 {
                let keys = 1 + random.below(400);
                let count = random.below(12);
                let tracks = Tracks::new(&mut random, count, keys, [4, 12, 25, 31][round % 4]);
                for _ in 0..8 {
                    let key = random.below(keys) as u32;
                    let part = if random.below(20) == 0 {
                        random.odd()
                    } else {
                        random.between(0.0, 1.0)
                    };
                    let leave_out = random.below(24) as i32 * 4;
                    let (mut theirs, mut ours) = ([Four([7.0; 4]); 12], [Four([7.0; 4]); 12]);
                    tracks.at(title_at_time, key, part, &mut theirs, leave_out);
                    tracks.at(at_time, key, part, &mut ours, leave_out);
                    assert!(
                        same(&theirs.map(|v| v.0).concat(), &ours.map(|v| v.0).concat()),
                        "{round}, key {key} of {keys}:\n{:?}\n{:?}",
                        theirs.map(|v| v.0),
                        ours.map(|v| v.0)
                    );
                }
            }
        });
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_keys() {
        let Some(title_at_time) = title_at_time() else {
            return;
        };
        let mut random = Random(15);
        for (count, keys, sets) in [(8, 60, 16), (60, 60, 16), (60, 300, 16), (60, 300, 200)] {
            let sets: Vec<_> = (0..sets)
                .map(|_| Tracks::new(&mut random, count, keys, 9))
                .collect();
            let times: Vec<_> = (0..400)
                .map(|n| {
                    (
                        n % sets.len(),
                        random.below(keys) as u32,
                        random.between(0.0, 1.0),
                    )
                })
                .collect();
            let out = std::cell::RefCell::new([Four([0.0; 4]); 64]);
            let run = |f: AtTime| {
                let mut out = out.borrow_mut();
                times
                    .iter()
                    .for_each(|&(n, key, part)| sets[n].at(f, key, part, &mut *out, 0));
            };
            let what = format!("{count} tracks of {keys} keys, {} sets", sets.len());
            ns_of(&what, times.len(), || run(title_at_time), || run(at_time));
        }
    }
}
