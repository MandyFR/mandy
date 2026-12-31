//! VIrage's mapped-title ABI, the same from v0.7.2 to v1.1.1. The benchmark runner supplies the DLL for this process.

use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path, sync::OnceLock};

use anyhow::{Context, Result, ensure};
use leonida_loader::LoadedImage;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LoadLibraryExW,
};

#[repr(C)]
struct TitleInfo {
    struct_size: u32,
    version: u32,
    image_base: *mut c_void,
    image_size: u64,
    exe_path: *const u16,
}

type MappedTitle = unsafe extern "C" fn(*const TitleInfo) -> i32;
static CALLBACK: OnceLock<MappedTitle> = OnceLock::new();

/// Acknowledge the DLL before Mandy's first-start preparation. VIrage waits only 90 seconds for that handshake.
pub fn load() -> Result<()> {
    let Some(path) = std::env::var_os("LEONIDA_BENCHMARK_DLL") else {
        return Ok(());
    };
    let run = std::env::var_os("BENCHMARK_RUN_DIR").context("VIrage run directory is missing")?;
    let path = Path::new(&path);
    ensure!(
        path.is_absolute() && path == Path::new(&run).join("virage.dll"),
        "Expected the VIrage DLL in its own run directory"
    );
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // VIrage installs callbacks that remain live for the duration of the process.
    let dll = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
    };
    ensure!(
        !dll.is_null(),
        "Loading VIrage: {}",
        std::io::Error::last_os_error()
    );
    // Upstream exports the same callback under Victory and Kelvaroq's names.
    let entry = unsafe { GetProcAddress(dll, c"kelvaroq_on_title_mapped".as_ptr().cast()) }
        .context("The installed VIrage DLL does not export the mapped-title callback")?;
    // This export has the signature of VIrage's public mapped-title callback.
    let callback: MappedTitle = unsafe { std::mem::transmute(entry) };
    ensure!(CALLBACK.set(callback).is_ok(), "VIrage was already loaded");
    std::fs::write(
        Path::new(&run).join("virage-loaded.txt"),
        "Loaded by Mandy, waiting for the mapped title\n",
    )
    .context("Acknowledging VIrage to the benchmark runner")?;
    Ok(())
}

pub fn title_mapped(exe: &Path, image: &LoadedImage) -> Result<()> {
    let Some(callback) = CALLBACK.get() else {
        return Ok(());
    };
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let info = TitleInfo {
        struct_size: std::mem::size_of::<TitleInfo>() as u32,
        version: 1,
        image_base: image.base() as *mut c_void,
        image_size: u64::from(image.info().size_of_image),
        exe_path: exe.as_ptr(),
    };
    // The title image is mapped and its imports are bound. The title thread has yet to start.
    let status = unsafe { callback(&info) };
    ensure!(
        status == 0,
        "VIrage refused this mapped title (code {status})"
    );
    Ok(())
}
