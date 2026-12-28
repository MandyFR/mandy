//! How many others each of the title's jobs waits for.
//!
//! There can be 4,352 jobs. A row of bits for each says which others wait for it, and how many a
//! job still waits for is a number of seven bits, of which each bit lies in a row of its own:
//! one step adds to, or takes from, as many jobs as a register has bits. When a job is done, one
//! is taken from all that waited for it ([`done`]).
//!
//! The title does it by 16 bytes, and takes one away by adding what a number of all ones is; here
//! it is 32, and what is borrowed goes from bit to bit.
//!
//! It wants AVX2 ([`crate::usable`]). (Origin of the idea: native/NOTICE.md.)

use std::arch::x86_64::*;

/// Bytes in a row.
const ROW: usize = 0x220;
/// The bits of the numbers, lowest first, and behind them who still waits at all.
const BITS: usize = 7;
const NUMBERS: usize = 0x310;
/// That who waits has changed.
const CHANGED: usize = 0x1850;
/// Where the rows of who waits for whom are.
const WAITING: usize = 0x1AA0;

/// Takes one from the number of every job that waited for `job` (`title+0x4e53ad0`).
///
/// # Safety
/// As the title calls its own: `jobs` is its block, which nobody else has meanwhile.
#[target_feature(enable = "avx2")]
pub(crate) unsafe extern "win64" fn done(jobs: *mut u8, job: i16) {
    // SAFETY: by contract; the title's own places. (A number below nought would be a row far
    // past the last, as it is for the title.)
    unsafe {
        let row = jobs.add(WAITING).cast::<*const u8>().read();
        let row = row.wrapping_add(job as u32 as usize * ROW);
        for at in (0..ROW).step_by(32) {
            let mut take = _mm256_loadu_si256(row.add(at).cast());
            let mut any = _mm256_setzero_si256();
            for bit in 0..BITS {
                let bits = jobs.add(NUMBERS + bit * ROW + at).cast::<__m256i>();
                let had = _mm256_loadu_si256(bits);
                let has = _mm256_xor_si256(had, take);
                take = _mm256_andnot_si256(had, take);
                any = _mm256_or_si256(any, has);
                _mm256_storeu_si256(bits, has);
            }
            _mm256_storeu_si256(jobs.add(NUMBERS + BITS * ROW + at).cast(), any);
        }
        jobs.add(CHANGED).write(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Random, ns_of, title};

    type Done = unsafe extern "win64" fn(*mut u8, i16);

    fn title_done() -> Option<Done> {
        let base = title()?;
        // SAFETY: the title's function, which has these arguments.
        Some(unsafe { std::mem::transmute::<usize, Done>(base + 0x4E5_3AD0) })
    }

    #[repr(C, align(16))]
    #[derive(Clone, PartialEq)]
    struct Block([u8; 0x1B00]);

    /// Rows for `jobs` jobs, of whose bits one in 2^`few` is set, at a multiple of 16.
    fn rows(random: &mut Random, jobs: usize, few: u32) -> Vec<u128> {
        let word = |random: &mut Random| (0..few).fold(u64::MAX, |all, _| all & random.next());
        (0..jobs * ROW / 16)
            .map(|_| u128::from(word(random)) << 64 | u128::from(word(random)))
            .collect()
    }

    fn block(random: &mut Random, rows: &[u128]) -> Box<Block> {
        let mut block = Box::new(Block([0; 0x1B00]));
        block.0.fill_with(|| random.next() as u8);
        block.0[WAITING..WAITING + 8].copy_from_slice(&(rows.as_ptr() as usize).to_le_bytes());
        block
    }

    #[test]
    fn jobs_wait_for_as_many_as_the_titles() {
        let Some(title_done) = title_done() else {
            return;
        };
        let mut random = Random(8);
        for few in 0..8 {
            let rows = rows(&mut random, 20, few);
            for _ in 0..200 {
                let mut theirs = block(&mut random, &rows);
                let mut ours = theirs.clone();
                for _ in 0..4 {
                    let job = random.below(20) as i16;
                    // SAFETY (both): all of it is ours.
                    unsafe {
                        title_done(theirs.0.as_mut_ptr(), job);
                        done(ours.0.as_mut_ptr(), job);
                    }
                    assert!(theirs == ours, "one of {few}, job {job}");
                }
            }
        }
    }

    #[test]
    #[ignore = "a measurement"]
    fn ns_of_waits() {
        let Some(title_done) = title_done() else {
            return;
        };
        let mut random = Random(9);
        // Few enough that they stay at hand, and more than do.
        for jobs in [16, 4000] {
            let rows = rows(&mut random, jobs, 6);
            let block = std::cell::RefCell::new(block(&mut random, &rows));
            let which: Vec<_> = (0..1024).map(|_| random.below(jobs) as i16).collect();
            let run = |f: Done| {
                let mut block = block.borrow_mut();
                // SAFETY: all of it is ours.
                which
                    .iter()
                    .for_each(|&job| unsafe { f(block.0.as_mut_ptr(), job) });
            };
            let what = format!("a job done, of {jobs}");
            ns_of(&what, which.len(), || run(title_done), || run(done));
        }
    }
}
