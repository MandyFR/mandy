//! A script's method call on an object that is gone (build b99f876b), answered "no" instead of
//! ending the game. On by default, `LEONIDA_NATIVE_SCRIPT_NULL=0` leaves the crash.
//!
//! The title's script interpreter reads a called object's class at `+0x3de5cea` without looking
//! whether there is an object. Mission scripts whose object is gone by then end the game there
//! (three scripts seen, each at the same place of its script every time). Where the
//! script's next steps show that one answer is right ([`one_answer_is_right`]), a call without an object
//! is given the answer 0: the arguments are taken off the script's stack but for the first slot, which is
//! the missing object itself and so already 0, and the interpreter goes on as after any call. The script
//! then takes the way it has for "no". Every other call is left alone, and the log says which steps
//! follow it: how many answers it has is not known there, and one too few would do harm.
//!
//! The place, the stack's layout and the way back in are those of an earlier port 0.8.1's guard for one such
//! call (`parachute_guard.rs`, GPL-3.0-or-later); the reading of the next steps is an earlier port's
//! (`leonida-native-loader` `script_null.rs`, GPL-3.0-or-later).
//!
//! An entry read from a list that is not there (`+0x3de39f1`) ended the game too, before the world
//! was loaded (one player). For a number past a list's end the interpreter answers 0 there and goes
//! on; a list that is not there is answered like one with nothing in it.
//!
//! A field read from an object that is not there (thirty steps of the interpreter, all made alike:
//! `mov rcx, [rax - 8] ; mov ecx, [rcx + rdx + 8]`) ended the game at a call for a car with the
//! phone (one player, four times). It is answered 0 too: the missing object lies as a 0 in the very
//! place the field goes to. A field written to one is written nowhere, and the script goes on.

use crate::crash::diagnostic_read;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_RECORD, WriteProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// `mov rdi, [r15] ; mov rcx, rdi ; vzeroupper`: the object's class read.
const READ: (usize, [u8; 9]) = (0x3de_5cea, [0x49, 0x8b, 0x3f, 0x48, 0x89, 0xf9, 0xc5, 0xf8, 0x77]);
/// Where the interpreter goes on after a call: `lea r12, [the steps' table] ; jmp`.
const GO_ON: (usize, [u8; 12]) = (0x3de_5e47, [0x4c, 0x8d, 0x25, 0xb2, 0xda, 0x76, 0x02, 0xe9, 0xd2, 0x37, 0, 0]);
/// `cmp edx, [rax + 8] ; jae ; imul edx, [rax + 16]`: a list's length read, for an entry of it.
const LIST: (usize, [u8; 9]) = (0x3de_39f1, [0x3b, 0x50, 0x08, 0x73, 0x11, 0x0f, 0xaf, 0x50, 0x10]);
/// Where the interpreter goes on after an entry: `add qword ptr [r13], -8 ; jmp`.
const AFTER_LIST: (usize, [u8; 10]) = (0x3de_82f7, [0x49, 0x83, 0x45, 0, 0xf8, 0xe9, 0x24, 0x13, 0, 0]);
/// The script interpreter's own code.
const INTERPRETER: std::ops::Range<usize> = 0x3de_2550..0x3de_9bab;
/// The most arguments a call may have here (the count is a byte of the step).
const MOST_ARGS: u64 = 255;

pub(crate) fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    let mut b = [0; N];
    diagnostic_read(at, &mut b).then_some(b)
}

fn word(base: usize, offset: usize) -> Option<usize> {
    Some(usize::from_le_bytes(read(base.checked_add(offset)?)?))
}

/// The number of the step whose two bytes are `b`, as the interpreter finds it (`+0x3de2671`).
fn step(b: [u8; 2]) -> u16 {
    u16::from_le_bytes(b).wrapping_mul(0x3315)
}

/// What is read of the script's next steps: a step's number, a byte of its own at the most, and the number of the one behind it.
const NEXT: usize = 5;

/// The numbers of the two steps at `next`; the second behind one alone whose length is known here.
fn next_steps(next: [u8; NEXT]) -> (u16, Option<u16>) {
    let at = |at: usize| step([next[at], next[at + 1]]);
    let second = match at(0) {
        0x18..=0x1e | 0x21..=0x2b | 0x80 => Some(at(2)),
        0x09 | 0x17 | 0x20 | 0x81 => Some(at(3)),
        _ => None,
    };
    (at(0), second)
}

/// Whether a single 0 is the right answer of the call before the steps at `next`: the same steps as in the Stable, for the reasons
/// given there (`leonida-loader`, `script_guard.rs`). A jump on the answer, or on it and a small number compared (32 such jumps); the
/// function ends (`0x90`, `0x91`), which puts the stack back whatever lies on it; or one value is thrown away or stored and then it ends.
fn one_answer_is_right(next: [u8; NEXT]) -> bool {
    matches!(
        next_steps(next),
        (0x9f..=0xa4 | 0x90 | 0x91, _) | (0x21..=0x2b, Some(0xa5..=0xc4)) | (0x80 | 0x09 | 0x17..=0x1e, Some(0x90))
    )
}

/// Whether `LEONIDA_NATIVE_SCRIPT_NULL` (its value) leaves the crash.
fn off(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "0")
}

pub(crate) fn turned_off() -> bool {
    off(std::env::var_os("LEONIDA_NATIVE_SCRIPT_NULL").as_deref())
}

/// Where the title is mapped; nought: such a call is left to crash.
static TITLE: AtomicUsize = AtomicUsize::new(0);

/// Has such calls answered in the title mapped at `base`, the build these places are of; whether it does.
pub fn answer_gone_objects(base: usize) -> bool {
    let on = !turned_off() && read(base + READ.0) == Some(READ.1) && read(base + GO_ON.0) == Some(GO_ON.1);
    TITLE.store(if on { base } else { 0 }, Relaxed);
    on
}

/// Answers such a call and lets the thread go on: whether it did.
pub(crate) fn recover(record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if record.ExceptionCode != EXCEPTION_ACCESS_VIOLATION {
        return false;
    }
    if (ctx.Rip as usize).checked_sub(LIST.0).is_some_and(|base| base != 0 && base == TITLE.load(Relaxed)) {
        return recover_list(TITLE.load(Relaxed), record, ctx);
    }
    if recover_field(TITLE.load(Relaxed), record, ctx) || recover_write(TITLE.load(Relaxed), record, ctx) {
        return true;
    }
    if ctx.R15 != 0 {
        return false;
    }
    let Some(base) = (ctx.Rip as usize).checked_sub(READ.0) else { return false };
    base == TITLE.load(Relaxed) && recover_at(base, record, ctx)
}

fn recover_at(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if record.NumberParameters != 2
        || record.ExceptionInformation[..2] != [0, 0]
        || ctx.R15 != 0
        || !(1..=MOST_ARGS).contains(&ctx.R14)
        || base == 0
        || base.checked_add(READ.0) != Some(ctx.Rip as usize)
        || read(base + READ.0) != Some(READ.1)
        || read(base + GO_ON.0) != Some(GO_ON.1)
    {
        return false;
    }
    let Some(call) = call_of(ctx) else { return false };
    let (kind, method, at, script) = (ctx.Rbx as u32, ctx.Rbp as u32, call.at, call.script);
    if !one_answer_is_right(call.next) {
        tracing::warn!("script {script:#010x}: method {method} of type {kind:#x} called at {at:#x} on an object that is gone, left to crash: {}", goes_on(call.next));
        return false;
    }
    let top = call.args + 8;
    let mut wrote = 0;
    // SAFETY: the kernel checks the place, which was read above as the script stack's top; the
    // new top is inside the arguments it held.
    let ok = unsafe { WriteProcessMemory(GetCurrentProcess(), ctx.R13 as *mut _, (&raw const top).cast(), 8, &mut wrote) };
    if ok == 0 || wrote != 8 {
        return false;
    }
    ctx.Rbp = call.vm as u64;
    ctx.Rdi = ctx.R14 * 8;
    ctx.Rip = (base + GO_ON.0) as u64;
    static SEEN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(script, at)) {
        seen.push((script, at));
        tracing::warn!("script {script:#010x}: method {method} of type {kind:#x} called at {at:#x} on an object that is gone, answered 0 (LEONIDA_NATIVE_SCRIPT_NULL)");
    }
    true
}

/// Answers 0 for an entry of a list that is not there, in the entry's place on the script's stack, as
/// the interpreter does for a number past a list's end. Whether it did.
fn recover_list(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if record.NumberParameters != 2
        || record.ExceptionInformation[..2] != [0, 8]
        || ctx.Rax != 0
        || base.checked_add(LIST.0) != Some(ctx.Rip as usize)
        || read(base + LIST.0) != Some(LIST.1)
        || read(base + AFTER_LIST.0) != Some(AFTER_LIST.1)
    {
        return false;
    }
    // The stack's top, two places above the list, which lies there as the 0 it is: so the answer is already in its place.
    let place = ctx.Rcx as usize;
    if word(ctx.R13 as usize, 0) != place.checked_add(16) || word(place, 0) != Some(0) {
        return false;
    }
    let program = word(ctx.Rsp as usize, 0x50);
    let script = program.and_then(|p| read(p.checked_add(0x10)?)).map_or(0, u32::from_le_bytes);
    let at = program.and_then(|p| (ctx.Rsi as usize).checked_sub(word(p, 0xe8)?)).unwrap_or(0);
    ctx.Rip = (base + AFTER_LIST.0) as u64;
    static SEEN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.contains(&(script, at)) {
        seen.push((script, at));
        tracing::warn!("script {script:#010x}: entry {} read at {at:#x} of a list that is not there, answered 0 (LEONIDA_NATIVE_SCRIPT_NULL)", ctx.Rdx as u32);
    }
    true
}

/// The length of a step's `mov`, `movzx` or `movsx` of a number into `rcx` from `[rcx + rdx + n]`, and `n`.
fn field_read(b: [u8; 5]) -> Option<(u64, usize)> {
    let opcode = match b {
        [0x0f, 0xb6 | 0xb7 | 0xbe | 0xbf, ..] | [0x48, 0x8b, ..] => 2,
        [0x8b, ..] => 1,
        _ => return None,
    };
    match b[opcode..] {
        [0x0c, 0x11, ..] => Some((opcode as u64 + 2, 0)),
        [0x4c, 0x11, n, ..] if n < 0x80 => Some((opcode as u64 + 3, n.into())),
        _ => None,
    }
}

/// The length of a step's `mov` of a number to `[object + field + n]`, `n`, and which registers hold the object and the field. (Not those that go on
/// to note where an object was written: that is by the address.)
fn field_write(b: [u8; 6]) -> Option<(u64, usize, Holds)> {
    let (opcode, near, far, holds) = match b {
        [0x88, ..] => (1, [0x0c, 0x10], [0x4c, 0x10], Holds::RaxRdx),
        [0x66, 0x42, 0x89, ..] => (3, [0x0c, 0x02], [0x4c, 0x02], Holds::RdxR8),
        [0x42, 0x89, ..] => (2, [0x0c, 0x02], [0x4c, 0x02], Holds::RdxR8),
        [0x4a, 0x89, ..] => (2, [0x14, 0x01], [0x54, 0x01], Holds::RcxR8),
        _ => return None,
    };
    let rest = &b[opcode..];
    if rest[..2] == near {
        return Some((opcode as u64 + 2, 0, holds));
    }
    let n = *rest.get(2)?;
    (rest[..2] == far && n < 0x80).then_some((opcode as u64 + 3, n.into(), holds))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holds {
    RaxRdx,
    RdxR8,
    RcxR8,
}

/// Leaves out what a script writes to a field of an object that is not there. Whether it did.
fn recover_write(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let rip = ctx.Rip as usize;
    if base == 0 || record.NumberParameters != 2 || !rip.checked_sub(base).is_some_and(|at| INTERPRETER.contains(&at)) {
        return false;
    }
    let Some((length, field, holds)) = read(rip).and_then(field_write) else { return false };
    let (object, index) = match holds {
        Holds::RaxRdx => (ctx.Rax, ctx.Rdx),
        Holds::RdxR8 => (ctx.Rdx, ctx.R8),
        Holds::RcxR8 => (ctx.Rcx, ctx.R8),
    };
    if object != 0 || index > 0xffff || record.ExceptionInformation[..2] != [1, index as usize + field] {
        return false;
    }
    // The object lies below what is written on the script's stack; the step takes both off by itself.
    if word(ctx.R13 as usize, 0).and_then(|top| word(top.checked_sub(16)?, 0)) != Some(0) {
        return false;
    }
    ctx.Rip += length;
    said(ctx, "written", index as usize + field, "left out");
    true
}

/// Says the first time what became of a field at a place in a script.
fn said(ctx: &CONTEXT, what: &str, field: usize, so: &str) {
    let program = word(ctx.Rsp as usize, 0x50);
    let script = program.and_then(|p| read(p.checked_add(0x10)?)).map_or(0, u32::from_le_bytes);
    let at = program.and_then(|p| (ctx.Rsi as usize).checked_sub(word(p, 0xe8)?)).unwrap_or(0);
    static SEEN: std::sync::Mutex<Vec<(u32, usize)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() < 200 && !seen.contains(&(script, at)) {
        seen.push((script, at));
        tracing::warn!("script {script:#010x}: field {field:#x} {what} at {at:#x} of an object that is not there, {so} (LEONIDA_NATIVE_SCRIPT_NULL)");
    }
}

/// Answers 0 for a field of an object that is not there. Whether it did.
fn recover_field(base: usize, record: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let rip = ctx.Rip as usize;
    if base == 0 || record.NumberParameters != 2 || ctx.Rcx != 0 || !rip.checked_sub(base).is_some_and(|at| INTERPRETER.contains(&at)) {
        return false;
    }
    let Some((length, field)) = read(rip).and_then(field_read) else { return false };
    // (The number of the field is two bytes of the step at the most.)
    if ctx.Rdx > 0xffff || record.ExceptionInformation[..2] != [0, ctx.Rdx as usize + field] {
        return false;
    }
    // The object is the last thing on the script's stack, where the answer goes.
    let top = ctx.Rax as usize;
    if word(ctx.R13 as usize, 0) != Some(top) || top.checked_sub(8).and_then(|place| word(place, 0)) != Some(0) {
        return false;
    }
    // (`rcx` is the answer as it stands.)
    ctx.Rip += length;
    said(ctx, "read", ctx.Rdx as usize + field, "answered 0");
    true
}

/// What the script does next, for the log.
fn goes_on(next: [u8; NEXT]) -> String {
    let (first, second) = next_steps(next);
    format!("the script goes on with step {first:#x}{}", second.map_or(String::new(), |second| format!(" and {second:#x}")))
}

/// A call as the interpreter holds it: the script's state, the first argument's address, the
/// script's number and the place in it, and its next steps.
struct Call {
    vm: usize,
    args: usize,
    script: u32,
    at: usize,
    next: [u8; NEXT],
}

fn call_of(ctx: &CONTEXT) -> Option<Call> {
    let program = word(ctx.Rsp as usize, 0x50)?;
    let vm = word(ctx.Rsp as usize, 0x58)?;
    let pc = ctx.Rsi as usize;
    if vm.checked_add(0x90)? != ctx.R13 as usize || word(word(vm, 0x48)?, 0)? != pc {
        return None;
    }
    let args = word(vm, 0x90)?.checked_sub(ctx.R14 as usize * 8)?;
    if !args.is_multiple_of(8) || word(args, 0)? != 0 {
        return None;
    }
    Some(Call {
        vm,
        args,
        script: u32::from_le_bytes(read(program.checked_add(0x10)?)?),
        at: pc.checked_sub(word(program, 0xe8)?)?,
        next: read(pc)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes of the step `number`.
    fn bytes_of(number: u16) -> [u8; 2] {
        (0..=u16::MAX).map(u16::to_le_bytes).find(|&bytes| step(bytes) == number).unwrap()
    }

    /// Two steps as they stand in a script, by the number of the first and the bytes of both: the first with a byte of its own where it has
    /// one, 0x80, which taken for a step's would be none of these.
    fn laid(first: u16, [a, b]: [u8; 2], [c, d]: [u8; 2]) -> [u8; NEXT] {
        if matches!(first, 0x09 | 0x17 | 0x20 | 0x81) { [a, b, 0x80, c, d] } else { [a, b, c, d, 0] }
    }

    fn steps(first: u16, second: u16) -> [u8; NEXT] {
        laid(first, bytes_of(first), bytes_of(second))
    }

    /// Every step the interpreter has, before every other: 0x212, the entries of its table (title+0x6553900). (Each one's bytes are looked
    /// for once.)
    fn every_pair() -> impl Iterator<Item = (u16, u16, [u8; NEXT])> {
        let bytes: Vec<_> = (0..0x212).map(bytes_of).collect();
        (0..0x212 * 0x212usize).map(move |n| (n / 0x212, n % 0x212)).map(move |(first, second)| {
            (first as u16, second as u16, laid(first as u16, bytes[first], bytes[second]))
        })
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
    fn one_answer_is_right_before_these_steps_alone() {
        // The two scripts whose steps are known: a jump on the answer, and 2 pushed and compared.
        assert!(one_answer_is_right([0x20, 0xa6, 0xc7, 0x7a, 0]));
        assert!(one_answer_is_right([0x57, 0x14, 0x45, 0x4c, 0]));
        assert_eq!((step([0x57, 0x14]), step([0x45, 0x4c]), step([0x20, 0xa6])), (0x23, 0xa9, 0xa0));
        assert!(!one_answer_is_right([0; NEXT]));
        // Each kind, and the numbers beside it. (The reasons and every pair: the Stable's test of the same name.)
        for (first, second, right) in [
            (0x9e, 0x90, false), (0x9f, 0x23, true), (0xa4, 0x23, true), (0xa5, 0x23, false),
            (0x20, 0xa9, false), (0x21, 0xa5, true), (0x2b, 0xc4, true), (0x2c, 0xa9, false),
            (0x23, 0xa4, false), (0x23, 0xb5, true), (0x23, 0xb6, true), (0x23, 0xc4, true), (0x23, 0xc5, false), (0x23, 0x23, false),
            (0x8f, 0x23, false), (0x90, 0x23, true), (0x91, 0x23, true), (0x92, 0x23, false),
            (0x80, 0x90, true), (0x80, 0x8f, false), (0x80, 0x91, false), (0x80, 0x80, false), (0x80, 0x23, false), (0x81, 0x90, false), (0x7f, 0x90, false),
            (0x08, 0x90, false), (0x09, 0x90, true), (0x0a, 0x90, false), (0x16, 0x90, false), (0x17, 0x90, true), (0x18, 0x90, true), (0x1e, 0x90, true),
            (0x1f, 0x90, false), (0x20, 0x90, false), (0x17, 0x17, false), (0x18, 0x19, false), (0x17, 0x91, false),
        ] {
            assert_eq!(one_answer_is_right(steps(first, second)), right, "{first:#x} {second:#x}");
        }
    }

    #[test]
    fn the_log_says_what_the_script_goes_on_with() {
        assert_eq!(goes_on(steps(0x80, 0x23)), "the script goes on with step 0x80 and 0x23");
        assert_eq!(goes_on(steps(0x81, 0x35)), "the script goes on with step 0x81 and 0x35");
        assert_eq!(goes_on(steps(0x35, 0x80)), "the script goes on with step 0x35");
    }

    #[test]
    fn on_unless_0() {
        assert!(!off(None));
        assert!(!off(Some("1".as_ref())));
        assert!(off(Some("0".as_ref())));
    }

    #[test]
    fn a_tested_call_without_an_object_is_answered_and_others_are_left() {
        let gap = GO_ON.0 - READ.0;
        let mut image = vec![0u8; gap + GO_ON.1.len()];
        image[..READ.1.len()].copy_from_slice(&READ.1);
        image[gap..].copy_from_slice(&GO_ON.1);
        let base = image.as_ptr() as usize - READ.0;
        let mut code = [0u8, 0, 0, 0, 0x57, 0x14, 0x45, 0x4c, 0];
        let first = code.as_mut_ptr();
        let pc = first as usize + 4;
        // SAFETY: a byte of `code`, which outlives every call.
        let step = |b: u8| unsafe { std::ptr::write_volatile(first.add(4), b) };
        let mut program = [0usize; 30];
        program[2] = 0x1234_5678;
        program[0xe8 / 8] = first as usize;
        let frame = [pc];
        let stack = [123usize, 0, 7, 8, 9, 10];
        let full = stack.as_ptr().wrapping_add(6) as usize;
        let mut vm = [0usize; 19];
        vm[0x48 / 8] = frame.as_ptr() as usize;
        vm[0x90 / 8] = full;
        let mut rsp = [0usize; 12];
        rsp[0x50 / 8] = program.as_ptr() as usize;
        rsp[0x58 / 8] = vm.as_ptr() as usize;
        // SAFETY: plain numbers, pointers and byte arrays.
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + READ.0) as u64;
        ctx.Rsp = rsp.as_ptr() as u64;
        ctx.R13 = vm.as_mut_ptr().wrapping_add(0x90 / 8) as u64;
        ctx.R14 = 5;
        ctx.Rsi = pc as u64;
        record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        record.NumberParameters = 2;

        // Its answer not tested, a write, no arguments, an object there: left.
        step(0);
        assert!(!recover_at(base, &record, &mut ctx));
        step(0x57);
        record.ExceptionInformation[0] = 1;
        assert!(!recover_at(base, &record, &mut ctx));
        record.ExceptionInformation[0] = 0;
        ctx.R14 = 0;
        assert!(!recover_at(base, &record, &mut ctx));
        ctx.R14 = 4;
        assert!(!recover_at(base, &record, &mut ctx));
        ctx.R14 = 5;
        image[gap] ^= 1;
        assert!(!recover_at(base, &record, &mut ctx));
        image[gap] ^= 1;
        // SAFETY: read as the kernel wrote it, if it did.
        let top = || unsafe { std::ptr::read_volatile(vm.as_ptr().add(0x90 / 8)) };
        assert_eq!(top(), full);

        assert!(recover_at(base, &record, &mut ctx));
        assert_eq!(top(), full - 4 * 8);
        assert_eq!((ctx.Rip as usize, ctx.Rbp as usize, ctx.Rsi as usize), (base + GO_ON.0, vm.as_ptr() as usize, pc));
        assert_eq!(stack, [123, 0, 7, 8, 9, 10]);
    }

    #[test]
    fn a_field_s_read_is_known_by_its_bytes() {
        // All the ways the interpreter has, and what they are not.
        let known = [
            ([0x0f, 0xb6, 0x4c, 0x11, 0x08], (5, 8)),
            ([0x0f, 0xbf, 0x0c, 0x11, 0xe9], (4, 0)),
            ([0x8b, 0x4c, 0x11, 0x18, 0xe9], (4, 0x18)),
            ([0x8b, 0x0c, 0x11, 0xe9, 0], (3, 0)),
            ([0x48, 0x8b, 0x4c, 0x11, 0x18], (5, 0x18)),
            ([0x48, 0x8b, 0x0c, 0x11, 0x48], (4, 0)),
        ];
        assert!(known.iter().all(|&(b, is)| field_read(b) == Some(is)));
        // A write, another register, another address.
        assert!([[0x89, 0x0c, 0x11, 0, 0], [0x8b, 0x14, 0x11, 0, 0], [0x8b, 0x4c, 0x10, 8, 0], [0x8b, 0x4c, 0x11, 0xf8, 0]].iter().all(|&b| field_read(b).is_none()));
    }

    #[test]
    fn a_field_s_write_is_known_by_its_bytes_and_left_out() {
        let known = [
            ([0x88, 0x0c, 0x10, 0xe9, 0, 0], (3, 0, Holds::RaxRdx)),
            ([0x88, 0x4c, 0x10, 0x08, 0x49, 0], (4, 8, Holds::RaxRdx)),
            ([0x66, 0x42, 0x89, 0x0c, 0x02, 0xe9], (5, 0, Holds::RdxR8)),
            ([0x66, 0x42, 0x89, 0x4c, 0x02, 0x18], (6, 0x18, Holds::RdxR8)),
            ([0x42, 0x89, 0x0c, 0x02, 0xe9, 0], (4, 0, Holds::RdxR8)),
            ([0x42, 0x89, 0x4c, 0x02, 0x08, 0xe9], (5, 8, Holds::RdxR8)),
            ([0x4a, 0x89, 0x14, 0x01, 0xe9, 0], (4, 0, Holds::RcxR8)),
            ([0x4a, 0x89, 0x54, 0x01, 0x18, 0xe9], (5, 0x18, Holds::RcxR8)),
        ];
        assert!(known.iter().all(|&(b, is)| field_write(b) == Some(is)));
        // Those that note where an object was written, and a read.
        assert!([[0x48, 0x89, 0x14, 0x08, 0, 0], [0x48, 0x89, 0x54, 0x08, 8, 0], [0x0f, 0xb6, 0x4c, 0x11, 8, 0]].iter().all(|&b| field_write(b).is_none()));

        const AT: usize = 0x3de_5f4f;
        let image = [0x42u8, 0x89, 0x4c, 0x02, 0x08, 0xe9, 0, 0];
        let base = image.as_ptr() as usize - AT;
        let mut stack = [7usize, 0, 5];
        let top = [stack.as_mut_ptr().wrapping_add(3) as usize];
        // SAFETY: plain numbers, pointers and byte arrays.
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + AT) as u64;
        ctx.R13 = top.as_ptr() as u64;
        ctx.R8 = 0x28;
        record.NumberParameters = 2;
        // A read, another address, an object that is there, a stack that has one: left.
        record.ExceptionInformation[1] = 0x30;
        assert!(!recover_write(base, &record, &mut ctx));
        record.ExceptionInformation[..2].copy_from_slice(&[1, 0x31]);
        assert!(!recover_write(base, &record, &mut ctx));
        record.ExceptionInformation[1] = 0x30;
        ctx.Rdx = 0x1000;
        assert!(!recover_write(base, &record, &mut ctx));
        ctx.Rdx = 0;
        // SAFETY: the middle place of `stack`, which outlives every call.
        let object = |n: usize| unsafe { std::ptr::write_volatile((top[0] - 16) as *mut usize, n) };
        object(1);
        assert!(!recover_write(base, &record, &mut ctx));
        object(0);
        assert!(!recover_write(base + 0x10_0000, &record, &mut ctx) && !recover_write(0, &record, &mut ctx));
        assert_eq!(ctx.Rip as usize, base + AT);
        assert!(recover_write(base, &record, &mut ctx));
        assert_eq!((ctx.Rip as usize, stack), (base + AT + 5, [7, 0, 5]));
    }

    #[test]
    fn a_field_of_an_object_that_is_not_there_is_0() {
        const AT: usize = 0x3de_8e27;
        let mut image = [0x0fu8, 0xb6, 0x4c, 0x11, 0x08, 0xe9, 0, 0];
        let base = image.as_mut_ptr() as usize - AT;
        let mut stack = [7usize, 0];
        let top = [stack.as_mut_ptr().wrapping_add(2) as usize];
        let program = [0usize; 30];
        let mut rsp = [0usize; 12];
        rsp[0x50 / 8] = program.as_ptr() as usize;
        // SAFETY: plain numbers, pointers and byte arrays.
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + AT) as u64;
        ctx.Rsp = rsp.as_ptr() as u64;
        ctx.R13 = top.as_ptr() as u64;
        ctx.Rax = top[0] as u64;
        ctx.Rdx = 0x115;
        record.NumberParameters = 2;

        // Another address, a write, an object that is there, and a stack that is not the script's: left.
        record.ExceptionInformation = [0; 15];
        assert!(!recover_field(base, &record, &mut ctx));
        record.ExceptionInformation[..2].copy_from_slice(&[1, 0x11d]);
        assert!(!recover_field(base, &record, &mut ctx));
        record.ExceptionInformation[0] = 0;
        ctx.Rcx = 0x1000;
        assert!(!recover_field(base, &record, &mut ctx));
        ctx.Rcx = 0;
        // SAFETY: the last place of `stack`, which outlives every call.
        let object = |n: usize| unsafe { std::ptr::write_volatile((top[0] - 8) as *mut usize, n) };
        object(1);
        assert!(!recover_field(base, &record, &mut ctx));
        object(0);
        ctx.Rax -= 8;
        assert!(!recover_field(base, &record, &mut ctx));
        ctx.Rax += 8;
        // The same bytes outside the interpreter, and no title: left.
        assert!(!recover_field(base + 0x10_0000, &record, &mut ctx) && !recover_field(0, &record, &mut ctx));
        assert_eq!(ctx.Rip as usize, base + AT);

        assert!(recover_field(base, &record, &mut ctx));
        assert_eq!((ctx.Rip as usize, ctx.Rcx, stack[0]), (base + AT + 5, 0, 7));
    }

    #[test]
    fn an_entry_of_a_list_that_is_not_there_is_0() {
        let gap = AFTER_LIST.0 - LIST.0;
        let mut image = vec![0u8; gap + AFTER_LIST.1.len()];
        image[..LIST.1.len()].copy_from_slice(&LIST.1);
        image[gap..].copy_from_slice(&AFTER_LIST.1);
        let base = image.as_ptr() as usize - LIST.0;
        let mut stack = [7usize, 0, 3, 9];
        let top = [stack.as_ptr().wrapping_add(3) as usize];
        let mut program = [0usize; 30];
        program[2] = 0x1234_5678;
        let mut rsp = [0usize; 12];
        rsp[0x50 / 8] = program.as_ptr() as usize;
        // SAFETY: plain numbers, pointers and byte arrays.
        let (mut ctx, mut record): (CONTEXT, EXCEPTION_RECORD) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
        ctx.Rip = (base + LIST.0) as u64;
        ctx.Rsp = rsp.as_ptr() as u64;
        ctx.R13 = top.as_ptr() as u64;
        ctx.Rcx = stack.as_ptr().wrapping_add(1) as u64;
        ctx.Rdx = 3;
        record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        record.NumberParameters = 2;

        // Another place than a missing list's length, a list that is there, and other steps: left.
        assert!(!recover_list(base, &record, &mut ctx));
        record.ExceptionInformation[1] = 8;
        ctx.Rax = 8;
        assert!(!recover_list(base, &record, &mut ctx));
        ctx.Rax = 0;
        stack[1] = 1;
        std::hint::black_box(&mut stack);
        assert!(!recover_list(base, &record, &mut ctx));
        stack[1] = 0;
        std::hint::black_box(&mut stack);
        image[gap] ^= 1;
        std::hint::black_box(&mut image);
        assert!(!recover_list(base, &record, &mut ctx));
        image[gap] ^= 1;
        std::hint::black_box(&mut image);
        assert_eq!(ctx.Rip as usize, base + LIST.0);

        assert!(recover_list(base, &record, &mut ctx));
        assert_eq!((ctx.Rip as usize, stack), (base + AFTER_LIST.0, [7, 0, 3, 9]));
    }
}
