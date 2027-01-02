//! The pages a list of commands has of the frame's memory are given back in fewer steps.
//!
//! A context has room for 2,248 of them, nearly all of it empty. At the end of a list the thread that records goes over the whole room a word at a time.
//! Ours looks at sixteen words at once and goes into those that hold something, in the same order and with the engine's own function for each page.
//!
//! `LEONIDA_NATIVE_HELD_PAGES=0`, or a processor without AVX2: the engine's own. (origin: NOTICE.md)
use std::arch::x86_64::{__m256i, _mm256_loadu_si256, _mm256_or_si256, _mm256_testz_si256};
use std::sync::atomic::{AtomicUsize, Ordering::*};

use super::image;

const SWITCH: &str = "LEONIDA_NATIVE_HELD_PAGES";

/// The function, how long it is and the blake3 of all of it; what it calls first, and for each page.
const AT: usize = 0x4DA_9EC0;
const LONG: usize = 129;
const IS: &str = "c33ede82c98a33d58b76bac2e10b0b4723ccc402202578db4e159015e235ac71";
const FIRST: usize = 0x4E8_AA10;
const GIVES_BACK: usize = 0x4DA_9F50;
/// Where a context has them.
const ROOM: std::ops::Range<usize> = 0xDB40..0x1_2180;
/// Looked at together, in bytes.
const TOGETHER: usize = 128;

static BASE: AtomicUsize = AtomicUsize::new(0);

/// # Safety
/// A processor with AVX2, and a context of the engine's.
#[target_feature(enable = "avx2")]
unsafe extern "system" fn gives_back(context: usize) {
    let base = BASE.load(Relaxed);
    // SAFETY: the engine's functions with what they take, and words of its context.
    unsafe {
        let first: extern "system" fn(usize) = std::mem::transmute(base + FIRST);
        let give_back: extern "system" fn(usize, usize) = std::mem::transmute(base + GIVES_BACK);
        first(context);
        for some in ROOM.step_by(TOGETHER) {
            let long = TOGETHER.min(ROOM.end - some);
            let of = |at: usize| _mm256_loadu_si256((context + some + at) as *const __m256i);
            let any = (64..long).step_by(32).fold(_mm256_or_si256(of(0), of(32)), |any, at| _mm256_or_si256(any, of(at)));
            if _mm256_testz_si256(any, any) != 0 {
                continue;
            }
            for at in (some..some + long).step_by(8) {
                let page = (context + at) as *mut usize;
                if page.read() != 0 {
                    give_back(context, page.read());
                    page.write(0);
                }
            }
        }
    }
}

/// # Safety
/// As [`super::install`], on a processor with AVX2.
unsafe fn place(base: usize) -> Result<(), String> {
    let mut code = [0; LONG];
    if !image::read(base + AT, &mut code) || blake3::hash(&code).to_hex().as_str() != IS {
        return Err(format!("other code at +{AT:#x}"));
    }
    BASE.store(base, Relaxed);
    // SAFETY: by contract; all of the function was compared, and ours does what it does.
    unsafe { leonida_native_loader::replace(base + AT, &code[..6], gives_back as *const () as usize) }.map_err(|e| e.to_string())
}

/// # Safety
/// As [`super::install`].
pub(super) unsafe fn install(base: usize) {
    if crate::title::BUILD != image::BUILD || !is_x86_feature_detected!("avx2") {
        return;
    }
    if !super::enabled(SWITCH) {
        return tracing::info!("the engine: a list's pages are looked for one by one ({SWITCH})");
    }
    // SAFETY: by contract.
    match unsafe { place(base) } {
        Ok(()) => tracing::info!("the engine: a list's pages are looked for sixteen at a time ({SWITCH})"),
        Err(why) => tracing::warn!("the engine: a list's pages are looked for one by one: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::mapped;
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static HEARD: RefCell<Vec<(usize, usize)>> = const { RefCell::new(Vec::new()) };
    }
    extern "system" fn begins(context: usize) {
        HEARD.with_borrow_mut(|heard| heard.push((context, 0)));
    }
    extern "system" fn page(context: usize, page: usize) {
        HEARD.with_borrow_mut(|heard| heard.push((context, page)));
    }

    /// The program with functions of the test's in place of the two it calls.
    fn program(file: &[u8]) -> usize {
        let base = mapped::laid_out(file);
        for (at, to) in [(FIRST, begins as *const () as usize), (GIVES_BACK, page as *const () as usize)] {
            // jmp [rip], and to where
            let code = [&[0xFF, 0x25, 0, 0, 0, 0][..], &to.to_le_bytes()].concat();
            // SAFETY: a program laid out for the test, of which nothing runs.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), (base + at) as *mut u8, code.len()) };
        }
        base
    }

    /// Needs the game's program. (In a process of its own: other tests' memory lies so close behind theirs that there is no room for the page between.)
    #[test]
    fn the_same_pages_are_given_back_in_the_same_order() {
        if !mapped::alone() {
            return;
        }
        let Some(file) = mapped::program().filter(|_| is_x86_feature_detected!("avx2")) else { return };
        let (engines, ours) = (program(&file), program(&file));
        let last = (ours + AT + LONG - 1) as *mut u8;
        // SAFETY (all): a program laid out for the test, of which nothing runs.
        unsafe { *last ^= 1 };
        assert!(unsafe { place(ours) }.is_err());
        unsafe { *last ^= 1 };
        unsafe { place(ours) }.unwrap();
        let words = ROOM.len() / 8;
        let mut context = vec![0u64; ROOM.end / 8 + 4];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut chance = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for turn in 0..400 {
            context.fill(0);
            // What lies on both sides is nobody's page.
            (context[ROOM.start / 8 - 1], context[ROOM.end / 8]) = (7, 7);
            let some = match turn {
                0 => Vec::new(),
                1 => (0..words).collect(),
                2 => vec![0, 15, 16, words - 9, words - 8, words - 1],
                _ => (0..chance() % 40).map(|_| chance() % words).collect::<Vec<_>>(),
            };
            some.iter().for_each(|&word| context[ROOM.start / 8 + word] = (word as u64 + 1) << 40 | 1);
            let filled = context.clone();
            let [theirs, same] = [engines, ours].map(|base| {
                context.copy_from_slice(&filled);
                // SAFETY: a context of the test's, as long as they look.
                unsafe { std::mem::transmute::<usize, extern "system" fn(usize)>(base + AT)(context.as_mut_ptr() as usize) };
                (HEARD.take(), context.clone())
            });
            assert!(theirs == same, "{turn}");
            assert_eq!(same.0.len(), 1 + some.iter().collect::<std::collections::HashSet<_>>().len());
            assert!(same.1[ROOM.start / 8..ROOM.end / 8].iter().all(|&word| word == 0));
        }
        // The time of both for a room with six pages, for people.
        let [theirs, same] = [engines, ours].map(|base| {
            // SAFETY: as above.
            let gives_back: extern "system" fn(usize) = unsafe { std::mem::transmute(base + AT) };
            let once = |_| {
                (0..6).for_each(|n| context[ROOM.start / 8 + n * 300] = 9);
                let from = std::time::Instant::now();
                gives_back(context.as_mut_ptr() as usize);
                from.elapsed()
            };
            let least = (0..2000).map(once).min().unwrap();
            HEARD.take();
            least
        });
        println!("a list's pages: {theirs:?} by the engine's, {same:?} by ours");
    }
}
