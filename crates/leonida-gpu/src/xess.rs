//! Intel XeSS Super Resolution in place of the title's FidelityFX upscaler:
//! the fourth answer of [`crate::dlss`], whose entry points pass a context
//! made for XeSS here. Asked for by name alone (`upscaler = xess`): no card
//! has it by default, and Intel's library is neither looked for nor loaded
//! until it is asked for.
//!
//! Intel's `libxess.dll` (XeSS SDK 3.0, `xess.h` and `xess_d3d12.h`) is loaded
//! from `LEONIDA_XESS_PATH`, else from a `xess` folder beside `leonida.exe`,
//! else from beside it, once Windows has found its signature valid
//! (`LEONIDA_XESS_VERIFY`, as for [`crate::xefg`]). It runs on every card with
//! shader model 6.4: by the matrix units of Intel's Arc cards, by ordinary
//! shaders on the others.
//!
//! What Intel's guide (`xess_sr_developer_guide_english.md`) asks, and where
//! it comes from:
//! - The inputs in `NON_PIXEL_SHADER_RESOURCE`, the output in
//!   `UNORDERED_ACCESS`: the library records no barrier on what it is handed,
//!   so a texture the title leaves in another state is moved for the call and
//!   back ([`crate::fsr::prepare_inputs`], as for FSR).
//! - The jitter in pixels as applied to the projection, half of one at most
//!   ([`bounded_jitter`]), the motion vectors in pixels from this frame to the
//!   one before, scaled ([`State::scale`]): FidelityFX's conventions, passed as
//!   the title states them.
//! - An output that holds the whole picture and that shaders may write
//!   ([`covers`]).
//! - A colour already multiplied by the frame's pre-exposure: its inverse as
//!   the exposure multiplier.
//! - An input size within the range of the quality setting the context was
//!   made with ([`fitting`]): the library's own answer, not a table of ours.
//! - Everything a list names alive until the list has run: each list holds a
//!   share of the context it recorded with.
//!
//! A context that cannot be made, or a call that fails, gives the place back
//! to the upscaler there was ([`crate::dlss`]), in the same frame, for the
//! rest of the run.

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
};
use windows::core::Interface;

use crate::fsr::{Described, DispatchUpscale};
use crate::object::This;

/// `xess_context_handle_t`.
type Handle = *mut c_void;
type LogFn = unsafe extern "C" fn(*const c_char, i32);

/// `xess_version_t`.
#[repr(C)]
#[derive(Default)]
struct Version {
    major: u16,
    minor: u16,
    patch: u16,
    reserved: u16,
}

/// `xess_d3d12_init_params_t`.
#[repr(C)]
struct InitParams {
    output: [u32; 2],
    quality: i32,
    flags: u32,
    creation_node_mask: u32,
    visible_node_mask: u32,
    temp_buffer_heap: *mut c_void,
    buffer_heap_offset: u64,
    temp_texture_heap: *mut c_void,
    texture_heap_offset: u64,
    pipeline_library: *mut c_void,
}

/// `xess_d3d12_execute_params_t`.
#[repr(C)]
struct ExecuteParams {
    colour: *mut c_void,
    vectors: *mut c_void,
    depth: *mut c_void,
    exposure: *mut c_void,
    responsive_mask: *mut c_void,
    output: *mut c_void,
    jitter: [f32; 2],
    exposure_scale: f32,
    reset_history: u32,
    input: [u32; 2],
    /// Where the colour, the motion vectors, the depth, the mask, a reserved
    /// one and the output begin in their textures.
    bases: [[u32; 2]; 6],
    descriptor_heap: *mut c_void,
    descriptor_heap_offset: u32,
}

const _: () = {
    assert!(size_of::<Version>() == 8);
    assert!(size_of::<InitParams>() == 64);
    assert!(std::mem::offset_of!(InitParams, temp_buffer_heap) == 24);
    assert!(size_of::<ExecuteParams>() == 136);
    assert!(std::mem::offset_of!(ExecuteParams, jitter) == 48);
    assert!(std::mem::offset_of!(ExecuteParams, input) == 64);
    assert!(std::mem::offset_of!(ExecuteParams, descriptor_heap) == 120);
};

const SUCCESS: i32 = 0;
/// A result above 0 is a warning: the call did its work.
const OLD_DRIVER: i32 = 2;

// `xess_init_flags_t`.
const HIGH_RES_MV: u32 = 1 << 0;
const INVERTED_DEPTH: u32 = 1 << 1;
const LDR_INPUT_COLOR: u32 = 1 << 6;
const JITTERED_MV: u32 = 1 << 7;
const ENABLE_AUTOEXPOSURE: u32 = 1 << 8;

/// `FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE` of the title's create flags (the
/// others: [`crate::fsr`]).
const FFX_HDR: u32 = 1 << 0;

/// `xess_quality_settings_t`, from the largest input to the smallest.
const QUALITIES: [(i32, &str); 7] = [
    (106, "native anti-aliasing"),
    (105, "ultra quality plus"),
    (104, "ultra quality"),
    (103, "quality"),
    (102, "balanced"),
    (101, "performance"),
    (100, "ultra performance"),
];

/// Messages of the library's kept in the log: warnings and errors.
const LOG_WARNING: i32 = 2;

/// Intel's calls.
struct Api {
    create: unsafe extern "C" fn(device: *mut c_void, out: *mut Handle) -> i32,
    destroy: unsafe extern "C" fn(Handle) -> i32,
    init: unsafe extern "C" fn(Handle, *const InitParams) -> i32,
    execute: unsafe extern "C" fn(Handle, list: *mut c_void, *const ExecuteParams) -> i32,
    /// `xessGetOptimalInputResolution`: for an output size and a quality
    /// setting, the best input size, the least and the largest.
    sizes: unsafe extern "C" fn(Handle, *const [u32; 2], i32, *mut [u32; 2], *mut [u32; 2], *mut [u32; 2]) -> i32,
    set_scale: unsafe extern "C" fn(Handle, f32, f32) -> i32,
    set_exposure: unsafe extern "C" fn(Handle, f32) -> i32,
    set_logging: unsafe extern "C" fn(Handle, i32, LogFn) -> i32,
    driver: unsafe extern "C" fn(Handle) -> i32,
}

/// The library, once loaded: never unloaded (a context may outlive its use).
static API: OnceLock<Api> = OnceLock::new();
static VERSION: OnceLock<String> = OnceLock::new();
/// Intel's card has an older driver than the library would have.
static DRIVER_IS_OLD: AtomicBool = AtomicBool::new(false);

/// How the library stands in this run.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stand {
    /// Never asked for.
    NotAsked,
    Loading,
    Ready,
    /// `libxess.dll` is in none of its places: looked for again when XeSS is
    /// asked for again.
    NoFile,
    /// Refused, or given up behind a failed call: for the rest of the run.
    Refused(String),
}

static STAND: Mutex<Stand> = Mutex::new(Stand::NotAsked);
/// [`Stand::Ready`], read at every frame.
static READY: AtomicBool = AtomicBool::new(false);

fn stand() -> MutexGuard<'static, Stand> {
    STAND.lock().unwrap_or_else(|e| e.into_inner())
}

/// XeSS can answer.
pub(crate) fn ready() -> bool {
    READY.load(Acquire)
}

/// The library's calls, one at a time whatever the context: it is not safe
/// for more, and a context goes on the thread that finds its lists run while
/// another records.
fn calling() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The library's version, once it is loaded.
pub(crate) fn version() -> Option<&'static str> {
    VERSION.get().map(String::as_str)
}

/// Why XeSS, asked for, does not answer: for the settings menu, in the
/// player's words where a file is all that lacks. None where it can answer.
pub(crate) fn status() -> Option<String> {
    said_of(&stand())
}

fn said_of(stand: &Stand) -> Option<String> {
    use leonida_core::i18n::{format, text};
    match stand {
        Stand::Ready => None,
        Stand::NotAsked | Stand::Loading => Some(text("status.xess_loading").to_owned()),
        Stand::NoFile => Some(text("status.xess_no_file").to_owned()),
        Stand::Refused(why) => Some(format("status.xess_refused", &[why])),
    }
}

/// Intel advises a newer graphics driver.
pub(crate) fn driver_is_old() -> bool {
    DRIVER_IS_OLD.load(Relaxed)
}

/// XeSS is asked for, from any thread: the library is loaded on a thread of
/// its own (its signature is read whole, some 75 MB), once there is a host
/// device; the title's start readies it itself ([`prepare`]).
pub(crate) fn asked() {
    if crate::host::host_if_initialized().is_none() || !begins(&mut stand(), || library().is_some()) {
        return;
    }
    let started = std::thread::Builder::new().name("leonida-xess".into()).spawn(|| match load() {
        Ok(line) => tracing::info!("upscaler: XeSS is ready: {line}"),
        Err(why) => tracing::warn!("upscaler: XeSS is not there: {why}"),
    });
    if let Err(why) = started {
        settle(Err(Lacks::Refused(format!("no thread to load it on: {why}"))));
    }
}

/// Whether the library is to be loaded now (`stand` then says so): not yet
/// tried, or its file, missing before, is there (`file`).
fn begins(stand: &mut Stand, file: impl FnOnce() -> bool) -> bool {
    let now = match stand {
        Stand::NotAsked => true,
        Stand::NoFile => file(),
        _ => false,
    };
    if now {
        *stand = Stand::Loading;
    }
    now
}

/// Loads the library at the title's start, where XeSS is asked for, and sees
/// that the card takes it. Ok: the line to print; Err: why it is not used.
pub(crate) fn prepare() -> Result<String, String> {
    if begins(&mut stand(), || true) {
        return load();
    }
    match &*stand() {
        Stand::Ready => Ok(format!("XeSS {}", version().unwrap_or("?"))),
        Stand::Refused(why) => Err(why.clone()),
        _ => Err("it is being loaded".to_owned()),
    }
}

/// Why the library is not there.
#[derive(Debug)]
enum Lacks {
    File,
    Refused(String),
}

/// Takes down what a load found.
fn settle(found: Result<(), Lacks>) {
    let mut stand = stand();
    *stand = match found {
        Ok(()) => Stand::Ready,
        Err(Lacks::File) => Stand::NoFile,
        Err(Lacks::Refused(why)) => Stand::Refused(why),
    };
    READY.store(*stand == Stand::Ready, Release);
}

/// XeSS failed in this run (`why`): it does not answer again before the next
/// start. What it was given up for first is what is said.
pub(crate) fn give_up(why: &str) {
    if matches!(*stand(), Stand::Refused(_)) {
        return;
    }
    tracing::error!("upscaler: XeSS is given up for this run: {why}");
    settle(Err(Lacks::Refused(why.to_owned())));
}

fn load() -> Result<String, String> {
    let _zone = leonida_tracy::zone!("upscaler: XeSS library");
    let found = open();
    let said = match &found {
        Ok(line) => Ok(line.clone()),
        Err(Lacks::File) => {
            Err(format!("no {LIBRARY} in LEONIDA_XESS_PATH, in the xess folder beside leonida.exe or beside it"))
        }
        Err(Lacks::Refused(why)) => Err(why.clone()),
    };
    settle(found.map(|_| ()));
    said
}

const LIBRARY: &str = "libxess.dll";

/// Where the library is: the first of its places that has it.
fn library() -> Option<PathBuf> {
    let asked = std::env::var_os("LEONIDA_XESS_PATH").filter(|v| !v.to_string_lossy().trim().is_empty()).map(PathBuf::from);
    let exe = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    found_in(&places(asked, exe))
}

/// The folders looked in, in order. (The variable may name a folder that has
/// the files of XeSS's frame generation alone: the others count then.)
fn places(asked: Option<PathBuf>, exe: Option<PathBuf>) -> Vec<PathBuf> {
    let beside = exe.into_iter().flat_map(|exe| [exe.join("xess"), exe]);
    asked.into_iter().chain(beside).collect()
}

fn found_in(folders: &[PathBuf]) -> Option<PathBuf> {
    folders.iter().map(|folder| folder.join(LIBRARY)).find(|file| file.is_file())
}

/// Loads the library, once in a run, and makes and lets go a context on the
/// host device: that says whether the card and its driver take XeSS.
fn open() -> Result<String, Lacks> {
    let file = library().ok_or(Lacks::File)?;
    let host = crate::host::host().ok_or_else(|| Lacks::Refused("no host D3D12 device".to_owned()))?;
    if crate::xefg::verify_wanted() {
        crate::slfg::authenticode(&file).map_err(|code| {
            Lacks::Refused(format!(
                "{} is not validly signed ({code:#x}; LEONIDA_XESS_VERIFY=0 skips the check)",
                file.display()
            ))
        })?;
    }
    let (api, version) = calls(&file).map_err(Lacks::Refused)?;
    let api = API.get_or_init(|| api);
    let _ = VERSION.set(version.clone());
    let probe = Runtime::new(api, host.device.as_raw()).map_err(Lacks::Refused)?;
    let driver = {
        let _one = calling();
        // SAFETY: the context just made.
        unsafe { (api.driver)(probe.handle) }
    };
    if driver == OLD_DRIVER {
        DRIVER_IS_OLD.store(true, Relaxed);
        tracing::warn!("upscaler: XeSS works better with a newer graphics driver, Intel's library says");
    }
    Ok(format!("XeSS {version}, {}", file.display()))
}

/// The library's exports, and its version.
fn calls(file: &Path) -> Result<(Api, String), String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(file.as_os_str()).chain([0]).collect();
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a terminated full path.
    let module = unsafe {
        LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    if module.is_null() {
        return Err(format!("{} did not load ({})", file.display(), std::io::Error::last_os_error()));
    }
    let find = |name: &CStr| -> Result<usize, String> {
        // SAFETY: a loaded module and a terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|at| at as usize)
            .ok_or_else(|| format!("{} has no {}", file.display(), name.to_string_lossy()))
    };
    macro_rules! export {
        ($name:literal) => {
            // SAFETY: the SDK's export, of the signature of where it goes.
            unsafe { std::mem::transmute::<usize, _>(find($name)?) }
        };
    }
    let of: unsafe extern "C" fn(*mut Version) -> i32 = export!(c"xessGetVersion");
    let mut v = Version::default();
    // SAFETY: room for the answer.
    let known = unsafe { of(&mut v) } >= SUCCESS;
    let version = if known { format!("{}.{}.{}", v.major, v.minor, v.patch) } else { "?".to_owned() };
    let api = Api {
        create: export!(c"xessD3D12CreateContext"),
        destroy: export!(c"xessDestroyContext"),
        init: export!(c"xessD3D12Init"),
        execute: export!(c"xessD3D12Execute"),
        sizes: export!(c"xessGetOptimalInputResolution"),
        set_scale: export!(c"xessSetVelocityScale"),
        set_exposure: export!(c"xessSetExposureMultiplier"),
        set_logging: export!(c"xessSetLoggingCallback"),
        driver: export!(c"xessIsOptimalDriver"),
    };
    Ok((api, version))
}

/// The library's warnings and errors, the first 50; from any of its threads.
unsafe extern "C" fn message(text: *const c_char, level: i32) {
    static SAID: AtomicU64 = AtomicU64::new(0);
    if text.is_null() || SAID.fetch_add(1, Relaxed) >= 50 {
        return;
    }
    // SAFETY: a terminated string, valid for the call.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    tracing::warn!(level, "upscaler: Intel's XeSS says: {}", text.trim_end());
}

/// What a result of the library's means (`xess_result_t`).
fn result_text(result: i32) -> String {
    let meaning = match result {
        SUCCESS => "success",
        1 => "a folder for its dumps is not there",
        OLD_DRIVER => "an old driver",
        -1 => "this card is not supported",
        -2 => "this graphics driver is not supported",
        -3 => "the context was not initialised",
        -4 => "an argument it does not take",
        -5 => "not enough memory on the card",
        -6 => "the device refused a call",
        -7 => "not implemented",
        -8 => "not a context of its own",
        -9 => "an operation is not over",
        -10 => "not supported as it is set up",
        -11 => "a library of its own did not load",
        -12 => "calls out of order",
        _ => "an unknown failure",
    };
    format!("{result}: {meaning}")
}

fn done(what: &str, result: i32) -> Result<(), String> {
    if result >= SUCCESS { Ok(()) } else { Err(format!("{what} failed ({})", result_text(result))) }
}

/// The flags a context is initialised with, for the title's create flags.
/// The title asks its upscaler to find the exposure of its HDR colour itself,
/// and so does this one; an LDR colour has none to find.
fn init_flags(title: u32) -> u32 {
    let of = |flag: u32, ours: u32| if title & flag != 0 { ours } else { 0 };
    let exposure = if title & FFX_HDR != 0 { ENABLE_AUTOEXPOSURE } else { LDR_INPUT_COLOR };
    of(crate::fsr::DISPLAY_RESOLUTION_MV, HIGH_RES_MV)
        | of(crate::fsr::DEPTH_INVERTED, INVERTED_DEPTH)
        | of(crate::fsr::MV_JITTERED, JITTERED_MV)
        | exposure
}

/// The jitter as the library takes it: half a pixel to either side at most,
/// its sign kept; none where it is no number.
// (Adapted from a GPL-3.0-or-later port, native/NOTICE.md.)
fn bounded_jitter(jitter: [f32; 2]) -> [f32; 2] {
    jitter.map(|j| if j.is_finite() { j.clamp(-0.5, 0.5) } else { 0.0 })
}

/// Whether the library may write a picture of `size` into a texture of `desc`:
/// from its corner on, so it may be larger.
// (Adapted from a GPL-3.0-or-later port, native/NOTICE.md.)
pub(crate) fn covers(desc: &D3D12_RESOURCE_DESC, size: [u32; 2]) -> bool {
    desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
        && desc.SampleDesc.Count == 1
        && desc.Flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        && !size.contains(&0)
        && desc.Width >= u64::from(size[0])
        && desc.Height >= size[1]
}

/// The least and the largest of the sizes a quality setting takes.
type Range = [[u32; 2]; 2];

fn holds(range: Range, size: [u32; 2]) -> bool {
    (0..2).all(|i| (range[0][i]..=range[1][i]).contains(&size[i]))
}

/// The quality setting to make a context with, for frames of `render`: the
/// first of [`QUALITIES`] whose sizes (`range`) hold it, and those. The native
/// one takes the output's size alone: a render size a few lines under it (the
/// title's are multiples of 16) goes to the next.
fn fitting(render: [u32; 2], mut range: impl FnMut(i32) -> Option<Range>) -> Option<(usize, Range)> {
    (0..QUALITIES.len()).find_map(|i| range(QUALITIES[i].0).filter(|&r| holds(r, render)).map(|r| (i, r)))
}

/// A context of the library's. Destroyed when the last share goes: the
/// title's context's, and each host list's that recorded with it
/// ([`crate::host::HostList::hold`]), let go once it has run: the library
/// lets its textures, heaps and pipelines go at once.
struct Runtime {
    api: &'static Api,
    handle: Handle,
    /// The output size it was made for, and the input sizes it takes.
    output: [u32; 2],
    range: Range,
    state: Mutex<State>,
}

// SAFETY: the library's handle, used by one thread at a time ([`calling`]).
unsafe impl Send for Runtime {}
// SAFETY: as above.
unsafe impl Sync for Runtime {}

/// What a context was last told, and its history.
#[derive(Default)]
struct State {
    /// The motion vectors' scale and the exposure multiplier it has; none
    /// before the first.
    scale: Option<[f32; 2]>,
    exposure: Option<f32>,
    /// When the frame before this one was upscaled, if it was: its history
    /// goes on from there.
    upscaled: Option<Instant>,
}

/// A history older than this is not gone on from: the title stopped upscaling
/// meanwhile (a full-screen menu, a load), and its motion vectors span one
/// frame.
const HISTORY_GAP: Duration = Duration::from_secs(1);

impl State {
    /// A frame begins: whether its history is to start anew. There is none
    /// for the next until `upscaled` says that this one was.
    fn starts_anew(&mut self, asked: bool, now: Instant) -> bool {
        let last = self.upscaled.take();
        asked || last.is_none_or(|last| now.saturating_duration_since(last) > HISTORY_GAP)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let result = {
            let _one = calling();
            // SAFETY: a context the library made, used by nothing still to run.
            unsafe { (self.api.destroy)(self.handle) }
        };
        if result < SUCCESS {
            tracing::warn!(result = %result_text(result), "XeSS: a context could not be destroyed");
        }
        DESTROYED.fetch_add(1, Relaxed);
    }
}

impl Runtime {
    /// A context not initialised yet.
    fn new(api: &'static Api, device: *mut c_void) -> Result<Runtime, String> {
        let mut handle: Handle = null_mut();
        let result = {
            let _one = calling();
            // SAFETY: the host device and room for the answer.
            unsafe { (api.create)(device, &mut handle) }
        };
        done("making a context", result)?;
        if handle.is_null() {
            return Err("making a context gave none".to_owned());
        }
        CREATED.fetch_add(1, Relaxed);
        Ok(Runtime { api, handle, output: [0; 2], range: [[0; 2]; 2], state: Mutex::new(State::default()) })
    }

    /// A context for the title's (its create `flags`), for frames of `render`
    /// to `output`. The library builds its pipelines and sends its network to
    /// the card before it returns.
    fn make(
        api: &'static Api,
        device: *mut c_void,
        flags: u32,
        render: [u32; 2],
        output: [u32; 2],
    ) -> Result<Runtime, String> {
        let _zone = leonida_tracy::zone!("upscaler: XeSS context");
        let began = Instant::now();
        let mut runtime = Runtime::new(api, device)?;
        let handle = runtime.handle;
        {
            let _one = calling();
            // SAFETY: the context just made, and a callback of the program's.
            unsafe { (api.set_logging)(handle, LOG_WARNING, message) };
        }
        let sizes = |quality| {
            let (mut best, mut least, mut most) = ([0; 2], [0; 2], [0; 2]);
            let _one = calling();
            // SAFETY: the context, and sizes alive for the call.
            let result = unsafe { (api.sizes)(handle, &output, quality, &mut best, &mut least, &mut most) };
            // (The native setting has one size, and may name no range.)
            let range = if holds([least, most], best) { [least, most] } else { [best, best] };
            (result >= SUCCESS).then_some(range)
        };
        let Some((quality, range)) = fitting(render, sizes) else {
            return Err(format!("no quality setting takes {}x{} for {}x{}", render[0], render[1], output[0], output[1]));
        };
        let flags = init_flags(flags);
        let params = InitParams {
            output,
            quality: QUALITIES[quality].0,
            flags,
            creation_node_mask: 0,
            visible_node_mask: 0,
            temp_buffer_heap: null_mut(),
            buffer_heap_offset: 0,
            temp_texture_heap: null_mut(),
            texture_heap_offset: 0,
            pipeline_library: null_mut(),
        };
        let result = {
            let _one = calling();
            // SAFETY: the context, which no list has recorded with yet, and
            // parameters alive for the call.
            unsafe { (api.init)(handle, &params) }
        };
        done("initialising the context", result)?;
        (runtime.output, runtime.range) = (output, range);
        tracing::info!(
            quality = QUALITIES[quality].1,
            flags = format_args!("{flags:#x}"),
            render = format_args!("{}x{}", render[0], render[1]),
            takes = format_args!("{}x{} to {}x{}", range[0][0], range[0][1], range[1][0], range[1][1]),
            output = format_args!("{}x{}", output[0], output[1]),
            ms = began.elapsed().as_millis() as u64,
            "XeSS: a context for the title's upscaler"
        );
        Ok(runtime)
    }

    /// Whether it takes a frame of `given`'s sizes.
    fn takes(&self, given: &Given) -> bool {
        self.output == given.upscale && holds(self.range, given.render)
    }

    /// Records a frame of `given` into `list`; `textures`: the colour, the
    /// motion vectors, the depth and the output. Ok: whether its history
    /// started anew.
    fn record(&self, list: *mut c_void, textures: [*mut c_void; 4], given: &Given, now: Instant) -> Result<bool, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let reset = state.starts_anew(given.reset, now);
        let (api, handle) = (self.api, self.handle);
        let _one = calling();
        if state.scale != Some(given.vectors_scale) {
            let [x, y] = given.vectors_scale;
            // SAFETY: the context, one caller at a time.
            done("setting the motion vectors' scale", unsafe { (api.set_scale)(handle, x, y) })?;
            state.scale = Some(given.vectors_scale);
        }
        let exposure = 1.0 / given.pre_exposure;
        if state.exposure != Some(exposure) {
            // SAFETY: as above.
            done("setting the exposure", unsafe { (api.set_exposure)(handle, exposure) })?;
            state.exposure = Some(exposure);
        }
        let [colour, vectors, depth, output] = textures;
        let params = ExecuteParams {
            colour,
            vectors,
            depth,
            exposure: null_mut(),
            responsive_mask: null_mut(),
            output,
            jitter: bounded_jitter(given.jitter),
            exposure_scale: 1.0,
            reset_history: u32::from(reset),
            input: given.render,
            bases: [[0; 2]; 6],
            descriptor_heap: null_mut(),
            descriptor_heap_offset: 0,
        };
        // SAFETY: an initialised context, an open list, and live textures in
        // the states the library reads and writes them in.
        done("recording a frame", unsafe { (api.execute)(handle, list, &params) })?;
        state.upscaled = Some(now);
        Ok(reset)
    }
}

/// What a dispatch of the title's gives besides its textures, read and made
/// sound by [`crate::dlss::dispatch`].
pub(crate) struct Given {
    pub jitter: [f32; 2],
    pub vectors_scale: [f32; 2],
    pub render: [u32; 2],
    pub upscale: [u32; 2],
    /// Finite and above 0.
    pub pre_exposure: f32,
    pub reset: bool,
}

/// The XeSS side of a context the title made.
pub(crate) struct Context {
    /// What the title asked, for the upscaler that takes over from this one.
    pub(crate) title: Described,
    /// None once it was given up.
    runtime: Mutex<Option<Arc<Runtime>>>,
}

/// Since the start: contexts of the library's made and destroyed.
static CREATED: AtomicU64 = AtomicU64::new(0);
static DESTROYED: AtomicU64 = AtomicU64::new(0);
/// Since the last report: frames recorded, and dispatches with nothing
/// recorded.
static RECORDED: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);

/// A context of the library's on the host device.
fn make(flags: u32, render: [u32; 2], output: [u32; 2]) -> Result<Runtime, String> {
    let api = API.get().filter(|_| ready()).ok_or("the library is not loaded")?;
    let host = crate::host::host().ok_or("no host D3D12 device")?;
    if crate::ffx::device_removed() {
        return Err("the host device is removed".to_owned());
    }
    // (What it takes of the card is in no pool of the account: the system's
    // figures around its making say it.)
    host.log_video_memory("right before the XeSS context is made");
    let before = host.video_memory_groups();
    let runtime = Runtime::make(api, host.device.as_raw(), flags, render, output);
    host.log_video_memory("right after the XeSS context is made");
    if runtime.is_ok() {
        host.say_memory_taken("XeSS upscaling", before);
    }
    runtime
}

/// `ffxCreateContext` for XeSS; Err: why there is none, for another upscaler
/// to answer in its place.
pub(crate) fn create(title: &Described) -> Result<Context, String> {
    // (A context declared past its output is asked for no more than that.)
    let render = std::array::from_fn(|i| title.max_render[i].min(title.max_upscale[i]));
    let runtime = make(title.flags, render, title.max_upscale)?;
    Ok(Context { title: *title, runtime: Mutex::new(Some(Arc::new(runtime))) })
}

impl Context {
    /// The library's context for a frame of `given`: the one there is, or one
    /// made for its sizes where the title went out of what it takes (ours
    /// change with a frame reset, and a new context: this is a change of the
    /// title's own). The wider of two ranges holds the other's sizes, so none
    /// is made back and forth.
    fn runtime_for(
        &self,
        given: &Given,
        make: impl FnOnce(u32, [u32; 2], [u32; 2]) -> Result<Runtime, String>,
    ) -> Result<Arc<Runtime>, String> {
        let mut slot = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let there = slot.as_ref().ok_or("it was given up")?;
        if there.takes(given) {
            return Ok(there.clone());
        }
        let made = Arc::new(make(self.title.flags, given.render, given.upscale)?);
        // (The lists still to run hold the one before.)
        *slot = Some(made.clone());
        Ok(made)
    }

    /// Lets the library's context go, for the upscaler that takes over.
    pub(crate) fn leave(&self) {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// A frame went by without it: the next one's history starts anew.
    fn missed(&self) {
        if let Some(runtime) = &*self.runtime.lock().unwrap_or_else(|e| e.into_inner()) {
            runtime.state.lock().unwrap_or_else(|e| e.into_inner()).upscaled = None;
        }
    }
}

/// How a dispatch went.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// The output is written as the list runs.
    Upscaled,
    /// Nothing recorded, for want of the list or of a texture's host copy, as
    /// with any upscaler here: the output keeps what it had.
    Nothing(String),
    /// XeSS cannot upscale: another is to, in this very list. The title's
    /// textures are back in the states it has them in.
    Failed(String),
}

/// `ffxDispatch` on an XeSS context: the title's frame recorded by the library
/// into the title's host list where the dispatch stands, then the layer's
/// sharpening ([`crate::sharpen`]: the library has none).
pub(crate) fn dispatch(ctx: &Context, desc: *const u8, title_list: This, given: &Given) -> Outcome {
    let _zone = leonida_tracy::zone!("upscaler: XeSS dispatch");
    let runtime = match ctx.runtime_for(given, make) {
        Ok(runtime) => runtime,
        Err(why) => return Outcome::Failed(why),
    };
    // SAFETY: the title's description of this type.
    let title = unsafe { desc.cast::<DispatchUpscale>().read_unaligned() };
    let mut outcome = Outcome::Nothing("the list the title named has no host list".to_owned());
    crate::list::with_state(title_list, |list, state| {
        outcome = record(list, state, title_list, &runtime, ctx.title.flags, &title, given);
    });
    if let Outcome::Nothing(why) = &outcome {
        ctx.missed();
        SKIPPED.fetch_add(1, Relaxed);
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            tracing::warn!("XeSS: a dispatch recorded nothing, and the output keeps what it had: {why} (said once; counted)");
        }
    }
    outcome
}

/// The slots of the title's description XeSS is given: its colour, depth,
/// motion vectors and output; the others named none.
fn named(title: &DispatchUpscale) -> [This; crate::fsr::RESOURCE_COUNT] {
    std::array::from_fn(|i| {
        let given = crate::fsr::REQUIRED.contains(&i);
        if given { title.resources[i].resource as This } else { null_mut::<c_void>() as This }
    })
}

/// [`dispatch`] in the title's host list.
fn record(
    list: &crate::host::HostList,
    state: &mut crate::draw::State,
    title_list: This,
    runtime: &Arc<Runtime>,
    flags: u32,
    title: &DispatchUpscale,
    given: &Given,
) -> Outcome {
    use crate::fsr::{OUTPUT, REQUIRED};
    crate::cardzones::own(list, "layer: upscaler (XeSS)");
    let named = named(title);
    if let Some(output) = crate::resource::host_resource(named[OUTPUT]) {
        // SAFETY: a live texture.
        let desc = unsafe { output.GetDesc() };
        if !covers(&desc, given.upscale) {
            let [x, y] = given.upscale;
            return Outcome::Nothing(format!(
                "an output of {}x{} (flags {:#x}) does not take a picture of {x}x{y}",
                desc.Width, desc.Height, desc.Flags.0
            ));
        }
    }
    let prepared = crate::fsr::prepare_inputs(
        named.map(|r| r as usize),
        title.resources.map(|r| r.state),
        std::array::from_fn(|i| i != OUTPUT && crate::resource::alias_of(named[i]).is_some()),
        |i| !named[i].is_null() && crate::resource::host_side(named[i]).is_some(),
        |i, from, to| crate::barriers::title_transition(list, named[i] as usize, u32::MAX, from, to),
        |i| match i {
            OUTPUT => crate::dlss::output_resource(list, named[i]),
            _ => crate::dlss::input_resource(list, named[i]),
        },
    );
    let mut slots = [0; REQUIRED.len()];
    let missing = crate::fsr::missing_slots(&prepared.host, &mut slots);
    let recorded = match (prepared.host[0], prepared.host[2], prepared.host[1], prepared.host[OUTPUT]) {
        (Some(colour), Some(vectors), Some(depth), Some(output)) => {
            // With `LEONIDA_UPSCALER_CLEAN`, the colour and the motion
            // vectors without their broken texels, in copies of ours.
            let cleaned = crate::upscaler_clean::record(list, state, title_list, colour, vectors, given.render);
            let colour = cleaned.colour.as_ref().unwrap_or(colour);
            let vectors = cleaned.vectors.as_ref().unwrap_or(vectors);
            // With `LEONIDA_UPSCALER_FIREFLY_CLAMP`, the colour's lone
            // over-bright pixels clamped into a texture of ours, which the
            // list holds.
            let clamped = crate::firefly::record(list, state, colour, given.render);
            let _direct = list.list.section();
            crate::cardzones::own(list, CARD_NAME);
            // (Through the recorder: the barriers above are on the list ahead
            // of the library's calls.)
            let raw = list.list.as_raw();
            let textures = [clamped.as_ref().unwrap_or(colour), vectors, depth, output].map(|t| t.as_raw());
            let noted = list.list.upscales(CARD_NAME);
            let result = runtime.record(raw, textures, given, Instant::now());
            list.list.upscaled(noted);
            // Failed or not, the library may have recorded: the list's run
            // needs its context, and the title's next call sets its own state.
            state.after_foreign(list);
            list.hold(Box::new(runtime.clone()));
            if result.is_ok() {
                crate::sharpen::record(list, state, output.as_raw(), flags & FFX_HDR != 0);
            }
            Some(result)
        }
        _ => None,
    };
    // The title's textures back in the states it has them in.
    for &(i, from, to) in prepared.moved.iter().rev() {
        crate::barriers::title_transition(list, named[i] as usize, u32::MAX, to, from);
    }
    let outcome = match recorded {
        Some(Ok(reset)) => {
            RECORDED.fetch_add(1, Relaxed);
            // The frame's depth, motion vectors and camera, for the frame
            // generated at its present.
            crate::dlssfg::dispatched(
                list,
                title_list,
                &crate::dlssfg::Dispatched {
                    depth: named[1],
                    vectors: named[2],
                    render: given.render,
                    upscale: given.upscale,
                    vectors_scale: given.vectors_scale,
                    jitter: given.jitter,
                    reset,
                    planes: title.planes,
                    fov: title.fov,
                    depth_inverted: flags & crate::fsr::DEPTH_INVERTED != 0,
                    vectors_jittered: flags & crate::fsr::MV_JITTERED != 0,
                    vectors_at_output: flags & crate::fsr::DISPLAY_RESOLUTION_MV != 0,
                },
            );
            Outcome::Upscaled
        }
        Some(Err(why)) => Outcome::Failed(why),
        None => Outcome::Nothing(format!(
            "no host copy of {missing:?} (the colour is 0, the depth 1, the motion vectors 2, the output 6)"
        )),
    };
    crate::cardzones::own(list, crate::cardzones::AFTER_UPSCALER);
    outcome
}

/// What the card's time in XeSS goes under (`crate::cardzones`).
pub(crate) const CARD_NAME: &str = "layer: XeSS upscaling";

/// The XeSS part of the upscaler's report line (diagnostics builds).
#[cfg(feature = "diagnostics")]
pub(crate) fn report(frames: f64) -> String {
    let per = |v: &AtomicU64| v.swap(0, Relaxed) as f64 / frames;
    format!(
        "XeSS {:.2} recorded, {:.2} with nothing recorded; since the start {} contexts made, {} destroyed",
        per(&RECORDED),
        per(&SKIPPED),
        CREATED.load(Relaxed),
        DESTROYED.load(Relaxed),
    )
}

#[cfg(test)]
mod tests;
