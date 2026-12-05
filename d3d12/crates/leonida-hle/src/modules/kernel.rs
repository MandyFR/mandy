//! Overrides of shared Windows APIs whose console meaning differs.
//!
//! Only the differences live here; everything else passes through to the
//! host (see `HostPolicy`).
#![allow(non_snake_case)]
// Title code calls these through its import table, passing pointers the real
// API would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{CStr, c_char, c_void};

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
    copy_truncated(&wide, title_buffer(out, size))
}

/// See [`GetModuleFileNameW`].
pub extern "system" fn GetModuleFileNameA(module: *mut c_void, out: *mut u8, size: u32) -> u32 {
    let Some(path) = title_path(module) else {
        return host::get_module_file_name_a(module, out, size);
    };
    copy_truncated(path.as_bytes(), title_buffer(out, size))
}

/// The title's buffer of `size` elements; none for a null pointer (a slice
/// may not start at null, even an empty one, so `(NULL, 0)` would be
/// undefined behaviour).
fn title_buffer<'a, T>(out: *mut T, size: u32) -> &'a mut [T] {
    if out.is_null() {
        return &mut [];
    }
    // SAFETY: the title passes a buffer of `size` elements.
    unsafe { std::slice::from_raw_parts_mut(out, size as usize) }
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
    // Values below 0x10000 are ordinals; we export by name only.
    if (name as usize) < 0x1_0000 {
        tracing::warn!(
            module = m.name,
            ordinal = name as usize,
            "GetProcAddress by ordinal"
        );
        return std::ptr::null_mut();
    }
    // SAFETY: not an ordinal, so the title passes a NUL-terminated name.
    let name = unsafe { CStr::from_ptr(name.cast()) }.to_string_lossy();
    match m.exports.iter().find(|e| e.name == name) {
        Some(e) => e.address as *mut c_void,
        None => {
            tracing::warn!(module = m.name, %name, "GetProcAddress: not implemented");
            std::ptr::null_mut()
        }
    }
}

/// What a host module's `name` (or ordinal) is bound to at import binding
/// when we override it: a title that looks a function up by name must not
/// get past our overrides (the network guard, path rewriting).
fn host_override(module: *mut c_void, name: *const u8) -> Option<*mut c_void> {
    if module.is_null() || runtime::image_path(module as usize).is_some() {
        return None;
    }
    let symbol = if (name as usize) < 0x1_0000 {
        format!("#{}", name as usize)
    } else {
        narrow(name)
    };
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
        let text = narrow(text);
        host::note_title_output(text.trim());
        tracing::info!(target: "title", "{}", text.trim_end());
    }
}

/// See [`OutputDebugStringA`].
pub extern "system" fn OutputDebugStringW(text: *const u16) {
    if !text.is_null() {
        let text = wide(text);
        host::note_title_output(text.trim());
        tracing::info!(target: "title", "{}", text.trim_end());
    }
}

/// The CRT's `exit`, through which the title's entry point returns: logs
/// the code and the caller, then exits on the host.
pub extern "C" fn exit(code: i32) -> ! {
    tracing::warn!(code, from = %host::callers(), "title exits");
    host::exit(code)
}

/// The CRT's `abort` (also reached from `terminate`): logged like [`exit`].
pub extern "C" fn abort() -> ! {
    tracing::error!(from = %host::callers(), "title aborts");
    host::abort()
}

/// The CRT's `terminate` and the STL's invalid-argument exit: logged, then
/// the host's `abort`.
pub extern "C" fn terminate() -> ! {
    tracing::error!(from = %host::callers(), "title calls terminate");
    host::abort()
}

/// See [`terminate`].
pub extern "C" fn _invalid_parameter_noinfo_noreturn() -> ! {
    tracing::error!(from = %host::callers(), "title passed an invalid parameter");
    host::abort()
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
        tracing::warn!(code, from = %host::callers(), "title terminates the process");
    }
    host::terminate_process(process, code)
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
                tracing::error!(dll = file, %error, "mapping a title DLL failed");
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
            tracing::info!(dll = file, "loaded as a pseudo module");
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
        tracing::warn!(dll = file, "a host DLL outside the host policy: refused");
        refused.push(file);
    }
}

const ERROR_MOD_NOT_FOUND: u32 = 126;

/// The title's argument list: the program, then what was given after `--`.
/// The host's own would be ours (`leonida run <exe> ...`), and the title
/// looks at fixed places in it (`-skipToIIS` only as the first argument).
struct TitleArgv {
    count: std::cell::UnsafeCell<i32>,
    list: std::cell::UnsafeCell<*mut *mut c_char>,
}

// SAFETY: never written here after it was made; the title's C runtime start
// reads it once, on one thread.
unsafe impl Send for TitleArgv {}
// SAFETY: as above.
unsafe impl Sync for TitleArgv {}

/// Kept for the whole run: the title holds on to the pointers.
fn title_argv(program: &str, args: &[String]) -> TitleArgv {
    let list: Vec<*mut c_char> = std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .filter_map(|a| std::ffi::CString::new(a).ok())
        .map(std::ffi::CString::into_raw)
        .collect();
    let count = list.len() as i32;
    // `argv[argc]` is null.
    let list: Box<[*mut c_char]> = list.into_iter().chain(Some(std::ptr::null_mut())).collect();
    TitleArgv {
        count: count.into(),
        list: Box::leak(list).as_mut_ptr().into(),
    }
}

fn argv() -> &'static TitleArgv {
    static ARGV: std::sync::OnceLock<TitleArgv> = std::sync::OnceLock::new();
    ARGV.get_or_init(|| {
        // The program's name stays what the host says (as it was before).
        let program = std::env::args_os().next().unwrap_or_default();
        let args = runtime::title_args();
        tracing::info!(?args, "the title's arguments");
        title_argv(&program.to_string_lossy(), args)
    })
}

/// See [`TitleArgv`].
pub extern "C" fn __p___argc() -> *mut i32 {
    argv().count.get()
}

/// See [`TitleArgv`].
pub extern "C" fn __p___argv() -> *mut *mut *mut c_char {
    argv().list.get()
}

/// The title's thread priorities, but for the lowest two, which become
/// "below normal". Six of the title's threads run at "idle", the streaming
/// pager's among them; on the console they have what the rest of the title
/// leaves of its cores. A PC's processors are also wanted by other programs
/// and by our own workers (sixteen when pipelines are made): with every
/// one of them busy such a thread ran once in four seconds or so, when the
/// host's scheduler took pity, and the loading that waits for it with it
/// (run stream-3: loads seen to be done 1.1 s late on average, 4.8 s at
/// worst). `LEONIDA_TITLE_PRIORITIES=0`: as the title sets them.
fn title_priority(asked: i32) -> i32 {
    const IDLE: i32 = -15;
    const LOWEST: i32 = -2;
    const BELOW_NORMAL: i32 = -1;
    match asked {
        IDLE..=LOWEST => BELOW_NORMAL,
        other => other,
    }
}

/// [`title_priority`].
pub extern "system" fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32 {
    static AS_SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let as_set = *AS_SET.get_or_init(|| std::env::var_os("LEONIDA_TITLE_PRIORITIES").is_some_and(|v| v == "0"));
    let priority = if as_set { priority } else { title_priority(priority) };
    // SAFETY: the title passes a thread handle.
    unsafe { windows_sys::Win32::System::Threading::SetThreadPriority(thread, priority) }
}

/// [`title_affinity`].
#[cfg(windows)]
pub extern "system" fn SetThreadGroupAffinity(
    thread: *mut c_void,
    affinity: *const windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY,
    previous: *mut windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY,
) -> i32 {
    title_affinity::asked(thread, affinity, previous)
}

/// Where the title's threads run. The title pins its threads by processor number, as on the
/// console's eight cores, which are all alike; on a PC the numbers name hyperthreads, two to a
/// core, so the threads it pins to the first numbers share a few cores while the others stand
/// idle. With `LEONIDA_TITLE_AFFINITY_FREE=1` the title's thread processor requests of group 0
/// are not passed on: a thread keeps the processors it has and is told them, as the host would
/// tell them (off by default: passed on, as before). A request the host would refuse is still
/// passed on, and nothing is held back unless all of the process's processors are in group 0.
/// Each mask asked for is logged at its first call and at every power of two of its calls (64
/// masks at most). Where the A/B switch list names it, every title thread that asks for
/// processors of group 0 is noted with a handle of ours (one that asks for another group is
/// forgotten) and placed again at each change: on every processor of the process, or on those
/// it asked for. Threads that ended or can no longer be placed are dropped; each placing again
/// is logged with how many were placed and dropped and how many requests were held back since
/// the change before.
///
/// After TrustNo1/Darner `title_affinity` (<https://git.gtahub.st/TrustNo1/Darner>, release v2026.12.04.01,
/// darner-hle kernel.rs, GPL-3.0-or-later; its `free` mode, its launcher's default), whose
/// mapping by processor number measured 4.7 ms a frame slower on an i9-13900K there. On this
/// tree (A/B within one run, 900 s): RTX 3090 +0.53 frames/s [+0.21; +0.85] and p99 -4.5 ms over
/// 4 runs; RTX 4060 with a Ryzen 5 3600 (12 logical processors) and a Core Ultra 7 155H neutral,
/// no hang and no device loss.
#[cfg(windows)]
mod title_affinity {
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessAffinityMask, GetProcessGroupAffinity, GetThreadGroupAffinity, GetThreadId,
        OpenThread, SetThreadGroupAffinity as host_set, THREAD_QUERY_INFORMATION, THREAD_SET_INFORMATION,
        THREAD_SYNCHRONIZE, WaitForSingleObject,
    };

    /// The switch ([`title_affinity`](self)).
    pub(super) const FREE: &str = "LEONIDA_TITLE_AFFINITY_FREE";

    /// Requests held back since the last change (told with the placing again).
    static HELD: AtomicU32 = AtomicU32::new(0);

    /// A title thread that asked for processors of group 0: its id, a handle of ours to it,
    /// and the processors it asked for.
    pub(super) struct Noted {
        id: u32,
        handle: usize,
        mask: usize,
    }

    /// The title's threads, noted while the switch changes as the title runs.
    #[cfg(feature = "diagnostics")]
    static NOTED: Mutex<Vec<Noted>> = Mutex::new(Vec::new());

    /// The title's call, as the switch has it now.
    pub(super) fn asked(thread: *mut c_void, affinity: *const GROUP_AFFINITY, previous: *mut GROUP_AFFINITY) -> i32 {
        if affinity.is_null() {
            // SAFETY: the title's arguments, as given (the host answers them).
            return unsafe { host_set(thread, affinity, previous) };
        }
        // SAFETY: the title passes an affinity to read (not necessarily aligned).
        let wanted = unsafe { affinity.read_unaligned() };
        tell_once(&wanted);
        #[cfg(feature = "diagnostics")]
        if leonida_gpu::switched(FREE).is_some() {
            static HUNG: std::sync::Once = std::sync::Once::new();
            HUNG.call_once(|| leonida_gpu::ab_on_change(place_again));
            return asked_noted(&NOTED, thread, &wanted, affinity, previous, || leonida_gpu::switched(FREE) == Some(true));
        }
        apply(thread, affinity, previous, free_from_start() && wanted.Group == 0)
    }

    /// The title's call where the A/B switch list names the switch: `thread` noted in `noted`
    /// for the changes to come, then its request (`wanted`, read from `affinity`) applied as
    /// `free` says, which is read under `noted`'s lock. A change's placing again takes that
    /// lock too, so this call comes wholly before that placing or after it.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(super) fn asked_noted(
        noted: &Mutex<Vec<Noted>>,
        thread: *mut c_void,
        wanted: &GROUP_AFFINITY,
        affinity: *const GROUP_AFFINITY,
        previous: *mut GROUP_AFFINITY,
        free: impl FnOnce() -> bool,
    ) -> i32 {
        let mut noted = noted.lock().unwrap_or_else(|e| e.into_inner());
        if wanted.Group == 0 {
            note(&mut noted, thread, wanted.Mask);
        } else {
            forget(&mut noted, thread);
        }
        apply(thread, affinity, previous, free() && wanted.Group == 0)
    }

    /// The switch from its variable, read once.
    fn free_from_start() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| free_from(std::env::var_os(FREE).as_deref()))
    }

    /// The switch from its variable's value: on when set to anything but `0`.
    fn free_from(value: Option<&std::ffi::OsStr>) -> bool {
        value.is_some_and(|v| v != "0")
    }

    /// Each mask the title asks for, logged when it is first asked for and again at every power
    /// of two of the calls that asked for it (64 masks at most).
    fn tell_once(wanted: &GROUP_AFFINITY) {
        static TOLD: Mutex<Vec<(u16, usize, u32)>> = Mutex::new(Vec::new());
        let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
        let calls = match told.iter().position(|t| (t.0, t.1) == (wanted.Group, wanted.Mask)) {
            Some(at) => {
                told[at].2 += 1;
                told[at].2
            }
            None if told.len() < 64 => {
                told.push((wanted.Group, wanted.Mask, 1));
                1
            }
            None => return,
        };
        drop(told);
        if calls.is_power_of_two() {
            tracing::info!(
                group = wanted.Group,
                mask = format_args!("{:#x}", wanted.Mask),
                calls,
                "title threads ask for these processors"
            );
        }
    }

    /// `affinity` given to `thread` (`previous`: what it had), or, if `free`, left out: the
    /// thread keeps what it has, and `previous` says it. Free too, a request the host would
    /// refuse (processors the process may not use) is the host's to refuse.
    pub(super) fn apply(
        thread: *mut c_void,
        affinity: *const GROUP_AFFINITY,
        previous: *mut GROUP_AFFINITY,
        free: bool,
    ) -> i32 {
        // SAFETY: `affinity` is read only when free, which a null one never is.
        let mask = if free { unsafe { affinity.read_unaligned() }.Mask } else { 0 };
        if !free || everywhere().is_none_or(|everywhere| mask & !everywhere != 0) {
            // SAFETY: the title's arguments, as given.
            return unsafe { host_set(thread, affinity, previous) };
        }
        let mut had = GROUP_AFFINITY { Mask: 0, Group: 0, Reserved: [0; 3] };
        // SAFETY: the title's thread handle, and a valid out pointer.
        if unsafe { GetThreadGroupAffinity(thread, &mut had) } == 0 {
            return 0;
        }
        if !previous.is_null() {
            // SAFETY: the title's out pointer (not necessarily aligned).
            unsafe { previous.write_unaligned(had) };
        }
        HELD.fetch_add(1, Relaxed);
        1
    }

    /// The processors the process may use, when they are all in group 0 (else `None`: nothing
    /// is held back or placed again).
    fn everywhere() -> Option<usize> {
        let (mut groups, mut count) = ([0u16; 2], 2u16);
        // SAFETY: our own process, and out pointers for `count` groups.
        if unsafe { GetProcessGroupAffinity(GetCurrentProcess(), &mut count, groups.as_mut_ptr()) } == 0
            || (count, groups[0]) != (1, 0)
        {
            return None;
        }
        let (mut process, mut system) = (0usize, 0usize);
        // SAFETY: our own process and two valid out pointers.
        let read = unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) } != 0;
        (read && process != 0).then_some(process)
    }

    /// Notes in `noted` that `thread` asked for `mask` (of group 0), with a handle of ours that
    /// can place it, whatever the title's may do. Threads that ended are dropped first: while we
    /// hold a handle to a thread its id is not given again, so an id names one thread here.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(super) fn note(noted: &mut Vec<Noted>, thread: *mut c_void, mask: usize) {
        // SAFETY: the title's thread handle, as it passed it (a pseudo handle names the caller).
        let id = unsafe { GetThreadId(thread) };
        if id == 0 {
            return;
        }
        noted.retain(|n| alive(n.handle) || close(n.handle));
        if let Some(n) = noted.iter_mut().find(|n| n.id == id) {
            n.mask = mask;
            return;
        }
        // SAFETY: a thread of this process, by its id; the handle is ours until it is dropped.
        let ours = unsafe { OpenThread(THREAD_SET_INFORMATION | THREAD_QUERY_INFORMATION | THREAD_SYNCHRONIZE, 0, id) };
        if !ours.is_null() {
            noted.push(Noted { id, handle: ours as usize, mask });
        }
    }

    /// Drops `thread` from `noted`, if it is there: it asked for processors of another group.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn forget(noted: &mut Vec<Noted>, thread: *mut c_void) {
        // SAFETY: the title's thread handle, as it passed it.
        let id = unsafe { GetThreadId(thread) };
        if let Some(at) = noted.iter().position(|n| n.id == id) {
            close(noted.swap_remove(at).handle);
        }
    }

    /// Places each thread of `noted` again: on all of `everywhere` if `free`, else on what it
    /// asked for. Threads that ended, or can no longer be placed, are dropped. How many were
    /// placed.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    pub(super) fn place_all(noted: &mut Vec<Noted>, free: bool, everywhere: usize) -> usize {
        noted.retain(|n| {
            let mask = if free { everywhere } else { n.mask };
            let affinity = GROUP_AFFINITY { Mask: mask, Group: 0, Reserved: [0; 3] };
            // SAFETY: a handle of ours to a title thread, and an affinity of ours.
            let placed = alive(n.handle) && unsafe { host_set(n.handle as _, &affinity, std::ptr::null_mut()) } != 0;
            placed || close(n.handle)
        });
        noted.len()
    }

    /// Whether the thread of `handle` (ours) still runs: its handle not yet signalled, whatever
    /// code it may end with.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn alive(handle: usize) -> bool {
        // SAFETY: a handle of ours to a thread, waited on for no time.
        unsafe { WaitForSingleObject(handle as _, 0) == WAIT_TIMEOUT }
    }

    /// Closes a handle of ours (dropped with it, so closed once); false, to drop it in a retain.
    #[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
    fn close(handle: usize) -> bool {
        // SAFETY: a handle of ours, closed once.
        unsafe { CloseHandle(handle as _) };
        false
    }

    /// Hung on the switch's changes: every noted thread placed again as the switch says now,
    /// read under the lock as the title's calls read it (so the last placing done follows the
    /// last change), on all the processors the process may use, or on those it asked for.
    #[cfg(feature = "diagnostics")]
    fn place_again(switch: &str, _: bool) {
        if switch != FREE {
            return;
        }
        let Some(everywhere) = everywhere() else { return };
        let mut noted = NOTED.lock().unwrap_or_else(|e| e.into_inner());
        let free = leonida_gpu::switched(FREE) == Some(true);
        let noted_before = noted.len();
        let placed = place_all(&mut noted, free, everywhere);
        drop(noted);
        let held = HELD.swap(0, Relaxed);
        tracing::info!(free, placed, dropped = noted_before - placed, held, "the title's threads placed again");
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentThread, GetProcessAffinityMask, GetThreadGroupAffinity,
        };

        /// The processors this process may run on, and the first of them alone.
        fn masks() -> (usize, usize) {
            let (mut process, mut system) = (0usize, 0usize);
            // SAFETY: our own process and two valid out pointers.
            assert_ne!(unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut process, &mut system) }, 0);
            assert!(process.count_ones() > 1, "a test of placement needs two processors");
            (process, 1 << process.trailing_zeros())
        }

        fn group0(mask: usize) -> GROUP_AFFINITY {
            GROUP_AFFINITY { Mask: mask, Group: 0, Reserved: [0; 3] }
        }

        /// The processors `thread` may run on now.
        fn placed(thread: *mut c_void) -> usize {
            let mut now = group0(0);
            // SAFETY: a live thread's handle and a valid out pointer.
            assert_ne!(unsafe { GetThreadGroupAffinity(thread, &mut now) }, 0);
            now.Mask
        }

        /// Off, the title's call is the host's: the thread runs where it asked, and is told
        /// where it ran before.
        #[test]
        fn off_the_thread_goes_where_it_asked() {
            let (everywhere, first) = masks();
            std::thread::spawn(move || {
                // SAFETY: this thread's pseudo handle.
                let me = unsafe { GetCurrentThread() };
                let mut before = group0(0);
                assert_ne!(apply(me, &group0(first), &mut before, false), 0);
                assert_eq!((placed(me), before.Mask), (first, everywhere));
            })
            .join()
            .unwrap();
        }

        /// Free, the thread stays where it was, and the call says so as the host's would.
        #[test]
        fn free_the_thread_stays_where_it_was() {
            let (everywhere, first) = masks();
            std::thread::spawn(move || {
                // SAFETY: this thread's pseudo handle.
                let me = unsafe { GetCurrentThread() };
                let mut before = group0(0);
                assert_ne!(apply(me, &group0(first), &mut before, true), 0);
                assert_eq!((placed(me), before.Mask), (everywhere, everywhere));
                assert_ne!(apply(me, &group0(first), std::ptr::null_mut(), true), 0);
                assert_eq!(placed(me), everywhere);
            })
            .join()
            .unwrap();
        }

        /// A noted thread is placed again as the switch turns, and dropped once it ended.
        #[test]
        fn noted_threads_follow_the_switch() {
            let (everywhere, first) = masks();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let worker = std::thread::spawn(move || wait.recv().unwrap());
            let thread = worker.as_raw_handle();
            let mut noted = Vec::new();
            assert_ne!(apply(thread, &group0(first), std::ptr::null_mut(), false), 0);
            note(&mut noted, thread, first);
            assert_eq!((place_all(&mut noted, true, everywhere), placed(thread)), (1, everywhere));
            assert_eq!((place_all(&mut noted, false, everywhere), placed(thread)), (1, first));
            go.send(()).unwrap();
            worker.join().unwrap();
            assert_eq!(place_all(&mut noted, true, everywhere), 0);
            assert!(noted.is_empty(), "an ended thread is dropped");
        }

        /// A thread that asks again keeps one entry, with what it asked for last.
        #[test]
        fn a_thread_that_asks_again_is_noted_once() {
            let (everywhere, first) = masks();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let worker = std::thread::spawn(move || wait.recv().unwrap());
            let thread = worker.as_raw_handle();
            let mut noted = Vec::new();
            note(&mut noted, thread, everywhere);
            note(&mut noted, thread, first);
            assert_eq!(noted.len(), 1);
            assert_eq!((place_all(&mut noted, false, everywhere), placed(thread)), (1, first));
            go.send(()).unwrap();
            worker.join().unwrap();
            assert_eq!(place_all(&mut noted, true, everywhere), 0);
        }

        /// A thread parked until `go` is sent, to note and place.
        fn parked() -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            (go, std::thread::spawn(move || wait.recv().unwrap()))
        }

        /// Where the A/B switch list names the switch, a thread that asks is noted, and the
        /// switch, read under the lock as it asks, says whether its request is held back.
        #[test]
        fn under_the_switch_list_a_thread_is_noted_and_held_back_while_free() {
            let (everywhere, first) = masks();
            let (go, worker) = parked();
            let thread = worker.as_raw_handle();
            let noted = Mutex::new(Vec::new());
            let ask = group0(first);
            assert_ne!(asked_noted(&noted, thread, &ask, &ask, std::ptr::null_mut(), || false), 0);
            assert_eq!((placed(thread), noted.lock().unwrap().len()), (first, 1));
            assert_eq!(place_all(&mut noted.lock().unwrap(), true, everywhere), 1);
            let under_lock = || noted.try_lock().is_err();
            assert_ne!(asked_noted(&noted, thread, &ask, &ask, std::ptr::null_mut(), under_lock), 0);
            assert_eq!(placed(thread), everywhere, "held back while free, the switch read under the lock");
            assert_eq!((place_all(&mut noted.lock().unwrap(), false, everywhere), placed(thread)), (1, first));
            go.send(()).unwrap();
            worker.join().unwrap();
            assert_eq!(place_all(&mut noted.lock().unwrap(), true, everywhere), 0);
        }

        /// A noted thread that asks for processors of another group is forgotten (a change no
        /// longer places it in group 0), and its request is the host's, free or not.
        #[test]
        fn a_thread_that_asks_for_another_group_is_forgotten() {
            let (_, first) = masks();
            let (go, worker) = parked();
            let thread = worker.as_raw_handle();
            let noted = Mutex::new(Vec::new());
            let ask = group0(first);
            asked_noted(&noted, thread, &ask, &ask, std::ptr::null_mut(), || false);
            let other = GROUP_AFFINITY { Mask: first, Group: 1, Reserved: [0; 3] };
            // SAFETY: a live thread's handle and an affinity of ours: what the host answers.
            let host = unsafe { host_set(thread, &other, std::ptr::null_mut()) };
            assert_eq!(asked_noted(&noted, thread, &other, &other, std::ptr::null_mut(), || true), host);
            assert!(noted.lock().unwrap().is_empty());
            go.send(()).unwrap();
            worker.join().unwrap();
        }

        /// The switch's variable: on when set to anything but 0.
        #[test]
        fn the_variable_turns_the_switch_on_unless_0() {
            use std::ffi::OsStr;
            assert!(!free_from(None));
            assert!(!free_from(Some(OsStr::new("0"))));
            assert!(free_from(Some(OsStr::new("1"))));
        }

        /// A thread that ended with the code that also means "still running" has ended.
        #[test]
        fn a_thread_that_ended_with_the_still_active_code_has_ended() {
            use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
            use windows_sys::Win32::System::Threading::{CreateThread, WaitForSingleObject};
            unsafe extern "system" fn ends(_: *mut c_void) -> u32 {
                259
            }
            // SAFETY: a thread of ours that returns at once.
            let thread = unsafe { CreateThread(std::ptr::null(), 0, Some(ends), std::ptr::null(), 0, std::ptr::null_mut()) };
            assert!(!thread.is_null());
            // SAFETY: our thread's handle.
            assert_eq!(unsafe { WaitForSingleObject(thread, 10_000) }, WAIT_OBJECT_0);
            assert!(!alive(thread as usize));
            close(thread as usize);
        }

        /// A thread is noted with a handle of ours that can place it, whatever the title's
        /// handle may do.
        #[test]
        fn a_thread_noted_through_a_handle_that_cannot_place_it_is_placed() {
            use windows_sys::Win32::System::Threading::{OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
            let (everywhere, first) = masks();
            let (go, worker) = parked();
            // SAFETY: a live thread's handle.
            let id = unsafe { GetThreadId(worker.as_raw_handle()) };
            // SAFETY: a thread of this process, opened to be asked about only.
            let narrow = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, id) };
            assert!(!narrow.is_null());
            let mut noted = Vec::new();
            note(&mut noted, narrow, first);
            close(narrow as usize);
            assert_eq!((place_all(&mut noted, false, everywhere), placed(worker.as_raw_handle())), (1, first));
            go.send(()).unwrap();
            worker.join().unwrap();
            assert_eq!(place_all(&mut noted, true, everywhere), 0);
        }

        /// Free, a request the host would refuse is still the host's to refuse.
        #[test]
        fn free_a_request_the_host_would_refuse_is_refused() {
            let (everywhere, first) = masks();
            std::thread::spawn(move || {
                // SAFETY: this thread's pseudo handle.
                let me = unsafe { GetCurrentThread() };
                if everywhere != usize::MAX {
                    assert_eq!(apply(me, &group0(!everywhere), std::ptr::null_mut(), true), 0, "processors not ours");
                }
                assert_eq!(apply(std::ptr::null_mut(), &group0(first), std::ptr::null_mut(), true), 0, "no thread");
                assert_eq!(placed(me), everywhere);
            })
            .join()
            .unwrap();
        }

        /// A thread that ended is dropped as another is noted, not kept until the next change.
        #[test]
        fn ended_threads_are_dropped_as_others_are_noted() {
            let (everywhere, first) = masks();
            let (go, ended) = parked();
            let mut noted = Vec::new();
            note(&mut noted, ended.as_raw_handle(), first);
            go.send(()).unwrap();
            ended.join().unwrap();
            let (go, worker) = parked();
            note(&mut noted, worker.as_raw_handle(), first);
            assert_eq!(noted.len(), 1);
            go.send(()).unwrap();
            worker.join().unwrap();
            assert_eq!(place_all(&mut noted, true, everywhere), 0);
        }

        /// With the switch unset the title's call, as it comes in, is the host's.
        #[test]
        fn unset_the_title_call_is_the_hosts() {
            assert!(std::env::var_os(FREE).is_none());
            let (everywhere, first) = masks();
            std::thread::spawn(move || {
                // SAFETY: this thread's pseudo handle.
                let me = unsafe { GetCurrentThread() };
                let mut before = group0(0);
                assert_ne!(super::super::SetThreadGroupAffinity(me, &group0(first), &mut before), 0);
                assert_eq!((placed(me), before.Mask), (first, everywhere));
            })
            .join()
            .unwrap();
        }

        /// The title's import of the call, from the API set it names, comes here.
        #[test]
        fn the_title_call_is_ours() {
            assert_eq!(
                crate::registry::lookup("api-ms-win-core-processtopology-l1-1-0.dll", "SetThreadGroupAffinity"),
                Some(super::super::SetThreadGroupAffinity as *const () as usize)
            );
        }
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "kernel",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-libraryloader-*",
            "api-ms-win-core-processthreads-*",
            "api-ms-win-core-processtopology-*",
            "api-ms-win-core-debug-*",
            "api-ms-win-core-errorhandling-*",
            "api-ms-win-crt-runtime-*",
        ],
        exports: vec![
            hle_export!(__p___argc),
            hle_export!(__p___argv),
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
            hle_export!(SetUnhandledExceptionFilter),
            hle_export!(SetThreadPriority),
            #[cfg(windows)]
            hle_export!(SetThreadGroupAffinity),
        ],
    }
}

/// The return addresses above the caller, as `module+rva`, for logs.
#[cfg(feature = "diagnostics")]
pub(crate) fn callers() -> String {
    host::callers()
}

#[cfg(windows)]
mod host {
    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::{FreeLibrary, SetLastError};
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

#[cfg(not(windows))]
mod host {
    use std::ffi::c_void;

    pub(super) fn get_module_handle_w(_: *const u16) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn get_module_handle_a(_: *const u8) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn load_library_ex_a(_: *const u8, _: *mut c_void, _: u32) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn get_module_file_name_w(_: *mut c_void, _: *mut u16, _: u32) -> u32 {
        0
    }

    pub(super) fn get_module_file_name_a(_: *mut c_void, _: *mut u8, _: u32) -> u32 {
        0
    }

    pub(super) fn set_last_error(_: u32) {}

    pub(super) fn load_library_ex_w(_: *const u16, _: *mut c_void, _: u32) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn get_proc_address(_: *mut c_void, _: *const u8) -> *mut c_void {
        std::ptr::null_mut()
    }

    pub(super) fn free_library(_: *mut c_void) -> i32 {
        0
    }

    pub(super) fn disable_thread_library_calls(_: *mut c_void) -> i32 {
        0
    }

    pub(super) fn exit(code: i32) -> ! {
        std::process::exit(code)
    }

    pub(super) fn abort() -> ! {
        std::process::abort()
    }

    pub(super) fn terminate_process(_: *mut c_void, code: u32) -> i32 {
        std::process::exit(code as i32)
    }

    pub(super) fn set_unhandled_exception_filter(_: extern "system" fn(*const c_void) -> i32) {}

    pub(super) fn report_unhandled(_: *const c_void) {}

    pub(super) fn note_title_output(_: &str) {}

    pub(super) fn callers() -> String {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The title's idle and lowest threads run below normal; the others as
    /// it sets them.
    #[test]
    fn no_title_thread_waits_for_idle_processors() {
        let given: Vec<i32> = [-15, -2, -1, 0, 1, 2, 15].into_iter().map(title_priority).collect();
        assert_eq!(given, [-1, -1, -1, 0, 1, 2, 15]);
        use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};
        std::thread::spawn(|| {
            // SAFETY: plain calls on this thread.
            let thread = unsafe { GetCurrentThread() };
            assert_eq!(SetThreadPriority(thread, -15), 1);
            // SAFETY: as above.
            assert_eq!(unsafe { GetThreadPriority(thread) }, -1);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn title_images_report_their_original_path() {
        let base = 0x7000_0000_0000;
        runtime::set_image_path(base, std::path::Path::new(r"C:\title\game.exe"));
        let module = base as *mut c_void;
        let mut buf = [0xFFFFu16; 32];
        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32);
        assert_eq!(
            String::from_utf16_lossy(&buf[..n as usize]),
            r"C:\title\game.exe"
        );
        assert_eq!(buf[n as usize], 0);

        // Too small: truncated, NUL-terminated, the buffer size returned.
        let mut small = [0u8; 4];
        assert_eq!(GetModuleFileNameA(module, small.as_mut_ptr(), 4), 4);
        assert_eq!(&small, &[b'C', b':', b'\\', 0]);
    }

    /// The title's arguments come right after the program, and the list ends
    /// in a null pointer; without any there is only the program.
    #[test]
    fn the_title_gets_its_own_arguments() {
        let read = |made: &TitleArgv| {
            // SAFETY: made above, kept for the whole run.
            unsafe {
                let (count, list) = (*made.count.get() as usize, *made.list.get());
                assert!((*list.add(count)).is_null());
                (0..count)
                    .map(|i| CStr::from_ptr(*list.add(i)).to_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            }
        };
        let some = title_argv("leonida.exe", &["-skipToIIS".into(), "-x=1".into()]);
        assert_eq!(read(&some), ["leonida.exe", "-skipToIIS", "-x=1"]);
        assert_eq!(read(&title_argv("leonida.exe", &[])), ["leonida.exe"]);
        // What the title is given: the same list every time.
        assert_eq!(__p___argc(), __p___argc());
        // SAFETY: as above.
        unsafe { assert_eq!((*__p___argc(), (**__p___argv()).is_null()), (1, false)) };
    }

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    #[cfg(windows)]
    #[test]
    fn host_lookups_by_name_get_our_overrides() {
        let kernel32 = GetModuleHandleW(w("kernel32.dll").as_ptr());
        assert!(!kernel32.is_null());
        let ours = crate::registry::lookup("kernel32.dll", "CreateFileW").unwrap();
        assert_eq!(
            GetProcAddress(kernel32, c"CreateFileW".as_ptr().cast()) as usize,
            ours
        );
        // A plain name stays the host's.
        let host = host::get_proc_address(kernel32, c"GetTickCount".as_ptr().cast());
        assert!(!host.is_null());
        assert_eq!(
            GetProcAddress(kernel32, c"GetTickCount".as_ptr().cast()),
            host
        );
        // Host DLLs outside the host policy do not exist for the title.
        assert!(LoadLibraryW(w("wininet.dll").as_ptr()).is_null());
        assert!(LoadLibraryA(c"C:\\Windows\\System32\\urlmon".as_ptr().cast()).is_null());
        assert!(GetModuleHandleW(w("WININET.DLL").as_ptr()).is_null());
        assert_eq!(
            // SAFETY: reads this thread's last error.
            unsafe { windows_sys::Win32::Foundation::GetLastError() },
            ERROR_MOD_NOT_FOUND
        );
        assert!(!LoadLibraryW(w("kernel32").as_ptr()).is_null());
        // By ordinal too (ws2_32 #4 is `connect`).
        let ws2 = LoadLibraryW(w("ws2_32.dll").as_ptr());
        assert_eq!(
            GetProcAddress(ws2, 4 as *const u8) as usize,
            crate::registry::lookup("ws2_32.dll", "connect").unwrap()
        );
    }

    #[test]
    fn title_dlls_and_pseudo_modules_are_found_by_name() {
        let base = 0x7100_0000_0000usize;
        runtime::set_image_path(base, std::path::Path::new(r"C:\title\Mapped.dll"));
        runtime::set_title_dll_loader(Box::new(|file| match file {
            "late.dll" => Ok(Some(0x7200_0000_0000)),
            "broken.dll" => Err("bad image".into()),
            _ => Ok(None),
        }));
        let mapped = base as *mut c_void;
        assert_eq!(GetModuleHandleW(w("MAPPED").as_ptr()), mapped);
        assert_eq!(GetModuleHandleA(c"sub\\mapped.dll".as_ptr().cast()), mapped);
        assert_eq!(LoadLibraryW(w("mapped.dll").as_ptr()), mapped);
        assert_eq!(FreeLibrary(mapped), 1, "title images stay loaded");

        // Not mapped yet: `LoadLibrary` maps it, `GetModuleHandle` does not.
        assert!(GetModuleHandleW(w("late.dll").as_ptr()).is_null());
        assert_eq!(
            LoadLibraryA(c"late".as_ptr().cast()) as usize,
            0x7200_0000_0000
        );
        assert!(LoadLibraryA(c"broken.dll".as_ptr().cast()).is_null());
        // As data it runs no code, so the host loads it (and finds nothing).
        let data = LoadLibraryExW(w("late.dll").as_ptr(), std::ptr::null_mut(), 0x2);
        assert_ne!(data as usize, 0x7200_0000_0000);

        let runtime = LoadLibraryA(c"xgameruntime.dll".as_ptr().cast());
        assert!(!runtime.is_null());
        assert_eq!(GetModuleHandleW(w("XGameRuntime.dll").as_ptr()), runtime);
    }

    /// No buffer: nothing written, the error says it was too small.
    #[test]
    fn a_title_image_name_into_no_buffer() {
        let base = 0x7300_0000_0000;
        runtime::set_image_path(base, std::path::Path::new(r"C:\title\game.exe"));
        let module = base as *mut c_void;
        assert_eq!(GetModuleFileNameW(module, std::ptr::null_mut(), 0), 0);
        assert_eq!(GetModuleFileNameA(module, std::ptr::null_mut(), 0), 0);
        #[cfg(windows)]
        {
            // SAFETY: reads this thread's last error.
            let last = unsafe { windows_sys::Win32::Foundation::GetLastError() };
            assert_eq!(last, ERROR_INSUFFICIENT_BUFFER);
        }
    }
}
