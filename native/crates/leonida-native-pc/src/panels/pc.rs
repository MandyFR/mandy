//! What this PC runs.

/// The Windows build (`CurrentBuildNumber`).
pub(crate) fn windows_build() -> Option<u32> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, value) = (wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), wide("CurrentBuildNumber"));
    let mut out = [0u16; 32];
    let mut bytes = std::mem::size_of_val(&out) as u32;
    // SAFETY: NUL-terminated names and room for a short string.
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), out.as_mut_ptr().cast(), &mut bytes)
    };
    if status != 0 {
        return None;
    }
    let len = out.iter().position(|&c| c == 0).unwrap_or(out.len());
    String::from_utf16_lossy(&out[..len]).trim().parse().ok()
}

/// Whether we run under Wine (ntdll exports `wine_get_version`).
pub(crate) fn on_wine() -> bool {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    // SAFETY: plain lookups in ntdll, always loaded.
    unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

/// Whether that is Wine on a Mac: its ntdll says what system it runs on. (After WinMac's `wine_darwin`: docs/credits.md.)
pub(crate) fn on_mac() -> bool {
    // (Asked with every message of the window's.)
    static MAC: std::sync::LazyLock<bool> = std::sync::LazyLock::new(wine_is_on_a_mac);
    *MAC
}

fn wine_is_on_a_mac() -> bool {
    use std::ffi::{CStr, c_char};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    type HostVersion = unsafe extern "C" fn(*mut *const c_char, *mut *const c_char);
    // SAFETY: a plain lookup in ntdll, always loaded; Wine's function (cdecl) sets both pointers to strings that stay: the system's name and release.
    unsafe {
        let Some(host) = GetProcAddress(GetModuleHandleA(c"ntdll.dll".as_ptr().cast()), c"wine_get_host_version".as_ptr().cast()) else { return false };
        let host: HostVersion = std::mem::transmute(host);
        let (mut system, mut release) = (std::ptr::null(), std::ptr::null());
        host(&mut system, &mut release);
        !system.is_null() && CStr::from_ptr(system) == c"Darwin"
    }
}
