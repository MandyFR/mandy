//! GPU crash dumps from NVIDIA's driver (`aftermath` feature,
//! `LEONIDA_AFTERMATH=<folder>`; off by default).
//!
//! The run loses the host device now and then, and DRED says little about
//! why on NVIDIA cards. The driver itself can record the fault (its kind,
//! the address, the resource, the shaders running) and hand it over as a
//! dump that Nsight Graphics opens. That needs NVIDIA's Aftermath library,
//! `GFSDK_Aftermath_Lib.x64.dll` from the Aftermath SDK, which the user puts
//! beside the program or names the folder of in `LEONIDA_AFTERMATH_PATH`:
//! it is never part of this repository.
//!
//! What lands in the folder for a fault: `leonida-<pid>-<seconds>.nv-gpudmp`
//! and, for its shaders, `<identifier>.nvdbg` (Nsight reads them together).
//! The calls follow the SDK's C header for API version 0x21B. Asked of the
//! driver: resource tracking and the shaders' debug information, nothing
//! that changes what the card runs. Skipped under Wine, whose D3D12 is not
//! NVIDIA's driver.

use std::ffi::{CStr, c_char, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D12::ID3D12Device;
use windows::core::Interface;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress, LoadLibraryW};

/// The header's API version; the library checks it on every call.
const VERSION: u32 = 0x21B;

/// Watch D3D12 devices.
const WATCH_D3D: u32 = 1;
/// Hand the shaders' debug information over only when a dump is made.
const DEFER_SHADER_INFO: u32 = 1;
/// Device features: resource tracking (2) and shader debug information (8).
const DEVICE_FEATURES: u32 = 2 | 8;
/// Description key of the application's name.
const APPLICATION_NAME: u32 = 1;

/// The dump states the wait tells apart.
mod status {
    pub(super) const NOT_STARTED: u32 = 0;
    pub(super) const COLLECTING_FAILED: u32 = 2;
    pub(super) const FINISHED: u32 = 4;
}

type BytesCallback = unsafe extern "C" fn(*const c_void, u32, *mut c_void);
type AddText = unsafe extern "C" fn(u32, *const c_char);
type DescribeCallback = unsafe extern "C" fn(AddText, *mut c_void);
type EnableDumps = unsafe extern "C" fn(
    u32,
    u32,
    u32,
    Option<BytesCallback>,
    Option<BytesCallback>,
    Option<DescribeCallback>,
    *const c_void,
    *mut c_void,
) -> u32;
type InitDevice = unsafe extern "C" fn(u32, u32, *mut c_void) -> u32;
type DumpStatus = unsafe extern "C" fn(*mut u32) -> u32;
type ShaderInfoId = unsafe extern "C" fn(u32, *const c_void, u32, *mut [u64; 2]) -> u32;

/// What is kept once dumps are on.
struct Driver {
    folder: PathBuf,
    init_device: InitDevice,
    dump_status: DumpStatus,
    shader_info_id: ShaderInfoId,
}

static DRIVER: OnceLock<Driver> = OnceLock::new();

/// The library's results: failures are `0xBAD0_xxxx`.
fn succeeded(result: u32) -> bool {
    result >> 20 != 0xBAD
}

/// The folder `LEONIDA_AFTERMATH` names.
fn asked_folder() -> Option<PathBuf> {
    std::env::var_os("LEONIDA_AFTERMATH").filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn under_wine() -> bool {
    // SAFETY: plain lookups in ntdll, which every process has.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

/// An export of `module` as the function type `F` the header gives it.
///
/// # Safety
/// `F` must be the export's real signature, a function pointer type.
unsafe fn export<F: Copy>(module: HMODULE, name: &CStr) -> Option<F> {
    // SAFETY: a loaded module and a null-terminated name.
    let found = unsafe { GetProcAddress(module, name.as_ptr().cast()) }?;
    assert_eq!(size_of::<F>(), size_of_val(&found));
    // SAFETY: the caller vouches for the type; both are function pointers.
    Some(unsafe { std::mem::transmute_copy::<_, F>(&found) })
}

/// Before the host device is made: loads the library and turns dumps on.
pub(crate) fn enable() {
    let Some(folder) = asked_folder() else { return };
    if under_wine() {
        tracing::warn!("AFTERMATH: not under Wine (its D3D12 is not NVIDIA's driver); off");
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&folder) {
        tracing::warn!(folder = %folder.display(), error = %e, "AFTERMATH: no folder for the dumps; off");
        return;
    }
    let library = std::env::var_os("LEONIDA_AFTERMATH_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("GFSDK_Aftermath_Lib.x64.dll");
    let wide: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a null-terminated path.
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        tracing::warn!(
            library = %library.display(),
            "AFTERMATH: NVIDIA's library is not there (copy it from the Aftermath SDK beside the program, or name its \
             folder in LEONIDA_AFTERMATH_PATH); off"
        );
        return;
    }
    // SAFETY: each type is the one the SDK's header declares for that name.
    let found = unsafe {
        (
            export::<EnableDumps>(module, c"GFSDK_Aftermath_EnableGpuCrashDumps"),
            export::<InitDevice>(module, c"GFSDK_Aftermath_DX12_Initialize"),
            export::<DumpStatus>(module, c"GFSDK_Aftermath_GetCrashDumpStatus"),
            export::<ShaderInfoId>(module, c"GFSDK_Aftermath_GetShaderDebugInfoIdentifier"),
        )
    };
    let (Some(enable_dumps), Some(init_device), Some(dump_status), Some(shader_info_id)) = found else {
        tracing::warn!("AFTERMATH: the library lacks a function this build calls (another SDK version?); off");
        return;
    };
    // The callbacks read it: set before dumps can come.
    if DRIVER.set(Driver { folder, init_device, dump_status, shader_info_id }).is_err() {
        return;
    }
    // SAFETY: as the header declares it; the callbacks are plain functions.
    let result = unsafe {
        enable_dumps(
            VERSION,
            WATCH_D3D,
            DEFER_SHADER_INFO,
            Some(dump_written),
            Some(shader_info_written),
            Some(describe),
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if !succeeded(result) {
        tracing::warn!("AFTERMATH: the driver refused crash dumps ({result:#x}); off");
    }
}

/// The host device was just made: the driver's features on it.
pub(crate) fn initialize(device: &ID3D12Device) {
    let Some(driver) = DRIVER.get() else { return };
    // SAFETY: as the header declares it, with a live device.
    let result = unsafe { (driver.init_device)(VERSION, DEVICE_FEATURES, device.as_raw()) };
    if succeeded(result) {
        tracing::info!(folder = %driver.folder.display(), "AFTERMATH: on; a card fault is dumped to the folder");
    } else {
        tracing::warn!("AFTERMATH: the device refused its features ({result:#x}); a dump would have the fault alone");
    }
}

/// The device was removed: gives the driver time to write its dump before
/// the run ends. At most 20 s; 5 s if the driver never starts one (the
/// device went for some other reason than a card fault).
pub(crate) fn wait_dump() {
    let Some(driver) = DRIVER.get() else { return };
    let since = Instant::now();
    loop {
        let mut now = status::NOT_STARTED;
        // SAFETY: as the header declares it.
        if !succeeded(unsafe { (driver.dump_status)(&mut now) }) {
            return;
        }
        let waited = since.elapsed();
        match now {
            status::FINISHED => return,
            status::COLLECTING_FAILED => {
                tracing::error!("AFTERMATH: the driver failed to collect its dump");
                return;
            }
            status::NOT_STARTED if waited > Duration::from_secs(5) => {
                tracing::error!("AFTERMATH: the driver saw no card fault; no dump");
                return;
            }
            _ if waited > Duration::from_secs(20) => {
                tracing::error!("AFTERMATH: no whole dump after 20 s (state {now})");
                return;
            }
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// A slice of what the driver hands over.
///
/// # Safety
/// `data` is null or `len` readable bytes.
unsafe fn handed<'a>(data: *const c_void, len: u32) -> &'a [u8] {
    if data.is_null() {
        return &[];
    }
    // SAFETY: as the caller vouches.
    unsafe { std::slice::from_raw_parts(data.cast(), len as usize) }
}

unsafe extern "C" fn dump_written(data: *const c_void, len: u32, _: *mut c_void) {
    let Some(driver) = DRIVER.get() else { return };
    // SAFETY: the driver hands `len` bytes for the call.
    let bytes = unsafe { handed(data, len) };
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let file = driver.folder.join(format!("leonida-{}-{seconds}.nv-gpudmp", std::process::id()));
    match std::fs::write(&file, bytes) {
        Ok(()) => tracing::error!(file = %file.display(), "AFTERMATH: the card's fault is dumped; open it in Nsight Graphics"),
        Err(e) => tracing::error!(file = %file.display(), error = %e, "AFTERMATH: the dump could not be written"),
    }
}

unsafe extern "C" fn shader_info_written(data: *const c_void, len: u32, _: *mut c_void) {
    let Some(driver) = DRIVER.get() else { return };
    let mut id = [0u64; 2];
    // SAFETY: as the header declares it, on what the driver handed.
    if !succeeded(unsafe { (driver.shader_info_id)(VERSION, data, len, &mut id) }) {
        return;
    }
    // SAFETY: the driver hands `len` bytes for the call.
    let bytes = unsafe { handed(data, len) };
    let _ = std::fs::write(driver.folder.join(format!("{:016x}{:016x}.nvdbg", id[0], id[1])), bytes);
}

unsafe extern "C" fn describe(add: AddText, _: *mut c_void) {
    // SAFETY: the driver's function; a null-terminated text.
    unsafe { add(APPLICATION_NAME, c"leonida".as_ptr()) };
}
