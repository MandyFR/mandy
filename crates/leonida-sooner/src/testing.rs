//! For the tests: the title's program mapped from the player's own copy, so that its functions
//! can be called beside ours, and input for both.

use std::sync::OnceLock;
use std::time::Instant;

use leonida_core::title_code::player_copy;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn VirtualAlloc(at: *const u8, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn GetCurrentThread() -> isize;
    fn GetModuleHandleExA(flags: u32, at: usize, module: *mut usize) -> i32;
    fn GetModuleFileNameA(module: usize, name: *mut u8, len: u32) -> u32;
    fn AddVectoredExceptionHandler(
        first: u32,
        handler: unsafe extern "system" fn(*const [*const u8; 2]) -> i32,
    ) -> usize;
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
        // SAFETY: a function that may be called so, for as long as the program runs.
        unsafe { AddVectoredExceptionHandler(1, say_where) };
        Some(base as usize)
    })
}

/// A read or write where nothing is ends a test: says where in the title that was.
unsafe extern "system" fn say_where(about: *const [*const u8; 2]) -> i32 {
    // SAFETY: the system's record and the registers beside it.
    let (code, at, registers) = unsafe {
        let [record, context] = *about;
        let registers = context.add(0x78).cast::<[usize; 17]>().read_unaligned();
        let at = record.add(16).cast::<usize>().read();
        (record.cast::<u32>().read(), at, registers)
    };
    // (Once: what comes after comes of the first.)
    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if code == 0xC000_0005 && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let base = title().unwrap_or(0);
        println!("nothing is there: at title+{:#x}", at.wrapping_sub(base));
        let mut name = [0u8; 260];
        // SAFETY: the system's own table of what is loaded; the stack of this thread.
        let on_stack: Vec<_> = unsafe {
            let mut module = 0usize;
            GetModuleHandleExA(6, at, &mut module);
            GetModuleFileNameA(module, name.as_mut_ptr(), 260);
            let name = String::from_utf8_lossy(&name);
            println!(
                "{} +{:#x}",
                name.trim_end_matches('\0'),
                at.wrapping_sub(module)
            );
            let mut own = 0usize;
            GetModuleHandleExA(6, say_where as *const () as usize, &mut own);
            (0..160)
                .map(|n| ((registers[4] & !7) as *const usize).add(n).read())
                .filter_map(|v| match v {
                    v if v > base && v < base + 0x600_0000 => Some(("title", v - base)),
                    v if v > own && v < own + 0x20_0000 => Some(("own", v - own)),
                    _ => None,
                })
                .collect()
        };
        println!("{on_stack:x?}");
        println!("rax, rcx, rdx, rbx, rsp, rbp, rsi, rdi, r8 to r15: {registers:x?}");
    }
    0
}

/// For the tests that change the title's code or its data, and those that look at all of it: one at
/// a time.
pub fn alone() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes a jump to `to` over the title's code at `at`, for a test that nobody else runs that code
/// beside.
///
/// # Safety
/// `at` is in [`title`], fourteen bytes that nobody runs meanwhile.
pub unsafe fn jump_to(at: usize, to: usize) {
    let mut code = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    code[6..].copy_from_slice(&to.to_le_bytes());
    // SAFETY: by contract.
    unsafe { (at as *mut [u8; 14]).write(code) };
}

/// Runs `f` with a longer block of its own for this thread's variables, `set` by the caller where
/// the title keeps its (it is the first program's, as in the title's own process).
pub fn with_own_block(set: impl FnOnce(*mut u8), f: impl FnOnce()) {
    const SIZE: usize = 0x4000;
    #[repr(C, align(64))]
    struct Block([u8; SIZE]);
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *const u8;
    }
    /// Puts the thread's block back, also if a test fails.
    struct Back {
        slots: *mut *mut u8,
        before: *mut u8,
        own: *mut u8,
        len: usize,
    }
    impl Drop for Back {
        fn drop(&mut self) {
            // SAFETY: this thread's, as it was found.
            unsafe {
                self.slots.write(self.before);
                self.before.copy_from_nonoverlapping(self.own, self.len);
            }
        }
    }
    let block = Box::leak(Box::new(Block([0; SIZE])));
    let own = block.0.as_mut_ptr();
    // SAFETY: this program's header, and this thread's block for it, which the longer one stands
    // for until `f` is done.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let word = |at: usize| module.add(at).cast::<u32>().read_unaligned() as usize;
        let table = module.add(word(word(0x3C) + 24 + 112 + 9 * 8));
        let [from, to] = table.cast::<[usize; 2]>().read_unaligned();
        let nought = table.add(32).cast::<u32>().read_unaligned() as usize;
        let len = to - from + nought;
        assert!(len <= 0x1000, "the title's are behind ours");
        let slots: *mut *mut u8;
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) slots);
        let before = slots.read();
        own.copy_from_nonoverlapping(before, len);
        set(own);
        let _back = Back {
            slots,
            before,
            own,
            len,
        };
        slots.write(own);
        f();
    }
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
