//! Microsoft PIX attaching to a running Leonida (`aftermath` feature,
//! `LEONIDA_PIX=1`; off by default).
//!
//! PIX can capture a process that loaded its GPU capturer before making its
//! first D3D12 device. With the switch, `WinPixGpuCapturer.dll` (and
//! `WinPixTimingCapturer.dll` when present) are loaded from the newest
//! installed PIX, `%ProgramFiles%\Microsoft PIX\<version>`, before the host
//! device is made. Nothing of PIX is in this repository; without the switch
//! nothing is loaded (the capturer hooks the device's calls).

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The installed PIX version folders that hold the GPU capturer, newest last
/// (their names are version numbers, which sort as text).
fn versions(root: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.join("WinPixGpuCapturer.dll").is_file()).collect())
        .unwrap_or_default();
    found.sort();
    found
}

fn load_one(path: &Path) -> bool {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a null-terminated path to a library of an installed PIX.
    !unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(wide.as_ptr()) }.is_null()
}

/// Before the host device is made.
pub(crate) fn load() {
    if std::env::var_os("LEONIDA_PIX").is_none_or(|v| v != "1") {
        return;
    }
    let root = std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Microsoft PIX"));
    let Some(newest) = root.as_deref().map(versions).and_then(|mut v| v.pop()) else {
        tracing::warn!("PIX: LEONIDA_PIX=1 but no installed PIX with WinPixGpuCapturer.dll was found");
        return;
    };
    let gpu = load_one(&newest.join("WinPixGpuCapturer.dll"));
    let timing = newest.join("WinPixTimingCapturer.dll");
    let timing = timing.is_file() && load_one(&timing);
    tracing::info!(folder = %newest.display(), gpu, timing, "PIX: capturers loaded; PIX can attach to this process");
}
