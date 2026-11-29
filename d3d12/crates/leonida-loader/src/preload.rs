//! Leonida: host DLLs a run loads before anything else of its own (`LEONIDA_PRELOAD_DLLS`).
//!
//! For proxy DLLs that expect to come up with the program, such as a frame-generation mod's `version.dll`: nothing
//! in this process imports `version.dll` by name (checked 2026-11-29: `leonida.exe`, Streamline's DLLs, d3d12,
//! dxgi, D3D12Core, nvapi64 and the NVIDIA user-mode driver reach its functions through the
//! `api-ms-win-core-version` sets, if at all), so one put beside the executable is never loaded by itself.

/// The paths of the DLLs to load, separated as in `PATH` (`;`).
pub const PRELOAD_DLLS_ENV: &str = "LEONIDA_PRELOAD_DLLS";

/// Loads every DLL [`PRELOAD_DLLS_ENV`] names, in order, and says how each went: one that does not load is
/// reported and skipped. Called by `run` before the host GPU is made.
pub fn preload_dlls() {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    let Some(list) = std::env::var_os(PRELOAD_DLLS_ENV) else {
        return;
    };
    for path in std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()) {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is a NUL-terminated path of a DLL the user asked to be loaded into this process.
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            tracing::warn!(
                path = %path.display(),
                error = %std::io::Error::last_os_error(),
                "preloaded DLL did not load ({})",
                PRELOAD_DLLS_ENV
            );
        } else {
            tracing::info!(path = %path.display(), "preloaded DLL ({})", PRELOAD_DLLS_ENV);
        }
    }
}
