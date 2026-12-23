//! Overrides of shared Windows APIs whose console meaning differs.
//!
//! Only the differences live here; everything else passes through to the
//! host (see `HostPolicy`).
#![allow(non_snake_case)]
// Title code calls these through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{CStr, c_void};
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};

use crate::modules::files::host;
use crate::{HleModule, HostPolicy, hle_export, registry, runtime};

/// `GetModuleHandleW(NULL)` must return the title's image, not our exe;
/// title images and our console modules are found by name.
pub extern "system" fn GetModuleHandleW(name: *const u16) -> *mut c_void {
    if name.is_null() {
        return runtime::main_image().unwrap_or(0) as *mut c_void;
    }
    find_module(&wide(name), false).unwrap_or_else(|| host::get_module_handle_w(name))
}

/// See [`GetModuleHandleW`].
pub extern "system" fn GetModuleHandleA(name: *const u8) -> *mut c_void {
    if name.is_null() {
        return runtime::main_image().unwrap_or(0) as *mut c_void;
    }
    find_module(&narrow(name), false).unwrap_or_else(|| host::get_module_handle_a(name))
}

/// A NUL-terminated string from the title.
fn narrow(text: *const u8) -> String {
    // SAFETY: the title passes a NUL-terminated string.
    unsafe { CStr::from_ptr(text.cast()) }
        .to_string_lossy()
        .into_owned()
}

/// See [`narrow`].
fn wide(text: *const u16) -> String {
    // SAFETY: the title passes a NUL-terminated string.
    unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

/// A title image's path is its original file, not our cache copy;
/// `NULL` means the title's exe.
pub extern "system" fn GetModuleFileNameW(module: *mut c_void, out: *mut u16, size: u32) -> u32 {
    let Some(path) = title_path(module) else {
        return host::get_module_file_name_w(module, out, size);
    };
    let wide: Vec<u16> = path.encode_utf16().collect();
    // SAFETY: the title passes a buffer of `size` characters.
    copy_truncated(&wide, unsafe {
        std::slice::from_raw_parts_mut(out, size as usize)
    })
}

/// See [`GetModuleFileNameW`].
pub extern "system" fn GetModuleFileNameA(module: *mut c_void, out: *mut u8, size: u32) -> u32 {
    let Some(path) = title_path(module) else {
        return host::get_module_file_name_a(module, out, size);
    };
    let path = wide_to_code_page(&path, CP_ACP);
    // SAFETY: the title passes a buffer of `size` bytes.
    copy_truncated(&path, unsafe {
        std::slice::from_raw_parts_mut(out, size as usize)
    })
}

/// Converts a Windows path for an `A` API using its specified code page.
pub(super) fn wide_to_code_page(text: &str, code_page: u32) -> Vec<u8> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let Ok(wide_len) = i32::try_from(wide.len()) else {
        return Vec::new();
    };
    // SAFETY: `wide` is valid UTF-16 and the null output requests the required size.
    let len = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            wide.as_ptr(),
            wide_len,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if len <= 0 {
        return Vec::new();
    }
    let mut bytes = vec![0; len as usize];
    // SAFETY: `bytes` has the capacity returned by the sizing call above.
    let written = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            wide.as_ptr(),
            wide_len,
            bytes.as_mut_ptr(),
            len,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if written == len { bytes } else { Vec::new() }
}

/// The inverse of [`wide_to_code_page`]: decodes the bytes of an `A` API
/// string written in `code_page`. Invalid input gives an empty string.
pub(super) fn code_page_to_string(bytes: &[u8], code_page: u32) -> String {
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::new();
    };
    if len == 0 {
        return String::new();
    }
    // SAFETY: `bytes` is valid for `len` bytes and the null output requests the required size.
    let wide_len =
        unsafe { MultiByteToWideChar(code_page, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    if wide_len <= 0 {
        return String::new();
    }
    let mut wide = vec![0u16; wide_len as usize];
    // SAFETY: `wide` has the capacity returned by the sizing call above.
    let written = unsafe {
        MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            len,
            wide.as_mut_ptr(),
            wide_len,
        )
    };
    if written == wide_len {
        String::from_utf16_lossy(&wide)
    } else {
        String::new()
    }
}

fn title_path(module: *mut c_void) -> Option<String> {
    let base = if module.is_null() {
        runtime::main_image()?
    } else {
        module as usize
    };
    Some(runtime::image_path(base)?.to_string_lossy().into_owned())
}

/// `GetModuleFileName`'s contract: copy with a NUL; if it does not fit,
/// truncate to the buffer, report `ERROR_INSUFFICIENT_BUFFER` and return
/// the buffer size.
fn copy_truncated<T: Copy + Default>(text: &[T], out: &mut [T]) -> u32 {
    let Some(room) = out.len().checked_sub(1) else {
        host::set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    };
    let n = text.len().min(room);
    out[..n].copy_from_slice(&text[..n]);
    out[n] = T::default();
    if n < text.len() {
        host::set_last_error(ERROR_INSUFFICIENT_BUFFER);
        return out.len() as u32;
    }
    n as u32
}

const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

/// Console-only DLLs we implement load as a pseudo handle (titles load
/// `xgameruntime.dll` this way), the title's DLLs as the images we map
/// (on first use if nothing imports them); anything else loads on the host.
pub extern "system" fn LoadLibraryExA(
    name: *const u8,
    file: *mut c_void,
    flags: u32,
) -> *mut c_void {
    if !name.is_null()
        && let Some(handle) = find_module(&narrow(name), runs_code(flags))
    {
        return handle;
    }
    host::load_library_ex_a(name, file, flags)
}

/// See [`LoadLibraryExA`].
pub extern "system" fn LoadLibraryExW(
    name: *const u16,
    file: *mut c_void,
    flags: u32,
) -> *mut c_void {
    if !name.is_null()
        && let Some(handle) = find_module(&wide(name), runs_code(flags))
    {
        return handle;
    }
    host::load_library_ex_w(name, file, flags)
}

/// False for loads as data or resources (`DONT_RESOLVE_DLL_REFERENCES`,
/// `LOAD_LIBRARY_AS_DATAFILE(_EXCLUSIVE)`, `AS_IMAGE_RESOURCE`): those run
/// no code, so a title DLL we have not mapped can go to the host.
fn runs_code(flags: u32) -> bool {
    flags & (0x1 | 0x2 | 0x20 | 0x40) == 0
}

pub extern "system" fn LoadLibraryA(name: *const u8) -> *mut c_void {
    LoadLibraryExA(name, std::ptr::null_mut(), 0)
}

pub extern "system" fn LoadLibraryW(name: *const u16) -> *mut c_void {
    LoadLibraryExW(name, std::ptr::null_mut(), 0)
}

/// Looks up our implementations behind a pseudo handle; real modules go to
/// the host.
pub extern "system" fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void {
    // `NULL` is the process's exe, which for the title is its own image.
    let module = if module.is_null() {
        runtime::main_image().unwrap_or(0) as *mut c_void
    } else {
        module
    };
    let Some(m) = registry().iter().find(|m| handle(m) == module) else {
        return host_override(module, name).unwrap_or_else(|| host::get_proc_address(module, name));
    };
    // Values below 0x10000 are ordinals; we export by name only. A miss
    // fails as the host's does, with the last error set.
    if (name as usize) < 0x1_0000 {
        tracing::warn!(
            module = m.name,
            ordinal = name as usize,
            "GetProcAddress: by ordinal, not supported"
        );
        host::set_last_error(ERROR_PROC_NOT_FOUND);
        return std::ptr::null_mut();
    }
    // SAFETY: not an ordinal, so the title passes a NUL-terminated name.
    let name = unsafe { CStr::from_ptr(name.cast()) }.to_string_lossy();
    match m.exports.iter().find(|e| e.name == name) {
        Some(e) => e.address as *mut c_void,
        None => {
            tracing::warn!(module = m.name, %name, "GetProcAddress: not implemented");
            host::set_last_error(ERROR_PROC_NOT_FOUND);
            std::ptr::null_mut()
        }
    }
}

/// Every name a module of ours exports (the registry does not change once
/// made), for [`host_override`]'s early answer.
fn overridden_name(name: &str) -> bool {
    static NAMES: std::sync::LazyLock<std::collections::HashSet<&'static str>> =
        std::sync::LazyLock::new(|| registry().iter().flat_map(|m| m.exports.iter().map(|e| e.name)).collect());
    NAMES.contains(name)
}

/// `LEONIDA_FAST_PROC_LOOKUP` (on unless `0`, `off`, `false`, `no`): the
/// title's `GetProcAddress` of a host function goes straight to the host
/// when no module of ours exports that name, without the image table's
/// lock and the module path query of every lookup. Same answers.
fn fast_override_reject() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var("LEONIDA_FAST_PROC_LOOKUP")
            .is_ok_and(|v| ["0", "off", "false", "no"].iter().any(|w| v.trim().eq_ignore_ascii_case(w)))
    })
}

/// What a host module's `name` (or ordinal) is bound to at import binding
/// when we override it: a title that looks a function up by name must not
/// get past our overrides (the network guard, path rewriting).
fn host_override(module: *mut c_void, name: *const u8) -> Option<*mut c_void> {
    if module.is_null() {
        return None;
    }
    let symbol = if (name as usize) < 0x1_0000 {
        format!("#{}", name as usize)
    } else {
        narrow(name)
    };
    // A name no module of ours exports cannot be overridden: no need for
    // the image table's lock or the module's path (the title looks native
    // functions up by name while it plays, events and waits among them).
    if fast_override_reject() && !overridden_name(&symbol) {
        return None;
    }
    if runtime::image_path(module as usize).is_some() {
        return None;
    }
    let mut path = [0u16; 260];
    let len = host::get_module_file_name_w(module, path.as_mut_ptr(), path.len() as u32) as usize;
    let path = String::from_utf16_lossy(&path[..len.min(path.len())]);
    let file = path.rsplit('\\').next()?;
    crate::registry::lookup(file, &symbol).map(|address| address as *mut c_void)
}

/// Our pseudo modules and the title's images stay loaded: `LoadLibrary`
/// took no reference on them, so the host's count must not drop.
pub extern "system" fn FreeLibrary(module: *mut c_void) -> i32 {
    if registry().iter().any(|m| handle(m) == module)
        || runtime::image_path(module as usize).is_some()
    {
        return 1;
    }
    host::free_library(module)
}

/// Title images hear of thread starts and ends from us, not from the
/// Windows loader (`leonida_loader::disable_thread_calls`).
pub extern "system" fn DisableThreadLibraryCalls(module: *mut c_void) -> i32 {
    host::disable_thread_library_calls(module)
}

/// Title debug output goes to our log (no debugger needs to be attached).
pub extern "system" fn OutputDebugStringA(text: *const u8) {
    if !text.is_null() {
        title_said(&narrow(text));
    }
}

/// See [`OutputDebugStringA`].
pub extern "system" fn OutputDebugStringW(text: *const u16) {
    if !text.is_null() {
        title_said(&wide(text));
    }
}

/// Logs a line of the title's debug output and keeps it for crash reports.
/// Players share both, so neither shows this PC's name or addresses
/// ([`super::net::scrub`]).
fn title_said(text: &str) {
    title_said_to(text, host::note_title_output);
}

/// [`title_said`] with where the line is kept given (a test's own in tests).
pub(crate) fn title_said_to(text: &str, keep: fn(&str)) {
    let text = super::net::scrub(text);
    keep(text.trim());
    tracing::info!(target: "title", "{}", text.trim_end());
}

/// Keeps how the title ended the run, and where from: the log that says so goes with the next start.
fn ends(how: std::fmt::Arguments) {
    leonida_loader::last_steps::said(format_args!("the end: {how}"));
    leonida_loader::last_steps::said(format_args!("from {}", host::callers()));
}

/// The CRT's `exit`, through which the title's entry point returns: logs
/// the code and the caller, then exits on the host.
pub extern "C" fn exit(code: i32) -> ! {
    ends(format_args!("the title exits, code {code}"));
    tracing::info!(code, from = %host::callers(), "title: exits");
    super::gameinput::shutdown();
    super::xgamesave::settle();
    host::exit(code)
}

/// The CRT's `abort` (also reached from `terminate`): logged like [`exit`].
pub extern "C" fn abort() -> ! {
    ends(format_args!("the title aborts"));
    tracing::error!(from = %host::callers(), "title: aborts");
    super::gameinput::shutdown();
    super::xgamesave::settle();
    host::abort()
}

/// The CRT's `terminate` and the STL's invalid-argument exit: logged, then
/// the host's `abort`.
pub extern "C" fn terminate() -> ! {
    ends(format_args!("the title calls terminate"));
    tracing::error!(from = %host::callers(), "title: calls terminate");
    super::gameinput::shutdown();
    super::xgamesave::settle();
    host::abort()
}

/// See [`terminate`].
pub extern "C" fn _invalid_parameter_noinfo_noreturn() -> ! {
    ends(format_args!("the title passed an invalid parameter"));
    tracing::error!(from = %host::callers(), "title: passed an invalid parameter");
    host::abort()
}

/// Logs where the host C runtime's `abort` was called from: an exit (code 3,
/// or the fast-fail exception 0xC0000409 when the C runtime reports the
/// fault, as the Windows C runtime does by default in release builds) that
/// the title's own hooks above never see, from inside a host DLL the title
/// passes through to (its C++ runtime terminating on an exception nothing
/// catches, a library's own fatal check) or from ours.
/// Under Proton the title vanished this way during its first load with
/// nothing in any log. The handler returns, and the abort goes on.
pub fn report_host_aborts() {
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn on_abort(_: i32) {
        let mut frames = [std::ptr::null_mut(); 40];
        // SAFETY: fills at most `frames.len()` return addresses.
        let n = unsafe {
            RtlCaptureStackBackTrace(0, frames.len() as u32, frames.as_mut_ptr(), std::ptr::null_mut())
        };
        let stack: Vec<_> = frames[..usize::from(n)]
            .iter()
            .map(|&f| leonida_loader::locate(f as usize))
            .collect();
        leonida_loader::log_crash(&host_abort_line(&std::thread::current(), &stack));
    }
    const SIGABRT: i32 = 22;
    // SAFETY: the C runtime's `signal` with a handler of the right type.
    unsafe { signal(SIGABRT, on_abort) };
}

/// The crash-log line for a host abort on `thread`, its stack innermost
/// first.
fn host_abort_line(thread: &std::thread::Thread, stack: &[String]) -> String {
    format!(
        "host abort (the process ends with exit code 3, or 0xC0000409 if the C runtime reports \
         the fault) on thread {:?} ({}): {}",
        thread.id(),
        thread.name().unwrap_or("unnamed"),
        stack.join(" < ")
    )
}

/// The title's unhandled-exception filter. Ours stands in front of it and
/// reports the crash first; the title still gets its own back.
static TITLE_FILTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub extern "system" fn SetUnhandledExceptionFilter(filter: usize) -> usize {
    host::set_unhandled_exception_filter(report_unhandled);
    TITLE_FILTER.swap(filter, std::sync::atomic::Ordering::AcqRel)
}

extern "system" fn report_unhandled(info: *const c_void) -> i32 {
    host::report_unhandled(info);
    match TITLE_FILTER.load(std::sync::atomic::Ordering::Acquire) {
        0 => 0, // EXCEPTION_CONTINUE_SEARCH
        filter => {
            type Filter = extern "system" fn(*const c_void) -> i32;
            // SAFETY: the title registered this filter.
            let filter: Filter = unsafe { std::mem::transmute(filter) };
            filter(info)
        }
    }
}

/// See [`exit`]; only the current process is logged.
pub extern "system" fn TerminateProcess(process: *mut c_void, code: u32) -> i32 {
    if process as isize == -1 {
        ends(format_args!("the title terminates the process, code {code:#x}"));
        tracing::info!(code, from = %host::callers(), "title: terminates the process");
        super::gameinput::shutdown();
        super::xgamesave::settle();
    }
    host::terminate_process(process, code)
}

/// The title's thread priorities: a request above normal ("above normal",
/// "highest") is held at normal; the others go through as asked (normal
/// and below, idle, time critical, which its audio thread asks for, and
/// the background modes). `LEONIDA_TITLE_PRIORITY_CAP=0` passes them all
/// through, as before. The requests held are logged at every power of two
/// of their count.
///
/// Darner saw ten of the title's job threads ask for "highest" and spin
/// while they wait, above the threads that record and submit its frames.
/// After Mandy's `LEONIDA_TITLE_PRIORITY_MAX=0` (on in its beta), itself
/// after `effective_title_priority` of the branch test/prio-ceiling-main
/// and TrustNo1/Darner's `title_priority` cap (GPL-3.0-or-later).
///
/// On this tree, PROVISIONAL (n = 2, A B B A after 2 warm-ups, DLSS
/// Quality, on autopilot): RTX 5070 Ti at Max 1440p neutral (off 25.15,
/// on 24.85 frames/s mean, within noise); RTX 4070 Laptop 8 GB on a Vice
/// City lap at 1080p with RT, on faster in both pairs by 1 to 4 frames/s
/// (medians off 18.2 / 21.4, on 22.3 / 22.6).
///
/// Measured first on Mandy's tree: there its own helper and
/// submitting threads ran above normal (here the layer's frame threads run
/// at normal, level with the threads held), idle and lowest were lifted to
/// below normal, and the A/B ran within runs beside the title's affinity.
/// RTX 3090 + i9-13900K: +1.02 frames/s [+0.49; +1.55] pooled over two
/// runs, 16-17 threads held. Six-core AMD + RX 6800, Series S, four ABBA
/// pairs (`perf/darner-title-priority-ceiling`, findings "Title job
/// priority on the Boat route"): standing still 28.55 against 26.95
/// frames/s, moving onto the bridge 19.07 against 21.31 with a p99 of
/// 271 against 123 ms, both intervals including zero and every moving run
/// compiling pipelines. Its audio captures (one run an arm, the longest
/// silence standing still): 90 ms held at normal, 20 ms at "highest", 60 ms
/// on that day's main, where nothing was held; on the bridge 50, 50 and 40.
/// The title decodes Opus and runs its convolutions on threads of its own
/// that ask for priority too: `LEONIDA_AUDIO_TITLE_PRIORITY` gives it to
/// those alone (`super::audiothreads`).
pub extern "system" fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32 {
    // The title sees the last error the host's call leaves, not one of the
    // switch's first read or of the log.
    let error = host::last_error();
    let capped = priority_given(priority, priority_cap());
    let id = host::thread_id(thread);
    let given = asked_priority(&mut asked_priorities(), id, priority, capped);
    host::set_last_error(error);
    let done = host::set_thread_priority(thread, given);
    if done != 0 && given != priority {
        let error = host::last_error();
        let held = PRIORITY_HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if held.is_power_of_two() {
            tracing::info!(
                held,
                asked = priority,
                thread = host::thread_id(thread),
                "title: thread priority requests held at normal"
            );
        }
        host::set_last_error(error);
    }
    done
}

/// The title's thread priority requests held at normal, and set, since the
/// start (one the host refused is not counted).
static PRIORITY_HELD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// What the cap knows of the title's threads, by thread id.
#[derive(Default)]
struct Asked {
    /// The priority a thread asked for and did not get.
    held: std::collections::HashMap<u32, i32>,
    /// Threads that make sound and keep what they ask
    /// (`LEONIDA_AUDIO_TITLE_PRIORITY`).
    audio: std::collections::HashSet<u32>,
}

fn asked_priorities() -> std::sync::MutexGuard<'static, Asked> {
    static ASKED: std::sync::OnceLock<std::sync::Mutex<Asked>> = std::sync::OnceLock::new();
    ASKED.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// The priority thread `id` gets for `asked`, `capped` being the cap's word:
/// a thread that makes sound gets what it asks, and what another is refused
/// is kept for the day it makes some.
fn asked_priority(threads: &mut Asked, id: u32, asked: i32, capped: i32) -> i32 {
    if capped == asked || threads.audio.contains(&id) {
        threads.held.remove(&id);
        return asked;
    }
    threads.held.insert(id, asked);
    capped
}

/// `LEONIDA_THREAD_ID_FRESH`: a thread the title creates starts with nothing
/// known of its id ([`forget_thread`]); on by default, read once.
pub(crate) fn fresh_thread_ids() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = leonida_core::switch::on_by_default("LEONIDA_THREAD_ID_FRESH");
        tracing::info!(on, "title: a new thread starts with nothing known of its id (LEONIDA_THREAD_ID_FRESH)");
        on
    })
}

/// The title's thread `id` is a new one, not running yet: what is known of a
/// thread that had the id before it is not its own. Windows gives the ids of
/// threads that ended again: a job thread that got one of a thread that made
/// sound kept the priority it asked for, above the threads that record the
/// frame, which the cap is there to stop. Source: `docs/credits.md`.
pub(crate) fn forget_thread(id: u32) {
    let mut threads = asked_priorities();
    threads.held.remove(&id);
    threads.audio.remove(&id);
}

/// The calling title thread makes sound (`super::audiothreads`): the priority
/// it asked for and did not get, if any, which it gets now with `give`. (A
/// thread's id may have been another's: what was known of that one went when
/// the title made this one, [`forget_thread`].)
pub(crate) fn audio_priority(give: bool) -> Option<i32> {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId};
    // SAFETY: no arguments.
    let (id, thread) = unsafe { (GetCurrentThreadId(), GetCurrentThread()) };
    let mut threads = asked_priorities();
    let held = threads.held.get(&id).copied();
    if !give {
        return held;
    }
    threads.audio.insert(id);
    threads.held.remove(&id);
    drop(threads);
    if let Some(asked) = held {
        host::set_thread_priority(thread, asked);
    }
    held
}

/// The priority a title thread gets for `asked`, with the cap `on`:
/// "above normal" (1) and "highest" (2) become normal (0); others as asked.
fn priority_given(asked: i32, on: bool) -> i32 {
    const NORMAL: i32 = 0;
    const HIGHEST: i32 = 2;
    if on && (NORMAL + 1..=HIGHEST).contains(&asked) {
        NORMAL
    } else {
        asked
    }
}

/// Whether [`SetThreadPriority`] holds requests at normal:
/// `LEONIDA_TITLE_PRIORITY_CAP`, read once and said in the log.
fn priority_cap() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = priority_cap_from(std::env::var("LEONIDA_TITLE_PRIORITY_CAP").ok().as_deref());
        if on {
            tracing::info!(
                "title: thread priorities above normal are held at normal (LEONIDA_TITLE_PRIORITY_CAP=0 turns it off)"
            );
        } else {
            tracing::info!("title: thread priorities as the title asks (LEONIDA_TITLE_PRIORITY_CAP off)");
        }
        on
    })
}

/// [`priority_cap`] for the variable's text: off for `0`, `off`, `false`
/// or `no`; on otherwise, unset included.
fn priority_cap_from(given: Option<&str>) -> bool {
    !given.map(str::trim).is_some_and(|v| {
        ["0", "off", "false", "no"]
            .iter()
            .any(|off| v.eq_ignore_ascii_case(off))
    })
}

/// The pseudo handle of one of our modules: its address, never a real image.
fn handle(m: &HleModule) -> *mut c_void {
    m as *const HleModule as *mut c_void
}

/// The title's images and our console modules by name; `None` leaves the
/// name to the host, which only DLLs `HostPolicy` passes through get (as at
/// import binding); others fail. With `load`, a title DLL not mapped yet is
/// mapped now.
fn find_module(path: &str, load: bool) -> Option<*mut c_void> {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    // As the Windows loader does, a name without extension means a DLL.
    let file = if file.contains('.') {
        file.to_owned()
    } else {
        format!("{file}.dll")
    };
    // Loads go through the title DLL loader first: it waits for a DLL that
    // another thread is still initialising, as the Windows loader lock does.
    if load {
        match runtime::load_title_dll(&file) {
            Ok(Some(base)) => return Some(base as *mut c_void),
            Ok(None) => {}
            // Not the host: it would load the unpatched DLL from the title's folder.
            Err(error) => {
                tracing::error!(dll = file, %error, "title DLL: mapping failed");
                host::set_last_error(ERROR_MOD_NOT_FOUND);
                return Some(std::ptr::null_mut());
            }
        }
    }
    if let Some(base) = runtime::image_named(&file) {
        return Some(base as *mut c_void);
    }
    // DLLs the host has too are real host modules, whatever `--strict` says.
    let host_dll = HostPolicy::default().allows(&file);
    if !host_dll && let Some(m) = registry().iter().find(|m| m.serves(&file)) {
        if load {
            tracing::debug!(dll = file, "pseudo module: loaded");
        }
        return Some(handle(m));
    }
    if host_dll {
        return None;
    }
    // Any other host DLL (wininet, urlmon, ...) is beyond what we guard, and
    // the console does not have it.
    refuse(&file);
    host::set_last_error(ERROR_MOD_NOT_FOUND);
    Some(std::ptr::null_mut())
}

/// Logs a DLL name the title is refused, once.
fn refuse(file: &str) {
    static REFUSED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let file = file.to_ascii_lowercase();
    let mut refused = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if !refused.contains(&file) {
        tracing::warn!(dll = file, "host DLL: outside the host policy, refused");
        refused.push(file);
    }
}

/// The title's `main` arguments: the count and the vector the C runtime's
/// `__argc` and `__argv` would hold in a process of the title's own.
struct TitleArgs {
    argc: usize,
    argv: usize,
}

static TITLE_ARGS: std::sync::OnceLock<TitleArgs> = std::sync::OnceLock::new();

/// The title's executable and the arguments given for it. Set once, before
/// the title starts; without it the title reads ours from the host's C
/// runtime, where its first argument is our subcommand (the title compares
/// `argv[1]` alone with `-skipToIIS`, title+0x2216220).
pub fn set_title_args(exe: &std::path::Path, args: &[String]) {
    let strings: Vec<*mut std::ffi::c_char> = std::iter::once(exe.to_string_lossy().into_owned())
        .chain(args.iter().cloned())
        .filter_map(|arg| std::ffi::CString::new(arg).ok())
        .map(std::ffi::CString::into_raw)
        .collect();
    let argc = Box::leak(Box::new(strings.len() as i32));
    // The vector ends with a null pointer, as the C runtime's does.
    let vector: &'static mut [*mut std::ffi::c_char] = Box::leak(
        strings
            .into_iter()
            .chain(std::iter::once(std::ptr::null_mut()))
            .collect(),
    );
    let argv = Box::leak(Box::new(vector.as_mut_ptr()));
    let _ = TITLE_ARGS.set(TitleArgs {
        argc: std::ptr::from_mut(argc) as usize,
        argv: std::ptr::from_mut(argv) as usize,
    });
}

/// `int* __p___argc()`: the address of the title's argument count.
pub extern "C" fn __p___argc() -> *mut i32 {
    match TITLE_ARGS.get() {
        Some(args) => args.argc as *mut i32,
        None => host!("ucrtbase.dll", "__p___argc": extern "C" fn() -> *mut i32)(),
    }
}

/// `char*** __p___argv()`: the address of the title's argument vector.
pub extern "C" fn __p___argv() -> *mut *mut *mut std::ffi::c_char {
    match TITLE_ARGS.get() {
        Some(args) => args.argv as *mut *mut *mut std::ffi::c_char,
        None => {
            host!("ucrtbase.dll", "__p___argv": extern "C" fn() -> *mut *mut *mut std::ffi::c_char)()
        }
    }
}

/// `_register_thread_local_exe_atexit_callback`, which the title's C runtime
/// calls at its start with what runs the destructors of its executable's
/// thread-local objects: taken here and not handed to the host's C runtime.
/// That one keeps a single callback for the process and ends the process
/// at a second (`terminate`), and the host program's own start-up may have
/// registered one first (the build with the Tracy client does). The
/// title's is not called: it would run at the title's return from `main`,
/// where the process ends.
pub extern "C" fn _register_thread_local_exe_atexit_callback(_callback: usize) {}

const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "kernel",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-libraryloader-*",
            "api-ms-win-core-processthreads-*",
            "api-ms-win-core-debug-*",
            "api-ms-win-core-errorhandling-*",
            "api-ms-win-crt-runtime-*",
        ],
        exports: vec![
            hle_export!(GetModuleHandleW),
            hle_export!(GetModuleHandleA),
            hle_export!(GetModuleFileNameW),
            hle_export!(GetModuleFileNameA),
            hle_export!(LoadLibraryExA),
            hle_export!(LoadLibraryExW),
            hle_export!(LoadLibraryA),
            hle_export!(LoadLibraryW),
            hle_export!(GetProcAddress),
            hle_export!(FreeLibrary),
            hle_export!(DisableThreadLibraryCalls),
            hle_export!(OutputDebugStringA),
            hle_export!(OutputDebugStringW),
            hle_export!(exit),
            hle_export!(abort),
            hle_export!(terminate),
            hle_export!(_invalid_parameter_noinfo_noreturn),
            hle_export!(TerminateProcess),
            hle_export!(SetThreadPriority),
            hle_export!(SetUnhandledExceptionFilter),
            hle_export!(__p___argc),
            hle_export!(__p___argv),
            hle_export!(_register_thread_local_exe_atexit_callback),
        ],
    }
}

/// The return addresses above the caller, as `module+rva`, for logs.
#[cfg(feature = "diagnostics")]
pub(crate) fn callers() -> String {
    host::callers()
}

mod host {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{FreeLibrary, GetLastError, SetLastError};
    use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
    use windows_sys::Win32::System::LibraryLoader::{
        DisableThreadLibraryCalls, GetModuleFileNameA, GetModuleFileNameW, GetModuleHandleA,
        GetModuleHandleW, GetProcAddress, LoadLibraryExA, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Threading::TerminateProcess;

    unsafe extern "C" {
        #[link_name = "exit"]
        fn crt_exit(code: i32) -> !;
        #[link_name = "abort"]
        fn crt_abort() -> !;
    }

    // SAFETY (every function): forwarding the title's own arguments to the
    // host API of the same name.

    pub(super) fn get_module_handle_w(name: *const u16) -> *mut c_void {
        // SAFETY: see above.
        unsafe { GetModuleHandleW(name) }
    }

    pub(super) fn get_module_handle_a(name: *const u8) -> *mut c_void {
        // SAFETY: see above.
        unsafe { GetModuleHandleA(name) }
    }

    pub(super) fn get_module_file_name_w(module: *mut c_void, out: *mut u16, size: u32) -> u32 {
        // SAFETY: see above.
        unsafe { GetModuleFileNameW(module, out, size) }
    }

    pub(super) fn get_module_file_name_a(module: *mut c_void, out: *mut u8, size: u32) -> u32 {
        // SAFETY: see above.
        unsafe { GetModuleFileNameA(module, out, size) }
    }

    pub(super) fn set_last_error(code: u32) {
        // SAFETY: see above.
        unsafe { SetLastError(code) }
    }

    pub(super) fn last_error() -> u32 {
        // SAFETY: plain call.
        unsafe { GetLastError() }
    }

    pub(super) fn load_library_ex_a(name: *const u8, file: *mut c_void, flags: u32) -> *mut c_void {
        // SAFETY: see above.
        unsafe { LoadLibraryExA(name, file, flags) }
    }

    pub(super) fn load_library_ex_w(
        name: *const u16,
        file: *mut c_void,
        flags: u32,
    ) -> *mut c_void {
        // SAFETY: see above.
        unsafe { LoadLibraryExW(name, file, flags) }
    }

    pub(super) fn get_proc_address(module: *mut c_void, name: *const u8) -> *mut c_void {
        // SAFETY: see above.
        unsafe { GetProcAddress(module, name) }.map_or(std::ptr::null_mut(), |f| f as *mut c_void)
    }

    pub(super) fn free_library(module: *mut c_void) -> i32 {
        // SAFETY: see above.
        unsafe { FreeLibrary(module) }
    }

    pub(super) fn disable_thread_library_calls(module: *mut c_void) -> i32 {
        match leonida_loader::disable_thread_calls(module as usize) {
            Some(done) => i32::from(done),
            // SAFETY: see above.
            None => unsafe { DisableThreadLibraryCalls(module) },
        }
    }

    pub(super) fn exit(code: i32) -> ! {
        // SAFETY: see above.
        unsafe { crt_exit(code) }
    }

    pub(super) fn abort() -> ! {
        // SAFETY: see above.
        unsafe { crt_abort() }
    }

    pub(super) fn terminate_process(process: *mut c_void, code: u32) -> i32 {
        // SAFETY: see above.
        unsafe { TerminateProcess(process, code) }
    }

    pub(super) fn set_thread_priority(thread: *mut c_void, priority: i32) -> i32 {
        // SAFETY: see above.
        unsafe { windows_sys::Win32::System::Threading::SetThreadPriority(thread, priority) }
    }

    /// The id of the title's `thread` handle, for logs (0: none).
    pub(super) fn thread_id(thread: *mut c_void) -> u32 {
        // SAFETY: see above.
        unsafe { windows_sys::Win32::System::Threading::GetThreadId(thread) }
    }

    pub(super) fn set_unhandled_exception_filter(filter: extern "system" fn(*const c_void) -> i32) {
        // SAFETY: our filter takes the exception pointers as an opaque pointer.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(
                std::mem::transmute::<
                    extern "system" fn(*const c_void) -> i32,
                    windows_sys::Win32::System::Diagnostics::Debug::LPTOP_LEVEL_EXCEPTION_FILTER,
                >(filter),
            )
        };
    }

    pub(super) fn report_unhandled(info: *const c_void) {
        // SAFETY: the system's exception pointers, passed to the filter.
        unsafe { leonida_loader::report_unhandled(info.cast()) };
    }

    pub(super) fn note_title_output(line: &str) {
        leonida_loader::note_title_output(line);
    }

    /// Our caller's callers, as `module+rva`.
    pub(super) fn callers() -> String {
        let mut frames = [std::ptr::null_mut(); 12];
        // SAFETY: fills at most `frames.len()` return addresses.
        let n = unsafe {
            RtlCaptureStackBackTrace(
                2,
                frames.len() as u32,
                frames.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        let names: Vec<_> = frames[..usize::from(n)]
            .iter()
            .map(|&f| leonida_loader::locate(f as usize))
            .collect();
        names.join(" < ")
    }
}

#[cfg(test)]
mod priority_tests {
    use super::{PRIORITY_HELD, SetThreadPriority, priority_cap_from, priority_given};

    #[test]
    fn above_normal_and_highest_are_held_at_normal_and_the_rest_go_through() {
        // Idle, lowest, below normal, normal, above normal, highest, time
        // critical, the background modes (begin, end).
        let asked = [-15, -2, -1, 0, 1, 2, 15, 0x1_0000, 0x2_0000];
        let on = asked.map(|a| priority_given(a, true));
        assert_eq!(on, [-15, -2, -1, 0, 0, 0, 15, 0x1_0000, 0x2_0000]);
        assert_eq!(asked.map(|a| priority_given(a, false)), asked);
    }

    #[test]
    fn the_titles_imports_and_lookups_of_it_find_ours() {
        for dll in [
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processthreads-l1-1-0.dll",
        ] {
            assert_eq!(
                crate::registry::lookup(dll, "SetThreadPriority"),
                Some(SetThreadPriority as *const () as usize),
                "{dll}"
            );
        }
    }

    #[test]
    fn the_cap_is_on_unless_turned_off() {
        for on in [None, Some("1"), Some("on"), Some("x"), Some("")] {
            assert!(priority_cap_from(on), "{on:?}");
        }
        for off in ["0", " off ", "FALSE", "no"] {
            assert!(!priority_cap_from(Some(off)), "{off}");
        }
    }

    /// The title's call sets the host thread's priority, held at normal
    /// unless the cap is off: in a process of its own for each, as the
    /// switch is read once per process.
    #[test]
    fn the_title_call_sets_the_thread_held_at_normal_unless_turned_off() {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        const CHILD: &str = "TEST_EXPECTED_TITLE_THREAD_PRIORITY";
        const NAME: &str = "modules::kernel::priority_tests::the_title_call_sets_the_thread_held_at_normal_unless_turned_off";
        if let Ok(expected) = std::env::var(CHILD) {
            // SAFETY: the pseudo handle of the calling thread.
            let thread = unsafe { GetCurrentThread() };
            assert_ne!(SetThreadPriority(thread, 2), 0);
            // SAFETY: as above.
            let got = unsafe { GetThreadPriority(thread) };
            SetThreadPriority(thread, 0);
            assert_eq!(got, expected.parse::<i32>().unwrap());
            return;
        }
        for (cap, expected) in [(None, "0"), (Some("0"), "2")] {
            run_alone(NAME, CHILD, expected, cap);
        }
    }

    /// The title sees the last error the host's call leaves: the one it had
    /// when the call succeeds, though the first request reads the switch
    /// and logs; the call's own when it fails.
    #[test]
    fn the_title_sees_the_last_error_the_host_call_leaves() {
        use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        const CHILD: &str = "TEST_TITLE_THREAD_PRIORITY_LAST_ERROR";
        const NAME: &str =
            "modules::kernel::priority_tests::the_title_sees_the_last_error_the_host_call_leaves";
        // Bit 29: an application's own code, which no system call sets.
        const KNOWN: u32 = 0x2000_0001;
        if std::env::var(CHILD).is_ok() {
            // SAFETY: the pseudo handle of the calling thread.
            let thread = unsafe { GetCurrentThread() };
            // SAFETY (every SetLastError and GetLastError here): plain calls.
            unsafe { SetLastError(KNOWN) };
            // The first request in this process: it reads the switch.
            let done = SetThreadPriority(thread, 2);
            let left = unsafe { GetLastError() };
            SetThreadPriority(thread, 0);
            assert_ne!(done, 0);
            assert_eq!(left, KNOWN, "a call that succeeds leaves it as it was");
            // No thread behind a null handle: ours fails as the host's does.
            unsafe { SetLastError(KNOWN) };
            assert_eq!(SetThreadPriority(std::ptr::null_mut(), 2), 0);
            let ours = unsafe { GetLastError() };
            unsafe { SetLastError(KNOWN) };
            // SAFETY: a null handle, refused.
            let host = unsafe {
                windows_sys::Win32::System::Threading::SetThreadPriority(std::ptr::null_mut(), 2)
            };
            let host_left = unsafe { GetLastError() };
            assert_eq!(host, 0);
            assert_ne!(host_left, KNOWN);
            assert_eq!(ours, host_left, "a call that fails leaves its own error");
            return;
        }
        for cap in [None, Some("0")] {
            run_alone(NAME, CHILD, "1", cap);
        }
    }

    /// A request held at normal is counted (and logged) once the host has
    /// set it; one the host refuses is not.
    #[test]
    fn a_request_the_host_refuses_is_not_counted_as_held() {
        use std::sync::atomic::Ordering::Relaxed;
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        const CHILD: &str = "TEST_TITLE_THREAD_PRIORITY_HELD";
        const NAME: &str =
            "modules::kernel::priority_tests::a_request_the_host_refuses_is_not_counted_as_held";
        if std::env::var(CHILD).is_ok() {
            let before = PRIORITY_HELD.load(Relaxed);
            assert_eq!(SetThreadPriority(std::ptr::null_mut(), 2), 0);
            assert_eq!(PRIORITY_HELD.load(Relaxed), before, "refused: not counted");
            // SAFETY: the pseudo handle of the calling thread.
            let thread = unsafe { GetCurrentThread() };
            assert_ne!(SetThreadPriority(thread, 2), 0);
            SetThreadPriority(thread, 0);
            assert_eq!(PRIORITY_HELD.load(Relaxed), before + 1, "set: counted");
            return;
        }
        run_alone(NAME, CHILD, "1", None);
    }

    /// Runs the test `name` again in a process of its own, as the switch is
    /// read once per process: with `var` set to `value` and the switch as
    /// `cap` (`None`: unset). Fails if that run fails or runs no test.
    fn run_alone(name: &str, var: &str, value: &str, cap: Option<&str>) {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args([name, "--exact", "--test-threads=1"])
            .env(var, value);
        match cap {
            Some(cap) => child.env("LEONIDA_TITLE_PRIORITY_CAP", cap),
            None => child.env_remove("LEONIDA_TITLE_PRIORITY_CAP"),
        };
        let output = child.output().unwrap();
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "cap {cap:?}: {said}");
        assert!(
            said.contains(" 1 passed"),
            "the child ran the test (cap {cap:?}): {said}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{host_abort_line, wide_to_code_page};

    #[test]
    fn only_names_a_module_of_ours_exports_can_be_overridden() {
        for name in super::registry().iter().flat_map(|m| m.exports.iter().map(|e| e.name)) {
            assert!(super::overridden_name(name), "{name}");
        }
        assert!(!super::overridden_name("ReleaseSemaphore"));
        assert!(!super::overridden_name(""));
    }

    /// An id that made sound, given to a new thread by the title's own
    /// `CreateThread`: the new thread is held at normal like any other. (The
    /// id of a thread that waits to be let go is known before it runs.)
    #[cfg(windows)]
    #[test]
    fn a_new_thread_does_not_keep_what_its_id_was_given() {
        use super::{asked_priorities, asked_priority};
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{GetCurrentThreadId, ResumeThread, WaitForSingleObject};
        extern "system" fn ask(out: *mut std::ffi::c_void) -> u32 {
            // SAFETY: no arguments; the place the test passes, alive until this thread has ended.
            unsafe { out.cast::<i32>().write(asked_priority(&mut asked_priorities(), GetCurrentThreadId(), 2, 0)) };
            0
        }
        const CREATE_SUSPENDED: u32 = 4;
        // Every id Windows may give next has made sound: how soon it gives one again is its own affair (after some
        // 23 000 threads on Windows 11 build 26300).
        let sound: std::collections::HashSet<u32> =
            (0..1 << 20).step_by(4).filter(|&id| asked_priorities().audio.insert(id)).collect();
        let mut again = 0;
        for round in 0..20 {
            let (mut given, mut id) = (-9i32, 0u32);
            let flags = if round % 2 == 0 { CREATE_SUSPENDED } else { 0 };
            let thread = super::super::placement::CreateThread(
                std::ptr::null(),
                0,
                ask as *const std::ffi::c_void,
                (&raw mut given).cast(),
                flags,
                &mut id,
            );
            assert!(!thread.is_null() && id != 0, "the title is told the id");
            // SAFETY: the handle just made.
            unsafe {
                if flags != 0 {
                    assert_eq!(ResumeThread(thread), 1, "still waiting to be let go, as asked");
                }
                WaitForSingleObject(thread, u32::MAX);
                CloseHandle(thread);
            }
            assert_eq!(given, 0, "held at normal: nothing of the thread that had the id before");
            again += usize::from(sound.contains(&id));
        }
        let mut threads = asked_priorities();
        sound.iter().for_each(|id| {
            threads.audio.remove(id);
            threads.held.remove(id);
        });
        drop(threads);
        assert!(again > 0, "no new thread had an id that made sound: nothing was tested");
    }

    #[test]
    fn a_thread_that_makes_sound_keeps_the_priority_it_asks() {
        use super::{Asked, asked_priority};
        let mut threads = Asked::default();
        assert_eq!(asked_priority(&mut threads, 7, 2, 0), 0);
        assert_eq!(threads.held.get(&7), Some(&2));
        // Another request that is not held replaces it.
        assert_eq!(asked_priority(&mut threads, 7, -1, -1), -1);
        assert!(threads.held.is_empty());
        threads.audio.insert(7);
        assert_eq!(asked_priority(&mut threads, 7, 2, 0), 2);
        assert_eq!(asked_priority(&mut threads, 8, 2, 0), 0);
        assert_eq!(threads.held.len(), 1);
    }

    #[test]
    fn host_abort_line_names_both_ways_the_process_ends() {
        let stack = ["leonida.exe+0x10".to_owned(), "ucrtbase.dll+0x20".to_owned()];
        let victim = std::thread::Builder::new().name("victim".to_owned());
        let (line, id) = victim
            .spawn(move || {
                let thread = std::thread::current();
                (host_abort_line(&thread, &stack), thread.id())
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(
            line,
            format!(
                "host abort (the process ends with exit code 3, or 0xC0000409 if the C runtime \
                 reports the fault) on thread {id:?} (victim): leonida.exe+0x10 < ucrtbase.dll+0x20"
            )
        );
    }

    #[test]
    fn module_filename_a_uses_the_requested_ansi_code_page() {
        assert_eq!(
            wide_to_code_page("C:\\Leonida\\café.exe", 1252),
            b"C:\\Leonida\\caf\xe9.exe"
        );
    }
}
