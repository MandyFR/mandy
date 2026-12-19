//! NVIDIA NVAPI CPU-Visible VRAM (CVV) heaps for cards without D3D12 GPU upload heaps.
//!
//! `D3D12_FEATURE_DATA_D3D12_OPTIONS16::GPUUploadHeapSupported` requires WDDM 3.2 (Windows 11 24H2)
//! on Ampere+ (RTX 30/40/50) and is always reported as `false` on Turing (RTX 20), even when the
//! PCIe BAR1 / Resizable BAR aperture exceeds 256 MiB. NVAPI CVV (`NvAPI_D3D12_CreateHeap2` with
//! `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM = 1`, available since driver R465) provides an
//! independent CPU-visible VRAM path for those NVIDIA configurations.
//!
//! Opt-in via the F10 menu (`nvapi_cvv = on` in `settings.ini`, takes effect on next start) or
//! `LEONIDA_CVV=1` (off by default; when off, `nvapi64.dll` is not loaded and default behaviour is
//! unchanged).
//!
//! And NVIDIA's shader extension for `LEONIDA_RT_HIT_POSITIONS` (off by default, not loaded
//! unasked): whether the driver takes the call of a ray query's committed triangle's corners, and
//! the place of the extension's view while a pipeline of a program that calls it is made.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE, D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, D3D12_HEAP_DESC,
    D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
    ID3D12Device, ID3D12Heap,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, Interface, PCSTR, w};

/// Function IDs from NVIDIA's `nvapi_interface.h`.
const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_QUERY_CPU_VISIBLE_VIDMEM: u32 = 0x2632_2BC3;
const ID_CREATE_HEAP2: u32 = 0x924B_E9D6;

/// `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM` from `nvapi.h`.
const NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM: u32 = 1;

/// Stock non-ReBAR RTX 20/30 cards report 200-256 MiB of CVV; only treat CVV as a
/// Resizable-BAR-class mapped VRAM pool when the aperture exceeds 256 MiB.
pub(crate) const MIN_EXPANDED_BAR_BYTES: u64 = 256 << 20;

/// Whether CVV was requested via `settings.ini` / F10 (`nvapi_cvv = on`) at boot.
static ASKED: AtomicBool = AtomicBool::new(false);

/// Live status line for the F10 settings menu.
static STATUS: Mutex<Option<String>> = Mutex::new(None);

/// Sets whether NVAPI CVV is requested for this run (called by `leonida-hle::settings::load`
/// before D3D12 device initialization). Off by default.
pub fn ask(on: bool) {
    ASKED.store(on, Ordering::Relaxed);
}

/// Records the probed mapped-card-memory backend status for the F10 menu.
pub(crate) fn note_status(text: impl Into<String>) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(text.into());
}

/// Current CVV status line shown in the F10 menu.
pub fn status() -> String {
    if let Some(s) = STATUS.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return s.clone();
    }
    if cvv_asked() {
        "enabled (awaiting GPU probe)".to_owned()
    } else {
        "off (default)".to_owned()
    }
}

/// `NV_HEAP_PARAMS_V1` from `nvapi.h`.
#[repr(C)]
struct NvHeapParams {
    version: u32,
    nv_heap_flags: u32,
}

/// `MAKE_NVAPI_VERSION(NV_HEAP_PARAMS_V1, 1)`.
const NV_HEAP_PARAMS_VER1: u32 = (size_of::<NvHeapParams>() as u32) | (1 << 16);

const _: () = assert!(size_of::<NvHeapParams>() == 8);
const _: () = assert!(NV_HEAP_PARAMS_VER1 == 0x0001_0008);

type QueryInterfaceFn = unsafe extern "C" fn(u32) -> *mut c_void;
type InitializeFn = unsafe extern "C" fn() -> i32;
type QueryCvvFn = unsafe extern "C" fn(*mut c_void, *mut u64, *mut u64) -> i32;
type CreateHeap2Fn =
    unsafe extern "C" fn(*mut c_void, *const D3D12_HEAP_DESC, *const NvHeapParams, *const GUID, *mut *mut c_void) -> i32;

struct NvApi {
    query_cvv: QueryCvvFn,
    create_heap2: CreateHeap2Fn,
}

fn parse_env_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "yes" => Some(true),
        "0" | "off" | "false" | "no" => Some(false),
        _ => None,
    }
}

fn cvv_asked() -> bool {
    if let Ok(v) = std::env::var("LEONIDA_CVV")
        && let Some(parsed) = parse_env_bool(&v)
    {
        return parsed;
    }
    ASKED.load(Ordering::Relaxed)
}

/// Dynamically load `nvapi64.dll` from `System32` and initialise NVAPI once: its
/// `nvapi_QueryInterface`. The module handle is intentionally kept loaded for the lifetime of the
/// process. Loaded only by a feature that asks for it (CVV, `LEONIDA_RT_HIT_POSITIONS`).
fn query_interface() -> Option<QueryInterfaceFn> {
    static QI: OnceLock<Option<QueryInterfaceFn>> = OnceLock::new();
    *QI.get_or_init(|| {
        // SAFETY: `LoadLibraryExW` with `LOAD_LIBRARY_SEARCH_SYSTEM32` and a NUL-terminated static
        // wide literal; `GetProcAddress` with a NUL-terminated ASCII literal. Function pointers are
        // checked for null before transmuting to the exact signatures published in `nvapi.h`.
        unsafe {
            let dll = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let qi_raw = GetProcAddress(dll, PCSTR::from_raw(c"nvapi_QueryInterface".as_ptr().cast()))?;
            let qi = std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryInterfaceFn>(qi_raw);
            let init_raw = qi(ID_INITIALIZE);
            if init_raw.is_null() {
                tracing::warn!("nvapi64.dll has no NvAPI_Initialize");
                return None;
            }
            let init = std::mem::transmute::<*mut c_void, InitializeFn>(init_raw);
            let init_status = init();
            if init_status != 0 {
                tracing::warn!(status = init_status, "NvAPI_Initialize failed");
                return None;
            }
            Some(qi)
        }
    })
}

/// NVAPI's CVV entry points ([`query_interface`]).
fn api() -> Option<&'static NvApi> {
    static API: OnceLock<Option<NvApi>> = OnceLock::new();
    API.get_or_init(|| {
        let qi = query_interface()?;
        // SAFETY: the IDs name the entry points whose signatures `QueryCvvFn` and `CreateHeap2Fn`
        // give; each pointer is checked for null before it is transmuted.
        unsafe {
            let query_raw = qi(ID_QUERY_CPU_VISIBLE_VIDMEM);
            let heap2_raw = qi(ID_CREATE_HEAP2);
            if query_raw.is_null() || heap2_raw.is_null() {
                tracing::warn!("nvapi64.dll is missing required CVV entry points");
                return None;
            }
            Some(NvApi {
                query_cvv: std::mem::transmute::<*mut c_void, QueryCvvFn>(query_raw),
                create_heap2: std::mem::transmute::<*mut c_void, CreateHeap2Fn>(heap2_raw),
            })
        }
    })
    .as_ref()
}

/// Align a requested byte size up to D3D12's 64 KiB placement alignment (at least one alignment unit).
fn heap_size_bytes(size: u64) -> Option<u64> {
    let align = u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT);
    size.max(1).checked_next_multiple_of(align)
}

/// Whether a reported CVV total represents an expanded BAR1 aperture (> 256 MiB).
pub(crate) fn has_expanded_bar(total: u64) -> bool {
    total > MIN_EXPANDED_BAR_BYTES
}

/// Total bytes of NVAPI CPU-visible video memory reported for `device`, cached once per process.
/// Opt-in via F10 (`nvapi_cvv = on`) or `LEONIDA_CVV=1`.
pub(crate) fn cpu_visible_vidmem(device: &ID3D12Device) -> Option<u64> {
    static TOTAL: OnceLock<Option<u64>> = OnceLock::new();
    *TOTAL.get_or_init(|| {
        if !cvv_asked() {
            return None;
        }
        let api = api()?;
        let mut total = 0u64;
        let mut free = 0u64;
        // SAFETY: `device.as_raw()` is a live `ID3D12Device` pointer and `total`/`free` are valid
        // writable out-parameters matching `NvAPI_D3D12_QueryCpuVisibleVidmem`.
        let status = unsafe { (api.query_cvv)(device.as_raw(), &raw mut total, &raw mut free) };
        if status != 0 || total == 0 {
            tracing::warn!(status, total, "NvAPI_D3D12_QueryCpuVisibleVidmem unavailable");
            return None;
        }
        tracing::info!(
            total_mib = total >> 20,
            free_mib = free >> 20,
            "NVAPI CPU-visible vidmem"
        );
        Some(total)
    })
}

/// Create a CPU-visible VRAM heap via `NvAPI_D3D12_CreateHeap2` (`CUSTOM` + `WRITE_COMBINE` + `L0`,
/// which honours `NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM` while permitting UAV + `COMMON`).
pub(crate) fn create_cpu_visible_heap(device: &ID3D12Device, size: u64) -> windows::core::Result<ID3D12Heap> {
    let api = api().ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    let bytes = heap_size_bytes(size).ok_or_else(|| windows::core::Error::from(E_INVALIDARG))?;
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: bytes,
        Properties: D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        },
        Alignment: u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT),
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let params = NvHeapParams {
        version: NV_HEAP_PARAMS_VER1,
        nv_heap_flags: NV_D3D12_HEAP_FLAG_CPUVISIBLE_VIDMEM,
    };
    let iid = ID3D12Heap::IID;
    let mut raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: `device.as_raw()` is a live `ID3D12Device`; `desc`, `params` and `iid` point to valid
    // structures for the duration of the call. On success (`status == 0` and non-null `raw`), NVAPI
    // returns an owning COM reference to `ID3D12Heap`, which `from_raw` adopts.
    let status = unsafe { (api.create_heap2)(device.as_raw(), &raw const desc, &raw const params, &raw const iid, &raw mut raw) };
    if status != 0 || raw.is_null() {
        tracing::warn!(status, bytes, "NvAPI_D3D12_CreateHeap2 failed");
        return Err(windows::core::Error::from(E_FAIL));
    }
    // SAFETY: `raw` is a non-null owning `ID3D12Heap` COM pointer returned by `CreateHeap2`.
    Ok(unsafe { ID3D12Heap::from_raw(raw) })
}

/// `NvAPI_D3D12_IsNvShaderExtnOpCodeSupported(ID3D12Device*, NvU32 opCode, bool* pSupported)`.
const ID_IS_EXTENSION_CALL_SUPPORTED: u32 = 0x3DFA_CEC8;
/// `NvAPI_D3D12_SetNvShaderExtnSlotSpaceLocalThread(IUnknown*, NvU32 uavSlot, NvU32 uavSpace)`:
/// the place of the shader extension's view for the pipelines this thread makes; slot `!0`
/// forgets it.
const ID_SET_EXTENSION_PLACE: u32 = 0x43D8_67C0;

type IsExtensionCallSupportedFn = unsafe extern "C" fn(*mut c_void, u32, *mut u8) -> i32;
type SetExtensionPlaceFn = unsafe extern "C" fn(*mut c_void, u32, u32) -> i32;

/// NVAPI's entry points of the shader extension ([`query_interface`]); `None` where the driver
/// has either not.
struct Extension {
    supported: IsExtensionCallSupportedFn,
    place: SetExtensionPlaceFn,
}

fn extension() -> Option<&'static Extension> {
    static EXTENSION: OnceLock<Option<Extension>> = OnceLock::new();
    EXTENSION
        .get_or_init(|| {
            let qi = query_interface()?;
            // SAFETY: the IDs name the entry points whose signatures the two types give; each
            // pointer is checked for null before it is transmuted.
            unsafe {
                let supported = qi(ID_IS_EXTENSION_CALL_SUPPORTED);
                let place = qi(ID_SET_EXTENSION_PLACE);
                if supported.is_null() || place.is_null() {
                    return None;
                }
                Some(Extension {
                    supported: std::mem::transmute::<*mut c_void, IsExtensionCallSupportedFn>(supported),
                    place: std::mem::transmute::<*mut c_void, SetExtensionPlaceFn>(place),
                })
            }
        })
        .as_ref()
}

/// Whether `LEONIDA_RT_HIT_POSITIONS` is turned on ([`leonida_shader::emit::sites::hit_positions`]):
/// asked, on an NVIDIA card (not under Wine) that takes ray queries, whose driver says it takes
/// the shader extension's call of the committed triangle's corners (`supported`; `None`: no
/// NVAPI or no such entry point).
fn takes_hit_positions(asked: bool, nvidia: bool, wine: bool, ray_queries: bool, supported: Option<bool>) -> bool {
    asked && nvidia && !wine && ray_queries && supported == Some(true)
}

/// `LEONIDA_RT_HIT_POSITIONS`: asks NVAPI, on an NVIDIA card (`nvidia`) that takes ray queries
/// (`ray_queries`), whether the driver takes the shader extension's call of the committed
/// triangle's corners, and tells the translator ([`leonida_shader::emit::sites::set_hit_positions`]).
/// Called once when the device is made, before any program is translated and before the
/// translation cache's key is made. Unasked (the default), NVAPI is not loaded for it and
/// nothing changes.
pub(crate) fn qualify_hit_positions(device: &ID3D12Device, nvidia: bool, ray_queries: bool) {
    use leonida_shader::emit::sites;
    if !sites::hit_positions_asked() {
        return;
    }
    let wine = crate::host::on_wine();
    let supported = (nvidia && !wine && ray_queries)
        .then(extension)
        .flatten()
        .and_then(|e| {
            let mut yes = 0u8;
            // SAFETY: `device` is a live `ID3D12Device`; `yes` a writable byte for the answer.
            let status = unsafe { (e.supported)(device.as_raw(), sites::EXTENSION_COMMITTED_POSITIONS, &raw mut yes) };
            (status == 0).then_some(yes != 0)
        });
    let on = takes_hit_positions(true, nvidia, wine, ray_queries, supported);
    sites::set_hit_positions(on);
    if on {
        tracing::info!(
            "LEONIDA_RT_HIT_POSITIONS: on: a ray query's hit triangle takes its own corners from the driver (NVIDIA \
             shader extension, call {}), not the copy of the positions (only the programs whose ray queries give the \
             corners are translated again)",
            sites::EXTENSION_COMMITTED_POSITIONS
        );
    } else {
        tracing::info!(
            nvidia,
            wine,
            ray_queries,
            driver_takes_it = ?supported,
            "LEONIDA_RT_HIT_POSITIONS: asked but off: the card's driver does not take the shader extension's call; \
             the copy of the positions as before"
        );
    }
}

/// While it lives, the pipelines this thread makes take the shader extension's view at
/// `u<EXTENSION_REGISTER>` in `EXTENSION_SPACE` ([`extension_place`]). Not `Send`: the driver
/// keeps the place per thread, and it is forgotten on the same thread.
pub(crate) struct ExtensionPlace<'a> {
    device: &'a ID3D12Device,
    place: SetExtensionPlaceFn,
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for ExtensionPlace<'_> {
    fn drop(&mut self) {
        // SAFETY: the device the place was set for, on the thread that set it.
        unsafe { (self.place)(self.device.as_raw(), u32::MAX, 0) };
    }
}

/// Tells the driver where the shader extension's view is for the pipelines this thread makes
/// until the guard is dropped: for a pipeline of a program that calls the extension
/// (`leonida_shader::emit::uses_extension`). `None` (and the pipeline made without it, which
/// the driver then refuses or runs without the call) where NVAPI has no such entry point or
/// the driver refuses.
pub(crate) fn extension_place(device: &ID3D12Device) -> Option<ExtensionPlace<'_>> {
    use leonida_shader::emit::sites::{EXTENSION_REGISTER, EXTENSION_SPACE};
    let e = extension()?;
    // SAFETY: `device` is a live `ID3D12Device`, held by the caller through the pipeline's making.
    let status = unsafe { (e.place)(device.as_raw(), EXTENSION_REGISTER, EXTENSION_SPACE) };
    if status != 0 {
        tracing::warn!(status, "NvAPI_D3D12_SetNvShaderExtnSlotSpaceLocalThread refused the extension's view");
        return None;
    }
    Some(ExtensionPlace { device, place: e.place, _thread: std::marker::PhantomData })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_params_layout_and_version_match_nvapi() {
        assert_eq!(size_of::<NvHeapParams>(), 8);
        assert_eq!(NV_HEAP_PARAMS_VER1, 0x0001_0008);
    }

    #[test]
    fn expanded_bar_requires_more_than_256_mib() {
        assert!(!has_expanded_bar(0));
        assert!(!has_expanded_bar(200 << 20));
        assert!(!has_expanded_bar(256 << 20));
        assert!(has_expanded_bar((256 << 20) + 1));
        assert!(has_expanded_bar(16 << 30));
    }

    #[test]
    fn heap_size_rounds_up_to_placement_alignment() {
        let align = u64::from(D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT);
        assert_eq!(heap_size_bytes(0), Some(align));
        assert_eq!(heap_size_bytes(1), Some(align));
        assert_eq!(heap_size_bytes(4096), Some(align));
        assert_eq!(heap_size_bytes(align), Some(align));
        assert_eq!(heap_size_bytes(align + 1), Some(2 * align));
        assert_eq!(heap_size_bytes(u64::MAX), None);
    }

    /// `LEONIDA_RT_HIT_POSITIONS` turns on only where asked, on an NVIDIA card not under Wine
    /// that takes ray queries and whose driver says it takes the call; every other case keeps
    /// the copy of the positions (the translation as before).
    #[test]
    fn hit_positions_only_where_the_driver_takes_the_call() {
        assert!(takes_hit_positions(true, true, false, true, Some(true)));
        assert!(!takes_hit_positions(false, true, false, true, Some(true)));
        assert!(!takes_hit_positions(true, false, false, true, Some(true)));
        assert!(!takes_hit_positions(true, true, true, true, Some(true)));
        assert!(!takes_hit_positions(true, true, false, false, Some(true)));
        assert!(!takes_hit_positions(true, true, false, true, Some(false)));
        assert!(!takes_hit_positions(true, true, false, true, None));
    }

    #[test]
    fn env_bool_parses_standard_tokens() {
        assert_eq!(parse_env_bool("1"), Some(true));
        assert_eq!(parse_env_bool("on"), Some(true));
        assert_eq!(parse_env_bool("0"), Some(false));
        assert_eq!(parse_env_bool("off"), Some(false));
        assert_eq!(parse_env_bool(""), None);
    }
}
