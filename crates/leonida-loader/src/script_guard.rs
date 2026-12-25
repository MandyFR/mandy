//! Two places where the title reads through nothing in a story mission, and goes on instead of ending (Series X
//! 1.0.2.1). On unless `LEONIDA_SCRIPT_GUARD=0`.
//!
//! 1. A script lets go of two handles (title+0x3de5030, as the mission with the game console begins). It asks of each
//!    whether it is 0 and, if not, clears and releases it; run without its data, the first question reads through
//!    nothing. It goes on where its own answer "it is 0" goes. Why the data is missing is not known, nor whether the
//!    mission can always be finished afterwards.
//! 2. A search among entities (title+0x4aad563). One of them has no model, and the search reads through it. It leaves
//!    by its own "none matches".
//!
//! Nothing is changed unless the title's code as it stands now, the registers and, for the first, the script's thread
//! and the very block of the script are the ones known. Anything else is a crash and is reported as one, and so is a
//! place that comes back without the title getting on. The handler only counts; [`script_guard_notice`] has another
//! thread say it.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use leonida_core::title_code::Code;
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, WriteProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::crash::diagnostic_read;

/// The script interpreter's instructions, its table of them (in `r12` while it runs), the one that reads 32 bits
/// (from its beginning, and where it faults) and the one that goes on `rcx` bytes further in the script.
const INTERPRETER: std::ops::Range<usize> = 0x3de_2000..0x3de_9bab;
const TABLE: usize = 0x655_3900;
const LOAD: usize = 0x3de_5028;
const LOAD_FAULT: usize = 0x3de_5030;
const BRANCH: usize = 0x3de_7e32;
/// The search's read, and where it leaves with "none matches".
const SEARCH: usize = 0x4aa_d563;
const NO_MATCH: usize = 0x4aa_d5e9;

/// The script that lets go of the handles; in each of its two blocks, how far the read is and what it reads: the
/// handle's place in nothing.
const PROGRAM: u32 = 0x6c65_3e50;
const READ_AT: usize = 11;
const HANDLE_AT: [usize; 2] = [0x2c, 0x30];

/// What is compared before anything is changed.
struct Known {
    load: Code,
    branch: Code,
    search: Code,
    no_match: Code,
    /// The script's blocks, one for each handle.
    blocks: [Code; 2],
}

const KNOWN: Known = Known {
    load: Code::new(15, 0xbf0c_b224_f028_9984),
    branch: Code::new(22, 0xd579_15d9_de6a_8297),
    search: Code::new(9, 0x3bd4_e621_8ee8_7866),
    no_match: Code::new(21, 0x8a61_714a_b8c6_6b6f),
    blocks: [Code::new(50, 0xdfa8_49c3_ba5b_d259), Code::new(50, 0x1708_4f3b_7109_38c6)],
};

/// Where the known image is, 0 without it or with the guard off.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Answers so far: the first handle, the second, searches. Then the places given up.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const SEARCHES: usize = 2;
const GIVEN_UP: usize = 3;

/// Turns the guard on for the image at `base` whose BLAKE3 is `hash`, if it is the one known. Before the title runs.
pub fn enable_script_guard(hash: &str, base: usize) -> bool {
    enable(hash, base, &KNOWN)
}

fn enable(hash: &str, base: usize, known: &Known) -> bool {
    let on =
        hash.starts_with(crate::hooks::BUILD_1_0_2_1) && base != 0 && known.scripts(base) && known.searches(base);
    BASE.store(if on { base } else { 0 }, Relaxed);
    on
}

impl Known {
    fn scripts(&self, base: usize) -> bool {
        stands(base + LOAD, &self.load) && stands(base + BRANCH, &self.branch)
    }

    fn searches(&self, base: usize) -> bool {
        stands(base + SEARCH, &self.search) && stands(base + NO_MATCH, &self.no_match)
    }
}

/// Whether `code` is at `at` now. No use of the heap.
fn stands(at: usize, code: &Code) -> bool {
    let mut found = [0u8; 64];
    found.get_mut(..code.length()).is_some_and(|found| diagnostic_read(at, found) && code.is(found))
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    diagnostic_read(at, &mut bytes).then_some(bytes)
}

fn word(at: usize) -> Option<usize> {
    read(at).map(usize::from_le_bytes)
}

/// The script being run and how far in it `rsi` is, by the interpreter's frame.
fn script(ctx: &CONTEXT) -> Option<(u32, usize)> {
    let program = word((ctx.Rsp as usize).checked_add(0x50)?)?;
    let id = u32::from_le_bytes(read(program.checked_add(0x10)?)?);
    Some((id, (ctx.Rsi as usize).checked_sub(word(program.checked_add(0xe8)?)?)?))
}

struct Counts([u64; 4]);

fn counts() -> Counts {
    Counts(std::array::from_fn(|i| COUNTS[i].load(Relaxed)))
}

impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [first, second, searches, given_up] = self.0;
        write!(
            f,
            "script guard: went on past a missing handle {first} + {second} times, past an entity without a model \
             {searches} times, gave up {given_up} times"
        )
    }
}

/// What the crash report says of the guard, and of the script for a read through nothing.
pub(crate) fn for_the_report(fault: &EXCEPTION_RECORD, ctx: &CONTEXT) -> Option<String> {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return None;
    }
    let mut text = format!("  {}", counts());
    if INTERPRETER.contains(&(ctx.Rip as usize).wrapping_sub(base))
        && fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && let Some((id, at)) = script(ctx)
    {
        text.push_str(&format!("\n  in the script {id:#010x} at {at:#x}"));
    }
    Some(text)
}

/// What there is to say since the last time: the first eight of a kind, then each doubling. For the one thread that
/// asks now and then.
pub fn script_guard_notice() -> Option<String> {
    static SAID: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
    let now = counts();
    let news = SAID.iter().zip(now.0).any(|(said, n)| {
        let said = said.load(Relaxed);
        n > said && (said < 8 || n >= 2 * said)
    });
    if !news {
        return None;
    }
    for (said, n) in SAID.iter().zip(now.0) {
        said.store(n, Relaxed);
    }
    crate::last_steps::said(format_args!("{now}"));
    Some(now.to_string())
}

/// For the exception handler: whether `ctx` now goes on past the fault. If not, nothing was changed.
pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    recover_as(fault, ctx, &KNOWN)
}

fn recover_as(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT, known: &Known) -> bool {
    let base = BASE.load(Relaxed);
    if base == 0 {
        return false;
    }
    let Some(kind) = answer(base, known, fault, ctx, Instant::now) else { return false };
    COUNTS[kind].fetch_add(1, Relaxed);
    kind != GIVEN_UP
}

/// What of [`COUNTS`] the fault is; `ctx` is changed for an answer alone.
fn answer(
    base: usize,
    known: &Known,
    fault: &EXCEPTION_RECORD,
    ctx: &mut CONTEXT,
    now: impl FnOnce() -> Instant,
) -> Option<usize> {
    let read_fault = fault.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && fault.ExceptionFlags == 0
        && fault.NumberParameters == 2
        && fault.ExceptionInformation[0] == 0
        && fault.ExceptionAddress as usize == ctx.Rip as usize;
    if !read_fault {
        return None;
    }
    let address = fault.ExceptionInformation[1];
    match (ctx.Rip as usize).wrapping_sub(base) {
        LOAD_FAULT => {
            let (handle, top) = missing_handle(base, known, address, ctx)?;
            if !gets_on(ctx.Rsi as usize, now()) {
                return Some(GIVEN_UP);
            }
            // The one thing written of the title's: a word on its boundary, so whole or not at all.
            if !write(ctx.R13 as usize, top) {
                return None;
            }
            ctx.Rcx = (known.blocks[handle].length() - READ_AT) as u64;
            ctx.Rip = (base + BRANCH) as u64;
            Some(handle)
        }
        SEARCH => {
            let entity = no_model(base, known, address, ctx)?;
            if !gets_on(entity, now()) {
                return Some(GIVEN_UP);
            }
            ctx.Rip = (base + NO_MATCH) as u64;
            Some(SEARCHES)
        }
        _ => None,
    }
}

/// Which handle the script asks about, and the top of the script's stack without the address of the read (all the
/// block has there).
fn missing_handle(base: usize, known: &Known, address: usize, ctx: &CONTEXT) -> Option<(usize, usize)> {
    let handle = HANDLE_AT.iter().position(|&at| at == address)?;
    let frame = ctx.Rsp as usize;
    let thread = word(frame.checked_add(0x58)?)?;
    let stack = thread.checked_add(0x90)?;
    let top = word(stack)?;
    let slot = top.checked_sub(8)?;
    let block = (ctx.Rsi as usize).checked_sub(READ_AT)?;
    let after = block.checked_add(known.blocks[handle].length())?;
    let sound = known.scripts(base)
        // The script's thread, running, as the interpreter's frame and registers have it.
        && word(frame.checked_add(0x70)?)? == stack
        && ctx.R13 as usize == stack
        && ctx.Rbp as usize == thread
        && ctx.R12 as usize == base + TABLE
        && read::<1>(thread.checked_add(0x10)?)? == [1]
        // What the read's own instructions had done before it.
        && ctx.Rcx as usize == top
        && ctx.Rdx as usize == address
        && word(slot)? == address
        && stack.is_multiple_of(8)
        && top.is_multiple_of(8)
        // The script, its block, and an instruction to go on with.
        && script(ctx)?.0 == PROGRAM
        && stands(block, &known.blocks[handle])
        && read::<10>(after).is_some();
    sound.then_some((handle, slot))
}

/// The entity that has no model. The search's first read is the one that fails, so its registers are still those it
/// began with, and it holds nothing yet.
fn no_model(base: usize, known: &Known, address: usize, ctx: &CONTEXT) -> Option<usize> {
    let sound = address == 8 && (ctx.R14, ctx.R15, ctx.Rbx, ctx.Rbp) == (0, 0x40, 0, 0) && known.searches(base);
    sound.then(|| word((ctx.Rsp as usize).checked_add(0x60)?))?
}

fn write(at: usize, value: usize) -> bool {
    let mut written = 0;
    // SAFETY: the system checks where it writes; what it copies is a live word.
    let ok = unsafe {
        WriteProcessMemory(GetCurrentProcess(), at as *const _, (&raw const value).cast(), size_of::<usize>(), &mut written)
    };
    ok != 0 && written == size_of::<usize>()
}

/// More answers for one place of one thread within [`TIGHT`] are a loop that does not get on; one in each frame stays
/// far below.
const MOST: u32 = 64;
const TIGHT: Duration = Duration::from_millis(100);

/// A place (the script's instruction, or the entity), since when, and how often.
#[derive(Clone, Copy)]
struct Repeat(usize, Option<Instant>, u32);

thread_local! {
    // (Plain data: nothing is run for it as a thread ends.)
    static REPEATS: Cell<[Repeat; 8]> = const { Cell::new([Repeat(0, None, 0); 8]) };
}

/// Counts an answer for `place` on this thread: false once it repeats without the title getting on.
fn gets_on(place: usize, now: Instant) -> bool {
    REPEATS
        .try_with(|repeats| {
            let mut all = repeats.get();
            let on = counted(&mut all, place, now);
            repeats.set(all);
            on
        })
        .unwrap_or(false)
}

fn counted(repeats: &mut [Repeat; 8], place: usize, now: Instant) -> bool {
    let recent = |r: &Repeat| r.1.is_some_and(|since| now.saturating_duration_since(since) < TIGHT);
    if let Some(repeat) = repeats.iter_mut().find(|r| r.0 == place && recent(r)) {
        repeat.2 += 1;
        return repeat.2 <= MOST;
    }
    // The oldest makes room, an unused one before any.
    if let Some(oldest) = repeats.iter_mut().min_by_key(|r| r.1) {
        *oldest = Repeat(place, Some(now), 1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_core::title_code::{in_file, player_copy};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect,
    };

    /// Bytes of ours in the places of the title's, as long as they are.
    fn ours<const N: usize>(seed: u8) -> [u8; N] {
        std::array::from_fn(|i| seed.wrapping_mul(31).wrapping_add((i as u8).wrapping_mul(7)))
    }

    const BLOCK: usize = 50;

    fn known() -> Known {
        Known {
            load: Code::of(&ours::<15>(1)),
            branch: Code::of(&ours::<22>(2)),
            search: Code::of(&ours::<9>(3)),
            no_match: Code::of(&ours::<21>(4)),
            blocks: [Code::of(&ours::<BLOCK>(5)), Code::of(&ours::<BLOCK>(6))],
        }
    }

    fn image() -> Vec<u8> {
        let mut image = vec![0u8; NO_MATCH + 64];
        image[LOAD..][..15].copy_from_slice(&ours::<15>(1));
        image[BRANCH..][..22].copy_from_slice(&ours::<22>(2));
        image[SEARCH..][..9].copy_from_slice(&ours::<9>(3));
        image[NO_MATCH..][..21].copy_from_slice(&ours::<21>(4));
        image
    }

    fn fault(rip: usize, address: usize) -> (EXCEPTION_RECORD, CONTEXT) {
        // SAFETY: numbers, pointers and arrays of bytes.
        let (mut fault, mut ctx): (EXCEPTION_RECORD, CONTEXT) = unsafe { std::mem::zeroed() };
        fault.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        fault.ExceptionAddress = rip as *mut _;
        fault.NumberParameters = 2;
        fault.ExceptionInformation[1] = address;
        ctx.Rip = rip as u64;
        (fault, ctx)
    }

    fn searching(base: usize, frame: &[usize; 16]) -> (EXCEPTION_RECORD, CONTEXT) {
        let (record, mut ctx) = fault(base + SEARCH, 8);
        ctx.R15 = 0x40;
        ctx.Rsp = frame.as_ptr() as u64;
        (record, ctx)
    }

    /// A script's thread at the read, with the registers and the words the interpreter has there. The thread is on a
    /// page of its own, so that a test can take the write away.
    struct Script {
        base: usize,
        page: *mut usize,
        code: Vec<u8>,
        program: Vec<usize>,
        frame: Vec<usize>,
        values: Vec<usize>,
    }

    impl Script {
        fn new(base: usize) -> Self {
            // SAFETY: a new page, given back by `drop`.
            let page = unsafe { VirtualAlloc(std::ptr::null(), 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
            assert!(!page.is_null());
            let page = page.cast::<usize>();
            let mut it = Self {
                base,
                page,
                code: [&ours::<BLOCK>(5)[..], &ours::<BLOCK>(6), &[0; 10]].concat(),
                program: vec![0; 30],
                frame: vec![0; 16],
                values: vec![7; 4],
            };
            it.program[0x10 / 8] = PROGRAM as usize;
            it.program[0xe8 / 8] = it.code.as_ptr() as usize;
            it.frame[0x50 / 8] = it.program.as_ptr() as usize;
            it.frame[0x58 / 8] = page as usize;
            it.frame[0x70 / 8] = page as usize + 0x90;
            it.set(0x10, 1);
            it.set(0x90, it.values.as_ptr() as usize + 3 * 8);
            it
        }

        fn set(&mut self, at: usize, value: usize) {
            // SAFETY: inside the page, writable here.
            unsafe { self.page.add(at / 8).write_volatile(value) };
        }

        fn top(&self) -> usize {
            // SAFETY: inside the page, always readable.
            unsafe { self.page.add(0x90 / 8).read_volatile() }
        }

        fn at(&mut self, handle: usize) -> (EXCEPTION_RECORD, CONTEXT) {
            let address = HANDLE_AT[handle];
            self.values[2] = address;
            let (record, mut ctx) = fault(self.base + LOAD_FAULT, address);
            ctx.Rsp = self.frame.as_ptr() as u64;
            ctx.Rbp = self.page as u64;
            ctx.R13 = self.page as u64 + 0x90;
            ctx.R12 = (self.base + TABLE) as u64;
            ctx.Rcx = self.values.as_ptr() as u64 + 3 * 8;
            ctx.Rdx = address as u64;
            ctx.Rsi = (self.code.as_ptr() as usize + handle * BLOCK + READ_AT) as u64;
            (record, ctx)
        }

        fn protect(&self, how: u32) {
            let mut before = 0;
            // SAFETY: a page of this test's own.
            assert_ne!(unsafe { VirtualProtect(self.page.cast(), 0x1000, how, &mut before) }, 0);
        }

        fn refuses(&self, record: &EXCEPTION_RECORD, mut ctx: CONTEXT, what: &str) {
            let (rip, rcx, top) = (ctx.Rip, ctx.Rcx, self.top());
            assert_eq!(answer(self.base, &known(), record, &mut ctx, Instant::now), None, "{what}");
            assert_eq!((ctx.Rip, ctx.Rcx, self.top()), (rip, rcx, top), "{what}: something changed");
        }
    }

    impl Drop for Script {
        fn drop(&mut self) {
            // SAFETY: the page of `new`, not used after this.
            unsafe { VirtualFree(self.page.cast(), 0, MEM_RELEASE) };
        }
    }

    #[test]
    fn a_missing_handle_goes_where_the_script_goes_for_none() {
        let image = image();
        let base = image.as_ptr() as usize;
        for handle in 0..2 {
            let mut script = Script::new(base);
            let (record, mut ctx) = script.at(handle);
            let (rsi, top) = (ctx.Rsi, script.top());
            assert_eq!(answer(base, &known(), &record, &mut ctx, Instant::now), Some(handle));
            assert_eq!((ctx.Rip as usize, ctx.Rsi), (base + BRANCH, rsi));
            // The end of this block, with the address off the script's stack.
            assert_eq!((ctx.Rsi + ctx.Rcx) as usize, script.code.as_ptr() as usize + (handle + 1) * BLOCK);
            assert_eq!(script.top(), top - 8);
        }
    }

    #[test]
    fn anything_that_is_not_known_stays_a_crash() {
        let mut image = image();
        let base = image.as_ptr() as usize;
        let registers: [(&str, fn(&mut CONTEXT)); 8] = [
            ("rcx", |c| c.Rcx += 8),
            ("rdx", |c| c.Rdx = 0),
            ("rbp", |c| c.Rbp += 8),
            ("rsi", |c| c.Rsi += 1),
            ("rsp", |c| c.Rsp += 8),
            ("r12", |c| c.R12 += 8),
            ("r13", |c| c.R13 += 8),
            ("no frame", |c| c.Rsp = 0),
        ];
        let mut script = Script::new(base);
        for (what, spoil) in registers {
            let (record, mut ctx) = script.at(0);
            spoil(&mut ctx);
            script.refuses(&record, ctx, what);
        }
        let (mut record, ctx) = script.at(0);
        record.ExceptionInformation[1] = 0x30;
        script.refuses(&record, ctx, "the other handle's place");
        record.ExceptionInformation = [0; 15];
        record.ExceptionInformation[..2].copy_from_slice(&[1, 0x2c]);
        script.refuses(&record, ctx, "a write");

        let (record, ctx) = script.at(0);
        for at in 0..BLOCK {
            script.code[at] ^= 1;
            script.refuses(&record, ctx, "another block");
            script.code[at] ^= 1;
        }
        script.program[0x10 / 8] ^= 1;
        script.refuses(&record, ctx, "another script");
        script.program[0x10 / 8] ^= 1;
        script.set(0x10, 2);
        script.refuses(&record, ctx, "a thread that is not running");
        script.set(0x10, 1);
        script.values[2] = 0x30;
        script.refuses(&record, ctx, "something else on its stack");
        script.values[2] = 0x2c;
        // The title's code, changed after the guard was turned on (a mod's hook).
        for at in [LOAD, LOAD_FAULT, BRANCH, BRANCH + 21] {
            image[at] ^= 1;
            script.refuses(&record, ctx, "other code");
            image[at] ^= 1;
        }
        script.protect(PAGE_READONLY);
        script.refuses(&record, ctx, "a stack that cannot be written");
        script.protect(PAGE_READWRITE);
        // And nothing above was left spoiled.
        assert_eq!(answer(base, &known(), &record, &mut { ctx }, Instant::now), Some(0));
    }

    #[test]
    fn a_loop_is_given_up_and_once_a_frame_is_not() {
        let image = image();
        let base = image.as_ptr() as usize;
        let mut script = Script::new(base);
        let full = script.top();
        let start = Instant::now();
        let mut run = |handle: usize, at: Duration| {
            script.set(0x90, full);
            let (record, mut ctx) = script.at(handle);
            answer(base, &known(), &record, &mut ctx, || start + at) == Some(handle)
        };
        for frame in 0..1000 {
            let at = Duration::from_millis(frame * 4);
            assert!(run(0, at) && run(1, at), "frame {frame}");
        }
        let later = Duration::from_secs(10);
        assert!((0..MOST).all(|_| run(0, later)));
        assert!(!run(0, later));
        // The other place has a count of its own, and so has this one again later.
        assert!(run(1, later) && run(0, later + TIGHT));
    }

    #[test]
    fn a_search_past_an_entity_without_a_model_finds_none() {
        let mut image = image();
        let base = image.as_ptr() as usize;
        let mut frame = [0usize; 16];
        frame[0x60 / 8] = 0x1234;
        let run = |spoil: fn(&mut EXCEPTION_RECORD, &mut CONTEXT)| {
            let (mut record, mut ctx) = searching(base, &frame);
            spoil(&mut record, &mut ctx);
            let before = ctx.Rip;
            let kind = answer(base, &known(), &record, &mut ctx, Instant::now);
            assert_eq!(ctx.Rip != before, kind.is_some());
            kind.map(|kind| (kind, ctx.Rip as usize - base))
        };
        assert_eq!(run(|_, _| ()), Some((SEARCHES, NO_MATCH)));
        assert_eq!(run(|_, c| c.R14 = 0x10), None);
        assert_eq!(run(|_, c| c.R15 = 0), None);
        assert_eq!(run(|_, c| c.Rbx = 1), None);
        assert_eq!(run(|_, c| c.Rsp = 0), None);
        assert_eq!(run(|r, _| r.ExceptionInformation[1] = 0x10), None);
        assert_eq!(run(|r, _| r.ExceptionInformation[0] = 1), None);
        for at in [SEARCH, NO_MATCH, NO_MATCH + 20] {
            image[at] ^= 1;
            assert_eq!(run(|_, _| ()), None, "{at:#x}");
            image[at] ^= 1;
        }
    }

    #[test]
    fn it_is_on_for_the_known_code_alone_and_says_what_it_did() {
        const HASH: &str = crate::hooks::BUILD_1_0_2_1;
        let mut image = image();
        let base = image.as_ptr() as usize;
        let frame = [0usize; 16];
        let (record, ctx) = searching(base, &frame);
        assert!(!enable("another build", base, &known()) && !enable(HASH, 0, &known()));
        assert!(!enable(HASH, base, &KNOWN), "bytes of ours are not the title's");
        image[BRANCH] ^= 1;
        assert!(!enable(HASH, base, &known()));
        image[BRANCH] ^= 1;
        assert!(!recover_as(&record, &mut { ctx }, &known()) && for_the_report(&record, &ctx).is_none());

        assert!(enable(HASH, base, &known()));
        assert!(recover_as(&record, &mut { ctx }, &known()));
        let report = for_the_report(&record, &ctx).unwrap();
        assert!(report.contains("without a model 1 times") && !report.contains("in the script"), "{report}");
        assert!(script_guard_notice().unwrap().contains("without a model 1 times"));
        assert!(script_guard_notice().is_none(), "nothing new");
        for (count, says) in [(8, true), (15, false), (16, true)] {
            COUNTS[SEARCHES].store(count, Relaxed);
            assert_eq!(script_guard_notice().is_some(), says, "{count}");
        }
        // A read through nothing that is not one of the two: the report names the script.
        let mut script = Script::new(base);
        let (mut record, mut ctx) = script.at(1);
        ctx.R12 = 0;
        record.ExceptionAddress = ctx.Rip as *mut _;
        assert!(!recover_as(&record, &mut { ctx }, &known()));
        let report = for_the_report(&record, &ctx).unwrap();
        assert!(report.contains(&format!("in the script 0x6c653e50 at {:#x}", BLOCK + READ_AT)), "{report}");
        // Off again, nothing is done.
        assert!(!enable("another build", base, &known()));
        let (record, ctx) = searching(base, &frame);
        assert!(!recover_as(&record, &mut { ctx }, &known()));
    }

    /// Goes into the search at its first read as its own beginning does, with an entity and no model; `rcx` is where
    /// that is. Its own end takes all of it back and returns.
    #[unsafe(naked)]
    extern "system" fn search_from(_at: usize) -> u32 {
        core::arch::naked_asm!(
            "push r15",
            "push r14",
            "push r13",
            "push r12",
            "push rsi",
            "push rdi",
            "push rbp",
            "push rbx",
            "sub rsp, 0x78",
            "mov qword ptr [rsp + 0x60], 0x1234",
            "xor r14d, r14d",
            "mov r15d, 0x40",
            "xor ebx, ebx",
            "xor ebp, ebp",
            "mov eax, 7",
            "jmp rcx",
        )
    }

    /// The title's own search, from the player's copy, really fails and really goes on: through the handler the game
    /// runs with. In a process of its own, as the handler stays.
    #[test]
    fn the_titles_own_search_goes_on_through_the_handler() {
        const CHILD: &str = "LEONIDA_TEST_SCRIPT_GUARD";
        let Some(file) = player_copy() else { return };
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--test-threads=1", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&child.stdout).into_owned();
            assert!(child.status.success() && said.contains("went on: 1"), "{said}{}", String::from_utf8_lossy(&child.stderr));
            return;
        }
        use windows_sys::Win32::System::Memory::PAGE_EXECUTE_READWRITE;
        // SAFETY: room for an image of which the pages with these places alone are there; the title's code in them.
        let base = unsafe {
            let base = VirtualAlloc(std::ptr::null(), 0x500_0000, MEM_RESERVE, PAGE_READWRITE) as usize;
            assert_ne!(base, 0);
            for (at, len) in [(LOAD, 15), (BRANCH, 22), (SEARCH, 9), (NO_MATCH, 21)] {
                let page = (base + at) & !0xfff;
                assert!(!VirtualAlloc(page as *const _, 0x2000, MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                let code = in_file(&file, at, len).unwrap();
                std::ptr::copy_nonoverlapping(code.as_ptr(), (base + at) as *mut u8, len);
            }
            base
        };
        crate::crash::report_crashes();
        assert!(enable_script_guard(crate::hooks::BUILD_1_0_2_1, base));
        assert_eq!(search_from(base + SEARCH), 0, "none matches");
        println!("went on: {}", COUNTS[SEARCHES].load(Relaxed));
    }

    /// The places of the title's own code, in the player's copy (`LEONIDA_GAME_DIR`).
    #[test]
    fn the_places_are_the_titles() {
        let Some(file) = player_copy() else { return };
        for (at, code) in
            [(LOAD, KNOWN.load), (BRANCH, KNOWN.branch), (SEARCH, KNOWN.search), (NO_MATCH, KNOWN.no_match)]
        {
            assert!(code.is(in_file(&file, at, code.length()).unwrap()), "{at:#x}");
        }
    }
}
