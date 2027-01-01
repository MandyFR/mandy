//! Five places where the title reads through nothing, four of them in a story mission, and goes on instead of ending
//! (Series X 1.0.2.1). On unless `LEONIDA_SCRIPT_GUARD=0`.
//!
//! 1. A script lets go of two handles (title+0x3de5030, as the mission with the game console begins). It asks of each
//!    whether it is 0 and, if not, clears and releases it; run without its data, the first question reads through
//!    nothing. It goes on where its own answer "it is 0" goes. Why the data is missing is not known, nor whether the
//!    mission can always be finished afterwards.
//! 2. A search among entities (title+0x4aad563). One of them has no model, and the search reads through it. It leaves
//!    by its own "none matches".
//! 3. Any script calls a method of an object that is gone (title+0x3de5cea): the interpreter reads the object's class
//!    without looking whether there is one. The call is answered 0, "no", where the script's next steps show that one
//!    answer is right ([`one_answer_is_right`]), and the script goes its own way for that. Where they do not, how many
//!    answers the call has is not known here, and one too few would do harm: that stays a crash, and the report says
//!    which steps they are.
//! 4. Any script reads an entry of a list that is not there (title+0x3de39f1). It is answered 0, what the interpreter
//!    itself gives for a number past a list's end.
//! 5. Something of the title's asks twice in a row for a part of an object (title+0x19bb7f5): it looks whether there is one
//!    the first time alone, and the second time it was gone, in the city at 40 pictures a second. It leaves where it leaves
//!    when there is none.
//!
//! Nothing is changed unless the title's code as it stands now, the registers, the script's thread and, for the first,
//! the very block of the script are the ones known. Anything else is a crash and is reported as one, and so is a
//! place that comes back without the title getting on. The handler only counts; [`script_guard_notice`] has another
//! thread say it.
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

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
/// The method's call: where the registers are made that are asked for below, the read of the object's class, and where
/// the interpreter goes on after a call that was answered.
const CALL: usize = 0x3de_5c6e;
const CALL_FAULT: usize = 0x3de_5cea;
const AFTER_CALL: usize = 0x3de_5e47;
/// The list's entry: its beginning, the read of the list's length, and where the entry is on the script's stack.
const ENTRY: usize = 0x3de_39e2;
const ENTRY_FAULT: usize = 0x3de_39f1;
const AFTER_ENTRY: usize = 0x3de_82f7;

/// The two questions for a part: the function up to the read, where that is, and where it leaves when there is none (the
/// stack is the same at all three past its beginning).
const PART: usize = 0x19b_b7c0;
const PART_FAULT: usize = 0x19b_b7f5;
const NO_PART: usize = 0x19b_b7d1;
/// How far in the part the read is.
const IN_PART: usize = 0x9c;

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
    call: Code,
    class_read: Code,
    after_call: Code,
    entry: Code,
    after_entry: Code,
    part: Code,
    /// The script's blocks, one for each handle.
    blocks: [Code; 2],
}

const KNOWN: Known = Known {
    load: Code::new(15, 0xbf0c_b224_f028_9984),
    branch: Code::new(22, 0xd579_15d9_de6a_8297),
    search: Code::new(9, 0x3bd4_e621_8ee8_7866),
    no_match: Code::new(21, 0x8a61_714a_b8c6_6b6f),
    call: Code::new(45, 0x1838_404b_22eb_088a),
    class_read: Code::new(9, 0x2f88_de7d_1d8c_0d16),
    after_call: Code::new(12, 0xe244_8a82_8991_b01b),
    entry: Code::new(37, 0xb13f_916a_374f_3783),
    after_entry: Code::new(10, 0xef7d_0e03_dce4_f2e2),
    part: Code::new(59, 0x2ada_cffd_df3a_69d0),
    blocks: [Code::new(50, 0xdfa8_49c3_ba5b_d259), Code::new(50, 0x1708_4f3b_7109_38c6)],
};

/// Where the known image is, 0 without it or with the guard off.
static BASE: AtomicUsize = AtomicUsize::new(0);

/// Answers so far: the first handle, the second, searches, calls, entries, parts. Then the places given up.
const KINDS: usize = 7;
static COUNTS: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
const SEARCHES: usize = 2;
const CALLS: usize = 3;
const ENTRIES: usize = 4;
const PARTS: usize = 5;
const GIVEN_UP: usize = 6;
/// The script of the last answer to one and how far in it that was, its number in the high half; 0: none.
static LAST_SCRIPT: AtomicU64 = AtomicU64::new(0);

/// Turns the guard on for the image at `base` whose BLAKE3 is `hash`, if it is the one known. Before the title runs.
pub fn enable_script_guard(hash: &str, base: usize) -> bool {
    enable(hash, base, &KNOWN)
}

fn enable(hash: &str, base: usize, known: &Known) -> bool {
    let on =
        hash.starts_with(crate::hooks::BUILD_1_0_2_1)
            && base != 0
            && known.scripts(base)
            && known.searches(base)
            && known.calls(base)
            && known.entries(base)
            && known.parts(base);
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

    fn calls(&self, base: usize) -> bool {
        stands(base + CALL, &self.call)
            && stands(base + CALL_FAULT, &self.class_read)
            && stands(base + AFTER_CALL, &self.after_call)
    }

    fn entries(&self, base: usize) -> bool {
        stands(base + ENTRY, &self.entry) && stands(base + AFTER_ENTRY, &self.after_entry)
    }

    fn parts(&self, base: usize) -> bool {
        stands(base + PART, &self.part)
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

struct Counts([u64; KINDS], u64);

fn counts() -> Counts {
    Counts(std::array::from_fn(|i| COUNTS[i].load(Relaxed)), LAST_SCRIPT.load(Relaxed))
}

impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [first, second, searches, calls, entries, parts, given_up] = self.0;
        write!(
            f,
            "script guard: went on past a missing handle {first} + {second} times, past an entity without a model \
             {searches} times, answered 0 for a call on an object that is gone {calls} times, for an entry of a missing \
             list {entries} times, past a part that went between two looks {parts} times, gave up {given_up} times"
        )?;
        match self.1 {
            0 => Ok(()),
            last => write!(f, "; last in the script {:#010x} at {:#x}", last >> 32, last as u32),
        }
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
        // (Which steps a call is left alone for: with them the next report says by itself what is missing here.)
        if (ctx.Rip as usize).wrapping_sub(base) == CALL_FAULT
            && let Some((first, second)) = read(ctx.Rsi as usize).map(next_steps)
        {
            let second = second.map_or(String::new(), |second| format!(" and {second:#x}"));
            text.push_str(&format!(
                "\n  a call on the object at {:#x}, with {} arguments; the script goes on with step {first:#x}{second}",
                ctx.R15, ctx.R14
            ));
        }
    }
    Some(text)
}

/// The same for the report of an engine that has a guard of the scripts itself: what this one did, if it did anything.
pub(crate) fn acted() -> Option<String> {
    let counts = counts();
    (BASE.load(Relaxed) != 0 && counts.0.iter().any(|n| *n != 0)).then(|| format!("  {counts}"))
}

/// What there is to say since the last time: the first eight of a kind, then each doubling. For the one thread that
/// asks now and then.
pub fn script_guard_notice() -> Option<String> {
    static SAID: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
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
    // (Read ahead: an answer moves the registers this goes by.)
    let script = script(ctx);
    let Some(kind) = answer(base, known, fault, ctx, Instant::now) else { return false };
    if !matches!(kind, SEARCHES | PARTS)
        && let Some((id, at)) = script
    {
        LAST_SCRIPT.store((u64::from(id) << 32) | (at as u64 & 0xffff_ffff), Relaxed);
    }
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
        CALL_FAULT => {
            let (thread, top) = gone_object(base, known, address, ctx)?;
            if !gets_on(ctx.Rsi as usize, now()) {
                return Some(GIVEN_UP);
            }
            // As above, the one thing written of the title's.
            if !write(ctx.R13 as usize, top) {
                return None;
            }
            (ctx.Rbp, ctx.Rdi) = (thread as u64, ctx.R14 * 8);
            ctx.Rip = (base + AFTER_CALL) as u64;
            Some(CALLS)
        }
        ENTRY_FAULT => {
            missing_list(base, known, address, ctx)?;
            if !gets_on(ctx.Rsi as usize, now()) {
                return Some(GIVEN_UP);
            }
            // (The list lies as the 0 it is where its entry goes.)
            ctx.Rip = (base + AFTER_ENTRY) as u64;
            Some(ENTRIES)
        }
        PART_FAULT => {
            if address != IN_PART || ctx.Rax != 0 || !known.parts(base) {
                return None;
            }
            if !gets_on(ctx.Rsi as usize, now()) {
                return Some(GIVEN_UP);
            }
            ctx.Rip = (base + NO_PART) as u64;
            Some(PARTS)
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

/// The most arguments a call has (their number is a byte of the step), with the object.
const MOST_ARGUMENTS: u64 = 255;

/// The number of the step whose two bytes are `step`, as the interpreter finds it.
fn number([low, high]: [u8; 2]) -> u16 {
    u16::from_le_bytes([low, high]).wrapping_mul(0x3315)
}

/// What is read of the script's next steps: a step's number, a byte of its own at the most, and the number of the one behind it.
const NEXT: usize = 5;

/// The numbers of the two steps at `next`; the second behind one alone whose length is known here.
fn next_steps(next: [u8; NEXT]) -> (u16, Option<u16>) {
    let at = |at: usize| number([next[at], next[at + 1]]);
    let second = match at(0) {
        0x18..=0x1e | 0x21..=0x2b | 0x80 => Some(at(2)),
        0x09 | 0x17 | 0x20 | 0x81 => Some(at(3)),
        _ => None,
    };
    (at(0), second)
}

/// Whether a single 0 is the right answer of the call before the steps at `next`.
///
/// How many values the method would have left is not known: the object that knows it is gone. One too few makes a later step
/// take what is not its own. One too many makes none run short: what a step takes off it takes from the top, and what is left
/// over lies below until the script's function ends (whose parameters lie further down and go by their place, and whose other
/// values lie elsewhere, the thread's `+0x70`). But the step that takes the top takes our 0 then, where a method without an
/// answer would have left it what lay below. Before `0x90`, which takes nothing, one too many makes no difference at all.
///
/// - A jump on the top of the stack; or a small number pushed (0 to 9, or -1) and a jump on the two compared, for which
///   the interpreter has 32 steps. The script asks for one value. (That the method left no more is not shown by it, but likely:
///   the rest would lie on the stack on both ways the jump can go.)
/// - The function ends, with nothing (`0x90`) or with the top as its own answer (`0x91`): the interpreter puts the stack
///   back to where the function began, whatever lies on it (title+0x3de5b30, +0x3de6d1e). Right for any number with the
///   first, and for one or more with the second.
/// - One value is thrown away (`0x80`) or stored (`0x09`, `0x17` to `0x1e`), and then the function ends with nothing. The
///   same.
///
/// Everything else stays a crash. One value thrown away or stored, and then another step: after a method that leaves two or
/// three (a place in the world is three) it looks the same, and the rest would be missing. Two in a row, or several at once
/// (`0x81`), are such a method's. A function that ends with several (`0x92`) would hand on what lies below.
fn one_answer_is_right(next: [u8; NEXT]) -> bool {
    matches!(
        next_steps(next),
        (0x9f..=0xa4 | 0x90 | 0x91, _) | (0x21..=0x2b, Some(0xa5..=0xc4)) | (0x80 | 0x09 | 0x17..=0x1e, Some(0x90))
    )
}

/// The script's thread by the interpreter's frame, whose stack `r13` is the place of.
fn thread(ctx: &CONTEXT) -> Option<usize> {
    let thread = word((ctx.Rsp as usize).checked_add(0x58)?)?;
    (thread.checked_add(0x90)? == ctx.R13 as usize && thread.is_multiple_of(8)).then_some(thread)
}

/// For a method's call on an object that is gone, for which one answer is right: the script's thread, and the top
/// of its stack with the arguments taken off and the answer on it. That is their first place, where the missing object
/// lies as the 0 it is.
fn gone_object(base: usize, known: &Known, address: usize, ctx: &CONTEXT) -> Option<(usize, usize)> {
    let sound = address == 0
        && ctx.R15 == 0
        && (1..=MOST_ARGUMENTS).contains(&ctx.R14)
        && ctx.R12 == ctx.R14.wrapping_neg()
        && known.calls(base);
    if !sound {
        return None;
    }
    let thread = thread(ctx)?;
    let next = ctx.Rsi as usize;
    let first = word(thread.checked_add(0x90)?)?.checked_sub(ctx.R14 as usize * 8)?;
    let sound = word(word(thread.checked_add(0x48)?)?)? == next
        && first.is_multiple_of(8)
        && word(first)? == 0
        && read::<10>(next).is_some()
        && one_answer_is_right(read(next)?);
    sound.then_some((thread, first + 8))
}

/// `Some` if the entry read is one of a list that is not there: `rcx` is the list's place on the script's stack, the
/// number is behind it, and the stack's top behind that.
fn missing_list(base: usize, known: &Known, address: usize, ctx: &CONTEXT) -> Option<()> {
    if address != 8 || ctx.Rax != 0 || !known.entries(base) {
        return None;
    }
    let (thread, place) = (thread(ctx)?, ctx.Rcx as usize);
    let sound = word(thread.checked_add(0x90)?)? == place.checked_add(16)?
        && place.is_multiple_of(8)
        && word(place)? == 0
        && word(place + 8)? as u32 == ctx.Rdx as u32
        && read::<10>(ctx.Rsi as usize).is_some();
    sound.then_some(())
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
            call: Code::of(&ours::<45>(7)),
            class_read: Code::of(&ours::<9>(8)),
            after_call: Code::of(&ours::<12>(9)),
            entry: Code::of(&ours::<37>(10)),
            after_entry: Code::of(&ours::<10>(11)),
            part: Code::of(&ours::<59>(12)),
            blocks: [Code::of(&ours::<BLOCK>(5)), Code::of(&ours::<BLOCK>(6))],
        }
    }

    fn image() -> Vec<u8> {
        let mut image = vec![0u8; NO_MATCH + 64];
        image[LOAD..][..15].copy_from_slice(&ours::<15>(1));
        image[BRANCH..][..22].copy_from_slice(&ours::<22>(2));
        image[SEARCH..][..9].copy_from_slice(&ours::<9>(3));
        image[NO_MATCH..][..21].copy_from_slice(&ours::<21>(4));
        image[CALL..][..45].copy_from_slice(&ours::<45>(7));
        image[CALL_FAULT..][..9].copy_from_slice(&ours::<9>(8));
        image[AFTER_CALL..][..12].copy_from_slice(&ours::<12>(9));
        image[ENTRY..][..37].copy_from_slice(&ours::<37>(10));
        image[AFTER_ENTRY..][..10].copy_from_slice(&ours::<10>(11));
        image[PART..][..59].copy_from_slice(&ours::<59>(12));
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

        /// The script calls a method on nothing with `arguments`, the object among them, and `next` is what it does
        /// then.
        fn calls_on_nothing(&mut self, arguments: usize, next: [u8; NEXT]) -> (EXCEPTION_RECORD, CONTEXT) {
            self.values = [7, 0].into_iter().chain(2..=arguments).collect();
            self.values.push(9);
            self.set(0x90, self.values.as_ptr() as usize + (1 + arguments) * 8);
            self.code[20..20 + NEXT].copy_from_slice(&next);
            // (Where the interpreter leaves how far the script is.)
            self.frame[0] = self.code.as_ptr() as usize + 20;
            self.set(0x48, self.frame.as_ptr() as usize);
            let (record, mut ctx) = fault(self.base + CALL_FAULT, 0);
            ctx.Rsp = self.frame.as_ptr() as u64;
            ctx.R13 = self.page as u64 + 0x90;
            ctx.R14 = arguments as u64;
            ctx.R12 = ctx.R14.wrapping_neg();
            ctx.Rsi = self.frame[0] as u64;
            (record, ctx)
        }

        /// The script reads the third entry of a list that is not there.
        fn reads_no_list(&mut self) -> (EXCEPTION_RECORD, CONTEXT) {
            self.values = vec![7, 0, 0xffff_0000_0000_0003, 9];
            self.set(0x90, self.values.as_ptr() as usize + 3 * 8);
            let (record, mut ctx) = fault(self.base + ENTRY_FAULT, 8);
            ctx.Rsp = self.frame.as_ptr() as u64;
            ctx.R13 = self.page as u64 + 0x90;
            ctx.Rcx = self.values.as_ptr() as u64 + 8;
            ctx.Rdx = 3;
            ctx.Rsi = self.code.as_ptr() as u64 + 30;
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

    /// Bytes of a step whose number is `number`.
    fn step(number: u16) -> [u8; 2] {
        (0..=u16::MAX).map(u16::to_le_bytes).find(|&bytes| super::number(bytes) == number).unwrap()
    }

    /// Two steps as they stand in a script, by the number of the first and the bytes of both: the first with a byte of its own where it has
    /// one, 0x80, which taken for a step's would be none of these.
    fn laid(first: u16, [a, b]: [u8; 2], [c, d]: [u8; 2]) -> [u8; NEXT] {
        if matches!(first, 0x09 | 0x17 | 0x20 | 0x81) { [a, b, 0x80, c, d] } else { [a, b, c, d, 0] }
    }

    fn steps(first: u16, second: u16) -> [u8; NEXT] {
        laid(first, step(first), step(second))
    }

    /// Every step the interpreter has, before every other: 0x212, the entries of its table (title+0x6553900). (Each one's bytes are looked
    /// for once.)
    fn every_pair() -> impl Iterator<Item = (u16, u16, [u8; NEXT])> {
        let bytes: Vec<_> = (0..0x212).map(step).collect();
        (0..0x212 * 0x212usize).map(move |n| (n / 0x212, n % 0x212)).map(move |(first, second)| {
            (first as u16, second as u16, laid(first as u16, bytes[first], bytes[second]))
        })
    }

    /// Every step the interpreter has, before every other: the pairs for which one answer is right are these and no more.
    #[test]
    fn one_answer_is_right_before_these_steps_alone() {
        let all: Vec<_> = every_pair().collect();
        let compared: Vec<u16> = vec![
            0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8,
            0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4,
        ];
        let any: Vec<u16> = (0..0x212).collect();
        for pairs in all.chunks(0x212) {
            let first = pairs[0].0;
            let right: Vec<u16> = pairs.iter().filter(|(_, _, next)| one_answer_is_right(*next)).map(|pair| pair.1).collect();
            let these: &[u16] = match first {
                // Jumps on the answer; ends of the function, with nothing and with the answer.
                0x9f | 0xa0 | 0xa1 | 0xa2 | 0xa3 | 0xa4 | 0x90 | 0x91 => &any,
                // -1 to 9 pushed: a jump on the two compared.
                0x21..=0x2b => &compared,
                // Thrown away, or stored: the function's end with nothing.
                0x80 | 0x09 | 0x17 | 0x18 | 0x19 | 0x1a | 0x1b | 0x1c | 0x1d | 0x1e => &[0x90],
                _ => &[],
            };
            assert_eq!(right, these, "{first:#x}");
        }
        // Those next to them, by name: stored and kept, thrown away twice, stored twice, several thrown away, turned round, a function's
        // end with several, yes made of no, one of two chosen, a call.
        for (first, second) in [
            (0x20, 0x90), (0x80, 0x80), (0x17, 0x17), (0x18, 0x19), (0x09, 0x80), (0x81, 0x90), (0x82, 0x90), (0x92, 0), (0xc5, 0x9f), (0xea, 0x9f), (0x87, 0x90),
        ] {
            assert!(!one_answer_is_right(steps(first, second)), "{first:#x} {second:#x}");
        }
    }

    /// What lies on the script's stack above where its function began, as the interpreter's own steps leave it: after `steps`, with
    /// `values` left by the call. `Err`: how many a step took that were not there.
    fn left_after(values: i32, steps: &[u16]) -> Result<i32, i32> {
        let mut on = values;
        for &step in steps {
            let (takes, puts) = match step {
                0x9f..=0xa4 | 0x80 | 0x09 | 0x17..=0x1e => (1, 0),
                0x21..=0x2b => (0, 1),
                0xa5..=0xc4 => (2, 0),
                // The function ends: back to where it began, and its own answer.
                0x90 => {
                    on = 0;
                    continue;
                }
                0x91 => (1, 1),
                other => panic!("{other:#x} has no place here"),
            };
            if on < takes {
                return Err(takes - on);
            }
            on = if step == 0x91 { 1 } else { on + puts - takes };
        }
        Ok(on)
    }

    /// Whatever the guard answers, held against a method that leaves one value, two, or three (a place in the world), with one 0 in their
    /// stead. It is asked for every pair of steps there is. What passes here is what it answers and no pair more: one let in is found by
    /// its steps, one left out by the number.
    #[test]
    fn what_is_answered_runs_no_step_short() {
        let mut answered = 0;
        for (first, second, next) in every_pair() {
            if !one_answer_is_right(next) {
                continue;
            }
            answered += 1;
            // (Behind a jump on the answer, or the end of the function, the second step is not this call's any more.)
            let both = [first, second];
            let steps = if matches!(first, 0x9f..=0xa4 | 0x90 | 0x91) { &both[..1] } else { &both[..] };
            let left = [1, 2, 3].map(|values| left_after(values, steps));
            if matches!(steps, [.., 0x90 | 0x91]) {
                // The function ends: the same stack, however many there were.
                assert!(left[0].is_ok() && left.iter().all(|one| *one == left[0]), "{steps:x?} {left:?}");
                // (A small number pushed and then the end would hold too: the guard leaves it alone.)
                assert!(!matches!(first, 0x21..=0x2b), "{steps:x?}");
            } else {
                // The script asks: right for one value. A method of three would leave two behind the jump that are not there with one answer:
                // a script would have to take such a one apart first (0x81, 0x82). The jump itself does not show it.
                assert_eq!(left, [Ok(0), Ok(1), Ok(2)], "{steps:x?}");
            }
        }
        // Six jumps on the answer and two ends of the function, before any step; eleven small numbers before 32 jumps on two compared; ten
        // that take one value, before the function's end.
        assert_eq!(answered, 8 * 0x212 + 11 * 32 + 10);
        // Why the others stay a crash: three thrown away or stored one by one, where one is there.
        for several in [[0x80, 0x80, 0x80], [0x18, 0x19, 0x1a]] {
            assert_eq!((left_after(3, &several), left_after(1, &several)), (Ok(0), Err(1)), "{several:x?}");
            assert!(!one_answer_is_right(steps(several[0], several[1])), "{several:x?}");
        }
    }

    #[test]
    fn a_call_on_an_object_that_is_gone_is_answered_no_where_the_script_asks() {
        let mut image = image();
        let base = image.as_ptr() as usize;
        let asks = steps(0x23, 0xa9);
        // The function ends, with nothing or with the answer; the answer is thrown away or stored, and then it ends.
        for next in [steps(0x24, 0xc4), steps(0xa0, 0), steps(0x90, 0), steps(0x91, 0), steps(0x80, 0x90), steps(0x17, 0x90), steps(0x18, 0x90)] {
            let mut script = Script::new(base);
            let (record, mut ctx) = script.calls_on_nothing(3, next);
            assert_eq!(answer(base, &known(), &record, &mut ctx, Instant::now), Some(CALLS), "{next:x?}");
            assert_eq!((script.top(), script.values[1]), (script.values.as_ptr() as usize + 16, 0));
        }
        for arguments in [1, 2, 9, 255] {
            let mut script = Script::new(base);
            let (record, mut ctx) = script.calls_on_nothing(arguments, asks);
            let (rsi, first) = (ctx.Rsi, script.values.as_ptr() as usize + 8);
            assert_eq!(answer(base, &known(), &record, &mut ctx, Instant::now), Some(CALLS));
            assert_eq!((ctx.Rip as usize, ctx.Rsi, ctx.Rbp as usize), (base + AFTER_CALL, rsi, script.page as usize));
            // Its answer alone is on the script's stack, and is 0.
            assert_eq!((script.top(), script.values[1]), (first + 8, 0));
        }

        let mut script = Script::new(base);
        let (record, ctx) = script.calls_on_nothing(4, steps(0x23, 0x23));
        script.refuses(&record, ctx, "the answer is not asked for");
        for next in [steps(0x80, 0x80), steps(0x80, 0x23), steps(0x18, 0x19), steps(0x81, 0x90), steps(0x92, 0)] {
            let (record, ctx) = script.calls_on_nothing(4, next);
            script.refuses(&record, ctx, "more than one may be missing");
        }
        let (mut record, ctx) = script.calls_on_nothing(4, asks);
        let registers: [(&str, fn(&mut CONTEXT)); 8] = [
            ("an object", |c| c.R15 = 8),
            ("no arguments", |c| (c.R14, c.R12) = (0, 0)),
            ("too many", |c| (c.R14, c.R12) = (256, 256u64.wrapping_neg())),
            ("another count", |c| (c.R14, c.R12) = (3, 3u64.wrapping_neg())),
            ("r12", |c| c.R12 += 1),
            ("r13", |c| c.R13 += 8),
            ("rsi", |c| c.Rsi += 1),
            ("no frame", |c| c.Rsp = 0),
        ];
        for (what, spoil) in registers {
            let mut other = ctx;
            spoil(&mut other);
            script.refuses(&record, other, what);
        }
        record.ExceptionInformation[1] = 8;
        script.refuses(&record, ctx, "another address");
        record.ExceptionInformation[1] = 0;
        for at in [CALL, CALL_FAULT, AFTER_CALL, AFTER_CALL + 11] {
            image[at] ^= 1;
            script.refuses(&record, ctx, "other code");
            image[at] ^= 1;
        }
        script.protect(PAGE_READONLY);
        script.refuses(&record, ctx, "a stack that cannot be written");
        script.protect(PAGE_READWRITE);
        assert_eq!(answer(base, &known(), &record, &mut { ctx }, Instant::now), Some(CALLS));
    }

    /// As a player's report had it: asked for twice, there the first time alone.
    #[test]
    fn a_part_that_went_between_two_looks_is_one_that_is_not_there() {
        let mut image = image();
        let base = image.as_ptr() as usize;
        let gone = || {
            let (record, mut ctx) = fault(base + PART_FAULT, IN_PART);
            (ctx.Rsi, ctx.Rsp, ctx.Rcx) = (0x9000, 0x7000, 0x5000);
            (record, ctx)
        };
        let (mut record, ctx) = gone();
        let mut went = ctx;
        assert_eq!(answer(base, &known(), &record, &mut went, Instant::now), Some(PARTS));
        assert_eq!((went.Rip as usize, went.Rsi, went.Rsp), (base + NO_PART, ctx.Rsi, ctx.Rsp));
        let refuses = |record: &EXCEPTION_RECORD, mut ctx: CONTEXT| {
            let rip = ctx.Rip;
            answer(base, &known(), record, &mut ctx, Instant::now).is_none() && ctx.Rip == rip
        };
        assert!(refuses(&record, CONTEXT { Rax: 8, ..ctx }), "something is there");
        record.ExceptionInformation[1] = 0xa4;
        assert!(refuses(&record, ctx), "another address");
        record.ExceptionInformation[1] = IN_PART;
        for at in [PART, NO_PART, PART + 58] {
            image[at] ^= 1;
            assert!(refuses(&record, ctx), "other code");
            image[at] ^= 1;
        }
        assert!(!refuses(&record, ctx));
    }

    #[test]
    fn an_entry_of_a_list_that_is_not_there_is_0() {
        let mut image = image();
        let base = image.as_ptr() as usize;
        let mut script = Script::new(base);
        let (mut record, ctx) = script.reads_no_list();
        let registers: [(&str, fn(&mut CONTEXT)); 7] = [
            ("a list", |c| c.Rax = 8),
            ("rcx", |c| c.Rcx += 8),
            ("rdx", |c| c.Rdx = 4),
            ("r13", |c| c.R13 += 8),
            ("rsi", |c| c.Rsi = 0),
            ("rsp", |c| c.Rsp += 8),
            ("no frame", |c| c.Rsp = 0),
        ];
        for (what, spoil) in registers {
            let mut other = ctx;
            spoil(&mut other);
            script.refuses(&record, other, what);
        }
        record.ExceptionInformation[1] = 0;
        script.refuses(&record, ctx, "another address");
        record.ExceptionInformation[1] = 8;
        script.values[1] = 1;
        script.refuses(&record, ctx, "something on its stack");
        script.values[1] = 0;
        for at in [ENTRY, ENTRY_FAULT, AFTER_ENTRY, AFTER_ENTRY + 9] {
            image[at] ^= 1;
            script.refuses(&record, ctx, "other code");
            image[at] ^= 1;
        }
        let (mut on, top) = (ctx, script.top());
        assert_eq!(answer(base, &known(), &record, &mut on, Instant::now), Some(ENTRIES));
        // The title's own step there takes the number off its stack.
        assert_eq!((on.Rip as usize, on.Rsi, script.top()), (base + AFTER_ENTRY, ctx.Rsi, top));
        assert_eq!(script.values, [7, 0, 0xffff_0000_0000_0003, 9]);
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
        // A call that is left alone: and what the script does next.
        for (next, says) in [(steps(0x80, 0x23), "step 0x80 and 0x23"), (steps(0x81, 0x35), "step 0x81 and 0x35"), (steps(0x35, 0x80), "step 0x35")] {
            let (record, ctx) = script.calls_on_nothing(3, next);
            assert!(!recover_as(&record, &mut { ctx }, &known()));
            let report = for_the_report(&record, &ctx).unwrap();
            assert!(report.ends_with(&format!("at 0x14\n  a call on the object at 0x0, with 3 arguments; the script goes on with {says}")), "{report}");
        }
        // An answer to a script names it.
        let (record, mut ctx) = script.reads_no_list();
        assert!(recover_as(&record, &mut ctx, &known()));
        let said = script_guard_notice().unwrap();
        assert!(said.contains("missing list 1 times") && said.contains("last in the script 0x6c653e50 at 0x1e"), "{said}");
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
            let places = [(LOAD, 15), (BRANCH, 22), (SEARCH, 9), (NO_MATCH, 21), (CALL, 45), (CALL_FAULT, 9)];
            for (at, len) in places.into_iter().chain([(AFTER_CALL, 12), (ENTRY, 37), (AFTER_ENTRY, 10), (PART, 59)]) {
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
        for (at, code) in [
            (LOAD, KNOWN.load),
            (BRANCH, KNOWN.branch),
            (SEARCH, KNOWN.search),
            (NO_MATCH, KNOWN.no_match),
            (CALL, KNOWN.call),
            (CALL_FAULT, KNOWN.class_read),
            (AFTER_CALL, KNOWN.after_call),
            (ENTRY, KNOWN.entry),
            (AFTER_ENTRY, KNOWN.after_entry),
            (PART, KNOWN.part),
        ] {
            assert!(code.is(in_file(&file, at, code.length()).unwrap()), "{at:#x}");
        }
    }
}
