//! For the tests: the title's program mapped from the player's own copy, so that its functions
//! can be called beside ours, and input for both.

use std::sync::OnceLock;
use std::time::Instant;

use leonida_core::title_code::player_copy;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *const u8, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn GetCurrentThread() -> isize;
    fn SetThreadAffinityMask(thread: isize, mask: usize) -> usize;
    fn SetThreadPriority(thread: isize, priority: i32) -> i32;
}

/// Where the program is, its sections at their places. Its imports are not bound and it is not
/// moved to fit where it lies, so only what calls nothing and goes by no address in its data can
/// run. `None`, and a line that says so, without the player's copy.
pub fn title() -> Option<usize> {
    static BASE: OnceLock<Option<usize>> = OnceLock::new();
    *BASE.get_or_init(|| {
        let file = player_copy()?;
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let half = |at: usize| word(at) & 0xFFFF;
        let pe = word(0x3C);
        // SAFETY: new memory, reserved and committed (0x3000), to read, write and run (0x40),
        // which is never given back.
        let base = unsafe { VirtualAlloc(std::ptr::null(), word(pe + 0x50), 0x3000, 0x40) };
        assert!(!base.is_null());
        let sections = pe + 24 + half(pe + 20);
        for at in (0..half(pe + 6)).map(|n| sections + 40 * n) {
            let (size, rva, in_file, from) =
                (word(at + 8), word(at + 12), word(at + 16), word(at + 20));
            let bytes = &file[from..from + in_file.min(size)];
            // SAFETY: inside the memory above.
            unsafe {
                base.add(rva)
                    .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len())
            };
        }
        Some(base as usize)
    })
}

/// Four numbers where the title wants them: at a multiple of 16.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug)]
pub struct Four(pub [f32; 4]);

/// Numbers that look random and are the same in every run.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    pub fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
    }

    /// A number a function may not expect: none, endless, next to nothing, nought.
    pub fn odd(&mut self) -> f32 {
        const ODD: [f32; 14] = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            1e-40,
            -3e-42,
            f32::MIN_POSITIVE,
            f32::MAX,
            f32::MIN,
            1e-20,
            1e20,
            1.0,
            -1.0,
        ];
        ODD[self.below(ODD.len())]
    }
}

/// Whether both are the same numbers: bit by bit, but for what one that is none looks like.
pub fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()))
}

/// Runs `test` as threads begin, and as they do that take what is next to nothing for nought.
pub fn in_both_modes(mut test: impl FnMut()) {
    test();
    let mut plain = 0u32;
    // SAFETY (the two): the thread's own mode, which is put back.
    unsafe {
        std::arch::asm!("stmxcsr [{}]", in(reg) &mut plain);
        std::arch::asm!("ldmxcsr [{}]", in(reg) &(plain | 0x8040));
    }
    test();
    unsafe { std::arch::asm!("ldmxcsr [{}]", in(reg) &plain) };
}

/// Prints how many nanoseconds a call of each takes, the title's and ours, over the same `calls`
/// calls: the best of many rounds, in turn, on the core `LEONIDA_TEST_CORE` numbers (a processor
/// may have two kinds, and they differ).
pub fn ns_of(what: &str, calls: usize, mut titles: impl FnMut(), mut ours: impl FnMut()) {
    let core = std::env::var("LEONIDA_TEST_CORE")
        .ok()
        .and_then(|n| n.parse::<u32>().ok());
    // SAFETY: this thread's own.
    unsafe {
        core.map(|n| SetThreadAffinityMask(GetCurrentThread(), 1 << n));
        SetThreadPriority(GetCurrentThread(), 2);
    }
    let mut best = [f64::MAX; 2];
    let from = Instant::now();
    while from.elapsed().as_millis() < 400 {
        for (best, run) in best
            .iter_mut()
            .zip([&mut titles as &mut dyn FnMut(), &mut ours])
        {
            let from = Instant::now();
            run();
            *best = best.min(from.elapsed().as_secs_f64() * 1e9 / calls as f64);
        }
    }
    let [titles, ours] = best;
    println!(
        "{what}: {titles:.1} ns the title's, {ours:.1} ns ours, {:+.0} %",
        (ours / titles - 1.0) * 100.0
    );
}
