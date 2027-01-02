//! DLSS Frame Generation and Reflex through NVIDIA Streamline: the second
//! frame generation backend, ported from Darner (`darner-gpu::streamline`,
//! its Linux/NVIDIA fork "ultimate"), where it is the path that shows
//! generated frames under Proton.
//!
//! `LEONIDA_FG_BACKEND` picks the backend of DLSS frame generation:
//!
//! - `streamline` (picked by itself on an RTX 40 or 50 that has the files,
//!   [`pick`]): Streamline's `sl.interposer.dll`
//!   and its plugins (`sl.dlss_g.dll`, `sl.reflex.dll`, `sl.pcl.dll`,
//!   `sl.common.dll`, `nvngx_dlssg.dll`) are loaded from a folder
//!   ([`dir`]) when the host device is made; the device and its queues stay
//!   the system's and only the DXGI factory is Streamline's proxy
//!   (`slUpgradeInterface`), so the swap chain made through it, on the host's
//!   own direct queue, is Streamline's and DLSS-G generates and paces the
//!   frames itself at each of our presents (2x to 6x: its
//!   `numFramesToGenerate`, no pacing of ours). Every present is tagged, on
//!   the list that fills its back buffer, with the copies of the frame's
//!   depth and motion vectors that [`crate::dlssfg`] takes at the title's
//!   upscaler dispatch and with its picture before the title's interface
//!   planes (the HUD-less colour), each valid only then (Streamline copies
//!   them there), and with constants made from the same camera. Reflex's
//!   sleep and PCL markers ([`crate::reflex`]) go through Streamline (DLSS-G
//!   needs them). This follows skuza-oss/vodka's Streamline path
//!   (`streamline.rs`, `dlssfg::streamline_frame`), GPL-3.0-or-later.
//! - `ngx` (elsewhere, and wherever Streamline gives way): leonida's own path, NGX's frame generation
//!   evaluated by the layer and paced by its own thread ([`crate::dlssfg`]).
//!
//! `LEONIDA_STREAMLINE_DIR` names the folder; without it the first of
//! `<exe>\streamline` and `<exe>\dlss` that
//! holds `sl.interposer.dll`. `LEONIDA_STREAMLINE_VERIFY=0` skips the
//! signature check of the interposer. `LEONIDA_STREAMLINE_LOG=<folder>`:
//! Streamline's own verbose log there. `LEONIDA_SL_BUFFERS` (2..8, default 2):
//! back buffers of the swap chain while Streamline owns it. `LEONIDA_VSYNC=1`:
//! its presents wait for the screen's refresh where DLSS-G says it can.
//! `LEONIDA_SL_PRESENT_QUEUE=1` (off by default): the swap chain is made on
//! the presents' own queue in place of the graphics queue, so the hold DLSS-G
//! puts on the queue that presents is not on the one the frames are drawn on
//! (`crate::show_queue::for_streamline`).
//!
//! How many frames are generated follows the layer's frame generation
//! setting (its menu: 2x to 6x), within what DLSS-G says this card gives.
//! Where Streamline does not start, or its swap chain is not ours, DLSS frame
//! generation goes through leonida's own path in the same run; where it starts
//! and shows no generated frame (`LEONIDA_SL_GIVE_UP=0`: not; [`gives_up`]),
//! from then on, on the same device and swap chain, and from the next start
//! ([`choice`]).
//!
//! Picked by itself, it is loaded only where frame generation is on at the
//! start: the swap chain has to be Streamline's from then, so turned on later
//! in the menu, the own path has it until the next start
//! (`LEONIDA_SL_PRELOAD=1`: loaded at every start). Another generator
//! chosen in the menu presents through that swap chain with DLSS-G off
//! ([`stand_aside`]).
//!
//! With MFG Unlocker asked for (`LEONIDA_MFG_UNLOCKER`), `LEONIDA_FG_BACKEND` not
//! set and Streamline's files found ([`find_runtime`]), `leonida run` picks
//! this backend itself ([`prefer`]): the unlocker lets DLSS frame generation
//! through only once Streamline has started (`slInit`, `slSetD3DDevice`),
//! and refuses every creation on the `ngx` path (`0xBAD00001`).
//!
//! Without `LEONIDA_FG_BACKEND=streamline` (or one of those picks) nothing of this module runs:
//! [`init`] is not called, nothing is loaded, and every hook in
//! `crate::host`, `crate::dlssfg` and `crate::reflex` sees it as off.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub(crate) mod abi;
mod choice;
mod focus;

pub use choice::{Choice, choose, facts, line, pick};
pub(crate) use choice::{Fallback, Load, fell_back, gave_way, loads, note, past_2x_is_own};

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

pub(crate) const INTERPOSER: &str = "sl.interposer.dll";
/// The project id NGX is given (engine "custom", no NVIDIA application id).
const PROJECT_ID: &CStr = c"4e1b7a3c-52d9-4f60-8c2e-91a7d3b5f04c";
const ENGINE_VERSION: &CStr = c"leonida 0.1";
/// Frame generation wants viewport 0.
const VIEWPORT_FG: u32 = 0;
/// `D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE`: the state of rest of
/// the input copies of `crate::dlssfg`.
const INPUT_STATE: u32 = 0x40;

macro_rules! once {
    ($level:ident, $($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::$level!($($arg)*));
    }};
}

/// Whether DLSS frame generation is meant to go through Streamline: with
/// `LEONIDA_FG_BACKEND=streamline` (or `sl`), or when `leonida run` picked it
/// ([`pick`], and [`prefer`] for MFG Unlocker and OptiScaler). Else leonida's
/// own NGX path.
pub fn backend_streamline() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = asks_streamline(std::env::var_os("LEONIDA_FG_BACKEND").as_deref());
        if on {
            tracing::info!("frame generation: Streamline backend asked for (LEONIDA_FG_BACKEND=streamline)");
        }
        on || PREFERRED.load(Acquire)
    })
}

/// `LEONIDA_FG_BACKEND` names Streamline (`streamline` or `sl`), as
/// [`leonida_core::switch::word`] reads it.
fn asks_streamline(value: Option<&std::ffi::OsStr>) -> bool {
    let backends = ["ngx", "streamline", "sl"];
    let backend = leonida_core::switch::word_in("LEONIDA_FG_BACKEND", value, &backends);
    matches!(backend, Some("streamline" | "sl"))
}

/// [`prefer`] was called.
static PREFERRED: AtomicBool = AtomicBool::new(false);

/// Picks the Streamline backend without `LEONIDA_FG_BACKEND`: `leonida run` does
/// when MFG Unlocker is asked for, the variable is not set and
/// [`find_runtime`] found Streamline (the unlocker lets DLSS frame
/// generation through only after Streamline's start). Call before the host
/// device is made; later it changes nothing.
pub fn prefer() {
    PREFERRED.store(true, Release);
}

fn preferred() -> bool {
    PREFERRED.load(Acquire)
}

struct Library(windows_sys::Win32::Foundation::HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: this owns the reference LoadLibraryExW took.
        unsafe { windows_sys::Win32::Foundation::FreeLibrary(self.0) };
    }
}

// SAFETY: a module handle.
unsafe impl Send for Library {}
// SAFETY: as above.
unsafe impl Sync for Library {}

struct Sl {
    _library: Library,
    init: abi::SlInit,
    shutdown: abi::SlShutdown,
    is_feature_supported: abi::SlIsFeatureSupported,
    set_tag_for_frame: abi::SlSetTagForFrame,
    get_feature_requirements: abi::SlGetFeatureRequirements,
    get_feature_version: abi::SlGetFeatureVersion,
    upgrade_interface: abi::SlUpgradeInterface,
    set_constants: abi::SlSetConstants,
    get_feature_function: abi::SlGetFeatureFunction,
    get_new_frame_token: abi::SlGetNewFrameToken,
    set_d3d_device: abi::SlSetD3DDevice,
}

static SL: OnceLock<Sl> = OnceLock::new();

#[derive(Default)]
struct Functions {
    dlssg_set_options: Option<abi::SlDlssgSetOptions>,
    dlssg_get_state: Option<abi::SlDlssgGetState>,
    reflex_set_options: Option<abi::SlReflexSetOptions>,
    reflex_sleep: Option<abi::SlReflexSleep>,
    pcl_set_marker: Option<abi::SlPclSetMarker>,
}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
/// Streamline refused a feature because Windows' hardware GPU scheduling is off.
static HWS_OFF: AtomicBool = AtomicBool::new(false);
/// slInit said DLSS-G and Reflex are supported on this adapter.
static SUPPORTED: AtomicBool = AtomicBool::new(false);
/// The device was handed over and the functions found.
static FG_READY: AtomicBool = AtomicBool::new(false);
static REFLEX_READY: AtomicBool = AtomicBool::new(false);
/// Our swap chain is Streamline's proxy.
static SWAP_CHAIN_PROXIED: AtomicBool = AtomicBool::new(false);
/// Streamline ran and showed no generated frame: leonida's own path has
/// frame generation for the rest of the run ([`gives_up`]).
static GAVE_UP: AtomicBool = AtomicBool::new(false);
/// It gave up in this run ([`GAVE_UP`]).
pub(crate) fn failed() -> bool {
    GAVE_UP.load(Acquire)
}
/// The most frames Streamline generates to each of the title's on this card,
/// as it takes them (0: not known yet).
static MOST: AtomicU32 = AtomicU32::new(0);
/// The most it generates natively, as [`read_most`] read it (0: not read).
static NATIVE_MOST: AtomicU32 = AtomicU32::new(0);
/// The card Streamline's support was checked on ([`default_adapter`]).
static CHECKED_ON: OnceLock<windows::Win32::Foundation::LUID> = OnceLock::new();

/// Frame generation through Streamline can run: device and swap chain are
/// its proxies.
pub(crate) fn live() -> bool {
    FG_READY.load(Acquire) && SWAP_CHAIN_PROXIED.load(Acquire)
}

/// The device was handed to Streamline for frame generation (its swap chain
/// is made through it when the presenter is made).
pub(crate) fn ready() -> bool {
    FG_READY.load(Acquire)
}

/// Another generator has the presents: [`GAVE_UP`], or [`LENT`].
pub(crate) fn gave_up() -> bool {
    GAVE_UP.load(Acquire) || LENT.load(Acquire)
}

/// Streamline has its presents back, at `now`: its frame generation is turned
/// on anew, so no cycle is needed. The cycles it was through before it lent
/// them stay counted, or a player who looks away every few seconds would keep
/// one that never generates; but it has its cooldown to show a frame first.
fn woken(state: &mut State, now: std::time::Instant) {
    (state.stuck, state.unfocused_since) = (0, None);
    state.last_retry = state.last_retry.map(|_| now);
    QUIET.store(0, Relaxed);
}

/// Streamline lent its presents to another generator while the window is
/// without the focus, where it generates nothing ([`out_of_sight`]); it has
/// them back with the focus ([`focus_back`]).
static LENT: AtomicBool = AtomicBool::new(false);

/// Before a present in window `hwnd`: Streamline takes the presents it lent
/// back once the window has the focus.
pub(crate) fn focus_back(hwnd: windows::Win32::Foundation::HWND) {
    if LENT.load(Acquire) && has_focus(hwnd) {
        LENT.store(false, Release);
        if let Some(state) = STATE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            woken(state, std::time::Instant::now());
        }
        tracing::info!("frame generation: the window has the focus again; Streamline generates DLSS's frames again");
    }
}

/// The highest multiplier Streamline takes on this card (2: 2x), while it is
/// what generates DLSS's frames; none where it is not or has not said.
pub fn most_times() -> Option<u32> {
    let most = MOST.load(Relaxed);
    (most != 0 && crate::dlssfg::left_to_streamline()).then_some(most + 1)
}

/// 3x and up can be asked for though Streamline takes less in this run: from
/// the next start leonida's own path has them ([`past_2x_is_own`]).
pub fn past_2x_next_start() -> bool {
    past_2x_is_own(2)
}

/// Reflex goes through Streamline ([`crate::reflex`]).
pub(crate) fn reflex_ready() -> bool {
    REFLEX_READY.load(Acquire)
}

/// The back buffers of a swap chain Streamline owns: 2, which engages
/// DLSS-G's flip metering on RTX 50, or `LEONIDA_SL_BUFFERS` (2..8). Adapted
/// from skuza-oss/vodka (`streamline::buffers`), GPL-3.0-or-later.
pub(crate) fn buffers() -> u32 {
    static N: OnceLock<u32> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("LEONIDA_SL_BUFFERS").ok().and_then(|v| v.trim().parse::<u32>().ok()).filter(|n| (2..=8).contains(n)).unwrap_or(2)
    })
}

/// The folder Streamline is loaded from: `LEONIDA_STREAMLINE_DIR`, else the
/// first of the usual places that holds the interposer.
pub fn dir() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("LEONIDA_STREAMLINE_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(v));
    }
    usual_dirs().into_iter().find(|d| d.join(INTERPOSER).is_file())
}

/// The usual places of Streamline's folder, in the order they are tried.
fn usual_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        candidates.push(exe_dir.join("streamline"));
        candidates.push(exe_dir.join("dlss"));
    }
    if let Some(dlss) = std::env::var_os("LEONIDA_DLSS_PATH").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(dlss));
    }
    candidates
}

/// What Streamline loads from its folder for frame generation, besides the
/// interposer: the plugins of the features [`init`] asks for.
pub(crate) const PLUGINS: [&str; 4] = ["sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll"];

/// A file of Streamline's that is not there, and the folders it was looked
/// for in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingFile {
    pub file: &'static str,
    pub searched: Vec<PathBuf>,
}

/// The folder [`dir`] gives if the interposer and every plugin of frame
/// generation are in it, else the first file missing. Nothing is loaded or
/// verified here: [`init`] does both.
pub fn find_runtime() -> Result<PathBuf, MissingFile> {
    let Some(dir) = dir().filter(|d| d.join(INTERPOSER).is_file()) else {
        let searched = match std::env::var_os("LEONIDA_STREAMLINE_DIR").filter(|v| !v.is_empty()) {
            Some(v) => vec![PathBuf::from(v)],
            None => usual_dirs(),
        };
        return Err(MissingFile { file: INTERPOSER, searched });
    };
    match PLUGINS.iter().find(|file| !dir.join(file).is_file()) {
        Some(&file) => Err(MissingFile { file, searched: vec![dir] }),
        None => Ok(dir),
    }
}

/// Loads Streamline and asks for DLSS-G, Reflex and PCL; call once, before
/// the host device is made, and only with [`backend_streamline`] (the
/// caller checks; this checks again). Fails soft: logged, and leonida's own
/// path has DLSS frame generation. Nothing in a process that does not run the
/// title (as skuza-oss/vodka's `HostUse`, GPL-3.0-or-later): the ones that
/// make pipelines would only lose the seconds it takes.
pub(crate) fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if !backend_streamline() || !choice::runs_the_title() {
            return;
        }
        match loads() {
            Load::Now => {}
            Load::OtherGenerator => {
                tracing::info!("frame generation: Streamline not loaded, another generator than DLSS is chosen");
                fell_back(Fallback::NextStart);
                return;
            }
            Load::Past2x => {
                tracing::info!(
                    "frame generation: Streamline not loaded, 3x or more is asked for on an RTX 40: leonida's own path has it"
                );
                fell_back(Fallback::NextStart);
                return;
            }
            Load::NotAsked => {
                tracing::info!(
                    "frame generation: Streamline not loaded, none is asked for at the start; turned on in the menu, DLSS goes through leonida's own path until the next start (LEONIDA_SL_PRELOAD=1 loads it anyway)"
                );
                fell_back(Fallback::NextStart);
                return;
            }
        }
        let began = std::time::Instant::now();
        match load_and_init() {
            Ok(()) => tracing::info!(ms = began.elapsed().as_millis() as u64, "Streamline: started"),
            Err(why) => {
                let code = HWS_OFF.load(Acquire).then_some(abi::RESULT_OS_DISABLED_HWS);
                fell_back(Fallback::for_refusal(code, why));
            }
        }
    });
}

fn load_and_init() -> Result<(), String> {
    let dir = dir().ok_or_else(|| {
        format!("no {INTERPOSER} found (LEONIDA_STREAMLINE_DIR, <exe>\\streamline, <exe>\\dlss)")
    })?;
    let path = std::path::absolute(dir.join(INTERPOSER)).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("no {INTERPOSER} in {}", dir.display()));
    }
    if std::env::var("LEONIDA_STREAMLINE_VERIFY").is_ok_and(|v| v.trim() == "0") {
        tracing::warn!("Streamline: the interposer's signature is not checked (LEONIDA_STREAMLINE_VERIFY=0)");
    } else {
        verify_signature(&path)?;
    }
    let loaded = load(&path)?;
    let _ = SL.set(loaded);
    let sl = SL.get().ok_or("Streamline was loaded twice")?;
    let search_dirs = plugin_search_paths(&dir, &ngx_folders());
    let wide_dirs: Vec<Vec<u16>> = search_dirs.iter().map(|p| wide(p)).collect();
    let paths: Vec<*const u16> = wide_dirs.iter().map(|w| w.as_ptr()).collect();
    let log_dir = std::env::var_os("LEONIDA_STREAMLINE_LOG").filter(|v| !v.is_empty() && v != "0").map(PathBuf::from);
    let log_wide = log_dir.as_deref().map(wide);
    let features = [abi::FEATURE_DLSS_G, abi::FEATURE_REFLEX, abi::FEATURE_PCL];
    let preferences = abi::Preferences {
        base: abi::BaseStructure::new(abi::PREFERENCES, 1),
        show_console: false,
        log_level: if log_dir.is_some() { abi::LOG_VERBOSE } else { abi::LOG_DEFAULT },
        paths_to_plugins: paths.as_ptr(),
        num_paths_to_plugins: paths.len() as u32,
        path_to_logs_and_data: log_wide.as_ref().map_or(std::ptr::null(), |w| w.as_ptr()),
        allocate_callback: std::ptr::null(),
        release_callback: std::ptr::null(),
        log_message_callback: Some(log_message),
        // No downloads (OTA): only what is in the folder runs. Manual
        // hooking without the DXGI factory proxy flag: the factory alone is
        // upgraded, by `slUpgradeInterface` ([`swap_chain_factory`]). Adapted
        // from skuza-oss/vodka (`streamline::load`), GPL-3.0-or-later.
        flags: abi::DISABLE_CL_STATE_TRACKING
            | abi::DISABLE_DEBUG_TEXT
            | abi::USE_MANUAL_HOOKING
            | abi::USE_FRAME_BASED_RESOURCE_TAGGING,
        features_to_load: features.as_ptr(),
        num_features_to_load: features.len() as u32,
        application_id: 0,
        engine: abi::ENGINE_CUSTOM,
        engine_version: ENGINE_VERSION.as_ptr(),
        project_id: PROJECT_ID.as_ptr(),
        render_api: abi::RENDER_API_D3D12,
    };
    // SAFETY: a filled preferences structure; the library copies what it keeps.
    let code = unsafe { (sl.init)(&preferences, abi::SDK_VERSION) };
    if code != 0 {
        return Err(format!("slInit failed: {} ({code})", abi::result_name(code)));
    }
    let adapter = default_adapter();
    let luid = adapter.as_ref().map(|a| a.1);
    if let Some(luid) = luid {
        let _ = CHECKED_ON.set(luid);
    }
    let supported = |feature: u32, name: &str| -> bool {
        let Some(luid) = luid else { return false };
        let info = abi::AdapterInfo {
            base: abi::BaseStructure::new(abi::ADAPTER_INFO, 1),
            device_luid: std::ptr::from_ref(&luid).cast(),
            device_luid_size: size_of_val(&luid) as u32,
            vk_physical_device: std::ptr::null_mut(),
        };
        // SAFETY: an adapter description that lives through the call.
        let code = unsafe { (sl.is_feature_supported)(feature, &info) };
        let needs = requirements(sl, feature);
        if code == abi::RESULT_OK {
            tracing::info!(requirements = needs, "Streamline: {name} is supported on this GPU");
            true
        } else {
            if code == abi::RESULT_OS_DISABLED_HWS {
                HWS_OFF.store(true, Release);
            }
            tracing::warn!(requirements = needs, "Streamline: {name} is not supported here: {} ({code})", abi::result_name(code));
            false
        }
    };
    let framegen = supported(abi::FEATURE_DLSS_G, "DLSS Frame Generation");
    let reflex = supported(abi::FEATURE_REFLEX, "Reflex");
    // (Here, not once the device is in: what fails there is when it helps.)
    log_plugins();
    focus::install();
    tracing::info!(
        library = %path.display(),
        adapter = adapter.as_ref().map_or("?", |a| a.0.as_str()),
        framegen,
        reflex,
        "Streamline loaded (manual hooking, no downloads)"
    );
    if !(framegen && reflex) {
        shut_down(sl);
        return Err("DLSS Frame Generation or Reflex is not supported on this adapter (see above)".into());
    }
    SUPPORTED.store(true, Release);
    Ok(())
}

/// Streamline started and cannot be used: shut down again, so that nothing of
/// it is left beside leonida's own path. As skuza-oss/vodka
/// (`streamline::load`), GPL-3.0-or-later.
fn shut_down(sl: &Sl) {
    // SAFETY: Streamline's own shutdown after its init; no swap chain of its is made.
    let code = unsafe { (sl.shutdown)() };
    tracing::info!(result = abi::result_name(code), "Streamline: shut down");
}

fn requirements(sl: &Sl, feature: u32) -> String {
    // SAFETY: plain data; pointers null, counts zero.
    let mut r: abi::FeatureRequirements = unsafe { std::mem::zeroed() };
    r.base = abi::BaseStructure::new(abi::FEATURE_REQUIREMENTS, 2);
    // SAFETY: a structure to fill.
    if unsafe { (sl.get_feature_requirements)(feature, &mut r) } != 0 {
        return "?".into();
    }
    format!(
        "OS {} (needs {}), driver {} (needs {}){}{}",
        r.os_version_detected,
        r.os_version_required,
        r.driver_version_detected,
        r.driver_version_required,
        if r.flags & abi::REQUIRES_HARDWARE_SCHEDULING != 0 { ", hardware GPU scheduling" } else { "" },
        if r.flags & abi::REQUIRES_VSYNC_OFF != 0 { ", v-sync off" } else { "" },
    )
}

/// The card the host device is made on first (`host::create_host_device`,
/// #852): the first hardware card of DXGI's high-performance order, else
/// DXGI's first card. On a hybrid laptop DXGI's first card is often the
/// integrated GPU, which Streamline was asked about before (#617).
fn default_adapter() -> Option<(String, windows::Win32::Foundation::LUID)> {
    // SAFETY: plain factory and adapter queries.
    unsafe {
        let mut listed = Vec::new();
        if let Ok(factory) = CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)) {
            // As in create_host_device: the order ends at the first error.
            while let Ok(adapter) = factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                listed.len() as u32,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            ) {
                listed.push(adapter.GetDesc1().ok());
            }
        }
        let desc = match first_tried(&listed) {
            // A card without a description is tried there too; it has no
            // LUID to check here.
            Some(at) => listed[at]?,
            None => CreateDXGIFactory1::<IDXGIFactory1>()
                .ok()?
                .EnumAdapters1(0)
                .ok()?
                .GetDesc1()
                .ok()?,
        };
        let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        Some((String::from_utf16_lossy(&desc.Description[..len]), desc.AdapterLuid))
    }
}

/// The version of that card's driver, as Windows counts it.
fn driver() -> Option<u64> {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    let (_, luid) = default_adapter()?;
    // SAFETY: plain factory and adapter queries.
    unsafe {
        let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
        let adapter = factory.EnumAdapterByLuid::<IDXGIAdapter1>(luid).ok()?;
        adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok().map(|v| v as u64)
    }
}

/// The place of the first card of `listed` that `create_host_device` tries:
/// not a software adapter (a card without a description is tried too).
fn first_tried(listed: &[Option<DXGI_ADAPTER_DESC1>]) -> Option<usize> {
    listed.iter().position(|desc| {
        desc.is_none_or(|desc| desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) == 0)
    })
}

/// Matches Streamline's per-present `setDynamicMFGParams failed` log line on
/// Wine/dxvk-nvapi, which lacks `NvAPI_D3D_SetReflexSync`.
fn is_wine_rsync_mfg_noise(text: &str) -> bool {
    text.contains("setDynamicMFGParams failed")
}

unsafe extern "C" fn log_message(kind: u32, message: *const c_char) {
    if message.is_null() {
        return;
    }
    // SAFETY: a NUL-terminated message for the call.
    let text = unsafe { CStr::from_ptr(message) }.to_string_lossy();
    let text = text.trim_end();
    // (Every plugin in the folder that was not asked for says so.)
    if text.contains("since it is was not requested by the host") {
        return;
    }
    if is_wine_rsync_mfg_noise(text) && crate::host::on_wine() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tracing::warn!(
                target: "streamline",
                "{text} (suppressed on subsequent presents: Wine/dxvk-nvapi lacks NvAPI_D3D_SetReflexSync)"
            );
        });
        return;
    }
    static SAID: AtomicU64 = AtomicU64::new(0);
    match kind {
        abi::LOG_ERROR | abi::LOG_WARN => {
            // A bound: Streamline repeats itself every frame when unhappy.
            let n = SAID.fetch_add(1, Relaxed);
            if n < 200 || n.is_multiple_of(1000) {
                if kind == abi::LOG_ERROR {
                    tracing::error!(target: "streamline", "{text}");
                } else {
                    tracing::warn!(target: "streamline", "{text}");
                }
            }
        }
        _ => tracing::debug!(target: "streamline", "{text}"),
    }
}

fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// Plugin and NGX feature search folders passed to `slInit`: Streamline's own
/// folder always comes first (so Streamline loads its plugins from there),
/// followed by those of [`ngx_folders`] that are distinct. Streamline's `sl.common` forwards all `paths_to_plugins` entries
/// to `NVSDK_NGX_FeatureCommonInfo::PathListInfo` on `slSetD3DDevice`, so
/// omitting the DLSS folder causes leonida's subsequent NGX DLSS Super Resolution
/// init to fail with `0xBAD00004` (`FeatureNotFound`) unless `nvngx_dlss.dll`
/// is duplicated into `<exe>\streamline` (issue #1080). A feature whose own
/// folder is left out is refused the same way (DLSS 5: `0xBAD0000B`, #3857).
fn plugin_search_paths(streamline_dir: &Path, ngx_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in std::iter::once(streamline_dir).chain(ngx_dirs.iter().map(PathBuf::as_path)) {
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !dirs.iter().any(|known| same_path(known, &dir)) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The folders leonida's own NGX init names (`dlss.rs`), in its order: the
/// DLSS model folder (`LEONIDA_DLSS_PATH` / `<exe>\dlss`), DLSS 5's
/// (`LEONIDA_DLSS_NR_DIR`), Frame Warp's. Streamline starts NGX before that
/// init, so it is given them too. Never the DLSS 5 compatibility build's
/// folder, which NGX must not search.
fn ngx_folders() -> Vec<PathBuf> {
    [crate::dlss::model_folder(), crate::dlssnr::folder(), crate::framewarp::folder()]
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .collect()
}

fn same_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        return ca == cb;
    }
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

/// The interposer is NVIDIA's, by its Authenticode signature.
fn verify_signature(path: &Path) -> Result<(), String> {
    authenticode(path).map_err(|code| {
        format!(
            "{} is not validly signed ({code:#x}; LEONIDA_STREAMLINE_VERIFY=0 skips the check)",
            path.display()
        )
    })
}

/// `path` carries a valid Authenticode signature (`WinVerifyTrust`, no
/// revocation check); else `WinVerifyTrust`'s code. Also for Intel's XeSS
/// DLLs (`crate::xefg`).
pub(crate) fn authenticode(path: &Path) -> Result<(), u32> {
    use windows_sys::Win32::Security::WinTrust::*;
    let file = wide(path);
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: file.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: filled structures that live through both calls.
    let code = unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; closes the state the first call opened.
    unsafe { WinVerifyTrust(std::ptr::null_mut(), &mut action, (&raw mut data).cast()) };
    if code == 0 { Ok(()) } else { Err(code as u32) }
}

fn load(path: &Path) -> Result<Sl, String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let file = wide(path);
    // Its own folder and System32 only, never the current folder.
    // SAFETY: a NUL-terminated full path.
    let module =
        unsafe { LoadLibraryExW(file.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module.is_null() {
        return Err(format!("{INTERPOSER} did not load ({})", std::io::Error::last_os_error()));
    }
    let library = Library(module);
    let find = |name: &CStr| {
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("{INTERPOSER} has no {}", name.to_string_lossy()))
    };
    macro_rules! get {
        ($name:literal, $t:ty) => {
            // SAFETY: the export of that name has the header's signature.
            unsafe { std::mem::transmute::<*const c_void, $t>(find($name)?) }
        };
    }
    Ok(Sl {
        init: get!(c"slInit", abi::SlInit),
        shutdown: get!(c"slShutdown", abi::SlShutdown),
        is_feature_supported: get!(c"slIsFeatureSupported", abi::SlIsFeatureSupported),
        set_tag_for_frame: get!(c"slSetTagForFrame", abi::SlSetTagForFrame),
        get_feature_requirements: get!(c"slGetFeatureRequirements", abi::SlGetFeatureRequirements),
        get_feature_version: get!(c"slGetFeatureVersion", abi::SlGetFeatureVersion),
        upgrade_interface: get!(c"slUpgradeInterface", abi::SlUpgradeInterface),
        set_constants: get!(c"slSetConstants", abi::SlSetConstants),
        get_feature_function: get!(c"slGetFeatureFunction", abi::SlGetFeatureFunction),
        get_new_frame_token: get!(c"slGetNewFrameToken", abi::SlGetNewFrameToken),
        set_d3d_device: get!(c"slSetD3DDevice", abi::SlSetD3DDevice),
        _library: library,
    })
}

fn log_version(sl: &Sl, feature: u32, name: &str) {
    let mut version = abi::FeatureVersion {
        base: abi::BaseStructure::new(abi::FEATURE_VERSION, 1),
        version_sl: abi::Version::default(),
        version_ngx: abi::Version::default(),
    };
    // SAFETY: a structure to fill.
    let code = unsafe { (sl.get_feature_version)(feature, &mut version) };
    if code == 0 {
        tracing::info!(streamline = %version.version_sl, ngx = %version.version_ngx, "Streamline: {name} loaded");
    }
}

/// Where each of Streamline's plugins was loaded from, and its version:
/// Streamline takes NVIDIA's own copies (`ProgramData\NVIDIA\NGX\models`,
/// put there by the driver's updates) over those of its folder.
fn log_plugins() {
    let ours = plugin_search_paths(&dir().unwrap_or_default(), &ngx_folders());
    for name in PLUGINS {
        let Some(path) = crate::dlssfg::loaded_from(name) else { continue };
        let version = crate::dlssfg::file_version_at(&path).map(|[a, b, c, d]| format!("{a}.{b}.{c}.{d}"));
        let own = path.parent().is_some_and(|from| ours.iter().any(|dir| same_path(dir, from)));
        tracing::info!(path = %path.display(), version = version.as_deref().unwrap_or("?"), own, "Streamline: {name}");
    }
}

/// Why Streamline stays out: the host device was made on another card than
/// its support was checked on (that card could not make the device the
/// layer needs, and `create_host_device` went on to the next one).
fn another_card(
    checked: Option<windows::Win32::Foundation::LUID>,
    made: windows::Win32::Foundation::LUID,
) -> Option<String> {
    let checked = checked?;
    (checked != made)
        .then(|| "the device was made on a different card from the one checked".to_owned())
}

#[cfg(test)]
mod card_tests {
    use super::{another_card, first_tried};
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Dxgi::{DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE};

    fn luid(low: u32) -> LUID {
        LUID {
            LowPart: low,
            HighPart: 0,
        }
    }

    fn card(low: u32, software: bool) -> DXGI_ADAPTER_DESC1 {
        DXGI_ADAPTER_DESC1 {
            AdapterLuid: luid(low),
            Flags: if software {
                DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32
            } else {
                0
            },
            ..Default::default()
        }
    }

    /// #617: checked on the integrated GPU, device made on the dedicated one.
    #[test]
    fn streamline_stays_out_when_the_device_is_on_another_card() {
        assert_eq!(another_card(Some(luid(1)), luid(1)), None);
        assert_eq!(another_card(None, luid(1)), None);
        assert!(
            another_card(Some(luid(2)), luid(1)).is_some_and(|why| why.contains("different card"))
        );
    }

    #[test]
    fn the_first_hardware_card_of_the_order_is_checked() {
        let order = [
            Some(card(9, true)),
            Some(card(1, false)),
            Some(card(2, false)),
        ];
        assert_eq!(first_tried(&order), Some(1));
        // A card without a description is tried, as create_host_device does.
        assert_eq!(first_tried(&[Some(card(9, true)), None]), Some(1));
        assert_eq!(first_tried(&[Some(card(9, true))]), None);
        assert_eq!(first_tried(&[]), None);
    }
}

/// The host device is made: it is handed to Streamline (`slSetD3DDevice`)
/// and frame generation's functions are looked up. The device and its
/// queues stay the system's (the host makes them as ever); only the DXGI
/// factory is upgraded, for the swap chain ([`swap_chain_factory`]).
/// Adapted from skuza-oss/vodka (`streamline::load`), GPL-3.0-or-later.
pub(crate) fn device_made(device: &ID3D12Device) {
    if !SUPPORTED.load(Acquire) {
        return;
    }
    // SAFETY: a plain query of the device.
    let made = unsafe { device.GetAdapterLuid() };
    if let Some(why) = another_card(CHECKED_ON.get().copied(), made) {
        SUPPORTED.store(false, Release);
        if let Some(sl) = SL.get() {
            shut_down(sl);
        }
        fell_back(Fallback::Failed(why));
        return;
    }
    let Some(sl) = SL.get() else { return };
    // Streamline reads the most frames the card generates inside the next
    // call and refuses more ever after: raised before it (RTX 40, with the
    // built-in MFG Unlocker on).
    if choice::raises_most() {
        let folders: Vec<PathBuf> = dir().into_iter().chain(crate::dlss::model_folder().map(PathBuf::from)).collect();
        crate::mfg::raise_streamline_most(&folders);
    }
    // SAFETY: the native device.
    let code = unsafe { (sl.set_d3d_device)(device.as_raw()) };
    if code != 0 {
        shut_down(sl);
        fell_back(Fallback::Failed(format!("slSetD3DDevice: {} ({code})", abi::result_name(code))));
        return;
    }
    let function = |feature: u32, name: &CStr| -> Option<*mut c_void> {
        let mut f = std::ptr::null_mut();
        // SAFETY: a NUL-terminated name and an out pointer.
        let code = unsafe { (sl.get_feature_function)(feature, name.as_ptr(), &mut f) };
        if code != 0 || f.is_null() {
            tracing::warn!("Streamline: no {} ({}, {code})", name.to_string_lossy(), abi::result_name(code));
            return None;
        }
        Some(f)
    };
    macro_rules! f {
        ($feature:expr, $name:literal, $t:ty) => {
            // SAFETY: the function of that name has the header's signature.
            function($feature, $name).map(|f| unsafe { std::mem::transmute::<*mut c_void, $t>(f) })
        };
    }
    let functions = Functions {
        dlssg_set_options: f!(abi::FEATURE_DLSS_G, c"slDLSSGSetOptions", abi::SlDlssgSetOptions),
        dlssg_get_state: f!(abi::FEATURE_DLSS_G, c"slDLSSGGetState", abi::SlDlssgGetState),
        reflex_set_options: f!(abi::FEATURE_REFLEX, c"slReflexSetOptions", abi::SlReflexSetOptions),
        reflex_sleep: f!(abi::FEATURE_REFLEX, c"slReflexSleep", abi::SlReflexSleep),
        pcl_set_marker: f!(abi::FEATURE_PCL, c"slPCLSetMarker", abi::SlPclSetMarker),
    };
    log_version(sl, abi::FEATURE_DLSS_G, "DLSS Frame Generation");
    log_version(sl, abi::FEATURE_REFLEX, "Reflex");
    let reflex = functions.reflex_set_options.is_some() && functions.reflex_sleep.is_some() && functions.pcl_set_marker.is_some();
    let have = reflex && functions.dlssg_set_options.is_some() && functions.dlssg_get_state.is_some();
    if !have {
        // (Reflex too stays the driver's own.)
        shut_down(sl);
        fell_back(Fallback::Failed("the device hand-over did not complete, see above".to_owned()));
        return;
    }
    let _ = FUNCTIONS.set(functions);
    REFLEX_READY.store(true, Release);
    FG_READY.store(true, Release);
}

/// Streamline's proxy of `factory`, through which the swap chain is made
/// on the host's own direct queue; `None` where frame generation through it
/// is not ready or the factory was not upgraded. Adapted from
/// skuza-oss/vodka (`streamline::upgrade_factory`), GPL-3.0-or-later.
pub(crate) fn swap_chain_factory(factory: &IDXGIFactory2) -> Option<IDXGIFactory2> {
    if !FG_READY.load(Acquire) {
        return None;
    }
    let sl = SL.get()?;
    // The proxy takes over this reference.
    let mut raw = factory.clone().into_raw();
    // SAFETY: a DXGI factory's pointer with a reference of its own.
    let code = unsafe { (sl.upgrade_interface)(&mut raw) };
    // SAFETY: on success the proxy, else the factory, each with that reference.
    let upgraded = unsafe { IDXGIFactory2::from_raw(raw) };
    if code != 0 || upgraded.as_raw() == factory.as_raw() {
        FG_READY.store(false, Release);
        fell_back(Fallback::Failed(format!("the DXGI factory was not upgraded: {} ({code})", abi::result_name(code))));
        return None;
    }
    Some(upgraded)
}

pub(crate) fn swap_chain_made(proxied: bool, error: Option<&windows::core::Error>) {
    SWAP_CHAIN_PROXIED.store(proxied, Release);
    if proxied {
        tracing::info!(buffers = buffers(), "Streamline: our swap chain is Streamline's proxy; DLSS Frame Generation runs on its presents");
        warn_of_rtss();
        read_most();
    } else {
        FG_READY.store(false, Release);
        let error = error.map(|e| e.to_string()).unwrap_or_default();
        fell_back(Fallback::Failed(format!("the swap chain could not be made through its proxy: {error}")));
    }
}

/// RivaTuner Statistics Server's overlay hooks the presents DLSS-G makes, and
/// can end the game there, with a fault that names NVIDIA's driver or
/// Streamline and not the overlay: said once, where its module is in this
/// process as the swap chain is made or frame generation is first on. Adapted
/// from a GPL-3.0-or-later port (docs/credits.md).
fn warn_of_rtss() {
    if !rtss_loaded(|name| {
        // SAFETY: a module looked up by its name, null-terminated.
        unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(name) }.is_ok()
    }) {
        return;
    }
    once!(
        warn,
        "Streamline: RivaTuner Statistics Server (RTSSHooks64.dll) is in the game with DLSS Frame Generation; if the game crashes, close RTSS, or set its Application detection level to None for leonida.exe, and start again (MSI Afterburner can stay, without its overlay)"
    );
}

/// Whether the overlay's module is `there`.
fn rtss_loaded(there: impl Fn(windows::core::PCWSTR) -> bool) -> bool {
    there(windows::core::w!("RTSSHooks64.dll"))
}

/// Asks DLSS-G, before any frame is generated, for the most it generates, for
/// the menu ([`most_times`]). As skuza-oss/vodka (`dlssfg::available`),
/// GPL-3.0-or-later.
fn read_most() {
    let Some(get_state) = FUNCTIONS.get().and_then(|f| f.dlssg_get_state) else { return };
    let mut state = abi::DlssgState::default();
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    // SAFETY: a structure to fill, no options.
    let code = unsafe { get_state(&viewport, &mut state, std::ptr::null()) };
    let native = native_reported(code, state.num_frames_to_generate_max, 0);
    if native != 0 {
        NATIVE_MOST.store(native, Relaxed);
        let most = most_taken(native);
        MOST.store(most, Relaxed);
        tracing::info!(reported = state.num_frames_to_generate_max, most, "Streamline: most frames generated to each on this card");
    }
}

/// The most the card generates natively after an answer of `slDLSSGGetState`:
/// its `max` where it answered (a warning of full memory is an answer) and
/// said one, else what was known `before`.
fn native_reported(code: i32, max: u32, before: u32) -> u32 {
    let answered = code == abi::RESULT_OK || code == abi::RESULT_WARN_OUT_OF_VRAM;
    if answered && max != 0 { max.min(5) } else { before }
}

/// The most frames generated to each that are asked of Streamline, where it
/// reports `native`: no more than that, since it refuses them ("greater than
/// DLSS-G supported numFramesToGenerateMax", an RTX 4070 with the built-in
/// unlocker, 2026-12-15), unless an external MFG Unlocker answers for it.
fn most_taken(native: u32) -> u32 {
    most_taken_with(native, crate::mfg::effective_max_generated(native), crate::mfg::external_loaded())
}

fn most_taken_with(native: u32, effective: u32, external: bool) -> u32 {
    if external { effective.clamp(1, 5) } else { effective.min(native).clamp(1, 5) }
}

fn frame_token(sl: &Sl, index: u32) -> Option<*mut abi::FrameToken> {
    let mut token = std::ptr::null_mut();
    // SAFETY: an out pointer and an index.
    let code = unsafe { (sl.get_new_frame_token)(&mut token, &index) };
    (code == 0 && !token.is_null()).then_some(token)
}

/// Frame numbers given to Streamline are 32-bit and never 0.
fn index(frame: u64) -> u32 {
    (frame as u32).max(1)
}

// Reflex through Streamline, for `crate::reflex` (same frame numbers, same
// marker kinds: SL's PCL markers are NVAPI's).

/// `LEONIDA_SL_MARKERS_OPTIMIZE=0`: Reflex through Streamline does not use
/// the markers to optimise (as before 2.0.6), for measuring what it costs.
pub(crate) fn markers_optimize() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !std::env::var("LEONIDA_SL_MARKERS_OPTIMIZE").is_ok_and(|v| v.trim() == "0");
        tracing::info!(on, "Streamline: Reflex uses its markers to optimise (LEONIDA_SL_MARKERS_OPTIMIZE)");
        on
    })
}

/// `slReflexSetOptions`: 0 off, 1 low latency, 2 with boost. The SL result.
/// The markers are used to optimise (DLSS-G paces with them). Adapted from
/// skuza-oss/vodka (`streamline::reflex_mode`), GPL-3.0-or-later.
pub(crate) fn reflex_set(mode: u32) -> i32 {
    REFLEX_MODE.store(mode, Relaxed);
    reflex_options(mode, CAP_US.load(Relaxed))
}

/// The Reflex mode last given ([`reflex_set`]); `u32::MAX` before.
static REFLEX_MODE: AtomicU32 = AtomicU32::new(u32::MAX);
/// Reflex's frame limit of the shown-frame cap ([`crate::fgcap`]), in
/// microseconds; 0 none.
static CAP_US: AtomicU32 = AtomicU32::new(0);

/// Reflex's frame limit for the shown-frame cap, in microseconds; 0 none.
pub(crate) fn frame_limit_us() -> u32 {
    CAP_US.load(Relaxed)
}

/// The shown-frame cap (`LEONIDA_FG_FRAME_CAP`) given to Reflex: its frame
/// limit, again where it changes (the screen's refresh with `auto`, or a
/// multiplier too high for the cap, [`crate::fgcap::interval_us`]). Off (the
/// default), nothing is done.
fn keep_cap(hwnd: windows::Win32::Foundation::HWND, multiplier: u32) {
    let request = crate::fgcap::request();
    if request == crate::fgcap::Request::Off {
        return;
    }
    let refresh = if request == crate::fgcap::Request::Auto { crate::fgcap::refresh_of(hwnd) } else { None };
    let us = crate::fgcap::interval_us(request, refresh, multiplier);
    if CAP_US.swap(us, Relaxed) == us {
        return;
    }
    let mode = REFLEX_MODE.load(Relaxed);
    let code = if mode == u32::MAX { -1 } else { reflex_options(mode, us) };
    crate::reflex::given_by_streamline();
    tracing::info!(
        multiplier,
        refresh_hz = refresh.map(|r| r / 1000),
        frame_limit_us = us,
        shown_fps = if us == 0 { 0.0 } else { 1e6 / f64::from(us) },
        own_fps = if us == 0 { 0.0 } else { 1e6 / f64::from(us) / f64::from(multiplier.max(1)) },
        result = abi::result_name(code),
        "Streamline: Reflex frame limit for the shown-frame cap (LEONIDA_FG_FRAME_CAP)"
    );
}

fn reflex_options(mode: u32, frame_limit_us: u32) -> i32 {
    let Some(set) = FUNCTIONS.get().and_then(|f| f.reflex_set_options) else { return -1 };
    let options = abi::ReflexOptions {
        base: abi::BaseStructure::new(abi::REFLEX_OPTIONS, 1),
        mode,
        frame_limit_us,
        use_markers_to_optimize: markers_optimize(),
        virtual_key: 0,
        id_thread: 0,
    };
    // SAFETY: filled options.
    unsafe { set(&options) }
}

/// `slReflexSleep` for frame `frame`.
pub(crate) fn reflex_sleep(frame: u64) -> i32 {
    let (Some(sl), Some(sleep)) = (SL.get(), FUNCTIONS.get().and_then(|f| f.reflex_sleep)) else { return -1 };
    let Some(token) = frame_token(sl, index(frame)) else { return -1 };
    // SAFETY: a live frame token.
    unsafe { sleep(token) }
}

/// `slPCLSetMarker` of `kind` (NVAPI's numbering) for frame `frame`.
pub(crate) fn pcl_marker(frame: u64, kind: u32) -> i32 {
    let (Some(sl), Some(marker)) = (SL.get(), FUNCTIONS.get().and_then(|f| f.pcl_set_marker)) else { return -1 };
    let Some(token) = frame_token(sl, index(frame)) else { return -1 };
    // SAFETY: a live frame token.
    unsafe { marker(kind, token) }
}

// Frame generation at the present.

/// The last usable present's sizes, for a frame looked at `now`: none after a
/// gap longer than [`history_gap`] since the last one, so that DLSS-G starts
/// its history anew instead of blending with a stale frame.
fn take_previous(state: &mut State, now: std::time::Instant) -> Option<[[u32; 2]; 3]> {
    let last = state.last_present.replace(now);
    let previous = state.previous_sizes.take();
    previous.filter(|_| !history_gap_passed(last, now, history_gap()))
}

/// Whether more than `gap` (none: never) separates the `last` present from `now`.
pub(crate) fn history_gap_passed(
    last: Option<std::time::Instant>,
    now: std::time::Instant,
    gap: Option<std::time::Duration>,
) -> bool {
    match (last, gap) {
        (Some(last), Some(gap)) => now.saturating_duration_since(last) > gap,
        _ => false,
    }
}

/// `LEONIDA_FG_HISTORY_GAP_MS`, read once: the longest time between two
/// presents over which frame generation keeps its history (100 ms unset;
/// `0` or `off`: kept whatever the time).
pub(crate) fn history_gap() -> Option<std::time::Duration> {
    static GAP: OnceLock<Option<std::time::Duration>> = OnceLock::new();
    *GAP.get_or_init(|| parse_history_gap(std::env::var("LEONIDA_FG_HISTORY_GAP_MS").ok().as_deref()))
}

fn parse_history_gap(value: Option<&str>) -> Option<std::time::Duration> {
    const DEFAULT: std::time::Duration = std::time::Duration::from_millis(100);
    let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Some(DEFAULT) };
    if value.eq_ignore_ascii_case("off") {
        return None;
    }
    match value.parse::<u64>() {
        Ok(0) => None,
        Ok(ms) => Some(std::time::Duration::from_millis(ms)),
        Err(_) => Some(DEFAULT),
    }
}

#[derive(Default)]
struct State {
    /// Frame generation on, and the frames generated to each it was asked.
    on: bool,
    generated: u32,
    /// The most the card generates natively, as DLSS-G reported (0 not asked yet).
    native_most: u32,
    /// The most the card generates, within DLSS-G and MFG unlocker limits (0 not asked yet).
    most: u32,
    /// True after `slDLSSGSetOptions` stepped down from a rejected higher count.
    stepped_down: bool,
    /// The input copies tagged last: kept until a later present.
    kept: Vec<Box<dyn std::any::Any + Send>>,
    /// Render, motion-vector and output sizes of the last usable present.
    previous_sizes: Option<[[u32; 2]; 3]>,
    /// When the last frame was looked at for tags ([`take_previous`]).
    last_present: Option<std::time::Instant>,
    /// The picture rectangle was last sent as a barred one (see [`send_picture`]).
    barred: bool,
    /// Frame Warp's distortion field was tagged once: a cleared frame clears it too.
    field_tagged: bool,
    /// What [`tag_on_list`] did for the coming present: its Reflex frame,
    /// whether the frame was tagged and its sizes. Taken by [`before_present`].
    prepared: Option<(u64, bool, Option<[[u32; 2]; 3]>)>,
    /// Consecutive presents on with one frame shown ([`watch_stuck`]).
    stuck: u32,
    /// Off and on cycles since a generated frame was last shown.
    tries: u32,
    /// When the last cycle was asked.
    last_retry: Option<std::time::Instant>,
    /// The window did not have the focus at the last present.
    unfocused: bool,
    /// The last frame [`tag_frame`] looked at had the upscaler's inputs.
    had_inputs: bool,
    /// Presents with inputs at which frame generation, asked for, was not on,
    /// since it last was ([`never_on`]).
    off_presents: u32,
    /// The first of the presents in a row made without the focus, with frame
    /// generation on and one frame shown ([`out_of_sight`]).
    unfocused_since: Option<std::time::Instant>,
    /// A generated frame was shown in this run.
    generated_once: bool,
    /// DLSS-G is off with its resources freed: another generator has the
    /// presents ([`stand_aside`]).
    aside: bool,
    /// An off-and-on cycle is due ([`watch_stuck`]): the next present is
    /// made with DLSS-G off, the one after with it on again.
    rearm_pending: bool,
    /// Presents in a row without tags while frame generation was asked for
    /// ([`grace_hold`]).
    untagged_streak: u32,
    /// DLSS-G was on since its resources were last freed: it may hold them
    /// while it is off ([`let_go`]).
    holds: bool,
    /// Presents in a row it was off and not asked for while it holds them,
    /// and the last submission sent at the first of them ([`let_go`]).
    rests: u32,
    behind: u64,
    /// The typed formats of the last tagged frame, with `LEONIDA_FG_FORMATS`
    /// ([`typed_formats`], `crate::dlssfg::gives_formats`), and those of the
    /// options DLSS-G was last given.
    formats: Option<Formats>,
    formats_given: Option<Formats>,
    /// What sets the player's car apart in the tagged depth and motion
    /// vectors, where it is asked for ([`car_apart`]).
    car: crate::fgcar::ForDlss,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static FG_PER: AtomicU32 = AtomicU32::new(1);
static FG_STATUS: AtomicU32 = AtomicU32::new(0);
static TAGGED: AtomicU64 = AtomicU64::new(0);
static UNTAGGED: AtomicU64 = AtomicU64::new(0);
static SHOWN: AtomicU64 = AtomicU64::new(0);
static PRESENTS: AtomicU64 = AtomicU64::new(0);
/// Since the last report line: presents with frame generation wanted and no
/// Reflex frame number or token, with no frame inputs, Streamline calls that
/// refused (constants, tags), `slDLSSGSetOptions` calls that turned it on and
/// off, and off-and-on cycles of [`watch_stuck`].
static NO_FRAME: AtomicU64 = AtomicU64::new(0);
static NO_INPUTS: AtomicU64 = AtomicU64::new(0);
static REFUSED_CALLS: AtomicU64 = AtomicU64::new(0);
static SWITCHED_ON: AtomicU64 = AtomicU64::new(0);
static SWITCHED_OFF: AtomicU64 = AtomicU64::new(0);
static REARMS: AtomicU64 = AtomicU64::new(0);
/// Presents without tags at which DLSS-G was kept on ([`grace_hold`]).
static GRACE_HELD: AtomicU64 = AtomicU64::new(0);
/// Presents at which DLSS-G was on (frames shown counted by [`after_present`]).
static ON_PRESENTS: AtomicU64 = AtomicU64::new(0);
/// Since the last report line: the time spent in Streamline's Present (the
/// graphics queue's lock held), in all and the longest, in microseconds.
static PRESENT_US: AtomicU64 = AtomicU64::new(0);
static PRESENT_MOST_US: AtomicU64 = AtomicU64::new(0);

/// One Present on Streamline's swap chain took `took` (`crate::host`).
pub(crate) fn present_took(took: std::time::Duration) {
    let us = took.as_micros() as u64;
    PRESENT_US.fetch_add(us, Relaxed);
    PRESENT_MOST_US.fetch_max(us, Relaxed);
}

/// Where the picture is in a back buffer of `size`: the part `bars` (the
/// window's aspect viewport) covers, or all of it where there are no bars.
fn picture_in(bars: Option<D3D12_VIEWPORT>, size: [u32; 2]) -> abi::Extent {
    bars.map_or(abi::Extent::sized(size), |v| picture_extent(&v))
}

/// Whether the back buffer's picture rectangle goes to Streamline this
/// present, and the state to keep: `barred` is whether the last present sent
/// a barred rectangle, `now_barred` whether the picture has bars now. Only a
/// change is sent: bars present (every present while they are, as the
/// rectangle can move), and once when they go away, to put the state back.
/// Without bars, and none to undo, nothing is sent, so a player's
/// Streamline that refuses the rectangle still generates frames in 16:9.
fn send_picture(barred: bool, now_barred: bool) -> (bool, bool) {
    (now_barred || barred, now_barred)
}

/// The back buffer's pixels a viewport covers (the pixels whose centres
/// are inside it), as Streamline's extent.
fn picture_extent(v: &D3D12_VIEWPORT) -> abi::Extent {
    let edge = |x: f32| (x - 0.5).ceil().max(0.0) as u32;
    let (left, top) = (edge(v.TopLeftX), edge(v.TopLeftY));
    abi::Extent {
        top,
        left,
        width: edge(v.TopLeftX + v.Width).saturating_sub(left),
        height: edge(v.TopLeftY + v.Height).saturating_sub(top),
    }
}

/// Consecutive presents, frame generation on, at which DLSS-G reported no
/// generated frame shown ([`quiet_step`]).
static QUIET: AtomicU32 = AtomicU32::new(0);

/// After this many presents in a row with frame generation on and nothing
/// generated (about ten seconds of play), the generator is taken as not
/// started: DLSS-G shows generated frames from its first presents.
const QUIET_PRESENTS: u32 = 600;

/// The quiet count after one more present at which `shown` frames were
/// shown for the title's one, and whether this present is the one where it
/// is reported (once on reaching [`QUIET_PRESENTS`], again only after a
/// generated frame has been shown in between).
fn quiet_step(quiet: u32, shown: u32) -> (u32, bool) {
    if shown > 1 {
        return (0, false);
    }
    let quiet = quiet.saturating_add(1);
    (quiet, quiet == QUIET_PRESENTS)
}

/// Frame generation is on through Streamline yet nothing was generated for
/// [`QUIET_PRESENTS`] presents: whatever answers for DLSS-G took the options
/// and generates nothing. MFG Unlocker does that on RTX 20/30 when its own
/// start fails ("DLSS frame generation could not start on this GPU").
/// Never said with OptiScaler next to `leonida.exe`: its frames are not in
/// DLSS-G's count.
fn refused(quiet: u32, optiscaler: bool) -> bool {
    quiet >= QUIET_PRESENTS && !optiscaler
}

/// What to do about [`refused`], for the log and the menu's status.
/// What to do where DLSS-G generates nothing ([`refused`]): the unlocker's
/// cards have their own way out.
fn refused_advice() -> &'static str {
    if crate::mfg::arch() == crate::mfg::Arch::AmpereTuring || crate::mfg::external_loaded() {
        REFUSED_ADVICE
    } else {
        "another generator takes over where one can; the FSR frame generator can be picked too: docs/frame-generation.md"
    }
}

const REFUSED_ADVICE: &str = "with MFG Unlocker on an RTX 20/30 card add OptiScaler (FGInput=dlssg, FGOutput=xefg), or pick the FSR frame generator and remove the unlocker: docs/frame-generation.md";

/// Whether the frame's inputs are tagged valid only now, on the present's
/// own list, which Streamline copies them on (the default), or valid until the
/// present with no list (`LEONIDA_SL_TAGS=present`, as before). The input
/// copies are one pair the title's next upscaler dispatch writes again, while
/// DLSS-G reads what was tagged later, on its own thread: a copy taken at the
/// tag is the frame's own. Adapted from skuza-oss/vodka (`streamline::tag`),
/// GPL-3.0-or-later.
pub(crate) fn tags_now() -> bool {
    static NOW: OnceLock<bool> = OnceLock::new();
    *NOW.get_or_init(|| {
        let value = std::env::var("LEONIDA_SL_TAGS").unwrap_or_default();
        let now = !value.trim().eq_ignore_ascii_case("present");
        tracing::info!(
            lifecycle = if now { "valid now, copied on the present's list" } else { "valid until the present" },
            "Streamline: how the frame's depth and motion vectors are tagged (LEONIDA_SL_TAGS)"
        );
        now
    })
}

/// `texture` in host state `state`, described as manual hooking asks: with
/// it Streamline tracks no resource, so the host gives the size, format,
/// levels and flags. Adapted from skuza-oss/vodka (`streamline::tag`),
/// GPL-3.0-or-later.
fn described(texture: &ID3D12Resource, state: u32) -> abi::Resource {
    let mut resource = abi::Resource::texture(texture.as_raw(), state);
    // SAFETY: a live texture of ours.
    let desc = unsafe { texture.GetDesc() };
    resource.width = desc.Width as u32;
    resource.height = desc.Height;
    resource.native_format = desc.Format.0 as u32;
    resource.mip_levels = u32::from(desc.MipLevels);
    resource.array_layers = u32::from(desc.DepthOrArraySize);
    resource.flags = desc.Flags.0 as u32;
    resource
}

/// On the present's own list, closed and run before the present of frame
/// `frame` (its Reflex number) of a picture of `size`: the frame's constants,
/// and its depth and motion vectors tagged valid now, so Streamline copies
/// them on `list` ([`tags_now`]). [`before_present`] then switches frame
/// generation. `hudless`: the picture before the title's interface planes,
/// at the back buffer's size, in its state (Streamline copies it too).
/// `field`: Frame Warp's bidirectional distortion field, in its state, and
/// its size (`crate::framewarp::field`). `plain`: a frame read back at once
/// (a saved one), presented with frame generation off. Call only on a swap
/// chain that is Streamline's ([`live`]). Whether the frame was tagged.
pub(crate) fn tag_on_list(
    list: &ID3D12GraphicsCommandList,
    frame: u64,
    size: [u32; 2],
    hudless: Option<(&ID3D12Resource, u32)>,
    field: Option<(&ID3D12Resource, u32, [u32; 2])>,
    plain: bool,
) -> FieldTag {
    if !live() || !tags_now() {
        return FieldTag::NotSent;
    }
    let Some(sl) = SL.get() else { return FieldTag::NotSent };
    let wanted = crate::dlssfg::streamline_count();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(State::default);
    if idle(wanted, state) {
        return FieldTag::NotSent;
    }
    let mut answer = FieldTag::NotSent;
    let (tagged, sizes) = tag_frame(sl, state, Some(list), frame, size, wanted, hudless, field, plain, &mut answer);
    state.prepared = Some((frame, tagged, sizes));
    answer
}

/// What became of Frame Warp's field in [`tag_on_list`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldTag {
    /// Not given to Streamline this frame (no field, no frame, no inputs,
    /// constants refused): the warp just skips the field.
    NotSent,
    Tagged,
    /// `slSetTagForFrame` refused the tags with the field among them.
    Refused,
}

/// Whether the present's list should copy the HUD-less picture
/// ([`hudless_target`]): Streamline generates, its tags go on that list and
/// frame generation is asked for.
/// Only for a present that will be tagged with DLSS-G on: a Reflex frame
/// `frame`, the frame's inputs waiting, no off-and-on cycle due at it, and
/// the colour without the interface not switched off (`LEONIDA_FG_HUDLESS=0`).
pub(crate) fn wants_hudless(frame: u64) -> bool {
    live()
        && tags_now()
        && frame != 0
        && crate::dlssfg::streamline_count() != 0
        && !crate::hudless::switched_off()
        && crate::dlssfg::inputs_waiting()
        && !STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.rearm_pending)
}

/// The HUD-less picture of ours ([`hudless_target`]): the texture, its size
/// and format.
static HUDLESS: Mutex<Option<(ID3D12Resource, [u32; 2], i32)>> = Mutex::new(None);

/// Frame generation is no longer asked for, or the swap chain is made
/// again: the HUD-less picture goes (retired: lists in flight may read it).
fn release_hudless() {
    if let Some((old, _, _)) = HUDLESS.lock().unwrap_or_else(|e| e.into_inner()).take() {
        crate::host::retire(Box::new(old));
    }
}

/// The HUD-less picture for Streamline, at the back buffer's `size` and
/// `format`: a texture of ours, in `D3D12_RESOURCE_STATE_COPY_DEST` between
/// uses, made again when either changes (the one before retired). The host
/// copies its back buffer into it once the title's picture is there and
/// before the interface planes go over it. Adapted from skuza-oss/vodka
/// (`dlssfg::sl_stretched`, the HUD-less colour), GPL-3.0-or-later.
pub(crate) fn hudless_target(device: &ID3D12Device, size: [u32; 2], format: DXGI_FORMAT) -> Option<ID3D12Resource> {
    let mut made = HUDLESS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, s, f)) = made.as_ref()
        && *s == size
        && *f == format.0
    {
        return Some(t.clone());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(size[0]),
        Height: size[1],
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: plain creation of a texture.
    let result = unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut texture)
    };
    let Some(texture) = result.ok().and(texture) else {
        once!(warn, width = size[0], height = size[1], "Streamline: no HUD-less picture of ours (no texture); frames are tagged without it");
        return None;
    };
    crate::hostmem::committed(crate::hostmem::Pool::FrameGen, &heap, &texture);
    tracing::info!(width = size[0], height = size[1], format = format.0, "Streamline: a HUD-less picture of ours made; it is tagged with each frame");
    if let Some((old, _, _)) = made.replace((texture.clone(), size, format.0)) {
        // Lists in flight may still read the one made before.
        crate::host::retire(Box::new(old));
    }
    Some(texture)
}

/// The frame's constants and tags (on `list`, valid now, or with no list
/// valid until the present), and the input copies kept; whether it was
/// tagged, and its render, vector and output sizes.
#[allow(clippy::too_many_arguments)]
fn tag_frame(
    sl: &Sl,
    state: &mut State,
    list: Option<&ID3D12GraphicsCommandList>,
    frame: u64,
    size: [u32; 2],
    wanted: u32,
    hudless: Option<(&ID3D12Resource, u32)>,
    field: Option<(&ID3D12Resource, u32, [u32; 2])>,
    plain: bool,
    field_tag: &mut FieldTag,
) -> (bool, Option<[[u32; 2]; 3]>) {
    // (The inputs are taken whatever: each frame's are its own.)
    let mut inputs = crate::dlssfg::for_streamline(wanted != 0 && !plain);
    state.had_inputs = inputs.is_some();
    let previous_sizes = take_previous(state, std::time::Instant::now());
    if frame == 0 {
        // Nothing is tagged below: they go as the others do.
        keep_inputs(state, inputs.take());
    }
    if plain {
        // As skuza-oss/vodka (`dlssfg::streamline_frame`): a frame read back
        // at once is presented with frame generation off.
        if wanted != 0 {
            NO_INPUTS.fetch_add(1, Relaxed);
        }
        return (false, None);
    }
    if frame == 0 {
        // Reflex is not active: no frame number, no markers, no generation.
        if wanted != 0 {
            NO_FRAME.fetch_add(1, Relaxed);
            once!(warn, "Streamline: a present without a Reflex frame number (Reflex refused?): frame generation needs Reflex");
        }
        return (false, None);
    }
    let Some(token) = frame_token(sl, index(frame)) else {
        NO_FRAME.fetch_add(1, Relaxed);
        once!(warn, frame, "Streamline: no frame token");
        return (false, None);
    };
    if wanted != 0 && inputs.is_none() {
        NO_INPUTS.fetch_add(1, Relaxed);
    }
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    let sizes = inputs.as_ref().map(|f| [f.render, f.vectors_size, size]);
    let car = car_apart(state, list, inputs.as_mut(), hudless, size, previous_sizes != sizes);
    let lifecycle = if list.is_some() { abi::ONLY_VALID_NOW } else { abi::VALID_UNTIL_PRESENT };
    let tagged = inputs.as_ref().is_some_and(|f| {
        let constants = f.constants(previous_sizes != sizes);
        // SAFETY: constants for this frame and viewport.
        let code = unsafe { (sl.set_constants)(&constants, token, &viewport) };
        if code != 0 {
            REFUSED_CALLS.fetch_add(1, Relaxed);
            once!(warn, "Streamline: slSetConstants: {} ({code})", abi::result_name(code));
            return false;
        }
        let [depth, vectors] = car.as_ref().map_or([&f.depth, &f.vectors], |[d, v]| [d, v]);
        let mut depth = described(depth, INPUT_STATE);
        let mut vectors = described(vectors, INPUT_STATE);
        // Where the picture is in the back buffer: all of it, or the middle
        // with bars where the window's aspect differs (`planes::aspect_viewport`).
        // Untold, DLSS-G lays the depth and vectors over the whole buffer, the
        // bars included, so they miss the picture and every edge that moves
        // gets a halo in the generated frames (a 2560x1440 swap chain on a
        // 3440x1440 monitor: each vector 1.34x too wide).
        let picture = picture_in(crate::planes::aspect_viewport(size), size);
        let (send, barred) = send_picture(state.barred, picture != abi::Extent::sized(size));
        state.barred = barred;
        let mut hudless = hudless.filter(|_| list.is_some()).map(|(texture, state)| described(texture, state));
        let mut tags = vec![
            abi::ResourceTag::new(&mut depth, abi::BUFFER_DEPTH, lifecycle, abi::Extent::sized(f.render)),
            abi::ResourceTag::new(&mut vectors, abi::BUFFER_MOTION_VECTORS, lifecycle, abi::Extent::sized(f.vectors_size)),
        ];
        // The picture before the interface, at the back buffer's size (on
        // `list`, valid now: copied there). Adapted from skuza-oss/vodka
        // (`streamline::tag`, its HUD-less tag), GPL-3.0-or-later.
        if let Some(hudless) = hudless.as_mut() {
            // Its rectangle is the back buffer's: over the whole buffer DLSS-G
            // read the bars as picture, and a row of dashes ran along them in
            // the generated frames while the camera turned (a 16:10 screen).
            tags.push(abi::ResourceTag::new(hudless, abi::BUFFER_HUDLESS_COLOR, abi::ONLY_VALID_NOW, picture));
        }
        // Frame Warp's distortion field (on `list`, valid now). Adapted from
        // skuza-oss/vodka (`streamline::tag`), GPL-3.0-or-later.
        let mut field = field.filter(|_| list.is_some()).map(|(texture, state, size)| (described(texture, state), size));
        if let Some((field, field_size)) = field.as_mut() {
            tags.push(abi::ResourceTag::new(
                field,
                abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD,
                abi::ONLY_VALID_NOW,
                abi::Extent::sized(*field_size),
            ));
        }
        if send {
            // (No resource: valid until the present whatever the others are.)
            tags.push(abi::ResourceTag::new(std::ptr::null_mut(), abi::BUFFER_BACKBUFFER, abi::VALID_UNTIL_PRESENT, picture));
        }
        let raw_list = list.map_or(std::ptr::null_mut(), |l| l.as_raw());
        // SAFETY: tags of live textures of ours in their state of rest (on
        // `list` too, where nothing moves them); the lists that wrote them
        // were submitted before this one, or before this present.
        let code = unsafe { (sl.set_tag_for_frame)(token, &viewport, tags.as_ptr(), tags.len() as u32, raw_list) };
        if field.is_some() {
            *field_tag = if code == 0 { FieldTag::Tagged } else { FieldTag::Refused };
            state.field_tagged |= code == 0;
        }
        if code != 0 {
            REFUSED_CALLS.fetch_add(1, Relaxed);
            once!(warn, "Streamline: slSetTagForFrame: {} ({code})", abi::result_name(code));
            return false;
        }
        let hudless_format = hudless.as_ref().map_or(0, |h| h.native_format);
        if !crate::dlssfg::gives_formats() {
            state.formats = None;
        } else if hudless_format != 0 {
            state.formats = Some(typed_formats(hudless_format, vectors.native_format, depth.native_format));
        }
        once!(
            info,
            render = ?f.render,
            motion_vectors = ?f.vectors_size,
            back_buffer = ?size,
            depth_format = depth.native_format,
            motion_vectors_format = vectors.native_format,
            hudless_format,
            camera = f.has_camera(),
            near = constants.camera_near,
            far = constants.camera_far,
            fov = constants.camera_fov,
            depth_inverted = constants.depth_inverted,
            jitter = ?constants.jitter_offset,
            mvec_scale = ?constants.mvec_scale,
            picture = ?picture,
            on_list = list.is_some(),
            hudless = hudless.is_some(),
            "Streamline: the first frame with depth and motion vectors tagged"
        );
        true
    });
    if !tagged && state.on {
        // A menu, load or rejected input invalidates the previous tags.
        // Frame Warp's field among them only where it is on or was tagged:
        // off, the tags are those they always were.
        let field = (crate::framewarp::active() || state.field_tagged).then_some(abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD);
        let tags: Vec<_> = [abi::BUFFER_DEPTH, abi::BUFFER_MOTION_VECTORS, abi::BUFFER_HUDLESS_COLOR]
            .into_iter()
            .chain(field)
            .chain([abi::BUFFER_BACKBUFFER])
            .map(|kind| abi::ResourceTag::new(std::ptr::null_mut(), kind, abi::VALID_UNTIL_PRESENT, abi::Extent::sized(size)))
            .collect();
        // SAFETY: null tags.
        unsafe { (sl.set_tag_for_frame)(token, &viewport, tags.as_ptr(), tags.len() as u32, std::ptr::null_mut()) };
    }
    if tagged { &TAGGED } else { &UNTAGGED }.fetch_add(1, Relaxed);
    keep_inputs(state, inputs);
    (tagged, sizes)
}

/// With `LEONIDA_FG_CAR_FIX_DLSS`: the depth and motion vectors to tag in the place of the frame's own, with the car
/// the player drives set apart in them (`crate::fgcar`), recorded on `list` before its tags; the frame then keeps what
/// that names with its copies. Only on the present's list (Streamline copies them there) and from the picture without
/// the interface: without either, or without the switch, nothing is recorded and the frame's own are tagged.
fn car_apart(
    state: &mut State,
    list: Option<&ID3D12GraphicsCommandList>,
    frame: Option<&mut crate::dlssfg::ForStreamline>,
    hudless: Option<(&ID3D12Resource, u32)>,
    size: [u32; 2],
    reset_history: bool,
) -> Option<[ID3D12Resource; 2]> {
    if !crate::fgcar::for_dlss() {
        state.car.clear();
        return None;
    }
    let (Some(list), Some(frame), Some((picture, rests))) = (list, frame, hudless) else {
        state.car.miss();
        return None;
    };
    let device = &crate::host::host()?.device;
    // SAFETY: a live texture of ours.
    let format = unsafe { picture.GetDesc() }.Format;
    let part = part_of(picture_in(crate::planes::aspect_viewport(size), size), size);
    let (rests, read) = (D3D12_RESOURCE_STATES(rests as i32), D3D12_RESOURCE_STATES(INPUT_STATE as i32));
    crate::cardzones::layer_mark(list, crate::fgcar::CARD_DLSS);
    // SAFETY: the present's list, open; our picture, in the state it rests in and left in it.
    unsafe { list.ResourceBarrier(&[crate::host::transition(picture, rests, read)]) };
    let given = state.car.record(device, list, &frame.car_inputs(picture, format, part, reset_history));
    // SAFETY: as above.
    unsafe { list.ResourceBarrier(&[crate::host::transition(picture, read, rests)]) };
    let (textures, lent) = given?;
    let copies = std::mem::replace(&mut frame.keep, Box::new(()));
    frame.keep = Box::new((copies, lent));
    Some(textures)
}

/// Where `picture` is in a back buffer of `size`, and how much of it it takes, in parts of its size.
fn part_of(picture: abi::Extent, size: [u32; 2]) -> [[f32; 2]; 2] {
    let [w, h] = size.map(|side| side.max(1) as f32);
    [
        [picture.left as f32 / w, picture.top as f32 / h],
        [picture.width as f32 / w, picture.height as f32 / h],
    ]
}

/// The input copies of a frame, kept until enough later ones came.
fn keep_inputs(state: &mut State, inputs: Option<crate::dlssfg::ForStreamline>) {
    let Some(f) = inputs else { return };
    state.kept.push(f.keep);
    let keep_limit = kept_limit(buffers());
    while state.kept.len() > keep_limit {
        let old = state.kept.remove(0);
        crate::host::retire(old);
    }
}

/// Frame generation is no longer asked for: the frames kept for DLSS-G go, and the copies made for them, some tens of
/// megabytes of the card's that nothing would let go of until it is turned on again. (Whoever else reads such copies
/// has them made again at the next frame.)
fn let_inputs_go(state: &mut State) {
    if state.kept.is_empty() {
        return;
    }
    for kept in state.kept.drain(..) {
        crate::host::retire(kept);
    }
    crate::dlssfg::let_copies_go();
}

/// Before the present of frame `frame` (its Reflex number) of a picture of
/// `size` (the back buffer's): the frame's constants and tags, unless
/// [`tag_on_list`] gave them on the present's list, and frame generation
/// switched as the layer's setting asks. Call only on a swap chain that is
/// Streamline's ([`live`]).
pub(crate) fn before_present(frame: u64, size: [u32; 2], plain: bool) {
    if !live() {
        return;
    }
    let (Some(sl), Some(functions)) = (SL.get(), FUNCTIONS.get()) else { return };
    PRESENTS.fetch_add(1, Relaxed);
    let wanted = crate::dlssfg::streamline_count();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = state.get_or_insert_with(State::default);
    if idle(wanted, state) {
        // (A frame's inputs left from when it was on are of no later frame.)
        let _ = crate::dlssfg::for_streamline(false);
        state.car.clear();
        let_inputs_go(state);
        let_go(functions, state, card());
        return;
    }
    state.aside = false;
    state.rests = 0;
    let (tagged, sizes) = match state.prepared.take() {
        Some((prepared, tagged, sizes)) if prepared == frame => (tagged, sizes),
        _ => tag_frame(sl, state, None, frame, size, wanted, None, None, plain, &mut FieldTag::NotSent),
    };
    let cycle = state.rearm_pending;
    // A present that could have been tagged (a Reflex frame, not read back
    // at once) and was not: one [`grace_hold`] may keep DLSS-G on over.
    present_step(functions, state, tagged, sizes, wanted, frame != 0 && !plain);
    if never_on(state, wanted, cycle) && gives_up(&Stuck::Rearm(0), give_up_facts(state)) {
        // Not kept for the next start: what refused it (Reflex, a call) may
        // not then.
        GAVE_UP.store(true, Release);
        fell_back(Fallback::NeverOn);
    }
    if wanted == 0 {
        // Whatever [`switch`] did: DLSS-G may have been off already (a menu, a
        // frame without tags) when frame generation was turned off.
        release_hudless();
        state.car.clear();
        let_inputs_go(state);
    }
}

/// Frame generation is off and stays off at this present: Streamline is told
/// nothing of the frame (its swap chain is there from the start for the menu
/// to turn it on).
fn idle(wanted: u32, state: &State) -> bool {
    wanted == 0 && !state.on && state.prepared.is_none()
}

/// Another generator presents on Streamline's swap chain (FSR, MVFG or DittoSR
/// chosen in the menu, or leonida's own DLSS path once Streamline gave up):
/// DLSS-G goes off before its first present, its resources freed some presents
/// later ([`let_go`]). As
/// skuza-oss/vodka, whose FSR frames go through the same proxy
/// (`dlssfg::present`, `streamline_off`), GPL-3.0-or-later.
pub(crate) fn stand_aside() {
    if !live() {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(state) = guard.as_mut() else { return };
    if state.aside {
        if let Some(functions) = FUNCTIONS.get() {
            let_go(functions, state, card());
        }
        return;
    }
    state.aside = true;
    if state.on
        && let Some(set_options) = FUNCTIONS.get().and_then(|f| f.dlssg_set_options)
    {
        let options = options(false, 1, true);
        let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
        // SAFETY: filled options for viewport 0, on the presenting thread.
        let code = unsafe { set_options(&viewport, &options) };
        SWITCHED_OFF.fetch_add(1, Relaxed);
        tracing::info!(result = abi::result_name(code), "Streamline: DLSS Frame Generation off; another generator has the presents");
    }
    state.on = false;
    state.rests = 0;
    state.generated = 0;
    state.prepared = None;
    state.previous_sizes = None;
    state.rearm_pending = false;
    state.car.clear();
    for kept in state.kept.drain(..) {
        crate::host::retire(kept);
    }
    FG_PER.store(1, Relaxed);
    QUIET.store(0, Relaxed);
    drop(guard);
    release_hudless();
}

/// Frame generation switched for the coming present: on where the frame was
/// tagged and it is asked for, except at an off-and-on cycle that is due
/// ([`watch_stuck`]), whose off is this present's (the on comes at the next:
/// never off and on again before one present, as skuza-oss/vodka's
/// `dlssg_rearm`, GPL-3.0-or-later).
fn present_step(
    functions: &Functions,
    state: &mut State,
    tagged: bool,
    sizes: Option<[[u32; 2]; 3]>,
    wanted: u32,
    could_tag: bool,
) {
    let rearm = std::mem::take(&mut state.rearm_pending);
    let (held, streak) = grace_hold(state.on && wanted != 0, tagged, could_tag, state.untagged_streak, tag_drop_grace());
    state.untagged_streak = streak;
    if held {
        GRACE_HELD.fetch_add(1, Relaxed);
    }
    switch(functions, state, (tagged || held) && !rearm, wanted);
    if rearm {
        // The frame after the cycle starts its history anew.
        state.previous_sizes = None;
    } else if tagged && state.on {
        state.previous_sizes = sizes;
    }
}

/// How many presents in a row without tags DLSS-G is kept on over
/// (`LEONIDA_SL_TAG_DROP_GRACE`, 0 to 8; 0, the default: switched off at the
/// first, as ever). Read once.
fn tag_drop_grace() -> u32 {
    static GRACE: OnceLock<u32> = OnceLock::new();
    *GRACE.get_or_init(|| {
        let grace = parse_tag_drop_grace(std::env::var("LEONIDA_SL_TAG_DROP_GRACE").ok().as_deref());
        if grace != 0 {
            tracing::info!(
                grace,
                "Streamline: DLSS-G kept on over up to this many presents in a row without tags, their tags cleared and the history started anew after (LEONIDA_SL_TAG_DROP_GRACE)"
            );
        }
        grace
    })
}

fn parse_tag_drop_grace(raw: Option<&str>) -> u32 {
    raw.and_then(|v| v.trim().parse::<u32>().ok()).map_or(0, |v| v.min(8))
}

/// Whether DLSS-G stays on at a present that was not tagged, and the
/// presents in a row without tags after it. A present without tags where
/// one could have been (`could_tag`: a Reflex frame, not one read back at
/// once) is held on while DLSS-G is `on` and it is one of the first `grace`
/// in a row: its tags are cleared ([`tag_frame`]) and the next tagged frame
/// starts the history anew, but DLSS-G is not switched off and on again (a
/// hitch of its own) for a frame or two the inputs missed. Any other
/// present without tags switches it off as before; a tagged one ends the
/// run.
fn grace_hold(on: bool, tagged: bool, could_tag: bool, streak: u32, grace: u32) -> (bool, u32) {
    if tagged || !could_tag {
        return (false, 0);
    }
    let streak = streak.saturating_add(1);
    (on && streak <= grace, streak)
}

/// Keeps enough prior tagged input textures alive to cover the proxy
/// swapchain depth plus two frames in flight.
fn kept_limit(swapchain_buffers: u32) -> usize {
    (swapchain_buffers as usize).saturating_add(2)
}

/// DLSS-G's options: on with `count` frames generated to each of the
/// title's, or off, its resources kept while off where `keep` says so (it
/// comes back without a stall); the back buffers, sizes and formats left to
/// DLSS-G, the presenting queue blocked while it works (no parallel queue), no
/// error callback. Adapted from skuza-oss/vodka (`streamline::dlssg`),
/// GPL-3.0-or-later.
fn options(on: bool, count: u32, keep: bool) -> abi::DlssgOptions {
    let mut options = abi::DlssgOptions::new(if on { abi::DLSSG_ON } else { abi::DLSSG_OFF });
    options.num_frames_to_generate = count.max(1);
    options.flags = if keep { abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF } else { 0 };
    options
}

/// Presents DLSS-G stays off for before its resources are freed ([`let_go`]).
const RESTS: u32 = 8;

/// The last submission sent and the last one the card has finished. (Of a
/// removed device none finishes any more: `crate::host`.)
fn card() -> [u64; 2] {
    [crate::host::started(), crate::host::finished()]
}

/// Frees what DLSS-G holds while it is off, once frame generation is no longer
/// asked for: some 490 MB of the card's memory at 1440p and 725 at 4K by
/// NVIDIA's guide. A menu, a load or a frame without tags keeps it, so that it
/// comes back without a stall. As a GPL-3.0-or-later port does
/// (docs/credits.md).
///
/// Called at each present it is off and not asked for: never with the call
/// that turns it off, whose resources the card may still be using, but
/// [`RESTS`] presents later and once what was `sent` by then is `finished`.
/// Nothing waits here; asked for again before that, it keeps them.
fn let_go(functions: &Functions, state: &mut State, [sent, finished]: [u64; 2]) {
    if !state.holds {
        return;
    }
    if state.rests == 0 {
        state.behind = sent;
    }
    state.rests = state.rests.saturating_add(1);
    if state.rests < RESTS || finished < state.behind {
        return;
    }
    state.holds = false;
    state.rests = 0;
    let Some(set_options) = functions.dlssg_set_options else { return };
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    // SAFETY: filled options for viewport 0, on the presenting thread.
    let code = unsafe { set_options(&viewport, &options(false, 1, false)) };
    tracing::info!(result = abi::result_name(code), "Streamline: DLSS Frame Generation is no longer asked for, its resources freed");
}

/// The formats of DLSS-G's options: the swap chain's, the motion vectors' and
/// the depth's, as DXGI numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Formats {
    colour: u32,
    vectors: u32,
    depth: u32,
}

/// The textures' formats as DLSS-G's options take them: a typeless one as the
/// typed one it is read as, any other as it is. Adapted from a GPL-3.0-or-later
/// port (docs/credits.md).
fn typed_formats(colour: u32, vectors: u32, depth: u32) -> Formats {
    use windows::Win32::Graphics::Dxgi::Common::*;
    let typed = |format: u32, pairs: &[(DXGI_FORMAT, DXGI_FORMAT)]| {
        pairs.iter().find(|(typeless, _)| typeless.0 as u32 == format).map_or(format, |(_, typed)| typed.0 as u32)
    };
    Formats {
        colour: typed(
            colour,
            &[
                (DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R16G16B16A16_FLOAT),
                (DXGI_FORMAT_R10G10B10A2_TYPELESS, DXGI_FORMAT_R10G10B10A2_UNORM),
                (DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R8G8B8A8_UNORM),
                (DXGI_FORMAT_B8G8R8A8_TYPELESS, DXGI_FORMAT_B8G8R8A8_UNORM),
            ],
        ),
        vectors: typed(
            vectors,
            &[
                (DXGI_FORMAT_R16G16_TYPELESS, DXGI_FORMAT_R16G16_FLOAT),
                (DXGI_FORMAT_R32G32_TYPELESS, DXGI_FORMAT_R32G32_FLOAT),
                (DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R16G16B16A16_FLOAT),
                (DXGI_FORMAT_R32G32B32A32_TYPELESS, DXGI_FORMAT_R32G32B32A32_FLOAT),
            ],
        ),
        depth: typed(
            depth,
            &[
                (DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32_FLOAT),
                (DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_D16_UNORM),
                (DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_D24_UNORM_S8_UINT),
                (DXGI_FORMAT_R24_UNORM_X8_TYPELESS, DXGI_FORMAT_D24_UNORM_S8_UINT),
                (DXGI_FORMAT_R32G8X24_TYPELESS, DXGI_FORMAT_D32_FLOAT_S8X24_UINT),
                (DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, DXGI_FORMAT_D32_FLOAT_S8X24_UINT),
            ],
        ),
    }
}

fn switch(functions: &Functions, state: &mut State, on: bool, wanted: u32) {
    let Some(set_options) = functions.dlssg_set_options else { return };
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    let on = on && wanted != 0;
    if on && state.native_most == 0 {
        crate::mfg::try_unlock_loaded_providers();
        let options = options(true, 1, true);
        let mut s = abi::DlssgState::default();
        // SAFETY: a structure to fill, options informing the estimate.
        let code = functions.dlssg_get_state.map_or(-1, |get| unsafe { get(&viewport, &mut s, &options) });
        crate::mfg::try_unlock_loaded_providers();
        let native_most = native_reported(code, s.num_frames_to_generate_max, NATIVE_MOST.load(Relaxed)).max(1);
        state.native_most = native_most;
        state.most = most_taken(native_most);
        MOST.store(state.most, Relaxed);
        tracing::info!(most = state.most, native_most, code, "Streamline: DLSS Frame Generation: most frames generated to each on this card");
    } else if on && state.native_most != 0 && !state.stepped_down {
        let refreshed = most_taken(state.native_most);
        if refreshed != state.most {
            state.most = refreshed;
            MOST.store(refreshed, Relaxed);
        }
    }
    let generated = if on { wanted.min(state.most.max(1)) } else { 0 };
    let formats = state.formats;
    if on == state.on && generated == state.generated && (!on || formats == state.formats_given) {
        return;
    }
    if on {
        crate::mfg::try_unlock_loaded_providers();
    }
    // Off, its resources are kept, whoever turned it off ([`let_go`]).
    let try_set = |enable: bool, gen_count: u32| -> i32 {
        let mut options = options(enable, gen_count, true);
        if let Some(f) = formats {
            options.color_buffer_format = f.colour;
            options.hud_less_buffer_format = f.colour;
            options.mvec_buffer_format = f.vectors;
            options.depth_buffer_format = f.depth;
        }
        // SAFETY: filled options for viewport 0, on the presenting thread.
        unsafe { set_options(&viewport, &options) }
    };
    let was_on = state.on;
    let code = try_set(on, generated);
    tracing::info!(on, times = if on { generated + 1 } else { 1 }, ?formats, code, result = abi::result_name(code), "Streamline: DLSS Frame Generation switched");
    if code == abi::RESULT_OK || code == abi::RESULT_WARN_OUT_OF_VRAM {
        if on != was_on {
            if on { &SWITCHED_ON } else { &SWITCHED_OFF }.fetch_add(1, Relaxed);
        }
        if on && !was_on {
            crate::mfg::try_unlock_loaded_providers();
            warn_of_rtss();
        }
        state.on = on;
        state.generated = generated;
        state.formats_given = formats;
        state.holds |= on;
        if on && !crate::mfg::gate_patched() {
            crate::mfg::try_unlock_loaded_providers();
            let unlocked = most_taken(state.native_most.max(1));
            if unlocked > state.most {
                state.most = unlocked;
                MOST.store(unlocked, Relaxed);
                tracing::info!(most = state.most, "Streamline: DLSS Frame Generation: Ada MFG gate unlocked after provider load");
            }
        }
        if !on {
            FG_PER.store(1, Relaxed);
            QUIET.store(0, Relaxed);
        }
        return;
    }
    if on && generated > 1 {
        let mut fallbacks = Vec::with_capacity(2);
        let native = state.native_most.clamp(1, 5);
        if generated > native {
            fallbacks.push(native);
        }
        let last = fallbacks.last().copied().unwrap_or(generated);
        if last > 1 {
            fallbacks.push(1);
        }
        for fallback in fallbacks {
            let code = try_set(true, fallback);
            tracing::warn!(
                requested_times = generated + 1,
                fallback_times = fallback + 1,
                code,
                result = abi::result_name(code),
                "Streamline: slDLSSGSetOptions stepped down generated frames"
            );
            if code == abi::RESULT_OK || code == abi::RESULT_WARN_OUT_OF_VRAM {
                if !state.on {
                    SWITCHED_ON.fetch_add(1, Relaxed);
                }
                state.on = true;
                state.holds = true;
                state.formats_given = formats;
                state.generated = fallback;
                state.most = state.most.min(fallback);
                MOST.store(state.most, Relaxed);
                state.stepped_down = true;
                return;
            }
        }
    }
}

/// After the present: what DLSS-G says it showed.
/// The present was made in window `hwnd`. Adapted in part from
/// skuza-oss/vodka (`dlssfg::streamline_frame`: a state that cannot be read
/// counts as one frame shown, and the focus), GPL-3.0-or-later.
pub(crate) fn after_present(hwnd: windows::Win32::Foundation::HWND) {
    if !live() {
        return;
    }
    let Some(functions) = FUNCTIONS.get() else { return };
    let Some(get_state) = functions.dlssg_get_state else { return };
    // (Answered with the title's window, Streamline goes on without the focus.)
    let focused = has_focus(hwnd);
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    keep_cap(hwnd, guard.as_ref().map_or(1, |s| if s.on { s.generated + 1 } else { 1 }));
    let Some(own) = guard.as_mut() else { return };
    focus::presents(hwnd, own.on);
    if !own.on {
        // Followed while off too: the focus coming back while it is off is
        // not a return to make a cycle for.
        own.unfocused = !focused;
        return;
    }
    ON_PRESENTS.fetch_add(1, Relaxed);
    let mut state = abi::DlssgState::default();
    let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
    // SAFETY: a structure to fill, no options.
    let code = unsafe { get_state(&viewport, &mut state, std::ptr::null()) };
    if code != 0 && code != abi::RESULT_WARN_OUT_OF_VRAM {
        REFUSED_CALLS.fetch_add(1, Relaxed);
        once!(warn, "Streamline: slDLSSGGetState: {} ({code})", abi::result_name(code));
        // Still one present more that showed no generated frame.
        watch_stuck(own, 1, u32::MAX, focused, std::time::Instant::now());
        return;
    }
    let vsync = if state.is_vsync_support_available != 0 { VSYNC_YES } else { VSYNC_NO };
    if VSYNC_SUPPORT.swap(vsync, Relaxed) != vsync {
        tracing::info!(
            supported = vsync == VSYNC_YES,
            asked = crate::host::vsync_requested(),
            "Streamline: DLSS Frame Generation says whether its presents can wait for the refresh (LEONIDA_VSYNC)"
        );
    }
    FG_PER.store(state.num_frames_actually_presented.max(1), Relaxed);
    // (Without the focus it generates nothing, and that is no fault.)
    let (quiet, say) = if focused {
        quiet_step(QUIET.load(Relaxed), state.num_frames_actually_presented)
    } else {
        (QUIET.load(Relaxed), false)
    };
    QUIET.store(quiet, Relaxed);
    if say && refused(quiet, crate::mfg::optiscaler().is_some()) {
        tracing::warn!(
            presents = quiet,
            external_unlocker = crate::mfg::external_loaded(),
            "Streamline: DLSS Frame Generation is on, but no generated frame was shown: the generator did not start; {}",
            refused_advice()
        );
    }
    SHOWN.fetch_add(u64::from(state.num_frames_actually_presented), Relaxed);
    if state.num_frames_actually_presented > 1 && !std::mem::replace(&mut own.generated_once, true) {
        choice::forget();
    }
    let before = FG_STATUS.swap(state.status, Relaxed);
    if state.status != before {
        tracing::warn!(
            status = format_args!("{:#x}", state.status),
            "Streamline: DLSS Frame Generation status changed (0 ok, 1 output too small, 2 Reflex not seen, 4 HDR format, 8 constants invalid, 16 back buffer index not asked)"
        );
    }
    watch_stuck(own, state.num_frames_actually_presented, state.status, focused, std::time::Instant::now());
}

/// What DLSS-G last said of presents that wait for the refresh: not asked
/// yet, it cannot, it can.
const VSYNC_UNKNOWN: u8 = 0;
const VSYNC_NO: u8 = 1;
const VSYNC_YES: u8 = 2;
static VSYNC_SUPPORT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(VSYNC_UNKNOWN);

/// The interval and flags of a present on Streamline's swap chain: with
/// `LEONIDA_VSYNC=1` at the refresh (interval 1), unless DLSS-G said it
/// cannot (interval 0, no tearing); else interval 0 and tearing where the
/// system allows it, as every other present. Adapted from skuza-oss/vodka
/// (`host::present_params`), GPL-3.0-or-later.
pub(crate) fn present_params(vsync: bool, plain_flags: DXGI_PRESENT) -> (u32, DXGI_PRESENT) {
    present_params_for(vsync, VSYNC_SUPPORT.load(Relaxed), plain_flags)
}

fn present_params_for(vsync: bool, support: u8, plain_flags: DXGI_PRESENT) -> (u32, DXGI_PRESENT) {
    match (vsync, support) {
        (false, _) => (0, plain_flags),
        (true, VSYNC_NO) => {
            once!(
                warn,
                "Streamline: DLSS Frame Generation says its presents cannot wait for the refresh here (LEONIDA_VSYNC=1): interval 0 without tearing"
            );
            (0, DXGI_PRESENT(0))
        }
        (true, _) => (1, DXGI_PRESENT(0)),
    }
}

/// Presents in a row, frame generation on, with one frame shown each, before
/// it is switched off for one present and on again at the next.
const STUCK_AFTER: u32 = 90;
/// Such cycles until a generated frame is shown again; then one more each
/// [`STUCK_COOLDOWN`].
const STUCK_TRIES: u32 = 3;
const STUCK_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(15);

/// `LEONIDA_SL_REARM=0`: no off-and-on cycle ([`watch_stuck`]).
/// Whether another generator takes the frames while the window is without
/// the focus (`LEONIDA_FG_LEND_UNFOCUSED=1`). Off by default: the picture of
/// another generator differs, both hold card memory, and the switch back can
/// stutter; without the focus the rendered frames are shown as they are.
fn lend_unfocused() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_FG_LEND_UNFOCUSED").is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true")))
}

fn rearm_allowed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_SL_REARM").is_ok_and(|v| v.trim() == "0"))
}

/// What [`watch_stuck`] does after a present: nothing, or frame generation
/// off now (on again at the next present, by [`switch`]).
#[derive(Debug, PartialEq, Eq)]
enum Stuck {
    Fine,
    /// The `n`th cycle since a generated frame was last shown (0: the one
    /// after the cooldown).
    Rearm(u32),
    /// The window has the focus again.
    Regained,
}

/// One present more with frame generation on and `shown` frames shown for
/// the title's one, at `now`, the window `focused` (and `regained`: it was
/// not at the present before): whether to switch it off for one present.
/// A DLSS-G that took the options and shows nothing generated is turned off
/// and on again (two presents, never twice on one), at most [`STUCK_TRIES`]
/// times, then once each [`STUCK_COOLDOWN`]; once at once when the window
/// has the focus again (DWM pauses DLSS-G's pacing while it has not), and
/// no try is spent while it has not. Adapted from skuza-oss/vodka
/// (`dlssfg::streamline_frame`, its stuck and focus recovery),
/// GPL-3.0-or-later.
fn stuck_step(state: &mut State, shown: u32, focused: bool, regained: bool, now: std::time::Instant) -> Stuck {
    if regained || shown >= 2 {
        state.stuck = 0;
        state.tries = 0;
        state.last_retry = None;
        return if regained { Stuck::Regained } else { Stuck::Fine };
    }
    if !focused {
        state.stuck = 0;
        return Stuck::Fine;
    }
    if state.tries < STUCK_TRIES {
        state.stuck += 1;
        if state.stuck < STUCK_AFTER {
            return Stuck::Fine;
        }
        state.stuck = 0;
        state.tries += 1;
        state.last_retry = Some(now);
        return Stuck::Rearm(state.tries);
    }
    if state.last_retry.is_some_and(|t| now.duration_since(t) >= STUCK_COOLDOWN) {
        state.stuck = 0;
        state.tries = 0;
        state.last_retry = Some(now);
        return Stuck::Rearm(0);
    }
    Stuck::Fine
}

/// Whether a Streamline that shows no generated frame gives way to leonida's
/// own path during the run, which is kept for the next start ([`gives_up`]);
/// `LEONIDA_SL_GIVE_UP=0`: never. (Off unless asked in 2.0.6, whose players
/// then had no generated frame at all.)
fn give_up_allowed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("LEONIDA_SL_GIVE_UP").is_ok_and(|v| v.trim() == "0"))
}

/// What [`gives_up`] goes by.
#[derive(Clone, Copy, Debug)]
struct GiveUp {
    /// Streamline was picked, for the card or for MFG Unlocker ([`pick`],
    /// [`prefer`]), not named, and may give way ([`give_up_allowed`]).
    automatic: bool,
    /// It showed a generated frame in this run.
    generated_once: bool,
    /// OptiScaler is there: its frames are not counted.
    helper: bool,
    /// A generator of leonida's can ([`crate::dlssfg::takes_over`]): with an
    /// external MFG Unlocker, whose DLSS goes through Streamline alone, that
    /// is FSR.
    own_path: bool,
}

/// Whether Streamline gives way to leonida's own path for the rest of the run:
/// picked by itself, it showed no generated frame since the start, through
/// [`STUCK_TRIES`] off-and-on cycles of [`STUCK_AFTER`] presents each and the
/// cooldown after them (an RTX 4060, 2026-12-15: none in a whole run). One
/// that generated before only stalls, and keeps its cycles.
fn gives_up(step: &Stuck, facts: GiveUp) -> bool {
    *step == Stuck::Rearm(0) && facts.automatic && !facts.generated_once && !facts.helper && facts.own_path
}

/// Presents with inputs and without frame generation on, before Streamline
/// gives way ([`never_on`]): some 25 s at 24 frames a second.
const NEVER_ON_AFTER: u32 = 600;

/// Whether frame generation, asked for (`wanted`), was not on at
/// [`NEVER_ON_AFTER`] presents that had the upscaler's inputs, with none
/// between them where it was: no Reflex frame number, no token, constants,
/// tags or options refused. [`after_present`] sees none of these. A present
/// without inputs (a menu, a load) and the off one of a `cycle` count for
/// nothing.
fn never_on(state: &mut State, wanted: u32, cycle: bool) -> bool {
    if wanted == 0 || state.on {
        state.off_presents = 0;
        return false;
    }
    if state.had_inputs && !cycle {
        state.off_presents += 1;
    }
    state.off_presents >= NEVER_ON_AFTER
}

/// Presents without the focus and without a generated frame, this long in a
/// row, before Streamline lends them ([`out_of_sight`]): a glance at another
/// window changes nothing.
pub(crate) const UNFOCUSED_FOR: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether the window has been without the focus for [`UNFOCUSED_FOR`] with
/// frame generation on and one frame shown a present: Streamline generates
/// nothing then (an RTX 4060, 2026-12-15), where leonida's own path does. A
/// game played with a pad beside another active window stays so.
fn out_of_sight(state: &mut State, shown: u32, focused: bool, now: std::time::Instant) -> bool {
    if focused || shown >= 2 {
        state.unfocused_since = None;
        return false;
    }
    now.duration_since(*state.unfocused_since.get_or_insert(now)) >= UNFOCUSED_FOR
}

/// Whether Streamline lends its presents while the window is without the
/// focus: as [`gives_up`], and though it generated before.
fn lends(facts: GiveUp) -> bool {
    facts.automatic && !facts.helper && facts.own_path
}

/// Whether the window `hwnd` has the focus. (No window has it while the
/// screen is locked: not a Streamline that fails.)
fn has_focus(hwnd: windows::Win32::Foundation::HWND) -> bool {
    // SAFETY: a plain query.
    let foreground = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    foreground == hwnd
}

fn give_up_facts(state: &State) -> GiveUp {
    GiveUp {
        automatic: !choice::named() && give_up_allowed(),
        generated_once: state.generated_once,
        helper: crate::mfg::optiscaler().is_some(),
        own_path: crate::dlssfg::takes_over(),
    }
}

/// What [`watch_stuck`] does after a present.
#[derive(Debug, PartialEq, Eq)]
enum Act {
    Nothing,
    /// Off for one present, on again at the next.
    Cycle(Stuck),
    /// Another generator has the frames until the focus is back.
    Lend,
    /// Another generator has them for the rest of the run; `keep`: and the
    /// next start goes by it.
    GiveUp { keep: bool },
}

/// The rule of [`watch_stuck`], one present more: `facts` and `automatic`
/// ([`choice::automatic`]) of the run, `rearm` ([`rearm_allowed`]).
#[allow(clippy::too_many_arguments)] // one present's figures
fn act(
    state: &mut State,
    shown: u32,
    status: u32,
    focused: bool,
    now: std::time::Instant,
    facts: GiveUp,
    automatic: bool,
    rearm: bool,
) -> Act {
    // (Not short-circuited: the focus is noted at every present.)
    let was_unfocused = std::mem::replace(&mut state.unfocused, !focused);
    let regained = focused && was_unfocused;
    let away = out_of_sight(state, shown, focused, now);
    let step = stuck_step(state, shown, focused, regained, now);
    if away {
        if !lends(facts) {
            return Act::Nothing;
        }
        state.unfocused_since = None;
        return Act::Lend;
    }
    if step == Stuck::Fine || (!rearm && step != Stuck::Regained) {
        return Act::Nothing;
    }
    if gives_up(&step, facts) {
        // (Only [`pick`] goes by what is kept: for MFG Unlocker, Streamline is
        // asked again at each start. A status says what refused it, such as
        // an HDR format: a setting, not this PC.)
        return Act::GiveUp { keep: automatic && status == 0 };
    }
    Act::Cycle(step)
}

fn watch_stuck(state: &mut State, shown: u32, status: u32, focused: bool, now: std::time::Instant) {
    let facts = give_up_facts(state);
    let step = match act(state, shown, status, focused, now, facts, choice::automatic(), rearm_allowed()) {
        Act::Nothing => return,
        Act::Lend if !lend_unfocused() => {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                tracing::info!(
                    "frame generation: the window is without the focus, where Streamline generates nothing; the frames shown are the rendered ones until it is back (LEONIDA_FG_LEND_UNFOCUSED=1 lends them to another generator)"
                );
            });
            return;
        }
        Act::Lend => {
            LENT.store(true, Release);
            tracing::info!(
                "frame generation: the window is without the focus, where Streamline generates nothing; another generator has the frames until it is back"
            );
            return;
        }
        Act::GiveUp { keep } => {
            GAVE_UP.store(true, Release);
            fell_back(Fallback::NoFrames);
            if keep {
                choice::remember();
            }
            return;
        }
        Act::Cycle(step) => step,
    };
    // Off at the next present, on at the one after ([`present_step`]).
    state.rearm_pending = true;
    REARMS.fetch_add(1, Relaxed);
    match step {
        Stuck::Regained => tracing::info!(
            "Streamline: the window has the focus again; DLSS Frame Generation off for the next present, on again at the one after"
        ),
        Stuck::Rearm(0) => tracing::info!(
            status = format_args!("{status:#x}"),
            "Streamline: cooldown elapsed after the off-and-on cycles; DLSS Frame Generation off for the next present, on again at the one after"
        ),
        Stuck::Rearm(tries) => tracing::warn!(
            presents = STUCK_AFTER,
            tries,
            status = format_args!("{status:#x}"),
            "Streamline: DLSS Frame Generation showed one frame a present; off for the next present, on again at the one after (LEONIDA_SL_REARM=0: never)"
        ),
        Stuck::Fine => {}
    }
}

/// Before the swap chain's buffers are made again: frame generation off
/// (asked on again at the next present).
pub(crate) fn resizing() {
    if !live() {
        return;
    }
    let Some(set_options) = FUNCTIONS.get().and_then(|f| f.dlssg_set_options) else { return };
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = state.as_mut().filter(|s| s.on) {
        let options = options(false, 1, true);
        let viewport = abi::ViewportHandle::new(VIEWPORT_FG);
        // SAFETY: filled options.
        unsafe { set_options(&viewport, &options) };
        s.on = false;
        s.generated = 0;
        s.previous_sizes = None;
        s.rearm_pending = false;
        FG_PER.store(1, Relaxed);
        QUIET.store(0, Relaxed);
    }
    drop(state);
    release_hudless();
}

/// Frame generation is on through Streamline, the window is without the focus
/// and no generated frame is shown: for the pill to say so.
pub(crate) fn out_of_focus() -> bool {
    live()
        && FG_PER.load(Relaxed) <= 1
        && STATE.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.on && s.unfocused)
}

/// Frames shown for each of the title's, as DLSS-G last said (1: none
/// generated).
pub fn shown_per_frame() -> u32 {
    if live() { FG_PER.load(Relaxed) } else { 1 }
}

/// For the layer's menu: what Streamline does, or why it does not.
pub(crate) fn status() -> Option<String> {
    use leonida_core::i18n::{format, text};
    if !crate::dlssfg::left_to_streamline() {
        return None;
    }
    let state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut said = match state.as_ref() {
        Some(s) if s.on && refused(QUIET.load(Relaxed), crate::mfg::optiscaler().is_some()) => {
            format("status.fg_sl_quiet", &[&(s.generated + 1)]) + " " + refused_advice() + "."
        }
        // (What is shown, never only what was asked.)
        Some(s) if s.on => format("status.fg_sl_active", &[&FG_PER.load(Relaxed)]),
        _ => text("status.fg_sl_waiting").to_owned(),
    };
    drop(state);
    let asked = crate::dlssfg::streamline_count() + 1;
    if let Some(most) = most_times().filter(|&most| asked > most) {
        said.push(' ');
        said.push_str(&format("status.fg_sl_most", &[&asked, &most]));
        if past_2x_is_own(asked - 1) {
            said.push(' ');
            said.push_str(text("status.fg_sl_past_2x"));
            return Some(said);
        }
        if crate::mfg::arch() == crate::mfg::Arch::Ada && !crate::mfg::external_loaded() {
            said.push(' ');
            said.push_str(text(if crate::mfg::enabled() { "status.fg_sl_not_raised" } else { "status.fg_sl_needs_unlocker" }));
            return Some(said);
        }
    }
    if let Some(note) = crate::mfg::status_note() {
        said.push(' ');
        said.push_str(&note);
    }
    Some(said)
}

/// The report's line (each frame-rate line of the log, release builds
/// too) while Streamline's frame generation is in: what was counted since the
/// last. Generated frames shown are what DLSS-G says it presented beyond the
/// title's own (`numFramesActuallyPresented`, read after each present it was
/// on); the display's own drops are not readable here (PresentMon).
pub(crate) fn report_line() {
    if !live() {
        return;
    }
    // Every count taken, so that a stretch with no present leaves none to
    // the next line.
    let take = |v: &AtomicU64| v.swap(0, Relaxed);
    let (presents, on, shown) = (take(&PRESENTS), take(&ON_PRESENTS), take(&SHOWN));
    let (tagged, untagged, no_inputs, no_frame) = (take(&TAGGED), take(&UNTAGGED), take(&NO_INPUTS), take(&NO_FRAME));
    let (refused, switched_on, switched_off, rearms) =
        (take(&REFUSED_CALLS), take(&SWITCHED_ON), take(&SWITCHED_OFF), take(&REARMS));
    let held = take(&GRACE_HELD);
    let (present_us, present_most_us) = (take(&PRESENT_US), take(&PRESENT_MOST_US));
    if presents == 0 || (on == 0 && crate::dlssfg::streamline_count() == 0) {
        // (Nothing to say of a swap chain that only waits for the menu.)
        return;
    }
    let (generated, most) = STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or((0, 0), |s| (if s.on { s.generated } else { 0 }, s.most));
    tracing::info!(
        "  Streamline frame generation: {presents} presents of the title's, {on} with DLSS-G on ({generated} generated asked, {most} most), \
         {shown} frames shown by DLSS-G of which {} generated; {tagged} tagged, {untagged} untagged ({no_inputs} without inputs, {no_frame} without a Reflex frame), \
         {refused} calls refused, switched on {switched_on} and off {switched_off}, {rearms} off-and-on cycles, {held} untagged kept on; status {:#x}; \
         Present {:.2} ms on average, the longest {:.1} ms; of those presents {}",
        shown.saturating_sub(on),
        FG_STATUS.load(Relaxed),
        present_us as f64 / 1e3 / presents as f64,
        present_most_us as f64 / 1e3,
        crate::dlssfg::displayed_said(),
    );
}

#[cfg(test)]
mod tests {

    /// (Whatever a present of ours names, tearing or nothing.)
    #[test]
    fn streamlines_presents_wait_for_the_refresh_only_with_vsync() {
        for plain in [DXGI_PRESENT_ALLOW_TEARING, DXGI_PRESENT(0)] {
            let params = |vsync| [VSYNC_UNKNOWN, VSYNC_NO, VSYNC_YES].map(|support| present_params_for(vsync, support, plain));
            assert_eq!(params(false), [(0, plain); 3]);
            assert_eq!(params(true), [(1, DXGI_PRESENT(0)), (0, DXGI_PRESENT(0)), (1, DXGI_PRESENT(0))]);
        }
    }

    #[test]
    fn history_gap_parsing() {
        let ms = std::time::Duration::from_millis;
        assert_eq!(parse_history_gap(None), Some(ms(100)));
        assert_eq!(parse_history_gap(Some("")), Some(ms(100)));
        assert_eq!(parse_history_gap(Some("0")), None);
        assert_eq!(parse_history_gap(Some(" OFF ")), None);
        assert_eq!(parse_history_gap(Some("250")), Some(ms(250)));
        assert_eq!(parse_history_gap(Some("nope")), Some(ms(100)));
    }

    #[test]
    fn history_gap_decision() {
        let gap = std::time::Duration::from_millis(100);
        let start = std::time::Instant::now();
        assert!(!history_gap_passed(None, start, Some(gap)), "first present");
        assert!(!history_gap_passed(Some(start), start + gap, Some(gap)), "exactly the gap");
        assert!(history_gap_passed(Some(start), start + gap * 3, Some(gap)));
        assert!(!history_gap_passed(Some(start), start + gap * 30, None), "off");
        assert!(!history_gap_passed(Some(start + gap), start, Some(gap)), "clock order");
    }

    #[test]
    fn previous_sizes_dropped_after_a_gap() {
        let sizes = Some([[1280, 720], [960, 540], [1920, 1080]]);
        let start = std::time::Instant::now();
        let mut state = State { previous_sizes: sizes, ..State::default() };
        assert_eq!(take_previous(&mut state, start), sizes);
        assert_eq!(take_previous(&mut state, start), None, "taken");
        state.previous_sizes = sizes;
        let short = start + std::time::Duration::from_millis(10);
        assert_eq!(take_previous(&mut state, short), sizes);
        state.previous_sizes = sizes;
        if let Some(gap) = history_gap() {
            assert_eq!(take_previous(&mut state, short + gap * 3), None, "after a gap");
        }
    }
    use super::*;

    #[test]
    fn the_tag_drop_grace_is_off_by_default_and_bounded() {
        assert_eq!(parse_tag_drop_grace(None), 0);
        assert_eq!(parse_tag_drop_grace(Some("")), 0);
        assert_eq!(parse_tag_drop_grace(Some("x")), 0);
        assert_eq!(parse_tag_drop_grace(Some(" 2 ")), 2);
        assert_eq!(parse_tag_drop_grace(Some("99")), 8);
    }

    #[test]
    fn a_short_run_without_tags_keeps_dlss_g_on_only_within_the_grace() {
        // Grace 0: off at the first untagged present, as before.
        assert_eq!(grace_hold(true, false, true, 0, 0), (false, 1));
        // Grace 2: two held, the third switches off.
        let (held, s) = grace_hold(true, false, true, 0, 2);
        assert!(held);
        let (held, s) = grace_hold(true, false, true, s, 2);
        assert!(held);
        let (held, s) = grace_hold(true, false, true, s, 2);
        assert!(!held);
        assert_eq!(s, 3);
        // Once off, an untagged present does not switch it on.
        assert_eq!(grace_hold(false, false, true, 0, 2), (false, 1));
        // A tagged one ends the run.
        assert_eq!(grace_hold(true, true, true, 5, 2), (false, 0));
        // No Reflex frame or a frame read back at once: off at once.
        assert_eq!(grace_hold(true, false, false, 0, 8), (false, 0));
    }

    #[test]
    fn the_picture_rectangle_is_sent_only_with_bars_and_once_when_they_go() {
        let mut barred = false;
        let mut sent = Vec::new();
        // 16:9, bars appear for two presents, go away, 16:9 again.
        for now in [false, false, true, true, false, false, false] {
            let (send, next) = send_picture(barred, now);
            sent.push(send);
            barred = next;
        }
        assert_eq!(sent, [false, false, true, true, true, false, false]);
        assert!(!barred);
        // Continuous 16:9 never sends.
        assert_eq!(send_picture(false, false), (false, false));
    }

    /// What sets the car apart reads the picture where it is, not the bars beside it.
    #[test]
    fn a_barred_picture_is_read_in_its_own_place() {
        assert_eq!(part_of(picture_in(None, [2560, 1440]), [2560, 1440]), crate::fgcar::WHOLE);
        let middle = abi::Extent { top: 0, left: 440, width: 2560, height: 1440 };
        assert_eq!(part_of(middle, [3440, 1440]), [[440.0 / 3440.0, 0.0], [2560.0 / 3440.0, 1.0]]);
    }

    #[test]
    fn a_barred_picture_is_its_part_of_the_back_buffer() {
        // 2560x1440 shown on 3440x1440: 1905.1 wide, centred.
        let w = 2560.0 * (2560.0 / 1440.0) / (3440.0 / 1440.0);
        let v = D3D12_VIEWPORT { TopLeftX: (2560.0 - w) / 2.0, TopLeftY: 0.0, Width: w, Height: 1440.0, MinDepth: 0.0, MaxDepth: 1.0 };
        let e = picture_extent(&v);
        assert_eq!((e.top, e.height), (0, 1440));
        assert!(e.width == 1905 || e.width == 1906, "{e:?}");
        assert!(e.left.abs_diff(2560 - e.left - e.width) <= 1, "{e:?}");
        // 2560x1440 shown on 1920x1200: 1296 high, 72 rows of bar above and below.
        let v = D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 72.0, Width: 2560.0, Height: 1296.0, MinDepth: 0.0, MaxDepth: 1.0 };
        assert_eq!(picture_extent(&v), abi::Extent { top: 72, left: 0, width: 2560, height: 1296 });
        // No bars (a matching aspect, or LEONIDA_STRETCH=1): the whole buffer, not an empty extent.
        assert_eq!(picture_in(None, [2560, 1440]), abi::Extent::sized([2560, 1440]));
        assert_eq!(picture_in(Some(v), [2560, 1440]), picture_extent(&v));
        // A viewport over all of it: the whole buffer too.
        let whole = D3D12_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: 2560.0, Height: 1440.0, MinDepth: 0.0, MaxDepth: 1.0 };
        assert_eq!(picture_extent(&whole), abi::Extent::sized([2560, 1440]));
    }

    /// An RTX 30 card with MFG Unlocker and no OptiScaler: Streamline took
    /// the options and every present showed the title's frame alone.
    #[test]
    fn a_generator_that_never_shows_a_frame_is_reported_once_and_not_with_optiscaler() {
        let mut quiet = 0;
        let mut reported = 0;
        for _ in 0..QUIET_PRESENTS * 3 {
            let (next, say) = quiet_step(quiet, 1);
            quiet = next;
            reported += u32::from(say);
        }
        assert_eq!(reported, 1);
        assert!(refused(quiet, false));
        assert!(!refused(quiet, true), "OptiScaler's frames are not in DLSS-G's count");
        assert!(!refused(QUIET_PRESENTS - 1, false));
        // 0 before DLSS-G's first present counts as 1.
        assert_eq!(quiet_step(5, 0), (6, false));
        // A generated frame restarts the count; it can be reported again later.
        assert_eq!(quiet_step(quiet, 3), (0, false));
        assert_eq!(quiet_step(QUIET_PRESENTS - 1, 1), (QUIET_PRESENTS, true));
        assert_eq!(quiet_step(u32::MAX, 1), (u32::MAX, false));
    }

    #[test]
    fn backend_variable_asks_streamline_only_by_its_names() {
        let asks = |v: &str| asks_streamline(Some(std::ffi::OsStr::new(v)));
        assert!(asks("streamline"));
        assert!(asks("sl"));
        assert!(asks("SL"));
        assert!(asks(" Streamline\r"));
        assert!(!asks_streamline(None), "unset");
        for v in ["ngx", "NGX", "", "streamlin", "1"] {
            assert!(!asks(v), "{v:?}");
        }
    }

    #[test]
    fn plugin_search_paths_includes_distinct_dlss_folder_second() {
        let sl = Path::new(r"C:\Leonida\bin\streamline");
        let dlss = Path::new(r"C:\Leonida\bin\dlss");
        let paths = plugin_search_paths(sl, &[dlss.to_path_buf()]);
        assert_eq!(paths.len(), 2);
        assert!(same_path(&paths[0], sl));
        assert!(same_path(&paths[1], dlss));
    }

    #[test]
    fn plugin_search_paths_deduplicates_same_folder_and_omits_none() {
        let sl = Path::new(r"C:\Leonida\bin\streamline");
        let sl_variant = Path::new(r"c:/leonida/bin/streamline/");
        assert_eq!(plugin_search_paths(sl, &[sl_variant.to_path_buf()]).len(), 1);
        assert_eq!(plugin_search_paths(sl, &[]).len(), 1);
    }

    /// Streamline starts NGX first: DLSS 5's folder has to be among its
    /// folders, or NGX refuses the feature though the DLL is there (#3857).
    #[test]
    fn plugin_search_paths_keeps_every_ngx_folder_once_and_in_order() {
        let sl = Path::new(r"C:\Leonida\bin\streamline");
        let given = [
            r"C:\Leonida\bin\dlss",
            r"C:\Leonida\bin\dlssnr",
            r"c:/leonida/bin/dlss/",
            r"C:\Leonida\bin\latewarp",
        ];
        let paths = plugin_search_paths(sl, &given.map(PathBuf::from));
        let expected = [r"C:\Leonida\bin\streamline", given[0], given[1], given[3]];
        assert_eq!(paths.len(), expected.len(), "{paths:?}");
        for (path, expected) in paths.iter().zip(expected) {
            assert!(same_path(path, Path::new(expected)), "{path:?} for {expected}");
        }
    }

    /// DLSS-G took the options and shows one frame a present: off for one
    /// present after STUCK_AFTER of them, three times, then once a cooldown.
    #[test]
    fn a_stuck_generator_is_cycled_three_times_then_after_a_cooldown() {
        let t = std::time::Instant::now();
        let mut state = State::default();
        let mut cycles = Vec::new();
        for n in 0..STUCK_AFTER * 5 {
            if let Stuck::Rearm(tries) = stuck_step(&mut state, 1, true, false, t) {
                cycles.push((n, tries));
            }
        }
        let after = STUCK_AFTER - 1;
        assert_eq!(cycles, [(after, 1), (after + STUCK_AFTER, 2), (after + 2 * STUCK_AFTER, 3)]);
        // No more before the cooldown; at its end one at once, then the
        // count starts again.
        assert_eq!(stuck_step(&mut state, 1, true, false, t + STUCK_COOLDOWN / 2), Stuck::Fine);
        assert_eq!(stuck_step(&mut state, 1, true, false, t + STUCK_COOLDOWN), Stuck::Rearm(0));
        assert_eq!(state.tries, 0);
        let rearmed = (0..STUCK_AFTER).filter(|_| stuck_step(&mut state, 1, true, false, t + STUCK_COOLDOWN) != Stuck::Fine).count();
        assert_eq!(rearmed, 1);
        // A generated frame shown resets everything.
        assert_eq!(stuck_step(&mut state, 3, true, false, t), Stuck::Fine);
        assert_eq!((state.stuck, state.tries, state.last_retry), (0, 0, None));
    }

    /// `slDLSSGSetOptions` as the tests see it: the modes asked, in order.
    static ASKED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    unsafe extern "C" fn record(_: *const abi::ViewportHandle, options: *const abi::DlssgOptions) -> i32 {
        // SAFETY: the options of the call.
        ASKED.lock().unwrap().push(unsafe { (*options).mode });
        abi::RESULT_OK
    }

    /// An off-and-on cycle (stuck, or the focus back) asks for nothing after
    /// the present that called for it: off at the next present, on at the
    /// one after, never both before one present.
    #[test]
    fn a_cycle_is_off_for_one_whole_present_then_on_at_the_next() {
        let functions = Functions { dlssg_set_options: Some(record), ..Default::default() };
        let mut state = State { native_most: 1, most: 1, stepped_down: true, ..Default::default() };
        let t = std::time::Instant::now();
        let (on, off) = (abi::DLSSG_ON, abi::DLSSG_OFF);
        ASKED.lock().unwrap().clear();
        present_step(&functions, &mut state, true, None, 1, true);
        assert_eq!(*ASKED.lock().unwrap(), [on]);
        // Stuck: the cycle is only scheduled after a present.
        for _ in 0..STUCK_AFTER {
            watch_stuck(&mut state, 1, 0, true, t);
        }
        assert!(state.rearm_pending && state.on);
        assert_eq!(*ASKED.lock().unwrap(), [on]);
        present_step(&functions, &mut state, true, None, 1, true);
        assert_eq!(*ASKED.lock().unwrap(), [on, off]);
        assert!(!state.on && !state.rearm_pending);
        present_step(&functions, &mut state, true, None, 1, true);
        assert_eq!(*ASKED.lock().unwrap(), [on, off, on]);
        // The focus goes and comes back: the same, one present off.
        watch_stuck(&mut state, 3, 0, false, t);
        assert!(!state.rearm_pending);
        watch_stuck(&mut state, 3, 0, true, t);
        assert!(state.rearm_pending);
        present_step(&functions, &mut state, true, None, 1, true);
        present_step(&functions, &mut state, true, None, 1, true);
        assert_eq!(*ASKED.lock().unwrap(), [on, off, on, off, on]);
    }

    /// `slDLSSGSetOptions` as the next test sees it: the mode and the flags
    /// asked, in order.
    static FLAGS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

    unsafe extern "C" fn record_flags(_: *const abi::ViewportHandle, options: *const abi::DlssgOptions) -> i32 {
        // SAFETY: the options of the call.
        let options = unsafe { &*options };
        FLAGS.lock().unwrap().push((options.mode, options.flags));
        abi::RESULT_OK
    }

    /// Off for a menu, a load or a cycle DLSS-G keeps its resources; turned off
    /// by the player it frees them, once, though it was off already: some
    /// presents later and behind the card, never in the call that turns it off.
    #[test]
    fn its_resources_go_only_when_frame_generation_is_no_longer_asked_for() {
        let functions = Functions { dlssg_set_options: Some(record_flags), ..Default::default() };
        let new = || State { native_most: 1, most: 1, stepped_down: true, ..Default::default() };
        let kept = (abi::DLSSG_OFF, abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF);
        let (freed, on) = ((abi::DLSSG_OFF, 0), (abi::DLSSG_ON, abi::DLSSG_RETAIN_RESOURCES_WHEN_OFF));
        let taken = || std::mem::take(&mut *FLAGS.lock().unwrap());
        // `n` presents off and not asked for, the card at `finished` of `sent`.
        let rest = |state: &mut State, n: u32, sent: u64, finished: u64| (0..n).for_each(|_| let_go(&functions, state, [sent, finished]));
        // Never on: nothing to free.
        let mut state = new();
        rest(&mut state, RESTS * 2, 1, 1);
        assert_eq!(taken(), []);
        // On, then turned off.
        present_step(&functions, &mut state, true, None, 1, true);
        assert!(state.holds);
        present_step(&functions, &mut state, false, None, 0, true);
        assert_eq!(taken(), [on, kept]);
        rest(&mut state, RESTS - 1, 7, 7);
        assert_eq!(taken(), []);
        rest(&mut state, RESTS, 8, 8);
        assert_eq!(taken(), [freed]);
        assert!(!state.holds && !state.on);
        // On, a menu (no tags), turned off in it; the card has not finished
        // what was sent by then: freed only once it has.
        present_step(&functions, &mut state, true, None, 1, true);
        present_step(&functions, &mut state, false, None, 1, true);
        assert!(state.holds && !state.on);
        rest(&mut state, 1, 20, 19);
        rest(&mut state, RESTS * 4, 30, 19);
        assert_eq!(taken(), [on, kept]);
        rest(&mut state, 2, 31, 20);
        assert_eq!(taken(), [freed]);
        // And on again.
        present_step(&functions, &mut state, true, None, 1, true);
        assert_eq!(taken(), [on]);
        assert!(state.holds);
    }

    #[test]
    fn the_options_formats_are_typed_and_a_change_is_given() {
        use windows::Win32::Graphics::Dxgi::Common::*;
        let n = |f: DXGI_FORMAT| f.0 as u32;
        let f = typed_formats(n(DXGI_FORMAT_R8G8B8A8_TYPELESS), n(DXGI_FORMAT_R16G16_TYPELESS), n(DXGI_FORMAT_R32_TYPELESS));
        assert_eq!(f, Formats { colour: n(DXGI_FORMAT_R8G8B8A8_UNORM), vectors: n(DXGI_FORMAT_R16G16_FLOAT), depth: n(DXGI_FORMAT_R32_FLOAT) });
        // A typed one stays: SDR in sRGB, HDR10, scRGB.
        for colour in [DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT] {
            let f = typed_formats(n(colour), n(DXGI_FORMAT_R16G16B16A16_FLOAT), n(DXGI_FORMAT_D32_FLOAT));
            assert_eq!([f.colour, f.vectors, f.depth], [n(colour), n(DXGI_FORMAT_R16G16B16A16_FLOAT), n(DXGI_FORMAT_D32_FLOAT)]);
        }
        for (raw, typed) in [
            (DXGI_FORMAT_R24G8_TYPELESS, DXGI_FORMAT_D24_UNORM_S8_UINT),
            (DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS, DXGI_FORMAT_D32_FLOAT_S8X24_UINT),
            (DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_D16_UNORM),
        ] {
            assert_eq!(typed_formats(28, 34, n(raw)).depth, n(typed));
        }
        // Given with the options, once, and again when they change (HDR
        // turned on); without them nothing is given twice.
        static GIVEN: Mutex<Vec<[u32; 4]>> = Mutex::new(Vec::new());
        unsafe extern "C" fn record(_: *const abi::ViewportHandle, options: *const abi::DlssgOptions) -> i32 {
            // SAFETY: the options of the call.
            let o = unsafe { &*options };
            GIVEN.lock().unwrap().push([o.color_buffer_format, o.mvec_buffer_format, o.depth_buffer_format, o.hud_less_buffer_format]);
            abi::RESULT_OK
        }
        let functions = Functions { dlssg_set_options: Some(record), ..Default::default() };
        let mut state = State { native_most: 1, most: 1, stepped_down: true, ..Default::default() };
        for _ in 0..3 {
            present_step(&functions, &mut state, true, None, 1, true);
        }
        assert_eq!(std::mem::take(&mut *GIVEN.lock().unwrap()), [[0; 4]]);
        for colour in [28, 28, 10, 10] {
            state.formats = Some(typed_formats(colour, 34, 41));
            present_step(&functions, &mut state, true, None, 1, true);
        }
        assert_eq!(*GIVEN.lock().unwrap(), [[28, 34, 41, 28], [10, 34, 41, 10]]);
    }

    #[test]
    fn the_overlay_is_looked_for_by_its_own_module() {
        let asked = std::cell::RefCell::new(Vec::new());
        // SAFETY: a literal of the function's.
        let name = |n: windows::core::PCWSTR| unsafe { n.to_string() }.unwrap();
        assert!(!rtss_loaded(|n| {
            asked.borrow_mut().push(name(n));
            false
        }));
        assert!(rtss_loaded(|_| true));
        assert_eq!(*asked.borrow(), ["RTSSHooks64.dll"]);
    }

    #[test]
    fn it_gives_way_only_where_it_never_generated_and_picked_itself() {
        let facts = GiveUp { automatic: true, generated_once: false, helper: false, own_path: true };
        let t = std::time::Instant::now();
        let mut state = State::default();
        let mut gave_up_at = None;
        // 20 presents a second.
        for n in 0..STUCK_AFTER * 10 {
            let now = t + std::time::Duration::from_millis(50) * n;
            if gives_up(&stuck_step(&mut state, 1, true, false, now), facts) {
                gave_up_at = Some(now - t);
                break;
            }
        }
        // Three cycles, then the cooldown.
        let least = std::time::Duration::from_millis(50) * (STUCK_AFTER * STUCK_TRIES - 1) + STUCK_COOLDOWN;
        assert_eq!(gave_up_at, Some(least));
        assert!(!gives_up(&Stuck::Rearm(3), facts));
        assert!(!gives_up(&Stuck::Regained, facts));
        for other in [
            GiveUp { automatic: false, ..facts },
            GiveUp { generated_once: true, ..facts },
            GiveUp { helper: true, ..facts },
            GiveUp { own_path: false, ..facts },
        ] {
            assert!(!gives_up(&Stuck::Rearm(0), other), "{other:?}");
        }
    }

    /// Runs of presents through the whole rule: what is done, and how often.
    #[test]
    fn a_run_of_presents_ends_in_the_right_hands() {
        let facts = GiveUp { automatic: true, generated_once: false, helper: false, own_path: true };
        let t = std::time::Instant::now();
        // `n` presents at 20 a second from second `from` on.
        let run = |state: &mut State, from: u32, n: u32, shown: u32, status: u32, focused: bool, facts: GiveUp, automatic: bool, rearm: bool| {
            (0..n)
                .map(|i| act(state, shown, status, focused, t + std::time::Duration::from_millis(u64::from(from) * 1000 + u64::from(i) * 50), facts, automatic, rearm))
                .filter(|a| *a != Act::Nothing)
                .collect::<Vec<_>>()
        };
        let cycles = || (1..=STUCK_TRIES).map(|n| Act::Cycle(Stuck::Rearm(n))).collect::<Vec<_>>();
        // Mute with the focus: three cycles, then given up, kept only where
        // Streamline was picked for the card and said nothing was wrong.
        for (status, automatic, keep) in [(0, true, true), (0, false, false), (4, true, false)] {
            let mut state = State::default();
            let done = run(&mut state, 0, 600, 1, status, true, facts, automatic, true);
            assert_eq!(done[..4], cycles().into_iter().chain([Act::GiveUp { keep }]).collect::<Vec<_>>()[..], "{status} {automatic}");
        }
        // A backend that was named, or no other generator: cycles for ever.
        for other in [GiveUp { automatic: false, ..facts }, GiveUp { own_path: false, ..facts }] {
            let done = run(&mut State::default(), 0, 2000, 1, 0, true, other, true, true);
            assert!(done.len() > 4 && done.iter().all(|a| matches!(a, Act::Cycle(_))), "{done:?}");
        }
        // Cycles turned off (LEONIDA_SL_REARM=0): nothing is done with the focus.
        assert_eq!(run(&mut State::default(), 0, 2000, 1, 0, true, facts, true, false), []);
        // Without the focus: lent once after its time, cycles allowed or not,
        // though it generated before; nothing where none can take them.
        let before = GiveUp { generated_once: true, ..facts };
        for (f, rearm) in [(facts, true), (before, true), (before, false)] {
            let mut state = State::default();
            assert_eq!(run(&mut state, 0, 100, 1, 0, false, f, true, rearm), []);
            assert_eq!(run(&mut state, 5, 1, 1, 0, false, f, true, rearm), [Act::Lend]);
            // Back: one cycle to wake it, whatever LEONIDA_SL_REARM says.
            assert_eq!(run(&mut state, 6, 1, 1, 0, true, f, true, rearm), [Act::Cycle(Stuck::Regained)]);
        }
        assert_eq!(run(&mut State::default(), 0, 400, 1, 0, false, GiveUp { own_path: false, ..facts }, true, true), []);
        // Generating: nothing, ever.
        assert_eq!(run(&mut State::default(), 0, 2000, 2, 0, true, before, true, true), []);
    }

    /// Cycled out before it lent its presents, Streamline is not given up at
    /// the first one it has back, nor kept for ever.
    #[test]
    fn back_from_lending_it_has_its_cooldown_to_show_a_frame() {
        let facts = GiveUp { automatic: true, generated_once: false, helper: false, own_path: true };
        let t = std::time::Instant::now();
        let at = |ms: u64| t + std::time::Duration::from_millis(ms);
        let mut state = State::default();
        // Three cycles with the focus, then five seconds without it.
        let cycles = (0..STUCK_AFTER * STUCK_TRIES).filter(|&i| act(&mut state, 1, 0, true, at(u64::from(i) * 50), facts, true, true) != Act::Nothing);
        assert_eq!(cycles.count(), STUCK_TRIES as usize);
        let from = u64::from(STUCK_AFTER * STUCK_TRIES) * 50;
        assert_eq!(act(&mut state, 1, 0, false, at(from), facts, true, true), Act::Nothing);
        assert_eq!(act(&mut state, 1, 0, false, at(from + 5000), facts, true, true), Act::Lend);
        // Half a minute lent, with DLSS-G off: the focus seen back there.
        state.unfocused = false;
        let back = from + 35_000;
        woken(&mut state, at(back));
        let mut given_up = None;
        for i in 0..2000 {
            match act(&mut state, 1, 0, true, at(back + i * 50), facts, true, true) {
                Act::Nothing => {}
                done => {
                    given_up = Some((i * 50, done));
                    break;
                }
            }
        }
        // Its cooldown to show one frame, and no more.
        assert_eq!(given_up, Some((STUCK_COOLDOWN.as_millis() as u64, Act::GiveUp { keep: true })));
    }

    #[test]
    fn it_gives_way_where_it_is_never_on_though_the_inputs_are_there() {
        let mut state = State { had_inputs: true, ..State::default() };
        let run = |state: &mut State, n: u32, wanted: u32, cycle: bool| (0..n).any(|_| never_on(state, wanted, cycle));
        assert!(!run(&mut state, NEVER_ON_AFTER - 1, 1, false));
        // Loads and menus, and the off present of a cycle: neither counted
        // nor a new start.
        state.had_inputs = false;
        assert!(!run(&mut state, 5000, 1, false));
        state.had_inputs = true;
        assert!(!run(&mut state, 5000, 1, true));
        assert!(run(&mut state, 1, 1, false));
        // On once, or turned off in the menu: from the start again.
        for (on, wanted) in [(true, 1), (false, 0)] {
            state.on = on;
            assert!(!never_on(&mut state, wanted, false));
            state.on = false;
            assert!(!run(&mut state, NEVER_ON_AFTER - 1, 1, false));
            assert!(run(&mut state, 1, 1, false));
        }
    }

    #[test]
    fn it_gives_way_without_the_focus_only_after_a_while_in_a_row() {
        let t = std::time::Instant::now();
        let at = |s: u64| t + std::time::Duration::from_secs(s);
        let mut state = State::default();
        assert!(!out_of_sight(&mut state, 1, false, at(0)));
        assert!(!out_of_sight(&mut state, 1, false, at(4)));
        assert!(out_of_sight(&mut state, 1, false, at(5)));
        // The focus, or a generated frame, starts it anew.
        for (n, (shown, focused)) in [(1, true), (2, false)].into_iter().enumerate() {
            let at = |s: u64| at(100 * n as u64 + s);
            assert!(!out_of_sight(&mut state, shown, focused, at(31)));
            assert!(!out_of_sight(&mut state, 1, false, at(32)));
            assert!(!out_of_sight(&mut state, 1, false, at(36)));
            assert!(out_of_sight(&mut state, 1, false, at(37)));
        }
        // One that generated before lends too, and gives up never.
        let facts = GiveUp { automatic: true, generated_once: true, helper: false, own_path: true };
        assert!(lends(facts) && !gives_up(&Stuck::Rearm(0), facts));
        for other in [
            GiveUp { automatic: false, ..facts },
            GiveUp { helper: true, ..facts },
            GiveUp { own_path: false, ..facts },
        ] {
            assert!(!lends(other), "{other:?}");
        }
    }

    /// 2026-12-15, an RTX 4070 with the built-in unlocker: 3x was asked of a
    /// Streamline that reported 2x, refused, and 2x ran.
    #[test]
    fn no_more_is_asked_of_streamline_than_it_reports_but_with_an_external_unlocker() {
        assert_eq!(most_taken_with(1, 5, false), 1);
        assert_eq!(most_taken_with(5, 5, false), 5);
        assert_eq!(most_taken_with(5, 1, false), 1, "the gate of the model itself is shut");
        assert_eq!(most_taken_with(1, 5, true), 5);
        assert_eq!(most_taken_with(0, 0, false), 1);
    }

    #[test]
    fn only_an_answer_with_a_most_replaces_the_one_known() {
        let (ok, full, error) = (abi::RESULT_OK, abi::RESULT_WARN_OUT_OF_VRAM, -1);
        assert_eq!(native_reported(ok, 3, 0), 3);
        assert_eq!(native_reported(full, 3, 0), 3);
        assert_eq!(native_reported(full, 0, 3), 3);
        assert_eq!(native_reported(error, 0, 3), 3);
        assert_eq!(native_reported(error, 0, 0), 0);
        assert_eq!(native_reported(ok, 1, 3), 1, "a true 2x is believed");
    }

    #[test]
    fn nothing_is_told_streamline_while_frame_generation_stays_off() {
        assert!(idle(0, &State::default()));
        assert!(!idle(1, &State::default()));
        assert!(!idle(0, &State { on: true, ..Default::default() }), "it is turned off first");
    }

    #[test]
    fn no_try_is_spent_without_the_focus_and_its_return_rearms_at_once() {
        let t = std::time::Instant::now();
        let mut state = State::default();
        for _ in 0..STUCK_AFTER * 3 {
            assert_eq!(stuck_step(&mut state, 1, false, false, t), Stuck::Fine);
        }
        assert_eq!((state.stuck, state.tries), (0, 0));
        state.tries = STUCK_TRIES;
        assert_eq!(stuck_step(&mut state, 1, true, true, t), Stuck::Regained);
        assert_eq!((state.stuck, state.tries, state.last_retry), (0, 0, None));
    }

    /// What the frames tagged for DLSS-G name is not held once frame generation is off.
    #[test]
    fn the_frames_kept_go_when_frame_generation_is_turned_off() {
        let mut state = State { kept: vec![Box::new(1), Box::new(2)], ..State::default() };
        let_inputs_go(&mut state);
        assert!(state.kept.is_empty());
        let text = include_str!("slfg.rs").replace("\r\n", "\n");
        let present = &text[text.find("pub(crate) fn before_present(").expect("before_present")..];
        let present = &present[..present.find("\n}\n").expect("its end")];
        assert_eq!(present.matches("let_inputs_go(state);").count(), 2, "off already, and turned off at this present");
    }

    #[test]
    fn kept_limit_scales_with_swapchain_buffers_and_saturates() {
        assert_eq!(kept_limit(0), 2);
        assert_eq!(kept_limit(2), 4);
        assert_eq!(kept_limit(4), 6);
        assert_eq!(kept_limit(u32::MAX), (u32::MAX as usize).saturating_add(2));
    }

    #[test]
    fn suppresses_only_wine_rsync_dynamic_mfg_noise() {
        assert!(is_wine_rsync_mfg_noise(
            "[20-14-47][streamline][error][tid:612][3s:687ms:391us]rsync.cpp:660[setDynamicMFGParams] RSYNC: setDynamicMFGParams failed with status 1"
        ));
        assert!(!is_wine_rsync_mfg_noise(
            "generic.cpp:1408[setReflexSyncFG] NvAPI_D3D_SetReflexSync(...) failed error -3"
        ));
        assert!(!is_wine_rsync_mfg_noise(
            "sl.dlss_g: DLSS Frame Generation present failed"
        ));
    }
}
