//! Names the faulting code when title code crashes.
//!
//! A vectored handler sees every exception first, so it only prints the
//! kinds that end a process (access violations and the like, and
//! breakpoints: titles assert with `int3`, fatal without a debugger) as
//! first-chance, since a handler may still take them (ntdll's loader does
//! with its own probes). What nobody handles, of any kind (an uncaught C++
//! exception too), is reported from the unhandled-exception filter
//! (`report_unhandled`, which the runtime calls ahead of the title's own)
//! and appended to the crash log, with the title's last debug output, which
//! often states the reason. Panics of ours go to the crash log too.
//!
//! Heap corruption (`0xC0000374`) is the exception: the unhandled filter
//! does not run for it, and the damaged heap cannot be used to describe it,
//! so the vectored handler reports it at once without allocating (see
//! `heap_report`).

use std::ptr::null_mut;

use leonida_core::title_code::Code;
use windows_sys::Win32::Foundation::{
    EXCEPTION_ACCESS_VIOLATION, EXCEPTION_BREAKPOINT, EXCEPTION_ILLEGAL_INSTRUCTION,
    EXCEPTION_INT_DIVIDE_BY_ZERO, EXCEPTION_PRIV_INSTRUCTION, EXCEPTION_STACK_OVERFLOW, HMODULE,
};

use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD, M128A, RtlLookupFunctionEntry,
    RtlVirtualUnwind, SetUnhandledExceptionFilter, UNW_FLAG_NHANDLER,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;

const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
/// Frames listed per report.
pub(crate) const MAX_FRAMES: usize = 40;

/// The file crash reports are appended to, besides being printed.
static LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
/// [`LOG`] open for appending: opening a path allocates, which a report of a
/// damaged heap cannot ([`heap_report`]).
static SEH_LOG: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();

/// Also appends every unhandled-exception report and panic to `file`, so a
/// crash can be read after the console is gone.
pub fn log_crashes_to(file: std::path::PathBuf) {
    if LOG.set(file).is_ok() {
        if let Some(handle) =
            LOG.get().and_then(|path| std::fs::OpenOptions::new().create(true).append(true).open(path).ok())
        {
            let _ = SEH_LOG.set(handle);
        }
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            print(info);
            append_to_log(&format!(
                "leonida: panic on thread {:?}: {info}\n{}",
                std::thread::current().name().unwrap_or("?"),
                title_output()
            ));
        }));
    }
}

/// Prints `text`, or does not: `eprint!` panics where the write fails, and one fails for good once nobody reads it (the
/// launcher is gone) or the disk is full. A panic in an exception handler ends the process with the first failure unsaid.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn say(text: &str) {
    use std::io::Write;
    let _ = std::io::stderr().write_all(text.as_bytes());
}

/// Appends a failure that is not an exception (the host GPU's) to the crash
/// log, with the title's last debug output, and prints it.
pub fn log_crash(text: &str) {
    let text = format!("{text}
{}", title_output());
    say(&text);
    append_to_log(&text);
}

/// The seconds the card has been waited for, while it is.
static CARD_WAIT: std::sync::OnceLock<fn() -> Option<u64>> = std::sync::OnceLock::new();

/// Has a crash report say for how long the card was waited for: a title whose frame stands on the card ends itself with
/// a breakpoint, which says nothing of the card. `seconds` is asked where a thread has faulted: it may neither lock nor
/// wait. Adapted from a GPL-3.0-or-later port (docs/credits.md).
pub fn card_wait_from(seconds: fn() -> Option<u64>) {
    let _ = CARD_WAIT.set(seconds);
}

/// How full the title's pools were seen.
static ROOMS: std::sync::OnceLock<fn() -> Option<String>> = std::sync::OnceLock::new();

/// Has a crash report say how full the title's pools were: a title with no place left in one ends itself with a
/// breakpoint, and which one was full, or nearly, is in a log its player may not send. `rooms` is asked where a thread
/// has faulted: it may neither lock nor wait, nor read what is the title's.
pub fn rooms_from(rooms: fn() -> Option<String>) {
    let _ = ROOMS.set(rooms);
}

/// Appends one line to the crash log, nothing else: no print, no debug output.
pub fn log_note(line: &str) {
    append_to_log(line);
}

fn append_to_log(text: &str) {
    let Some(file) = LOG.get() else { return };
    crate::last_steps::said(format_args!("a report goes to the crash log"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    append_record(file, now, std::process::id(), text);
}

/// Appends one record, its header and its text in a single write. Threads fail
/// together (a removed device fails every list's reset), and a formatted write
/// goes out piece by piece: records came out in one another ("unix time unix
/// time 17..."), and the launcher found this run's in none. An append is put
/// whole at the end of the file. Adapted from a GPL-3.0-or-later port
/// (docs/credits.md).
fn append_record(file: &std::path::Path, now: u64, process: u32, text: &str) {
    use std::io::Write;
    let record = format!("unix time {now}, process {process}\n{text}\n");
    let opened = std::fs::OpenOptions::new().create(true).append(true).open(file);
    if let Ok(mut f) = opened {
        let _ = f.write_all(record.as_bytes());
    }
}

/// The title's last lines of debug output, kept for crash reports.
static SAID: std::sync::Mutex<std::collections::VecDeque<String>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
const SAID_LINES: usize = 8;

/// Keeps a line of the title's debug output for the next crash report.
pub fn note_title_output(line: &str) {
    if line.is_empty() {
        return;
    }
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    if said.len() == SAID_LINES {
        said.pop_front();
    }
    said.push_back(line.to_owned());
}

/// The kept lines, one per report line; nothing if another thread holds
/// them (it may be the one that faulted).
fn title_output() -> String {
    let Ok(said) = SAID.try_lock() else {
        return String::new();
    };
    said.iter().map(|l| format!("  title said: {l}\n")).collect()
}

/// The report of a thread that ran out of stack, made by another one.
///
/// The thread itself has a page or two left: the walk of its frames and the text of a report do not fit, the process was
/// ended in the middle of it, and the crash log had nothing. (Windows' own journal has it as an access violation.)
mod no_stack {
    use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};

    use super::*;

    /// The exception, then the bounds of the stack that is used up.
    static INFO: AtomicPtr<EXCEPTION_POINTERS> = AtomicPtr::new(null_mut());
    static LOW: AtomicUsize = AtomicUsize::new(0);
    static HIGH: AtomicUsize = AtomicUsize::new(0);
    /// Events: a report is asked for, and it is done.
    static ASKED: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());
    static DONE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(null_mut());
    /// How long the thread waits for it: the lock its report needs may be one it holds.
    const PATIENCE_MS: u32 = 5_000;

    pub(super) fn start() {
        // SAFETY: unnamed events of ours, never closed.
        let [asked, done] = [(); 2].map(|()| unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        if asked.is_null() || done.is_null() {
            return;
        }
        let ours = asked as usize;
        let waits = std::thread::Builder::new().name("leonida: out of stack".into()).spawn(move || {
            loop {
                // SAFETY: the events above; the exception stands until DONE is set.
                unsafe {
                    WaitForSingleObject(ours as HANDLE, INFINITE);
                    if let Some(info) = INFO.load(Ordering::Acquire).as_ref() {
                        report(info, LOW.load(Ordering::Acquire), HIGH.load(Ordering::Acquire));
                    }
                    SetEvent(DONE.load(Ordering::Acquire));
                }
            }
        });
        if waits.is_ok() {
            DONE.store(done, Ordering::Release);
            ASKED.store(asked, Ordering::Release);
        }
    }

    /// # Safety
    /// `info` comes from the system, or is null.
    pub(super) unsafe fn is_it(info: *const EXCEPTION_POINTERS) -> bool {
        // SAFETY: the system's own pointers, looked at when they are there.
        unsafe {
            info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()).is_some_and(|r| r.ExceptionCode == EXCEPTION_STACK_OVERFLOW)
        }
    }

    /// Has the other thread report `info`, and waits for it.
    ///
    /// # Safety
    /// `info` comes from the system, for an exception being dispatched on this thread.
    pub(super) unsafe fn hand_over(info: *mut EXCEPTION_POINTERS) {
        let asked = ASKED.load(Ordering::Acquire);
        if asked.is_null() || INFO.compare_exchange(null_mut(), info, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return;
        }
        let (mut low, mut high) = (0, 0);
        // SAFETY: writes the current thread's stack bounds; the events of `start`.
        unsafe {
            GetCurrentThreadStackLimits(&mut low, &mut high);
            LOW.store(low, Ordering::Release);
            HIGH.store(high, Ordering::Release);
            SetEvent(asked);
            WaitForSingleObject(DONE.load(Ordering::Acquire), PATIENCE_MS);
        }
        INFO.store(null_mut(), Ordering::Release);
    }

    fn report(info: &EXCEPTION_POINTERS, low: usize, high: usize) {
        // SAFETY: the record and the context of an exception being dispatched; its thread waits.
        let (Some(record), Some(context)) = (unsafe { info.ExceptionRecord.as_ref() }, unsafe { info.ContextRecord.as_ref() })
        else {
            return;
        };
        let mut text = format!(
            "leonida: exception {:#010x} at {}: a thread ran out of stack ({} KB, rsp {:#x})\n",
            record.ExceptionCode as u32,
            locate(record.ExceptionAddress as usize),
            (high - low) / 1024,
            context.Rsp
        );
        let mut frames = Vec::with_capacity(MAX_FRAMES);
        unwind_into(*context, low, high, &mut frames);
        for (i, pc) in frames.into_iter().enumerate() {
            text.push_str(&format!("  #{i:<2} {}\n", locate(pc as usize)));
        }
        text.push_str(&title_output());
        say(&text);
        append_to_log(&text);
    }
}

/// Installs the handlers; call once before running title code.
pub fn report_crashes() {
    no_stack::start();
    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        unsafe { report_unhandled(info) };
        EXCEPTION_CONTINUE_SEARCH
    }
    crate::console_insn::configure();
    let limit = repeats_limited(std::env::var("LEONIDA_FIRST_CHANCE_LIMIT").ok().as_deref());
    REPEATS_LIMITED.store(limit, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: registers handlers that only read the exception they are
    // given; the title's own filter, once it sets one, takes the place of
    // ours and calls `report_unhandled` first.
    unsafe {
        AddVectoredExceptionHandler(0, Some(handler));
        SetUnhandledExceptionFilter(Some(filter));
    }
    #[cfg(feature = "diagnostics")]
    crate::tls_watch::install();
}

/// `STATUS_HEAP_CORRUPTION`: ntdll found a damaged heap block (a double
/// free, a write past an allocation). Nothing continues after it.
const HEAP_CORRUPTION: i32 = 0xC000_0374_u32 as i32;

/// What the vectored handler reports as it happens.
const FATAL: [i32; 7] = [
    EXCEPTION_ACCESS_VIOLATION,
    EXCEPTION_ILLEGAL_INSTRUCTION,
    EXCEPTION_PRIV_INSTRUCTION,
    EXCEPTION_INT_DIVIDE_BY_ZERO,
    EXCEPTION_STACK_OVERFLOW,
    EXCEPTION_BREAKPOINT,
    HEAP_CORRUPTION,
];

fn is_fatal(code: i32) -> bool {
    FATAL.contains(&code)
}

/// Console CPUs are Zen 2: titles use AMD-only instructions Intel CPUs
/// lack. Does their job instead: `clzero` (`0f 01 fc`) zeroes the 64-byte
/// line at `rax`; `monitorx`/`mwaitx` (`0f 01 fa`/`fb`) are wait hints, so
/// a spin loop around them works with mwaitx as a yield.
unsafe fn emulate_amd_only(info: *mut EXCEPTION_POINTERS) -> bool {
    // SAFETY: the system passes valid exception pointers; the faulting
    // instruction's bytes are readable, as the CPU just fetched them.
    unsafe {
        let record = &*(*info).ExceptionRecord;
        let context = &mut *(*info).ContextRecord;
        if record.ExceptionCode != EXCEPTION_ILLEGAL_INSTRUCTION {
            return false;
        }
        let code = context.Rip as *const u8;
        match code.cast::<[u8; 3]>().read_unaligned() {
            [0x0f, 0x01, 0xfc] => ((context.Rax & !63) as *mut u8).write_bytes(0, 64),
            [0x0f, 0x01, 0xfa] => {}
            [0x0f, 0x01, 0xfb] => std::thread::yield_now(),
            _ => {
                // Only bytes inside the faulting instruction's page are read: the next page may
                // not be mapped.
                let room = 0x1000 - (context.Rip as usize & 0xfff);
                let mut bytes = [0u8; 32];
                let n = room.min(bytes.len());
                std::ptr::copy_nonoverlapping(code, bytes.as_mut_ptr(), n);
                if let Some(pass) = clwb_loop(&bytes[..n]) {
                    // A whole write-back loop in one exception (see `clwb_loop`).
                    let limit = *gpr(context, pass.limit);
                    let base = gpr(context, pass.base);
                    *base = if *base <= limit {
                        base.wrapping_add(((limit - *base) / 64 + 1).wrapping_mul(64))
                    } else {
                        base.wrapping_add(64)
                    };
                    let flags = cmp_flags(*base, limit);
                    context.EFlags = context.EFlags & !CMP_FLAGS | flags;
                    context.Rip += pass.len as u64;
                    return true;
                }
                if n >= 15
                    && let Some(len) = clwb_len(bytes[..15].try_into().unwrap_or([0; 15]))
                {
                    // A write-back hint: the PC's memory is coherent, so it has nothing to do.
                    context.Rip += len as u64;
                    return true;
                }
                let Some(len) = sse4a(code, &mut context.Anonymous.FltSave.XmmRegisters) else {
                    return false;
                };
                context.Rip += len as u64;
                return true;
            }
        }
        context.Rip += 3;
    }
    true
}

/// `clwb m8` (`66 [rex] 0f ae /6`, a memory operand), which Intel CPUs before
/// Ice Lake lack: its length, or `None` for any other instruction.
fn clwb_len(code: [u8; 15]) -> Option<usize> {
    let at = if code[1] & 0xf0 == 0x40 { 2 } else { 1 };
    if code[0] != 0x66 || code[at] != 0x0f || code[at + 1] != 0xae {
        return None;
    }
    let modrm = code[at + 2];
    let (mode, rm) = (modrm >> 6, modrm & 7);
    if mode == 3 || (modrm >> 3) & 7 != 6 {
        return None;
    }
    let mut len = at + 3;
    let mut base = rm;
    if rm == 4 {
        base = code[len] & 7;
        len += 1;
    }
    len += match mode {
        0 if rm == 5 || (rm == 4 && base == 5) => 4,
        1 => 1,
        2 => 4,
        _ => 0,
    };
    Some(len)
}

/// A `clwb` write-back loop as the title's compilers build it, one cache line a
/// pass (`base` and `limit` any registers):
///
/// ```text
/// top: clwb [base]
///      add  base, 0x40
///      cmp  base, limit
///      jbe  top
/// ```
///
/// An exception costs about a microsecond and the title writes back whole
/// buffers this way while it loads, so the loop is done in one: `clwb` has
/// nothing to do on the PC, `base` ends past `limit` as the last pass leaves it.
struct ClwbLoop {
    base: u8,
    limit: u8,
    /// Bytes from `clwb` to the instruction after `jbe`.
    len: usize,
}

fn clwb_loop(code: &[u8]) -> Option<ClwbLoop> {
    // clwb [base]: 66 [40|41] 0f ae, ModRM mod 00, reg 6, no SIB or displacement.
    let (rex, at) = match code.get(1)? {
        0x40 | 0x41 => (code[1], 2),
        _ => (0, 1),
    };
    if *code.first()? != 0x66 || code.get(at..at + 2)? != [0x0f, 0xae] {
        return None;
    }
    let modrm = *code.get(at + 2)?;
    let rm = modrm & 7;
    if modrm >> 6 != 0 || (modrm >> 3) & 7 != 6 || rm == 4 || rm == 5 {
        return None;
    }
    let base = rm | (rex & 1) << 3;
    // add base, 0x40: REX.W(+B) 83 /0 ib.
    let add = at + 3;
    if *code.get(add..add + 4)? != [0x48 | base >> 3, 0x83, 0xc0 | (base & 7), 0x40] {
        return None;
    }
    // cmp base, limit: REX.W 39 /r with base in r/m.
    let cmp = add + 4;
    let &[cmp_rex @ 0x48..=0x4f, 0x39, cmp_modrm] = code.get(cmp..cmp + 3)? else {
        return None;
    };
    if cmp_modrm >> 6 != 3 || (cmp_modrm & 7 | (cmp_rex & 1) << 3) != base {
        return None;
    }
    let limit = (cmp_modrm >> 3) & 7 | (cmp_rex & 4) << 1;
    // jbe top.
    let jump = cmp + 3;
    let len = jump + 2;
    if *code.get(jump)? != 0x76 || i64::from(*code.get(jump + 1)? as i8) != -(len as i64) {
        return None;
    }
    (limit != base).then_some(ClwbLoop { base, limit, len })
}

/// The general register numbered `n` as instructions encode it.
fn gpr(context: &mut CONTEXT, n: u8) -> &mut u64 {
    match n & 15 {
        0 => &mut context.Rax,
        1 => &mut context.Rcx,
        2 => &mut context.Rdx,
        3 => &mut context.Rbx,
        4 => &mut context.Rsp,
        5 => &mut context.Rbp,
        6 => &mut context.Rsi,
        7 => &mut context.Rdi,
        8 => &mut context.R8,
        9 => &mut context.R9,
        10 => &mut context.R10,
        11 => &mut context.R11,
        12 => &mut context.R12,
        13 => &mut context.R13,
        14 => &mut context.R14,
        _ => &mut context.R15,
    }
}

/// The status flags `cmp a, b` leaves (CF, PF, AF, ZF, SF, OF) as `EFLAGS` bits.
fn cmp_flags(a: u64, b: u64) -> u32 {
    let r = a.wrapping_sub(b);
    u32::from(a < b)
        | u32::from((r as u8).count_ones().is_multiple_of(2)) << 2
        | (((a ^ b ^ r) >> 4) as u32 & 1) << 4
        | u32::from(r == 0) << 6
        | ((r >> 63) as u32) << 7
        | ((((a ^ b) & (a ^ r)) >> 63) as u32) << 11
}
const CMP_FLAGS: u32 = 0x8d5;

/// SSE4a's `extrq`/`insertq` (register forms, the only ones there are) on
/// the saved XMM registers; returns the instruction's length.
unsafe fn sse4a(code: *const u8, xmm: &mut [M128A; 16]) -> Option<usize> {
    // SAFETY: the caller's code bytes are readable up to the instruction's end.
    let b = |i: usize| unsafe { code.add(i).read() };
    let prefix = b(0);
    let (rex, at) = if b(1) & 0xf0 == 0x40 {
        (b(1), 2)
    } else {
        (0, 1)
    };
    if !matches!(prefix, 0x66 | 0xf2) || b(at) != 0x0f || !matches!(b(at + 1), 0x78 | 0x79) {
        return None;
    }
    let modrm = b(at + 2);
    if modrm >> 6 != 3 {
        return None;
    }
    let dst = usize::from((modrm >> 3) & 7 | (rex & 4) << 1);
    let src = usize::from(modrm & 7 | (rex & 1) << 3);
    let immediate = b(at + 1) == 0x78;
    let (fields, len) = if immediate {
        ((b(at + 3), b(at + 4)), at + 5)
    } else {
        // extrq reads its fields from src's low half, insertq from its high.
        let f = if prefix == 0x66 { xmm[src].Low } else { xmm[src].High as u64 };
        ((f as u8, (f >> 8) as u8), at + 3)
    };
    let (n, at_bit) = (u32::from(fields.0 & 63), u32::from(fields.1 & 63));
    let bits = if n == 0 { 64 } else { n };
    let mask = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
    if prefix == 0x66 {
        // extrq: register form takes its fields from src, works on dst.
        if immediate && (modrm >> 3) & 7 != 0 {
            return None;
        }
        let target = if immediate { src } else { dst };
        xmm[target].Low = (xmm[target].Low >> at_bit) & mask;
    } else {
        let value = (xmm[src].Low & mask) << at_bit;
        xmm[dst].Low = xmm[dst].Low & !(mask << at_bit) | value;
    }
    Some(len)
}

/// The `int3` a frame pool allocation stops on when its pool has no room
/// (title+0x31f50 in 1.0.2.1), with the instruction after it.
const FRAME_POOL_STOP: usize = 0x31f50;
const FRAME_POOL_STOP_CODE: Code = Code::new(5, 0xfad4_3506_37e4_cc29);
/// Where the same function loads its pool's word (title+0x31ee0):
/// `lea rax, [rip + ...]` then `mov r14, [rax + r12*8]`.
const FRAME_POOL_LOAD: usize = 0x31ee0;
const FRAME_POOL_LOAD_CODE: Code = Code::new(11, 0xae8d_a1e7_12c0_db69);
/// The instruction after the load and its flag test (title+0x31ef4): from
/// there the function works with the word in `r14`.
const FRAME_POOL_RESUME: usize = 0x31ef4;
/// The pools' words, one per pool (title+0x77ae340), and how many pools.
const FRAME_POOL_WORDS: usize = 0x77a_e340;
const FRAME_POOLS: u64 = 6;
/// How long a stop waits for the set-up to write its pool's word.
const FRAME_POOL_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Resumed stops logged, at most.
const FRAME_POOL_LOGGED: u32 = 8;

/// What a breakpoint turned out to be for [`frame_pool_written`].
#[derive(Debug, PartialEq, Eq)]
enum FramePoolStop {
    /// Anything else: another place, another build, other bytes, or a pool
    /// whose word was already written (set up and full: the title's own stop).
    NotThis,
    /// The frame pool stop on a word read as 0 that stayed 0 for the whole wait.
    NeverWritten,
    /// The word is written now: `r14` takes `word`, execution goes on at `rip`.
    Resume { word: u64, rip: u64 },
}

/// The title's frame pools hand out memory between two marks kept in one
/// 64-bit word per pool. The pool's set-up (title+0xcc8570, on its own
/// thread) writes the word first; an allocation loads it once
/// (title+0x31ee0) and, with no room, stops on `int3` (title+0x31f50).
///
/// Early in the start another thread can allocate from a pool before the
/// set-up has run: it loads 0, finds no room and stops ("Game Init, frame
/// 0", about one start in 22). When that stop is taken on a word loaded as
/// 0, this waits (at most [`FRAME_POOL_WAIT`]) for the set-up to write it
/// and has the allocation go on after its load with the word as written. A
/// word still 0 after the wait, or one loaded as written, leaves the stop
/// fatal as before.
///
/// `at` is the breakpoint's address, `pool` and `loaded` the title's `r12`
/// and `r14`; `module` names `at` as `module+rva`, `read` reads memory;
/// `code` is the stop's and the load's.
fn frame_pool_written(
    at: usize,
    pool: u64,
    loaded: u64,
    module: impl FnOnce() -> Option<String>,
    read: impl Fn(usize, &mut [u8]) -> bool,
    [stop, load]: &[Code; 2],
    wait: std::time::Duration,
) -> FramePoolStop {
    if loaded != 0 || pool >= FRAME_POOLS {
        return FramePoolStop::NotThis;
    }
    let Some(base) = at.checked_sub(FRAME_POOL_STOP) else {
        return FramePoolStop::NotThis;
    };
    let ours = module().is_some_and(|m| {
        m.starts_with(&format!("leonida-image-{}", crate::hooks::BUILD_1_0_2_1))
            && m.ends_with(&format!("+{FRAME_POOL_STOP:#x}"))
    });
    let stands = |at: usize, code: &Code| {
        let mut found = vec![0u8; code.length()];
        read(at, &mut found) && code.is(&found)
    };
    if !ours || !stands(at, stop) || !stands(base + FRAME_POOL_LOAD, load) {
        return FramePoolStop::NotThis;
    }
    let address = base + FRAME_POOL_WORDS + pool as usize * 8;
    let started = std::time::Instant::now();
    loop {
        let mut word = [0u8; 8];
        if !read(address, &mut word) {
            return FramePoolStop::NeverWritten;
        }
        match u64::from_le_bytes(word) {
            0 if started.elapsed() < wait => std::thread::sleep(std::time::Duration::from_millis(1)),
            0 => return FramePoolStop::NeverWritten,
            word => return FramePoolStop::Resume { word, rip: (base + FRAME_POOL_RESUME) as u64 },
        }
    }
}

/// [`frame_pool_written`] for the exception being dispatched: true when the
/// thread was set to go on.
///
/// # Safety
/// `info` is the exception pointers the system passed to the handler, with a
/// record and a context.
unsafe fn resume_frame_pool(info: *mut EXCEPTION_POINTERS) -> bool {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static RESUMED: AtomicU32 = AtomicU32::new(0);
    // SAFETY: the caller checked both pointers.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    if record.ExceptionCode != EXCEPTION_BREAKPOINT {
        return false;
    }
    let at = record.ExceptionAddress as usize;
    let started = std::time::Instant::now();
    let code = [FRAME_POOL_STOP_CODE, FRAME_POOL_LOAD_CODE];
    match frame_pool_written(at, context.R12, context.R14, || module_of(at), diagnostic_read, &code, FRAME_POOL_WAIT) {
        FramePoolStop::NotThis => false,
        FramePoolStop::NeverWritten => {
            tracing::warn!(pool = context.R12, "frame pool stop: the pool's word is still 0 after the wait; the stop is fatal");
            false
        }
        FramePoolStop::Resume { word, rip } => {
            if RESUMED.fetch_add(1, Relaxed) < FRAME_POOL_LOGGED {
                tracing::warn!(
                    pool = context.R12,
                    waited_ms = started.elapsed().as_millis() as u64,
                    "frame pool read before its set-up wrote it: waited for the set-up, the allocation goes on"
                );
            }
            context.R14 = word;
            context.Rip = rip;
            true
        }
    }
}

/// The break of the title's frame-stall check (title+0x2279daa in 1.0.2.1),
/// `int3` with the short jump after it.
const FRAME_STALL_BREAK: usize = 0x227_9daa;
const FRAME_STALL_BREAK_CODE: Code = Code::new(3, 0x77f1_301c_2b08_9f7c);
/// Breaks stepped over that are logged, at most; then one at each power of two.
const FRAME_STALLS_LOGGED: u64 = 4;

/// Whether a breakpoint at `at` is the title's frame-stall break.
///
/// After a few slow frames in a row that none of the jobs it lists explains,
/// that check stops for a debugger, then jumps to its function's normal
/// return: nothing is wrong in the title's state, and nobody listens here.
/// Cards short of memory (6 and 8 GB) stall that way while streaming is
/// refused, and the game ended there with 0x80000003.
///
/// `module` names `at` as `module+rva`, `read` reads memory; `code` is the
/// break's.
fn frame_stall_break(
    at: usize,
    module: impl FnOnce() -> Option<String>,
    read: impl Fn(usize, &mut [u8]) -> bool,
    code: &Code,
) -> bool {
    // The offset's low bits first: the name costs a call to the system.
    if at & 0xfff != FRAME_STALL_BREAK & 0xfff {
        return false;
    }
    let ours = module().is_some_and(|m| {
        m.starts_with(&format!("leonida-image-{}", crate::hooks::BUILD_1_0_2_1))
            && m.ends_with(&format!("+{FRAME_STALL_BREAK:#x}"))
    });
    let mut found = vec![0u8; code.length()];
    ours && read(at, &mut found) && code.is(&found)
}

/// Steps over [`frame_stall_break`] for the exception being dispatched, as a
/// debugger would: true when the thread was set to go on after the `int3`.
///
/// # Safety
/// `info` is the exception pointers the system passed to the handler, with a
/// record and a context.
unsafe fn step_over_frame_stall(info: *mut EXCEPTION_POINTERS) -> bool {
    // SAFETY: the caller checked both pointers.
    let (record, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
    goes_on_after_stall(record, context, module_of)
}

/// The same for an engine that maps the title itself, at `base` ([`crate::answer_known_fault`]).
pub(crate) fn step_over_frame_stall_at(base: usize, record: &EXCEPTION_RECORD, context: &mut CONTEXT) -> bool {
    goes_on_after_stall(record, context, |at| {
        Some(format!("leonida-image-{}+{:#x}", crate::hooks::BUILD_1_0_2_1, at.wrapping_sub(base)))
    })
}

fn goes_on_after_stall(
    record: &EXCEPTION_RECORD,
    context: &mut CONTEXT,
    module: impl FnOnce(usize) -> Option<String>,
) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static SEEN: AtomicU64 = AtomicU64::new(0);
    let at = record.ExceptionAddress as usize;
    if record.ExceptionCode != EXCEPTION_BREAKPOINT
        || !frame_stall_break(at, || module(at), diagnostic_read, &FRAME_STALL_BREAK_CODE)
    {
        return false;
    }
    let seen = SEEN.fetch_add(1, Relaxed) + 1;
    if seen <= FRAME_STALLS_LOGGED || seen.is_power_of_two() {
        tracing::warn!(
            seen,
            "the title's frame-stall check stopped for a debugger after slow frames in a row; stepped over, the game goes on"
        );
    }
    context.Rip = at as u64 + 1;
    true
}

unsafe extern "system" fn handler(info: *mut EXCEPTION_POINTERS) -> i32 {
    // First, and with next to nothing on the stack: there is none left.
    // SAFETY: the system passes the exception being dispatched.
    if unsafe { no_stack::is_it(info) } {
        // SAFETY: as above.
        unsafe { no_stack::hand_over(info) };
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: as above.
    unsafe { handle(info) }
}

/// [`handler`], for a thread that has a stack to do it on.
#[inline(never)]
unsafe fn handle(info: *mut EXCEPTION_POINTERS) -> i32 {
    // A fault inside the heap-corruption report (its unwind reading a
    // damaged frame) must not enter emulation or another report.
    if info.is_null() || heap_report::reporting_on_this_thread() {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    // SAFETY: the system passes a valid EXCEPTION_POINTERS structure.
    let pointers = unsafe { &*info };
    if pointers.ExceptionRecord.is_null() || pointers.ContextRecord.is_null() {
        return EXCEPTION_CONTINUE_SEARCH;
    }

    // an instruction of the console's CPU this one lacks: emulated, the title goes on
    // SAFETY: the system passed a non-null exception record above.
    if unsafe { (*pointers.ExceptionRecord).ExceptionCode } == EXCEPTION_ILLEGAL_INSTRUCTION {
        // SAFETY: the faulting thread's context, for the exception being dispatched.
        let r = unsafe { crate::console_insn::emulate(&mut *(*info).ContextRecord) };
        if r != 0 {
            return r;
        }
    }
    // SAFETY: the system passes valid exception pointers.
    if unsafe { emulate_amd_only(info) } {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above; record and context checked non-null.
    if unsafe { resume_frame_pool(info) } {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above.
    if unsafe { step_over_frame_stall(info) } {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above.
    if crate::script_guard::recover(unsafe { &*(*info).ExceptionRecord }, unsafe { &mut *(*info).ContextRecord }) {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above.
    if crate::script_reads::recover(unsafe { &*(*info).ExceptionRecord }, unsafe { &mut *(*info).ContextRecord }) {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above.
    if crate::title_faults::recover(unsafe { &*(*info).ExceptionRecord }, unsafe { &mut *(*info).ContextRecord }) {
        return -1; // EXCEPTION_CONTINUE_EXECUTION
    }
    // SAFETY: as above.
    let (code, at) = unsafe { ((*(*info).ExceptionRecord).ExceptionCode, (*(*info).ExceptionRecord).ExceptionAddress as usize) };
    if is_fatal(code) {
        match first_chance(&SITES, code, at) {
            // SAFETY: as above.
            FirstChance::Report => unsafe { report("first-chance exception", info, false) },
            FirstChance::Quiet => {}
            FirstChance::Summary(seen) => say(&format!(
                "leonida: first-chance exception {:#010x} at {} seen {seen} times; only the first {REPORTS_PER_SITE} were reported in full\n",
                code as u32,
                locate(at)
            )),
        }
        // SAFETY: as above.
        if unsafe { writes_zero(&*(*info).ExceptionRecord) } && stacks_at_kill() {
            crate::stacks::dump_stacks();
        }
    }
    EXCEPTION_CONTINUE_SEARCH
}

/// Faulting instructions whose first-chance access violations are counted:
/// a mod (or a library) that catches its own faults can raise thousands a
/// second, and a full report with its stack walk for each costs the frame
/// more than the fault itself. A site past the table is always reported.
const SITE_COUNT: usize = 64;
/// Full reports for one faulting instruction; after them a one-line summary
/// at each power of two.
const REPORTS_PER_SITE: u32 = 8;

struct Site {
    at: std::sync::atomic::AtomicUsize,
    seen: std::sync::atomic::AtomicU32,
}

impl Site {
    const fn new() -> Self {
        Self { at: std::sync::atomic::AtomicUsize::new(0), seen: std::sync::atomic::AtomicU32::new(0) }
    }
}

static SITES: [Site; SITE_COUNT] = [const { Site::new() }; SITE_COUNT];

/// `LEONIDA_FIRST_CHANCE_LIMIT`, read once at [`report_crashes`] (the
/// handler reads no environment): on unless `0`, `off`, `false` or `no`.
static REPEATS_LIMITED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn repeats_limited(value: Option<&str>) -> bool {
    !value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
}

#[derive(Debug, PartialEq, Eq)]
enum FirstChance {
    /// The full report.
    Report,
    /// Counted only.
    Quiet,
    /// One line: the site has been seen this many times.
    Summary(u32),
}

/// What a first-chance exception `code` at `at` gets, without a lock (any
/// thread, inside the vectored handler). Only access violations are
/// limited: a heap corruption needs its own report and a stack overflow
/// the report that skips the module lookup, and every other code is rare.
fn first_chance(sites: &[Site], code: i32, at: usize) -> FirstChance {
    use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed};
    if code != EXCEPTION_ACCESS_VIOLATION || at == 0 || !REPEATS_LIMITED.load(Relaxed) {
        return FirstChance::Report;
    }
    for site in sites {
        let owner = match site.at.compare_exchange(0, at, AcqRel, Acquire) {
            Ok(_) => at,
            Err(current) => current,
        };
        if owner != at {
            continue;
        }
        let seen = site.seen.fetch_add(1, Relaxed).saturating_add(1);
        return if seen <= REPORTS_PER_SITE {
            FirstChance::Report
        } else if seen.is_power_of_two() {
            FirstChance::Summary(seen)
        } else {
            FirstChance::Quiet
        };
    }
    FirstChance::Report
}

/// The same for an engine with a handler of its own: whether this first chance gets the full report.
pub fn reports_first_chance(code: i32, at: usize) -> bool {
    first_chance(&SITES, code, at) == FirstChance::Report
}

/// A write to address 0: how the title kills itself on purpose. Its
/// watchdog (`hooks::HEARTBEAT`) writes there 30 s after the frame loop
/// stops (`+0x23cf683`).
fn writes_zero(record: &windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD) -> bool {
    record.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
        && record.NumberParameters >= 2
        && record.ExceptionInformation[0] == 1
        && record.ExceptionInformation[1] == 0
}

/// `LEONIDA_STACKS_AT_KILL=1`: on the first such write, every other thread's
/// stack, to name what the frame loop was stuck in.
fn stacks_at_kill() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    *ON.get_or_init(|| std::env::var_os("LEONIDA_STACKS_AT_KILL").is_some_and(|v| v == "1"))
        && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// For an unhandled-exception filter: reports the exception that is about
/// to end the process, and appends it to the crash log.
///
/// # Safety
/// `info` comes from the system, for an exception being dispatched.
pub unsafe fn report_unhandled(info: *const EXCEPTION_POINTERS) {
    // Reported when it was raised ([`no_stack`]).
    // SAFETY: forwarded from the caller.
    if unsafe { no_stack::is_it(info) } {
        return;
    }
    // SAFETY: forwarded from the caller.
    unsafe { report("unhandled exception", info, true) };
}

/// The bytes at `at` as hex, as many as the longest x86 instruction (15),
/// but none past the end of `at`'s page: the next page may not be mapped.
/// For an instruction the CPU refused, they name it (`0f 01 fd` is
/// `rdpru`), which the address alone does not.
///
/// # Safety
/// `at`'s page is readable.
unsafe fn instruction_bytes(at: usize) -> String {
    let n = (0x1000 - (at & 0xfff)).min(15);
    // SAFETY: `n` bytes from `at` stay inside its page, which the caller
    // says is readable.
    let bytes = unsafe { std::slice::from_raw_parts(at as *const u8, n) };
    let hex: Vec<_> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    hex.join(" ")
}

/// MSVC's code for a C++ `throw`, and its magic first parameter.
const CPP_EXCEPTION: i32 = 0xE06D_7363_u32 as i32;
const CPP_MAGIC: usize = 0x1993_0520;

/// What a C++ throw threw: the decorated name of its type, then its value
/// where that names the cause (an integer, e.g. an HRESULT; a standard
/// exception's message).
///
/// # Safety
/// `p` are the parameters of a live MSVC throw (`p[0]` the magic).
unsafe fn thrown(p: &[usize]) -> Option<String> {
    if p.len() < 4 || p[0] != CPP_MAGIC || p[2] == 0 || p[3] == 0 {
        return None;
    }

    // A corrupted count must not make the crash handler walk an unbounded
    // array while the process is already failing.
    const MAX_CATCHABLE_TYPES: usize = 64;
    let rva = |at: usize| -> Option<usize> {
        if at == 0 {
            return None;
        }
        let value = unsafe { (at as *const u32).read_unaligned() } as usize;
        (value != 0).then_some(value)
    };

    // SAFETY: for a live MSVC throw, ThrowInfo + 12 holds the catchable-type
    // array RVA relative to the image base in p[3].
    let types = p[3].checked_add(rva(p[2].checked_add(12)?)?)?;
    let count = unsafe { (types as *const u32).read_unaligned() } as usize;
    if count == 0 || count > MAX_CATCHABLE_TYPES {
        return None;
    }

    let name = |i: usize| -> Option<String> {
        let entry = types.checked_add(4usize.checked_add(i.checked_mul(4)?)?)?;
        let catchable = p[3].checked_add(rva(entry)?)?;
        let descriptor = p[3].checked_add(rva(catchable.checked_add(4)?)?)?;
        let at = descriptor.checked_add(16)?;
        // SAFETY: a live catchable type points to its TypeDescriptor; the
        // decorated name begins after the two pointer-sized header fields.
        Some(unsafe {
            std::ffi::CStr::from_ptr(at as *const std::ffi::c_char)
                .to_string_lossy()
                .into_owned()
        })
    };

    // Do not read the first entry until the array's count has been checked.
    let first = name(0)?;
    let value = match first.as_str() {
        // int, unsigned, long (HRESULT), unsigned long
        ".H" | ".I" | ".J" | ".K" if p[1] != 0 => {
            let value = unsafe { (p[1] as *const u32).read_unaligned() };
            format!(" = {value:#010x}")
        }
        // std::exception keeps its message after the table pointer.
        _ if (0..count).any(|i| name(i).as_deref() == Some(".?AVexception@std@@")) => {
            if p[1] == 0 {
                String::new()
            } else {
                let at = p[1].checked_add(std::mem::size_of::<usize>())?;
                // SAFETY: the object is a live std::exception; its message
                // pointer follows the vtable pointer.
                let message = unsafe { (at as *const *const std::ffi::c_char).read_unaligned() };
                if message.is_null() {
                    String::new()
                } else {
                    format!(": {}", unsafe {
                        std::ffi::CStr::from_ptr(message).to_string_lossy()
                    })
                }
            }
        }
        _ => String::new(),
    };
    Some(format!("{first}{value}"))
}

fn access_violation_detail(
    record: &windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD,
) -> String {
    if record.NumberParameters < 2 {
        return format!(
            " (access violation details unavailable: {} exception parameter(s))",
            record.NumberParameters
        );
    }

    let p = record.ExceptionInformation;
    let kind = match p[0] {
        0 => "read",
        1 => "write",
        _ => "execute",
    };
    format!(" ({kind} {:#x}: {})", p[1], memory_at(p[1]))
}

/// # Safety
/// See [`report_unhandled`].
unsafe fn report(what: &str, info: *const EXCEPTION_POINTERS, to_file: bool) {
    if info.is_null() {
        let text = format!("leonida: {what}: null exception pointers\n");
        say(&text);
        if to_file {
            append_to_log(&text);
        }
        return;
    }
    // SAFETY: the system passes a valid EXCEPTION_POINTERS structure.
    let pointers = unsafe { &*info };
    if pointers.ExceptionRecord.is_null() || pointers.ContextRecord.is_null() {
        let text = format!("leonida: {what}: exception record or context is null\n");
        say(&text);
        if to_file {
            append_to_log(&text);
        }
        return;
    }
    // SAFETY: both pointers were checked above and come from the system.
    let (record, context) = unsafe { (&*pointers.ExceptionRecord, &*pointers.ContextRecord) };
    let code = record.ExceptionCode;
    if code == HEAP_CORRUPTION {
        // SAFETY: forwarded from the caller, both pointers checked above.
        unsafe { heap_report::report(info) };
        return;
    }
    // The heap is damaged from then on: what follows is not described with it.
    if heap_report::started() {
        return;
    }
    // Asked before anything is written: the wait may end meanwhile.
    let card_wait = CARD_WAIT.get().filter(|_| to_file).and_then(|seconds| seconds());
    let at = record.ExceptionAddress as usize;
    let p = record.ExceptionInformation;
    let detail = if code == EXCEPTION_ACCESS_VIOLATION {
        access_violation_detail(record)
    } else if code == CPP_EXCEPTION && record.NumberParameters >= 4 && p[0] == CPP_MAGIC {
        // SAFETY: the exception record has the four parameters required for an MSVC throw.
        match unsafe { thrown(&p) } {
            Some(thrown) => format!(" (C++ {thrown} thrown)"),
            None => " (C++ exception metadata unavailable)".into(),
        }
    } else if code == EXCEPTION_ILLEGAL_INSTRUCTION || code == EXCEPTION_PRIV_INSTRUCTION {
        // SAFETY: the CPU refused the instruction at `at`, so it fetched it.
        format!(" (code {})", unsafe { instruction_bytes(at) })
    } else {
        String::new()
    };
    // Printed line by line (a fault while unwinding must not lose the
    // lines before it), and kept for the file.
    let mut text = String::new();
    let mut line = |l: String| {
        say(&format!("{l}\n"));
        text.push_str(&l);
        text.push('\n');
    };
    line(format!(
        "leonida: {what} {:#010x} at {}{detail}",
        code as u32,
        locate(at)
    ));
    if let Some(seconds) = card_wait {
        line(format!("  the card was being waited for, for {seconds} s"));
    }
    line(format!(
        "  rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rsp {:#x} rbp {:#x}",
        context.Rax,
        context.Rbx,
        context.Rcx,
        context.Rdx,
        context.Rsi,
        context.Rdi,
        context.Rsp,
        context.Rbp
    ));
    line(format!(
        "  r8 {:#x} r9 {:#x} r10 {:#x} r11 {:#x} r12 {:#x} r13 {:#x} r14 {:#x} r15 {:#x}",
        context.R8,
        context.R9,
        context.R10,
        context.R11,
        context.R12,
        context.R13,
        context.R14,
        context.R15
    ));
    for (i, pc) in unwind(*context).into_iter().enumerate() {
        line(format!("  #{i:<2} {}", locate(pc as usize)));
    }
    if let Some(text) = crate::script_guard::for_the_report(record, context) {
        line(text);
    }
    if let Some(text) = crate::script_reads::for_the_report() {
        line(text);
    }
    if let Some(text) = crate::title_faults::for_the_report() {
        line(text);
    }
    if let Some(text) = crate::one_bit::for_the_report(context) {
        line(text);
    }
    if let Some(text) = ROOMS.get().filter(|_| to_file).and_then(|rooms| rooms()) {
        line(format!("  {text}"));
    }
    // A breakpoint is a title assertion. One of them fires on a pointer
    // read from the thread's static block (the texture-request job's lists
    // at +0x188 to +0x1C8): the words
    // there say how wide the write that spoiled it was.
    if code as u32 == 0x8000_0003 {
        if let Some(index) = crate::tls::title_tls_index() {
            let array: usize;
            // SAFETY: the thread's TLS array pointer, a plain load.
            unsafe { std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags)) };
            // SAFETY: the array has the title's slot; its block, if the
            // thread has one, is larger than the words read.
            let block = if array == 0 { 0 } else { unsafe { ((array + index as usize * 8) as *const usize).read() } };
            if block != 0 {
                // SAFETY: as above.
                let words: Vec<String> =
                    (0x180..0x1D0).step_by(8).map(|at| format!("{:#x}", unsafe { ((block + at) as *const u64).read() })).collect();
                line(format!("  the title's thread-local block at {block:#x}, +0x180 to +0x1c8: {}", words.join(" ")));
                #[cfg(feature = "diagnostics")]
                line(crate::tls_watch::at_assertion(block));
            }
        }
    }
    // An access violation nobody handled: the faulting instruction (which
    // register it read through, without the reporter's disassembler) and
    // the memory the registers point at. A field of ours that was written
    // over (#3345: a vector's pointer and length) is told from a wild
    // pointer by the words beside it, which also show how wide the write
    // was. After the frames: a fault here loses none of them.
    if to_file && code == EXCEPTION_ACCESS_VIOLATION {
        if readable(at, 1) {
            // SAFETY: the instruction's page is readable, checked above.
            line(format!("  code {}", unsafe { instruction_bytes(at) }));
        }
        let registers = [
            ("rax", context.Rax),
            ("rbx", context.Rbx),
            ("rcx", context.Rcx),
            ("rdx", context.Rdx),
            ("rsi", context.Rsi),
            ("rdi", context.Rdi),
            ("r8", context.R8),
            ("r9", context.R9),
            ("r10", context.R10),
            ("r11", context.R11),
            ("r12", context.R12),
            ("r13", context.R13),
            ("r14", context.R14),
            ("r15", context.R15),
        ];
        let mut shown: Vec<usize> = Vec::new();
        for (name, value) in registers {
            let value = value as usize;
            // (Registers that hold the same pointer, or one a few fields
            // on, are shown once.)
            if shown.iter().any(|s| value.abs_diff(*s) < WORDS_BEFORE * 8) {
                continue;
            }
            if let Some(words) = words_near(value) {
                shown.push(value);
                line(format!("  {name} -> {words}"));
            }
        }
    }
    if to_file {
        let said = title_output();
        say(&said);
        text.push_str(&said);
        append_to_log(&text);
    }
}

/// Words listed below and in all around a register's value ([`words_near`]).
const WORDS_BEFORE: usize = 4;
const WORDS_NEAR: usize = 16;

/// Whether `len` bytes at `address` are committed memory that reads do not
/// fault on (no guard page, some access), by the address space's
/// bookkeeping: nothing at `address` is read.
fn readable(address: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    let Some(end) = address.checked_add(len) else {
        return false;
    };
    let mut at = address;
    while at < end {
        // SAFETY: a zeroed MEMORY_BASIC_INFORMATION is valid.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: reads the address space's bookkeeping, not `at` itself.
        let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
        if n == 0
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
            || info.Protect & 0xff == 0
        {
            return false;
        }
        let next = (info.BaseAddress as usize).saturating_add(info.RegionSize);
        if next <= at {
            return false;
        }
        at = next;
    }
    true
}

/// The [`WORDS_NEAR`] 8-byte words around `address`, from [`WORDS_BEFORE`]
/// words below it (the address taken down to a word), as hex after the
/// address of the first: for a register of a crash report. None for a value
/// that is no pointer to data (a small number, memory that is not there or
/// not readable, an image's pages: code and constants say nothing here).
fn words_near(address: usize) -> Option<String> {
    let start = (address & !7).checked_sub(WORDS_BEFORE * 8)?;
    if start < 0x1_0000 || !readable(start, WORDS_NEAR * 8) || module_of(address).is_some() {
        return None;
    }
    let mut words = Vec::with_capacity(WORDS_NEAR);
    for i in 0..WORDS_NEAR {
        // SAFETY: the words are readable memory, checked above.
        let word = unsafe { ((start + i * 8) as *const u64).read_volatile() };
        words.push(format!("{word:x}"));
    }
    Some(format!("{start:#x}: {}", words.join(" ")))
}

/// Return addresses of the faulting thread's frames, from the faulting
/// instruction up, by the unwind data of each image (the Windows loader
/// registered it for title images too). Code without unwind data (our
/// thunks, leaf functions) is taken to have its return address at `rsp`.
pub(crate) fn unwind(context: CONTEXT) -> Vec<u64> {
    let (mut low, mut high) = (0, 0);
    // SAFETY: writes the current thread's stack bounds.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let mut frames = Vec::with_capacity(MAX_FRAMES);
    unwind_into(context, low, high, &mut frames);
    frames
}

/// A `CONTEXT` at the 16-byte alignment the unwind and capture functions need.
#[repr(C, align(16))]
pub(crate) struct Aligned16(pub(crate) CONTEXT);

/// [`unwind`] for any thread of the process, its stack being `low..high`;
/// pushes no more than `MAX_FRAMES`, so it does not allocate when `frames`
/// has that capacity (another thread may be suspended holding the heap).
pub(crate) fn unwind_into(context: CONTEXT, low: usize, high: usize, frames: &mut Vec<u64>) {
    let room = MAX_FRAMES.saturating_sub(frames.len());
    walk_frames(context, low, high, room, |pc| frames.push(pc));
}

/// Gives `frame` up to `room` (at least one) addresses of the stack, the
/// faulting one first, with no use of the heap.
fn walk_frames(context: CONTEXT, low: usize, high: usize, room: usize, mut frame: impl FnMut(u64)) {
    let mut found = 1;
    // `RtlVirtualUnwind` writes the context with 16-byte aligned stores, and
    // windows-sys declares `CONTEXT` without that alignment: a by-value copy on
    // the stack can land 8 bytes off and fault (seen in a debug build).
    let mut aligned = Aligned16(context);
    let context = &mut aligned.0;
    frame(context.Rip);
    while found < room {
        // Stop where reading the stack would fault inside this handler.
        let rsp = context.Rsp as usize;
        if rsp < low || rsp + 8 > high {
            break;
        }
        let mut image = 0;
        // SAFETY: looks up the function table entry covering `Rip`, if any.
        let entry = unsafe { RtlLookupFunctionEntry(context.Rip, &mut image, null_mut()) };
        if entry.is_null() {
            // SAFETY: `rsp` is inside this thread's stack.
            context.Rip = unsafe { (rsp as *const u64).read() };
            context.Rsp += 8;
        } else {
            // A function that keeps a frame register is unwound through it:
            // RtlVirtualUnwind reads the stack at that register. Walking a
            // thread that was stopped anywhere (`stacks::dump_stacks`), the
            // register can hold anything, and the read faulted inside ntdll.
            // Stop where it does not point into this thread's stack.
            // SAFETY: `entry` is the table entry the lookup gave for `image`;
            // its unwind information lies in that image, the frame register
            // in the low four bits of its fourth byte.
            let frame_register = unsafe {
                let info = image as usize + (*entry).Anonymous.UnwindInfoAddress as usize;
                (info as *const u8).add(3).read() & 0x0F
            };
            if frame_register != 0 {
                let value = register(context, frame_register) as usize;
                if value < low || value >= high {
                    break;
                }
            }
            let (mut data, mut establisher) = (null_mut(), 0);
            // SAFETY: `entry` belongs to `image`; the context is our copy.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image,
                    context.Rip,
                    entry,
                    context,
                    &mut data,
                    &mut establisher,
                    null_mut(),
                )
            };
        }
        if context.Rip == 0 {
            break;
        }
        frame(context.Rip);
        found += 1;
    }
}

/// Diagnostic pointers may be stale. Let Windows check the source range and
/// discard partial reads instead of faulting again inside the crash reporter.
pub(crate) fn diagnostic_read(address: usize, bytes: &mut [u8]) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    if address == 0 || address.checked_add(bytes.len()).is_none() {
        return false;
    }
    let mut copied = 0;
    // SAFETY: the destination is a writable slice. Windows checks the source.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut copied,
        )
    };
    ok != 0 && copied == bytes.len()
}

fn diagnostic_bytes<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    diagnostic_read(address, &mut bytes).then_some(bytes)
}

/// The general register an unwind code numbers `n` (0 rax .. 15 r15).
fn register(context: &CONTEXT, n: u8) -> u64 {
    match n {
        1 => context.Rcx,
        2 => context.Rdx,
        3 => context.Rbx,
        4 => context.Rsp,
        5 => context.Rbp,
        6 => context.Rsi,
        7 => context.Rdi,
        8 => context.R8,
        9 => context.R9,
        10 => context.R10,
        11 => context.R11,
        12 => context.R12,
        13 => context.R13,
        14 => context.R14,
        15 => context.R15,
        _ => context.Rax,
    }
}

/// [`unwind_into`] over a copy of a thread's stack: `copy` holds the bytes
/// from `context.Rsp` up (`len` of them, then zeros), taken while the
/// thread was suspended. Every address the unwind data makes it read is
/// then in the copy, never in a live stack the thread may have grown or
/// left (walking live threads read reserved stack pages and faulted).
/// Registers that point into the copied range are moved into the copy; a
/// frame register that points elsewhere ends the walk.
pub(crate) fn unwind_copy(context: CONTEXT, copy: &[u8], len: usize, frames: &mut Vec<u64>) {
    let mut aligned = Aligned16(context);
    let context = &mut aligned.0;
    frames.push(context.Rip);
    let (real_lo, buf_lo) = (context.Rsp as usize, copy.as_ptr() as usize);
    let (real_hi, buf_hi) = (real_lo + len, buf_lo + len);
    let moved = |x: u64| -> u64 {
        let x = x as usize;
        (if x >= real_lo && x < real_hi { x - real_lo + buf_lo } else { x }) as u64
    };
    let move_all = |c: &mut CONTEXT| {
        for r in [
            &mut c.Rbx, &mut c.Rbp, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14,
            &mut c.R15,
        ] {
            *r = moved(*r);
        }
    };
    context.Rsp = buf_lo as u64;
    move_all(context);
    while frames.len() < MAX_FRAMES {
        let rsp = context.Rsp as usize;
        if rsp < buf_lo || rsp + 8 > buf_hi {
            break;
        }
        let mut image = 0;
        // SAFETY: looks up the function table entry covering `Rip`, if any.
        let entry = unsafe { RtlLookupFunctionEntry(context.Rip, &mut image, null_mut()) };
        if entry.is_null() {
            // SAFETY: `rsp` is inside the copy.
            context.Rip = unsafe { (rsp as *const u64).read_unaligned() };
            context.Rsp += 8;
        } else {
            // SAFETY: as in `unwind_into`.
            let frame_register = unsafe {
                let info = image as usize + (*entry).Anonymous.UnwindInfoAddress as usize;
                (info as *const u8).add(3).read() & 0x0F
            };
            if frame_register != 0 {
                let register = match frame_register {
                    1 => &mut context.Rcx,
                    2 => &mut context.Rdx,
                    3 => &mut context.Rbx,
                    5 => &mut context.Rbp,
                    6 => &mut context.Rsi,
                    7 => &mut context.Rdi,
                    8 => &mut context.R8,
                    9 => &mut context.R9,
                    10 => &mut context.R10,
                    11 => &mut context.R11,
                    12 => &mut context.R12,
                    13 => &mut context.R13,
                    14 => &mut context.R14,
                    15 => &mut context.R15,
                    _ => break,
                };
                *register = moved(*register);
                let at = *register as usize;
                if at < buf_lo || at >= buf_hi {
                    break;
                }
            }
            let (mut data, mut frame) = (null_mut(), 0);
            // SAFETY: `entry` belongs to `image`; the context is our copy and
            // its stack registers point into `copy`, whose zeros after `len`
            // take reads past the frames copied.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image,
                    context.Rip,
                    entry,
                    context,
                    &mut data,
                    &mut frame,
                    null_mut(),
                )
            };
            move_all(context);
        }
        if context.Rip == 0 {
            break;
        }
        frames.push(context.Rip);
    }
}

/// The first `len` UTF-16 units of `buf`, clamped to `buf`'s length.
/// `GetModuleFileNameW`'s contract says `len` never exceeds the buffer, but a
/// crash reporter must never panic: an unexpected `len` is clamped instead of
/// indexing out of range.
fn path_name(buf: &[u16], len: usize) -> &[u16] {
    &buf[..len.min(buf.len())]
}

/// `module+rva`, or the bare address.
pub fn locate(address: usize) -> String {
    module_of(address).unwrap_or_else(|| format!("{address:#x}"))
}

fn module_of(address: usize) -> Option<String> {
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: looks up the module containing `address`; no reference taken.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        )
    };
    if found == 0 {
        return None;
    }
    let mut path = [0u16; 260];
    // SAFETY: `module` is a loaded module; the buffer length is passed.
    let len = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(path_name(&path, len as usize));
    let name = path.rsplit('\\').next().unwrap_or(&path);
    Some(format!("{name}+{:#x}", address - module as usize))
}

/// What is at `address`, for an access violation there: nothing, memory
/// reserved but never committed, a guard page, or the protection the access
/// broke (with the module, for an image's pages). Each points at a different
/// cause: a wild pointer, an allocation whose commit failed, a stack
/// overrun, a write to code or constants.
fn memory_at(address: usize) -> String {
    use windows_sys::Win32::System::Memory::{
        MEM_FREE, MEM_IMAGE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE,
        PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD,
        PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
    };
    // SAFETY: a zeroed MEMORY_BASIC_INFORMATION is valid.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: reads the address space's bookkeeping, not `address` itself.
    let n = unsafe { VirtualQuery(address as *const _, &mut info, size_of_val(&info)) };
    if n == 0 {
        // Above the process's address space: Windows reports a
        // non-canonical address as all ones.
        return "outside the address space".into();
    }
    let protect = match info.State {
        MEM_FREE => return "nothing mapped there".into(),
        MEM_RESERVE => return "reserved, never committed".into(),
        _ if info.Protect & PAGE_GUARD != 0 => return "a guard page".into(),
        _ => match info.Protect & 0xff {
            PAGE_NOACCESS => "no access".into(),
            PAGE_READONLY => "read-only".into(),
            PAGE_READWRITE => "read-write".into(),
            PAGE_WRITECOPY => "copy-on-write".into(),
            PAGE_EXECUTE => "execute-only".into(),
            PAGE_EXECUTE_READ => "read-execute".into(),
            PAGE_EXECUTE_READWRITE => "read-write-execute".into(),
            PAGE_EXECUTE_WRITECOPY => "copy-on-write, executable".into(),
            _ => format!("protection {:#x}", info.Protect),
        },
    };
    match module_of(address) {
        Some(module) if info.Type == MEM_IMAGE => format!("{protect}, in {module}"),
        _ => protect,
    }
}

/// The report for [`HEAP_CORRUPTION`]. The heap is damaged and its lock may
/// be held, by this thread or by one waiting on it, so nothing here
/// allocates, formats through `String` or `Vec`, logs through `tracing`, or
/// takes the loader lock: lines are formatted into a buffer on the stack,
/// modules are found through `VirtualQuery` and checked reads of the loader's
/// module list, and each line goes out through `WriteFile`, to stderr and to
/// the crash log opened ahead by [`log_crashes_to`].
mod heap_report {
    use std::fmt::Write as _;
    use std::os::windows::io::AsRawHandle;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::Debug::{CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD};
    use windows_sys::Win32::System::Memory::{MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQuery};
    use windows_sys::Win32::System::Threading::{GetCurrentThreadId, GetCurrentThreadStackLimits};

    use super::{MAX_FRAMES, SEH_LOG, diagnostic_bytes, diagnostic_read, walk_frames};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> HANDLE;
        fn WriteFile(
            file: HANDLE,
            bytes: *const u8,
            len: u32,
            written: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }
    const STD_ERROR_HANDLE: u32 = -12_i32 as u32;

    /// Raw stack words printed from `rsp`, four to a line.
    const STACK_WORDS: usize = 32;

    /// Set by the first report: heap corruption is reported once (a second
    /// one is raised from the same damage, or from inside this report).
    static REPORTED: AtomicBool = AtomicBool::new(false);

    /// The thread making the report, 0 before one starts (no thread has id 0).
    static REPORTER: AtomicU32 = AtomicU32::new(0);

    /// Whether a heap-corruption report has started, on any thread: the
    /// heap is damaged from then on, so nothing else should be reported
    /// through it.
    pub(super) fn started() -> bool {
        REPORTED.load(Ordering::Acquire)
    }

    /// Whether this thread is making the heap-corruption report (an
    /// exception now was raised inside it).
    pub(super) fn reporting_on_this_thread() -> bool {
        let reporter = REPORTER.load(Ordering::Acquire);
        // SAFETY: no arguments.
        reporter != 0 && reporter == unsafe { GetCurrentThreadId() }
    }

    /// One report line, cut short rather than grown.
    pub(super) struct Line {
        bytes: [u8; 256],
        len: usize,
    }

    impl Line {
        pub(super) const fn new() -> Self {
            Self { bytes: [0; 256], len: 0 }
        }

        /// The line and its newline.
        pub(super) fn finish(&mut self) -> &[u8] {
            self.bytes[self.len] = b'\n';
            &self.bytes[..=self.len]
        }
    }

    impl std::fmt::Write for Line {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            // (the last byte is kept for the newline)
            let n = s.len().min(self.bytes.len() - 1 - self.len);
            self.bytes[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
            self.len += n;
            Ok(())
        }
    }

    fn write_all(handle: HANDLE, mut bytes: &[u8]) {
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return;
        }
        while !bytes.is_empty() {
            let mut written = 0;
            // SAFETY: a valid buffer of the length passed; a synchronous handle.
            let ok = unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    bytes.len().min(u32::MAX as usize) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                return;
            }
            bytes = &bytes[(written as usize).min(bytes.len())..];
        }
    }

    /// The base of the image `address` is in, from the address space's own
    /// bookkeeping.
    fn image_base(address: usize) -> Option<usize> {
        // SAFETY: a zeroed MEMORY_BASIC_INFORMATION is valid.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: reads the address space's bookkeeping, not `address` itself.
        let n = unsafe { VirtualQuery(address as *const _, &mut info, size_of_val(&info)) };
        (n != 0 && info.Type == MEM_IMAGE && !info.AllocationBase.is_null())
            .then_some(info.AllocationBase as usize)
    }

    /// The loader's name for the image at `base`, from its module list, read
    /// without its lock: each read is checked, so a list another thread is
    /// changing gives no name at worst. Returns the UTF-16 units in `name`.
    fn image_name(base: usize, name: &mut [u16; 128]) -> Option<usize> {
        let word = |at: usize| diagnostic_bytes::<8>(at).map(usize::from_le_bytes);
        let peb: usize;
        // SAFETY: the thread's PEB pointer, a plain load.
        unsafe {
            std::arch::asm!("mov {}, gs:[0x60]", out(reg) peb, options(nostack, readonly, preserves_flags));
        }
        // PEB.Ldr, then PEB_LDR_DATA.InLoadOrderModuleList, whose links are
        // the first field of each LDR_DATA_TABLE_ENTRY.
        let head = word(peb.wrapping_add(0x18))?.wrapping_add(0x10);
        let mut entry = word(head)?;
        for _ in 0..4096 {
            if entry == head {
                return None;
            }
            // DllBase, then BaseDllName (a UNICODE_STRING: length in bytes,
            // then its buffer at +8).
            if word(entry.wrapping_add(0x30))? == base {
                let bytes = u16::from_le_bytes(diagnostic_bytes(entry.wrapping_add(0x58))?);
                let units = (usize::from(bytes) / 2).min(name.len());
                let buffer = word(entry.wrapping_add(0x60))?;
                // SAFETY: `units` u16 of `name`, viewed as bytes.
                let out = unsafe { std::slice::from_raw_parts_mut(name.as_mut_ptr().cast::<u8>(), units * 2) };
                return diagnostic_read(buffer, out).then_some(units);
            }
            entry = word(entry)?;
        }
        None
    }

    /// `module+rva` as [`super::locate`] writes it, or the bare address.
    pub(super) fn locate(out: &mut Line, address: usize) {
        let mut name = [0u16; 128];
        if let Some(base) = image_base(address)
            && let Some(units) = image_name(base, &mut name)
            && units > 0
        {
            for c in char::decode_utf16(name[..units].iter().copied()) {
                let _ = out.write_char(c.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            let _ = write!(out, "+{:#x}", address.wrapping_sub(base));
        } else {
            let _ = write!(out, "{address:#x}");
        }
    }

    /// The stack word `index` words above `rsp`, if it lies inside the
    /// thread's stack `low..high` and reads; else why not. The address is
    /// computed with checked arithmetic, so a damaged `rsp` cannot wrap
    /// around into some other mapping.
    pub(super) fn stack_word(rsp: usize, index: usize, low: usize, high: usize) -> Result<u64, &'static str> {
        let Some(at) = index
            .checked_mul(8)
            .and_then(|offset| rsp.checked_add(offset))
            .filter(|&at| at >= low && at.checked_add(8).is_some_and(|end| end <= high))
        else {
            return Err("off-stack");
        };
        diagnostic_bytes::<8>(at).map(u64::from_le_bytes).ok_or("unreadable")
    }

    /// What can be said from the exception record and context alone, with
    /// checked reads of the stack: everything but the frames, whose unwind
    /// may fault on a damaged stack.
    fn write_core(handle: HANDLE, record: &EXCEPTION_RECORD, context: &CONTEXT, low: usize, high: usize) {
        let emit = |line: &mut Line| write_all(handle, line.finish());

        let mut line = Line::new();
        let _ = write!(line, "leonida: unhandled exception {:#010x} at ", record.ExceptionCode as u32);
        locate(&mut line, record.ExceptionAddress as usize);
        let _ = write!(line, " (heap corruption: reported before the process ends, without using the heap)");
        emit(&mut line);

        let count = (record.NumberParameters as usize).min(record.ExceptionInformation.len());
        if count > 0 {
            let mut line = Line::new();
            let _ = write!(line, "  parameters:");
            for p in &record.ExceptionInformation[..count] {
                let _ = write!(line, " {p:#x}");
            }
            emit(&mut line);
        }

        let mut line = Line::new();
        let _ = write!(
            line,
            "  rax {:#x} rbx {:#x} rcx {:#x} rdx {:#x} rsi {:#x} rdi {:#x} rsp {:#x} rbp {:#x}",
            context.Rax, context.Rbx, context.Rcx, context.Rdx, context.Rsi, context.Rdi, context.Rsp, context.Rbp
        );
        emit(&mut line);
        let mut line = Line::new();
        let _ = write!(
            line,
            "  r8 {:#x} r9 {:#x} r10 {:#x} r11 {:#x} r12 {:#x} r13 {:#x} r14 {:#x} r15 {:#x}",
            context.R8, context.R9, context.R10, context.R11, context.R12, context.R13, context.R14, context.R15
        );
        emit(&mut line);

        let rsp = context.Rsp as usize;
        for row in (0..STACK_WORDS).step_by(4) {
            let mut line = Line::new();
            let _ = write!(line, "  stack rsp+{:#04x}:", row * 8);
            for i in row..row + 4 {
                match stack_word(rsp, i, low, high) {
                    Ok(word) => {
                        let _ = write!(line, " {word:#018x}");
                    }
                    Err(why) => {
                        let _ = write!(line, " {why}");
                    }
                }
            }
            emit(&mut line);
        }
    }

    fn write_frames(handle: HANDLE, frames: &[u64]) {
        for (index, &pc) in frames.iter().enumerate() {
            let mut line = Line::new();
            let _ = write!(line, "  #{index:<2} ");
            locate(&mut line, pc as usize);
            write_all(handle, line.finish());
        }
    }

    /// # Safety
    /// `info` comes from the system, for the heap-corruption exception being
    /// dispatched.
    pub(super) unsafe fn report(info: *const EXCEPTION_POINTERS) {
        if REPORTED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        // From here an exception on this thread goes past the handlers of
        // this module untouched (see `handler` and `report`).
        // SAFETY: no arguments.
        REPORTER.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
        // SAFETY: the system passes valid exception pointers.
        let (record, context) = unsafe { (&*(*info).ExceptionRecord, &*(*info).ContextRecord) };
        // SAFETY: no arguments beyond the constant.
        let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
        let log = SEH_LOG.get().map_or(std::ptr::null_mut(), |file| file.as_raw_handle());
        let has_log = !log.is_null() && log != INVALID_HANDLE_VALUE;
        let (mut low, mut high) = (0, 0);
        // SAFETY: writes the current thread's stack bounds (this handler
        // runs on the faulting thread).
        unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };

        // The crash log comes first and whole: a launcher that stopped
        // draining stderr leaves a write to it blocked, which must not keep
        // the report off disk. And what needs no unwind is written before
        // the unwind, which may fault on a damaged frame: that fault is
        // passed on untouched and ends the process, with this much said.
        let mut line = Line::new();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // The record header the other crash-log entries start with.
        let _ = write!(line, "unix time {now}, process {}", std::process::id());
        write_all(log, line.finish());
        write_core(log, record, context, low, high);
        if !has_log {
            // stderr is the only place it goes: said before the unwind too.
            write_core(stderr, record, context, low, high);
        }

        let mut frames = [0u64; MAX_FRAMES];
        let mut count = 0;
        walk_frames(*context, low, high, MAX_FRAMES, |pc| {
            frames[count] = pc;
            count += 1;
        });
        write_frames(log, &frames[..count]);

        if has_log {
            write_core(stderr, record, context, low, high);
        }
        write_frames(stderr, &frames[..count]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In a process of its own whose stderr nobody reads any more: `eprint!` panics there, [`say`] does not.
    #[test]
    fn a_report_nobody_reads_does_not_end_the_process() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        const INNER: &str = "LEONIDA_TEST_NOBODY_READS";
        if std::env::var_os(INNER).is_some() {
            // (Until the reader is gone.)
            let _ = std::io::stdin().read_to_end(&mut Vec::new());
            assert!(std::panic::catch_unwind(|| eprint!("x")).is_err());
            say("x");
            return;
        }
        let mut run = Command::new(std::env::current_exe().unwrap())
            .args(["crash::tests::a_report_nobody_reads_does_not_end_the_process", "--exact", "--nocapture"])
            .env(INNER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(run.stderr.take());
        drop(run.stdin.take());
        assert!(run.wait().unwrap().success());
    }

    #[repr(C, align(8))]
    struct ThrowStorage([u8; 128]);

    fn put_u32(storage: &mut ThrowStorage, offset: usize, value: u32) {
        // SAFETY: callers use offsets within the 128-byte test buffer.
        unsafe {
            storage
                .0
                .as_mut_ptr()
                .add(offset)
                .cast::<u32>()
                .write_unaligned(value);
        }
    }

    #[test]
    fn records_of_threads_that_fail_together_stay_whole() {
        let file = std::env::temp_dir().join(format!("leonida-crash-records-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let body = "host GPU failure: a list did not reset\n  title said: loading";
        std::thread::scope(|scope| {
            for thread in 0..8u32 {
                let file = &file;
                scope.spawn(move || (0..50).for_each(|i| append_record(file, 1_797_353_951 + i, 21_032 + thread, body)));
            }
        });
        let text = std::fs::read_to_string(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let records: Vec<&str> = text.split_terminator(&format!("\n{body}\n")).collect();
        assert_eq!(records.len(), 8 * 50);
        for header in records {
            let (time, process) = header.strip_prefix("unix time ").and_then(|h| h.split_once(", process ")).unwrap();
            assert!(time.parse::<u64>().is_ok() && process.parse::<u32>().is_ok(), "{header:?}");
        }
    }

    #[test]
    fn words_near_lists_the_words_around_a_pointer_and_nothing_for_a_number() {
        let words: Vec<u64> = (0..32).map(|i| 0xA000 + i).collect();
        let at = words.as_ptr() as usize + 8 * 8;
        // From four words below, sixteen words; an address inside a word
        // is taken down to it.
        let want: Vec<String> = words[4..20].iter().map(|w| format!("{w:x}")).collect();
        let want = format!("{:#x}: {}", at - 32, want.join(" "));
        assert_eq!(words_near(at).as_deref(), Some(want.as_str()));
        assert_eq!(words_near(at + 3).as_deref(), Some(want.as_str()));
        // A vector's pointer and length written over, as in #3345: the
        // zero and the all-ones stand beside their neighbours.
        let spoiled = [7u64, 0x40, 0, u64::MAX, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let listed = words_near(spoiled.as_ptr() as usize + 4 * 8).unwrap();
        assert!(listed.contains(": 7 40 0 ffffffffffffffff 9 0 "), "{listed}");
        // Not pointers to data: small numbers, an address with nothing
        // mapped, the top of the address space, code.
        for number in [0usize, 4, 0x5f, 0x17ed, usize::MAX - 3, usize::MAX] {
            assert_eq!(words_near(number), None, "{number:#x}");
        }
        assert_eq!(words_near(words_near as fn(usize) -> Option<String> as usize), None);
    }

    #[test]
    fn readable_is_false_for_memory_that_is_not_there() {
        let word = 5u64;
        assert!(readable(std::ptr::from_ref(&word) as usize, 8));
        assert!(!readable(0, 1));
        assert!(!readable(usize::MAX - 7, 16));
        // SAFETY: reserves (does not commit) a page, released below.
        let reserved = unsafe {
            windows_sys::Win32::System::Memory::VirtualAlloc(
                std::ptr::null(),
                0x1000,
                windows_sys::Win32::System::Memory::MEM_RESERVE,
                windows_sys::Win32::System::Memory::PAGE_READWRITE,
            )
        } as usize;
        assert_ne!(reserved, 0);
        assert!(!readable(reserved, 8));
        assert_eq!(words_near(reserved + 0x100), None);
        // SAFETY: the reservation made above.
        unsafe {
            windows_sys::Win32::System::Memory::VirtualFree(
                reserved as *mut _,
                0,
                windows_sys::Win32::System::Memory::MEM_RELEASE,
            )
        };
    }

    #[test]
    fn access_violation_without_two_parameters_has_no_memory_detail() {
        let mut record: windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD =
            // SAFETY: EXCEPTION_RECORD is a C record; zero is a valid empty value.
            unsafe { std::mem::zeroed() };
        for count in [0, 1] {
            record.NumberParameters = count;
            assert_eq!(
                access_violation_detail(&record),
                format!(" (access violation details unavailable: {count} exception parameter(s))")
            );
        }
    }

    #[test]
    fn thrown_rejects_null_throw_metadata() {
        let parameters = [CPP_MAGIC, 0, 0, 0];
        assert_eq!(unsafe { thrown(&parameters) }, None);
    }

    #[test]
    fn thrown_rejects_empty_catchable_type_array() {
        let mut storage = ThrowStorage([0; 128]);
        let base = storage.0.as_mut_ptr() as usize;
        put_u32(&mut storage, 12, 32); // ThrowInfo::pCatchableTypeArray RVA.
        put_u32(&mut storage, 32, 0); // Empty catchable type array.
        let parameters = [CPP_MAGIC, 0, base, base];

        assert_eq!(unsafe { thrown(&parameters) }, None);
    }

    #[test]
    fn thrown_handles_null_std_exception_object() {
        let mut storage = ThrowStorage([0; 128]);
        let base = storage.0.as_mut_ptr() as usize;
        put_u32(&mut storage, 12, 32); // ThrowInfo::pCatchableTypeArray RVA.
        put_u32(&mut storage, 32, 1); // One catchable type.
        put_u32(&mut storage, 36, 48); // CatchableType RVA.
        put_u32(&mut storage, 52, 64); // TypeDescriptor RVA.
        let name = b".?AVexception@std@@\0";
        // SAFETY: the name and its NUL terminator fit in the test buffer.
        unsafe {
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                storage.0.as_mut_ptr().add(80),
                name.len(),
            );
        }
        let parameters = [CPP_MAGIC, 0, base, base];

        assert_eq!(
            unsafe { thrown(&parameters) },
            Some(".?AVexception@std@@".into())
        );
    }
}


#[cfg(test)]
mod handler_tests {
    use super::*;

    #[test]
    fn handler_ignores_null_exception_pointers() {
        assert_eq!(
            unsafe { handler(std::ptr::null_mut()) },
            EXCEPTION_CONTINUE_SEARCH
        );
    }
}


#[cfg(test)]
mod handler_record_tests {
    use super::*;

    #[test]
    fn handler_ignores_missing_record_or_context() {
        let mut record: windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD =
            // SAFETY: EXCEPTION_RECORD is a C record; zero is a valid empty value.
            unsafe { std::mem::zeroed() };
        let mut context: CONTEXT =
            // SAFETY: CONTEXT is a C record; zero is a valid empty value.
            unsafe { std::mem::zeroed() };

        let mut pointers = EXCEPTION_POINTERS {
            ExceptionRecord: &mut record,
            ContextRecord: std::ptr::null_mut(),
        };
        assert_eq!(
            unsafe { handler(&mut pointers) },
            EXCEPTION_CONTINUE_SEARCH
        );

        pointers.ExceptionRecord = std::ptr::null_mut();
        pointers.ContextRecord = &mut context;
        assert_eq!(
            unsafe { handler(&mut pointers) },
            EXCEPTION_CONTINUE_SEARCH
        );
    }
}

#[cfg(test)]
mod clwb_loop_tests {
    use super::*;
    use windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD;

    #[repr(align(32))]
    struct AlignedCode([u8; 32]);

    #[repr(align(16))]
    struct AlignedContext(CONTEXT);

    #[test]
    fn clwb_loop_does_not_overflow_near_u64_max() {
        // clwb [rax]; add rax, 0x40; cmp rax, rdx; jbe -13
        let mut code = AlignedCode([0u8; 32]);
        let loop_bytes = [
            0x66, 0x0f, 0xae, 0x30, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x76, 0xf3,
        ];
        code.0[..loop_bytes.len()].copy_from_slice(&loop_bytes);

        let mut record: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        record.ExceptionCode = EXCEPTION_ILLEGAL_INSTRUCTION;

        let mut ctx = AlignedContext(unsafe { std::mem::zeroed() });
        ctx.0.Rip = code.0.as_ptr() as u64;
        ctx.0.Rax = 0;
        ctx.0.Rdx = u64::MAX - 63;

        let mut ptrs = EXCEPTION_POINTERS {
            ExceptionRecord: &mut record,
            ContextRecord: &mut ctx.0,
        };

        assert!(unsafe { emulate_amd_only(&mut ptrs) });
        assert_eq!(ctx.0.Rip, code.0.as_ptr() as u64 + loop_bytes.len() as u64);
        assert_eq!(ctx.0.Rax, 0);
    }
}

#[cfg(test)]
mod path_name_tests {
    use super::*;

    #[test]
    fn path_name_clamps_to_buffer() {
        let buf = [7u16; 260];
        // Valid length: the first `len` units, unchanged.
        let got = path_name(&buf, 10);
        assert_eq!(got.len(), 10);
        assert!(got.iter().all(|&u| u == 7));
        // An out-of-range `len` would panic on `&buf[..len]` without the
        // clamp; now the whole buffer comes back.
        assert_eq!(path_name(&buf, 300).len(), 260);
        assert_eq!(path_name(&buf, 260).len(), 260);
        assert_eq!(path_name(&buf, 0).len(), 0);
    }
}

#[cfg(test)]
mod heap_tests {
    use super::*;
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn crash_codes_reported_as_they_happen_include_heap_corruption() {
        for (code, fatal) in [
            (EXCEPTION_ACCESS_VIOLATION, true),
            (EXCEPTION_ILLEGAL_INSTRUCTION, true),
            (EXCEPTION_PRIV_INSTRUCTION, true),
            (EXCEPTION_INT_DIVIDE_BY_ZERO, true),
            (EXCEPTION_STACK_OVERFLOW, true),
            (EXCEPTION_BREAKPOINT, true),
            (0xC000_0374_u32 as i32, true),
            (CPP_EXCEPTION, false),
            (0x4001_0006, false),              // DBG_PRINTEXCEPTION_C
            (0x406D_1388, false),              // a thread name for a debugger
            (0xC000_0409_u32 as i32, false),   // a fail-fast, which skips the handlers
            (0, false),
        ] {
            assert_eq!(is_fatal(code), fatal, "{:#010x}", code as u32);
        }
    }

    #[test]
    fn crash_report_lines_are_cut_short_and_keep_their_newline() {
        let mut line = heap_report::Line::new();
        let _ = write!(line, "leonida: {}", "x".repeat(300));
        let bytes = line.finish();
        assert_eq!(bytes.len(), 256);
        assert!(bytes.starts_with(b"leonida: xxx"));
        assert_eq!(bytes.last(), Some(&b'\n'));
        let mut line = heap_report::Line::new();
        heap_report::locate(&mut line, 0x10);
        assert_eq!(line.finish(), b"0x10\n");
    }

    #[test]
    fn crash_report_stack_words_stay_inside_the_stack() {
        let words = [0x11_u64, 0x22, 0x33, 0x44, 0x55];
        let base = words.as_ptr() as usize;
        let (low, high) = (base, base + 32);
        assert_eq!(heap_report::stack_word(base, 0, low, high), Ok(0x11));
        assert_eq!(heap_report::stack_word(base, 3, low, high), Ok(0x44));
        // Readable, but past the top of the stack or below its bottom.
        assert_eq!(heap_report::stack_word(base, 4, low, high), Err("off-stack"));
        assert_eq!(heap_report::stack_word(base - 8, 0, low, high), Err("off-stack"));
        // An address that would wrap around the address space.
        assert_eq!(heap_report::stack_word(usize::MAX - 7, 1, 0, usize::MAX), Err("off-stack"));
        assert_eq!(heap_report::stack_word(8, usize::MAX, 0, usize::MAX), Err("off-stack"));
        // Inside the bounds given, but not mapped.
        assert_eq!(heap_report::stack_word(0x10, 0, 0, 0x1000), Err("unreadable"));
    }

    /// 0 until the other thread tried the lock, then 1 if it holds it.
    static HELD: AtomicU8 = AtomicU8::new(0);

    /// Sets up a child: no fault dialog, the crash log at `log`, and the
    /// process heap's lock held by another thread from now on, so a report
    /// that allocated would wait forever.
    fn child_with_heap_locked(log: std::path::PathBuf) {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
        };
        use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapLock};
        use windows_sys::Win32::System::Threading::Sleep;

        // SAFETY: no Windows dialog for a fault in this process.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        log_crashes_to(log);
        std::thread::spawn(|| {
            // SAFETY: the process heap, locked and never unlocked.
            let held = unsafe { HeapLock(GetProcessHeap()) } != 0;
            HELD.store(if held { 1 } else { 2 }, Ordering::Release);
            // SAFETY: waits forever, holding the lock.
            unsafe { Sleep(u32::MAX) };
        });
        let held = loop {
            match HELD.load(Ordering::Acquire) {
                0 => std::hint::spin_loop(),
                state => break state == 1,
            }
        };
        if !held {
            std::process::exit(97);
        }
    }

    /// Ends this process with `code`, without the heap.
    fn end_process(code: u32) -> ! {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: ends this process.
        unsafe { TerminateProcess(GetCurrentProcess(), code) };
        unreachable!("the process was ended");
    }

    /// The child: raises heap corruption with the process heap locked.
    fn raise_heap_corruption(log: std::path::PathBuf) -> ! {
        use windows_sys::Win32::System::Diagnostics::Debug::RaiseException;

        // Ends the process with the exception's code after the loader's
        // handler, before Windows Error Reporting would see it.
        unsafe extern "system" fn end(info: *mut EXCEPTION_POINTERS) -> i32 {
            // SAFETY: the system passes valid exception pointers.
            let code = unsafe { (*(*info).ExceptionRecord).ExceptionCode };
            if code == HEAP_CORRUPTION {
                end_process(code as u32);
            }
            EXCEPTION_CONTINUE_SEARCH
        }

        // SAFETY: both stay valid for the process lifetime; the loader's
        // handler is called first.
        unsafe {
            AddVectoredExceptionHandler(1, Some(handler));
            AddVectoredExceptionHandler(0, Some(end));
        }
        child_with_heap_locked(log);
        // SAFETY: a non-continuable exception without parameters.
        unsafe { RaiseException(HEAP_CORRUPTION as u32, 1, 0, std::ptr::null()) };
        unreachable!("heap corruption continued");
    }

    /// Exit code of the second child when both handlers passed the later
    /// access violation on; 98 when the vectored handler did not.
    const PASSED_ON: u32 = 0x2A;

    /// The child: once heap corruption is being reported, an access
    /// violation on the reporting thread (as the unwind reading a damaged
    /// frame would raise) is passed on by the vectored handler and the
    /// unhandled filter alike, with nothing allocated or printed for it.
    fn fault_after_heap_corruption(log: std::path::PathBuf) -> ! {
        use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_RECORD, RtlCaptureContext};

        child_with_heap_locked(log);
        // SAFETY: a zeroed CONTEXT is valid, then filled with this thread's.
        let mut context = Aligned16(unsafe { std::mem::zeroed() });
        // SAFETY: an aligned, writable CONTEXT.
        unsafe { RtlCaptureContext(&mut context.0) };
        // SAFETY: a zeroed EXCEPTION_RECORD is valid.
        let mut record: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        record.ExceptionCode = HEAP_CORRUPTION;
        record.ExceptionAddress = context.0.Rip as *mut _;
        let mut info = EXCEPTION_POINTERS { ExceptionRecord: &mut record, ContextRecord: &mut context.0 };
        // SAFETY: valid pointers for the duration of each call.
        unsafe { handler(&mut info) };

        // SAFETY: as above; the record is not borrowed by `info` while written.
        unsafe {
            let record = &mut *info.ExceptionRecord;
            record.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
            record.NumberParameters = 2;
            record.ExceptionInformation[0] = 0;
            record.ExceptionInformation[1] = 0x10;
        }
        // SAFETY: as above.
        if unsafe { handler(&mut info) } != EXCEPTION_CONTINUE_SEARCH {
            end_process(98);
        }
        // SAFETY: as above.
        unsafe { report_unhandled(&info) };
        end_process(PASSED_ON);
    }

    /// Runs the calling test again in a child with `var` set to a fresh log
    /// path. Returns whether it ended within a minute, its exit code, its
    /// stderr and the log. Both pipes are drained while it runs, so a child
    /// that fills one cannot look hung.
    fn run_child(var: &str) -> (bool, Option<i32>, String, String) {
        use std::io::Read as _;

        let exe = std::env::current_exe().unwrap();
        let log = exe.with_file_name(format!("{}-{}.log", var.to_ascii_lowercase(), std::process::id()));
        let _ = std::fs::remove_file(&log);
        let mut child = std::process::Command::new(&exe)
            .args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--test-threads=1"])
            .env(var, &log)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let drain = |mut pipe: Box<dyn std::io::Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.read_to_end(&mut bytes);
                bytes
            })
        };
        let stdout = drain(Box::new(child.stdout.take().unwrap()));
        let stderr = drain(Box::new(child.stderr.take().unwrap()));
        let started = Instant::now();
        let ended = loop {
            if child.try_wait().unwrap().is_some() {
                break true;
            }
            if started.elapsed() > Duration::from_secs(60) {
                let _ = child.kill();
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let status = child.wait().unwrap();
        let _ = stdout.join();
        let stderr = String::from_utf8_lossy(&stderr.join().unwrap()).into_owned();
        let file = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(&log);
        (ended, status.code(), stderr, file)
    }

    #[test]
    fn heap_corruption_crash_is_reported_without_the_heap() {
        const CHILD: &str = "LEONIDA_TEST_HEAP_CORRUPTION_LOG";
        if let Some(log) = std::env::var_os(CHILD) {
            raise_heap_corruption(log.into());
        }
        let (ended, code, stderr, file) = run_child(CHILD);
        assert!(ended, "the report waited on the locked heap:\n{stderr}");
        assert_eq!(code, Some(HEAP_CORRUPTION), "{stderr}");

        let exe = std::env::current_exe().unwrap();
        let binary = exe.file_name().unwrap().to_string_lossy().to_ascii_lowercase();
        for report in [&stderr, &file] {
            let lower = report.to_ascii_lowercase();
            assert_eq!(lower.matches("leonida: unhandled exception 0xc0000374 at ").count(), 1, "{report}");
            assert!(
                lower
                    .lines()
                    .any(|line| line.trim_start().starts_with('#') && line.contains(&format!(" {binary}+0x"))),
                "no frame in {binary}:\n{report}"
            );
            assert!(lower.contains("\n  stack rsp+0x00: 0x"), "{report}");
        }
        assert!(file.starts_with("unix time "), "{file}");
        // What needs no unwind is on disk before the unwind starts.
        let core = file.find("\n  stack rsp+0xe0:").expect("the last stack line");
        let frame = file.find("\n  #0 ").expect("the first frame");
        assert!(core < frame, "{file}");
    }

    /// The child: a breakpoint nobody handles, as the title's own when its frame stands, with the card waited for.
    fn break_with_the_card_waited_for(log: std::path::PathBuf) -> ! {
        use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_RECORD, RtlCaptureContext};

        log_crashes_to(log);
        // SAFETY: a zeroed CONTEXT is valid, then filled with this thread's; so is a zeroed EXCEPTION_RECORD.
        let mut context = Aligned16(unsafe { std::mem::zeroed() });
        let mut record: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        // SAFETY: an aligned, writable CONTEXT.
        unsafe { RtlCaptureContext(&mut context.0) };
        record.ExceptionCode = EXCEPTION_BREAKPOINT;
        record.ExceptionAddress = context.0.Rip as *mut _;
        let info = EXCEPTION_POINTERS { ExceptionRecord: &mut record, ContextRecord: &mut context.0 };
        // Not waited for: nothing of it. Then 27 s, and one second more at each time it is asked.
        static SECONDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(26);
        card_wait_from(|| Some(SECONDS.fetch_add(1, Ordering::Relaxed)).filter(|&s| s > 26));
        // Nothing is known of the pools at first, either.
        rooms_from(|| (SECONDS.load(Ordering::Relaxed) > 27).then(|| "a pool: at most 7 of 9".into()));
        // SAFETY: valid pointers for the duration of each call.
        unsafe {
            report_unhandled(&info);
            report_unhandled(&info);
        }
        end_process(0);
    }

    #[test]
    fn a_report_says_for_how_long_the_card_was_waited_for() {
        const CHILD: &str = "LEONIDA_TEST_CARD_WAIT_LOG";
        if let Some(log) = std::env::var_os(CHILD) {
            break_with_the_card_waited_for(log.into());
        }
        let (ended, code, stderr, file) = run_child(CHILD);
        assert!(ended && code == Some(0), "{stderr}");
        for report in [&stderr, &file] {
            assert_eq!(report.matches("leonida: unhandled exception 0x80000003 at ").count(), 2, "{report}");
            // Asked once a report, so both places have the same.
            assert_eq!(report.matches("the card was being waited for").count(), 1, "{report}");
            assert!(report.contains("\n  the card was being waited for, for 27 s\n  rax "), "{report}");
            // How full the pools were: behind the frames, which a fault there would lose.
            assert_eq!(report.matches("\n  a pool: at most 7 of 9\n").count(), 1, "{report}");
            assert!(report.rfind("\n  #0 ") < report.find("\n  a pool: "), "{report}");
        }
    }

    /// Uses up the stack of the thread it runs on.
    #[inline(never)]
    fn deeper(n: u64) -> u64 {
        let here = std::hint::black_box([n; 64]);
        if n == 0 { here[1] } else { deeper(std::hint::black_box(n + 1)) + here[(n % 64) as usize] }
    }

    /// The child: a thread made as the title makes its own runs out of stack.
    fn run_out_of_stack(log: std::path::PathBuf) -> ! {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
        };
        use windows_sys::Win32::System::Threading::{CreateThread, INFINITE, WaitForSingleObject};

        unsafe extern "system" fn start(_: *mut core::ffi::c_void) -> u32 {
            deeper(1) as u32
        }

        // SAFETY: no Windows dialog for a fault in this process.
        unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
        log_crashes_to(log);
        report_crashes();
        // SAFETY: a thread of ours, waited for until the process ends with it.
        unsafe {
            let thread = CreateThread(std::ptr::null(), 0x4_0000, Some(start), std::ptr::null(), 0, std::ptr::null_mut());
            WaitForSingleObject(thread, INFINITE);
        }
        end_process(97);
    }

    #[test]
    fn a_thread_of_the_titles_that_runs_out_of_stack_is_reported() {
        const CHILD: &str = "LEONIDA_TEST_STACK_OVERFLOW_LOG";
        if let Some(log) = std::env::var_os(CHILD) {
            run_out_of_stack(log.into());
        }
        let (ended, code, stderr, file) = run_child(CHILD);
        assert!(ended, "{stderr}");
        assert_eq!(code, Some(EXCEPTION_STACK_OVERFLOW), "{stderr}");
        let lower = file.to_ascii_lowercase();
        assert!(lower.contains("0xc00000fd") && lower.contains("ran out of stack"), "{file:?}\n{stderr}");
        let exe = std::env::current_exe().unwrap();
        let ours = format!(" {}+0x", exe.file_name().unwrap().to_string_lossy().to_ascii_lowercase());
        assert!(lower.lines().filter(|l| l.trim_start().starts_with('#') && l.contains(&ours)).count() > 8, "{file}");
    }

    #[test]
    fn exceptions_after_heap_corruption_are_not_described_with_the_heap() {
        const CHILD: &str = "LEONIDA_TEST_HEAP_CORRUPTION_THEN_FAULT_LOG";
        if let Some(log) = std::env::var_os(CHILD) {
            fault_after_heap_corruption(log.into());
        }
        let (ended, code, stderr, file) = run_child(CHILD);
        assert!(ended, "a report waited on the locked heap:\n{stderr}");
        assert_eq!(code, Some(PASSED_ON as i32), "{stderr}");
        for report in [&stderr, &file] {
            let lower = report.to_ascii_lowercase();
            assert_eq!(lower.matches("leonida: unhandled exception 0xc0000374 at ").count(), 1, "{report}");
            assert!(!lower.contains("0xc0000005"), "{report}");
        }
    }
}

#[cfg(test)]
mod frame_pool_tests {
    use super::{
        FRAME_POOL_LOAD, FRAME_POOL_LOAD_CODE, FRAME_POOL_RESUME, FRAME_POOL_STOP, FRAME_POOL_WORDS, FramePoolStop,
    };
    use leonida_core::title_code::Code;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    const BASE: usize = 0x7ff6_0000_0000;
    const STOP: usize = BASE + FRAME_POOL_STOP;
    const WORD: u64 = 0x0040_0000_0000_0000;
    const SHORT: Duration = Duration::from_millis(5);
    /// Code of ours in the place of the stop's and the load's.
    const STOP_BYTES: [u8; 5] = [0xcc, 1, 2, 3, 4];
    const LOAD_BYTES: [u8; 11] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

    /// [`super::frame_pool_written`] of an image that holds our code.
    fn frame_pool_written(
        at: usize,
        pool: u64,
        loaded: u64,
        module: impl FnOnce() -> Option<String>,
        read: impl Fn(usize, &mut [u8]) -> bool,
        wait: Duration,
    ) -> FramePoolStop {
        super::frame_pool_written(at, pool, loaded, module, read, &[Code::of(&STOP_BYTES), Code::of(&LOAD_BYTES)], wait)
    }

    /// A fake image at `BASE`: the stop's and the load's bytes, and pool 1's
    /// word as `word` holds it. Nothing else is readable.
    fn image(word: Arc<AtomicU64>) -> impl Fn(usize, &mut [u8]) -> bool {
        move |at, out: &mut [u8]| {
            let bytes = if at == STOP {
                STOP_BYTES.to_vec()
            } else if at == BASE + FRAME_POOL_LOAD {
                LOAD_BYTES.to_vec()
            } else if at == BASE + FRAME_POOL_WORDS + 8 {
                word.load(Ordering::Acquire).to_le_bytes().to_vec()
            } else {
                return false;
            };
            out.copy_from_slice(&bytes[..out.len()]);
            true
        }
    }

    fn fixed(word: u64) -> impl Fn(usize, &mut [u8]) -> bool {
        image(Arc::new(AtomicU64::new(word)))
    }

    fn named(rva: usize) -> impl FnOnce() -> Option<String> {
        move || Some(format!("leonida-image-{}.dll+{rva:#x}", crate::hooks::BUILD_1_0_2_1))
    }

    #[test]
    fn a_word_written_by_then_resumes_after_the_load() {
        assert_eq!(
            frame_pool_written(STOP, 1, 0, named(FRAME_POOL_STOP), fixed(WORD), SHORT),
            FramePoolStop::Resume { word: WORD, rip: (BASE + FRAME_POOL_RESUME) as u64 }
        );
    }

    #[test]
    fn a_word_written_during_the_wait_resumes_with_that_word() {
        let word = Arc::new(AtomicU64::new(0));
        let setup = {
            let word = word.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                word.store(WORD, Ordering::Release);
            })
        };
        let found = frame_pool_written(STOP, 1, 0, named(FRAME_POOL_STOP), image(word), Duration::from_secs(5));
        setup.join().unwrap();
        assert_eq!(found, FramePoolStop::Resume { word: WORD, rip: (BASE + FRAME_POOL_RESUME) as u64 });
    }

    #[test]
    fn a_word_never_written_leaves_the_stop_after_the_whole_wait() {
        let started = Instant::now();
        assert_eq!(
            frame_pool_written(STOP, 1, 0, named(FRAME_POOL_STOP), fixed(0), Duration::from_millis(30)),
            FramePoolStop::NeverWritten
        );
        assert!(started.elapsed() >= Duration::from_millis(30));
        // A word that cannot be read (pool 2 is not in the fake image) is not waited for.
        assert_eq!(
            frame_pool_written(STOP, 2, 0, named(FRAME_POOL_STOP), fixed(WORD), Duration::from_secs(5)),
            FramePoolStop::NeverWritten
        );
    }

    #[test]
    fn any_other_breakpoint_is_left_alone() {
        let unasked = || -> Option<String> { panic!("module asked for") };
        // A pool loaded as written (set up and full), and a pool number past the last.
        assert_eq!(frame_pool_written(STOP, 1, WORD, unasked, fixed(WORD), SHORT), FramePoolStop::NotThis);
        assert_eq!(frame_pool_written(STOP, 6, 0, unasked, fixed(WORD), SHORT), FramePoolStop::NotThis);
        // Another place in the image, another build, no module.
        assert_eq!(frame_pool_written(STOP, 1, 0, named(0x131f50), fixed(WORD), SHORT), FramePoolStop::NotThis);
        let other = || Some("leonida-image-0123456789abcdef.dll+0x31f50".to_owned());
        assert_eq!(frame_pool_written(STOP, 1, 0, other, fixed(WORD), SHORT), FramePoolStop::NotThis);
        assert_eq!(frame_pool_written(STOP, 1, 0, || None, fixed(WORD), SHORT), FramePoolStop::NotThis);
        // Other bytes at the stop or the load.
        let nothing = |_: usize, _: &mut [u8]| false;
        assert_eq!(frame_pool_written(STOP, 1, 0, named(FRAME_POOL_STOP), nothing, SHORT), FramePoolStop::NotThis);
        let other_load = |at: usize, out: &mut [u8]| {
            if at == STOP {
                out.copy_from_slice(&STOP_BYTES);
            } else {
                out.fill(0x90);
            }
            true
        };
        assert_eq!(frame_pool_written(STOP, 1, 0, named(FRAME_POOL_STOP), other_load, SHORT), FramePoolStop::NotThis);
        // An address below the stop's offset cannot be the image.
        assert_eq!(frame_pool_written(0x1000, 1, 0, named(FRAME_POOL_STOP), fixed(WORD), SHORT), FramePoolStop::NotThis);
    }

    /// The load, its flag test (9 bytes) and the resume point follow each
    /// other, a short way before the stop.
    #[test]
    fn the_resume_point_follows_the_load_in_the_same_function() {
        assert_eq!(FRAME_POOL_LOAD + FRAME_POOL_LOAD_CODE.length() + 9, FRAME_POOL_RESUME);
        const { assert!(FRAME_POOL_RESUME < FRAME_POOL_STOP && FRAME_POOL_STOP - FRAME_POOL_RESUME < 0x80) };
    }
}

#[cfg(test)]
mod frame_stall_tests {
    use super::{FRAME_STALL_BREAK, FRAME_STALL_BREAK_CODE, frame_stall_break};
    use leonida_core::title_code::Code;

    const BASE: usize = 0x7ff6_0000_0000;
    const AT: usize = BASE + FRAME_STALL_BREAK;
    /// Code of ours in the place of the break's.
    const BYTES: [u8; 3] = [0xcc, 1, 2];

    fn read(at: usize, out: &mut [u8]) -> bool {
        out.copy_from_slice(&BYTES[..out.len()]);
        at == AT
    }

    fn named(build: &str, rva: usize) -> impl FnOnce() -> Option<String> + use<> {
        let name = format!("leonida-image-{build}.dll+{rva:#x}");
        move || Some(name)
    }

    #[test]
    fn the_frame_stall_break_is_known_by_its_place_and_its_code() {
        let build = crate::hooks::BUILD_1_0_2_1;
        let code = Code::of(&BYTES);
        assert!(frame_stall_break(AT, named(build, FRAME_STALL_BREAK), read, &code));
        assert_eq!(FRAME_STALL_BREAK_CODE.length(), BYTES.len());
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`; skipped without. It is only read.
    #[test]
    fn the_break_is_where_the_build_has_it() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        let there = |at: usize, out: &mut [u8]| {
            let found = leonida_core::title_code::in_file(&file, at - BASE, out.len());
            found.map(|found| out.copy_from_slice(found)).is_some()
        };
        let name = named(crate::hooks::BUILD_1_0_2_1, FRAME_STALL_BREAK);
        assert!(frame_stall_break(AT, name, there, &FRAME_STALL_BREAK_CODE));
    }

    #[test]
    fn every_other_breakpoint_stays_a_stop() {
        let build = crate::hooks::BUILD_1_0_2_1;
        let code = Code::of(&BYTES);
        // Another place of the page: the module is not even asked for.
        assert!(!frame_stall_break(AT + 1, || panic!("asked"), read, &code));
        // The same place in a page of the title that is not its own, another build, no module.
        assert!(!frame_stall_break(AT, named(build, FRAME_STALL_BREAK + 0x1000), read, &code));
        assert!(!frame_stall_break(AT, named(build, 0x1227_9daa), read, &code));
        assert!(!frame_stall_break(AT, named("0123456789abcdef", FRAME_STALL_BREAK), read, &code));
        assert!(!frame_stall_break(AT, || None, read, &code));
        // Other code there, and memory that cannot be read.
        assert!(!frame_stall_break(AT, named(build, FRAME_STALL_BREAK), read, &Code::of(&[0xcc, 1, 3])));
        assert!(!frame_stall_break(AT, named(build, FRAME_STALL_BREAK), |_, _| false, &code));
    }
}

#[cfg(test)]
mod first_chance_tests {
    use super::{EXCEPTION_ACCESS_VIOLATION as AV, FATAL, FirstChance, REPORTS_PER_SITE, Site, first_chance, repeats_limited};

    #[test]
    fn a_repeating_access_violation_is_reported_then_summed_up() {
        let sites = [const { Site::new() }; 4];
        for _ in 0..REPORTS_PER_SITE {
            assert_eq!(first_chance(&sites, AV, 0x1000), FirstChance::Report);
        }
        let mut lines = Vec::new();
        for _ in REPORTS_PER_SITE..1024 {
            match first_chance(&sites, AV, 0x1000) {
                FirstChance::Quiet => {}
                FirstChance::Summary(n) => lines.push(n),
                FirstChance::Report => panic!("a full report past the limit"),
            }
        }
        assert_eq!(lines, [16, 32, 64, 128, 256, 512, 1024]);
        // Another instruction has its own reports.
        assert_eq!(first_chance(&sites, AV, 0x2000), FirstChance::Report);
    }

    #[test]
    fn other_codes_a_null_address_and_a_full_table_are_always_reported() {
        let sites = [const { Site::new() }; 2];
        for at in [0x10, 0x20] {
            for _ in 0..=REPORTS_PER_SITE {
                first_chance(&sites, AV, at);
            }
        }
        for _ in 0..100 {
            assert_eq!(first_chance(&sites, AV, 0x30), FirstChance::Report);
            assert_eq!(first_chance(&sites, AV, 0), FirstChance::Report);
            for code in FATAL.into_iter().filter(|&c| c != AV) {
                assert_eq!(first_chance(&sites, code, 0x10), FirstChance::Report, "{code:#x}");
            }
        }
    }

    #[test]
    fn the_switch_is_on_unless_said_off() {
        assert!(repeats_limited(None));
        assert!(repeats_limited(Some("1")));
        for off in ["0", "off", "FALSE", " no "] {
            assert!(!repeats_limited(Some(off)), "{off}");
        }
    }
}
