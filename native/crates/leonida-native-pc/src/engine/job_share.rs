//! Every job that waits for the engine's workers counts for a whole worker.
//!
//! Each job says how much of a worker it is worth, in sixteenths, and a pool is given as many workers as its unfinished jobs are worth together
//! ([`super::jobs`]). Most kinds say five, some one. So three jobs of the usual kind that could run side by side get one worker, which does them one after
//! the other while the rest sleep, and a job that ends and lets two or three others begin wakes nobody at all, if it was worth as much as they are. On the
//! console that saves wakes a small job is not worth. On a PC there are processors with nothing to do, and the thread a frame waits for waits longer.
//!
//! Here the five places that read what a job is worth take [`WHOLE`] instead: what queues jobs (one, a list, a row of them), and in the worker's loop what
//! it takes off when a job is done and what it adds for those that can begin now. These are all that change a pool's sum, so what is added is what comes
//! off again. Which jobs there are, which wait for which, and which goes first stays the engine's; a pool never has more workers awake than it has.
//!
//! Measured at 1920x1080 on an RTX 5090, where the processor sets the pace, two rounds each: 2 % more frames, 4 % more for the slowest hundredth, and
//! the longest frame 27 ms, not 55. On an RTX 4070 of a laptop, where the card does, nothing either way.
//!
//! `LEONIDA_NATIVE_JOB_SHARE=0`: the engine's own numbers count.

const SWITCH: &str = "LEONIDA_NATIVE_JOB_SHARE";

/// Sixteen sixteenths.
const WHOLE: u8 = 16;

/// A place that reads what a job is worth into a register: where, its bytes, and the same register given [`WHOLE`] in as many bytes, flags as they were.
struct Place {
    at: usize,
    is: &'static [u8],
    becomes: &'static [u8],
}

const PLACES: [Place; 5] = [
    // One job.
    Place { at: 0x050F_6BDD, is: &[0x0F, 0xB6, 0x7A, 0x0D], becomes: &[0x6A, WHOLE, 0x5F, 0x90] },
    // A list of them.
    Place { at: 0x04DA_4155, is: &[0x0F, 0xB6, 0x42, 0x0D], becomes: &[0x6A, WHOLE, 0x58, 0x90] },
    // A row of them.
    Place { at: 0x0527_192B, is: &[0x0F, 0xB6, 0x44, 0x03, 0x0D], becomes: &[0xB8, WHOLE, 0, 0, 0] },
    // The one a worker is about to do.
    Place { at: 0x0221_C28E, is: &[0x0F, 0xB6, 0x6B, 0x0D], becomes: &[0x6A, WHOLE, 0x5D, 0x90] },
    // One that can begin because of it.
    Place { at: 0x0221_C2D2, is: &[0x0F, 0xB6, 0x42, 0x0D], becomes: &[0x6A, WHOLE, 0x58, 0x90] },
];

/// Whether it is wanted: yes, unless told otherwise.
fn asked(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        None | Some("" | "whole" | "1" | "on" | "true" | "yes") => true,
        Some("0" | "off" | "false" | "no") => false,
        Some(other) => {
            tracing::warn!("the engine: {SWITCH}={other} says nothing: whole, or 0; every job counts for a whole worker");
            true
        }
    }
}

/// All five or none: with some of them a pool's sum would run away.
///
/// # Safety
/// See [`super::install`].
unsafe fn put(base: usize) -> Result<(), String> {
    for p in &PLACES {
        // SAFETY: code of the program mapped at `base`, only read.
        let found = unsafe { std::slice::from_raw_parts((base + p.at) as *const u8, p.is.len()) };
        if found != p.is {
            return Err(format!("the engine: what a job is worth at +{:#x}: {found:02x?}", p.at));
        }
    }
    for p in &PLACES {
        // SAFETY: by contract; whole instructions, whose registers get what they did, and nothing jumps into them.
        unsafe { super::change(base, p.at, p.is, p.becomes, "what a job is worth") }?;
    }
    Ok(())
}

/// # Safety
/// See [`super::install`].
pub(super) unsafe fn install(base: usize) -> Result<(), String> {
    if !asked(std::env::var(SWITCH).ok().as_deref()) {
        return Ok(());
    }
    // SAFETY: by contract.
    unsafe { put(base) }?;
    tracing::info!("the engine: every job counts for a whole worker ({SWITCH})");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unless_it_is_told_otherwise() {
        for on in [None, Some(""), Some("whole"), Some(" Whole "), Some("1"), Some("half")] {
            assert!(asked(on), "{on:?}");
        }
        for off in ["0", "off", " No "] {
            assert!(!asked(Some(off)), "{off}");
        }
    }

    #[test]
    fn each_place_keeps_its_length() {
        for p in &PLACES {
            assert_eq!(p.is.len(), p.becomes.len(), "+{:#x}", p.at);
        }
    }

    #[test]
    fn the_program_has_these_places() {
        let Some(file) = super::super::mapped::program() else { return };
        for p in &PLACES {
            assert_eq!(super::super::mapped::code(&file, p.at, p.is.len()), Some(p.is), "+{:#x}", p.at);
        }
    }

    /// The engine's own code queues jobs for eight workers that sleep. How many it wakes.
    #[test]
    #[ignore = "needs the game's program (LEONIDA_NATIVE_TEST_PROGRAM)"]
    fn as_many_workers_wake_as_there_are_jobs() {
        use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
        const WORKERS: usize = 8;
        const LEVELS: usize = 6;
        const LEVEL: usize = 0x6008;
        /// What puts jobs in: a pool, the jobs, how many, how far apart.
        type Queue = unsafe extern "system" fn(*mut u64, *const u8, u32, u32);

        let base = super::super::mapped::mapped();
        // SAFETY: a copy of the program that is this test's alone; its one import on the way is given what it wants.
        unsafe {
            // (A jump through a slot, the slot's place in its last four bytes.)
            let away = ((base + 0x5933) as *const i32).read_unaligned();
            ((base + 0x5937).wrapping_add_signed(away as isize) as *mut usize).write_unaligned(SetEvent as *const () as usize);
            let queue: Queue = std::mem::transmute(base + 0x0527_18E0);
            let awake = |jobs: usize, worth: u8| {
                let mut workers = vec![0u64; WORKERS * 8];
                (0..WORKERS).for_each(|w| workers[w * 8 + 3] = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) as u64);
                let mut levels = vec![0u64; LEVELS * LEVEL / 8 + 1];
                for level in 0..LEVELS {
                    let places = levels.as_mut_ptr().cast::<u8>().add(level * LEVEL + 8).cast::<u32>();
                    (0..2048).for_each(|n| places.add(n).write_unaligned(n as u32));
                }
                let mut pool = [workers.as_ptr() as u64, levels.as_ptr() as u64, (WORKERS as u64) << 32, LEVELS as u64 - 1, 1, 0, 0, 0];
                let mut all = vec![0u8; jobs * 64];
                all.chunks_mut(64).for_each(|job| (job[0xC], job[0xD]) = (4, worth));
                queue(pool.as_mut_ptr(), all.as_ptr(), jobs as u32, 64);
                assert_eq!(levels.as_ptr().cast::<u8>().add(4 * LEVEL).cast::<u32>().read_unaligned() as usize, jobs, "all of them are in");
                ((0..WORKERS).filter(|w| workers[w * 8 + 2] != 0).count(), pool[3] >> 32)
            };
            assert_eq!([1, 2, 3, 4, 8, 20].map(|jobs| awake(jobs, 5)), [(1, 5), (1, 10), (1, 15), (2, 20), (3, 40), (7, 100)], "the engine's own");
            put(base).unwrap();
            assert_eq!([1, 2, 3, 4, 8, 20].map(|jobs| awake(jobs, 5)), [(1, 16), (2, 32), (3, 48), (4, 64), (8, 128), (8, 320)]);
            assert_eq!([0, 1, 16].map(|worth| awake(3, worth)), [(3, 48); 3], "whatever they say");
        }
    }
}
