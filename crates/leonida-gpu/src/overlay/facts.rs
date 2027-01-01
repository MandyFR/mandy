//! What the F3 overlay (`super::pill`, `super::panel`) shows beside the
//! renderer's own counters, read from the system as it is: the file versions
//! of the DLSS and FidelityFX libraries loaded, the processor's use and the
//! PC's memory. Nothing is guessed: what cannot be read is `None`
//! and not shown.

use std::sync::OnceLock;

use leonida_menu::hud::Tech;

/// The file version of the module `name` loaded in this process, or `None`
/// (not loaded, or no version resource).
pub(crate) fn dll_version(name: &str) -> Option<[u16; 4]> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: plain queries into buffers of our own, as large as they say.
    // `GetModuleHandleW` takes no reference: a module unloaded meanwhile
    // makes `GetModuleFileNameW` give 0, which is checked. The pointer
    // `VerQueryValueW` gives points into `data`, alive while it is read.
    unsafe {
        let module = GetModuleHandleW(wide.as_ptr());
        if module.is_null() {
            return None;
        }
        let mut path = vec![0u16; 1024];
        let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
        if n == 0 || n >= path.len() {
            return None;
        }
        path.truncate(n);
        path.push(0);
        let mut handle = 0;
        let size = GetFileVersionInfoSizeW(path.as_ptr(), &mut handle);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let root: Vec<u16> = "\\".encode_utf16().chain(Some(0)).collect();
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let fixed = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        let (ms, ls) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
        Some([(ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16])
    }
}

/// [`dll_version`], kept once read (a loaded library does not change).
fn kept(slot: &'static OnceLock<[u16; 4]>, name: &str) -> Option<[u16; 4]> {
    if let Some(v) = slot.get() {
        return Some(*v);
    }
    let v = dll_version(name)?;
    Some(*slot.get_or_init(|| v))
}

/// DLSS super resolution as loaded (`nvngx_dlss.dll`).
pub(super) fn dlss() -> Tech {
    static V: OnceLock<[u16; 4]> = OnceLock::new();
    Tech {
        family: "DLSS",
        version: kept(&V, "nvngx_dlss.dll"),
    }
}

/// DLSS frame generation as loaded (`nvngx_dlssg.dll`).
pub(super) fn dlss_g() -> Tech {
    static V: OnceLock<[u16; 4]> = OnceLock::new();
    Tech {
        family: "DLSS",
        version: kept(&V, "nvngx_dlssg.dll"),
    }
}

/// FSR frame generation as it runs: the version of the generator FidelityFX
/// made for the last context, else the DLL's. The DLL holds the generators of
/// more than one FSR generation, so its own version does not say which runs.
pub(super) fn fsr_fg() -> Tech {
    static V: OnceLock<[u16; 4]> = OnceLock::new();
    let made = crate::dlssfg::fsr_runs().and_then(|name| provider_version(&name));
    Tech {
        family: "FSR",
        version: made.or_else(|| kept(&V, "amd_fidelityfx_framegeneration_dx12.dll")),
    }
}

/// The version of the FSR upscaler AMD's runtime runs (`[3, 1, 4, 0]`), once
/// it named one.
pub(super) fn fsr_version() -> Option<[u16; 4]> {
    crate::fsr::version(crate::ffx::Library::Amd).and_then(|name| provider_version(&name))
}

/// "3.1.5" (a FidelityFX provider's version name) as `[3, 1, 5, 0]`; `None`
/// for anything else.
fn provider_version(name: &str) -> Option<[u16; 4]> {
    let mut v = [0u16; 4];
    let mut parts = name.trim().split('.');
    for slot in v.iter_mut() {
        match parts.next() {
            Some(p) => *slot = p.parse().ok()?,
            None => break,
        }
    }
    (parts.next().is_none() && v[0] > 0).then_some(v)
}

/// The processor's use since the last call, by every program of the PC
/// together, as a share (0 to 1) of all its cores.
#[derive(Default)]
pub(super) struct Cpu {
    last: Option<(u64, u64)>,
}

impl Cpu {
    pub(super) fn sample(&mut self) -> Option<f64> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetSystemTimes;
        let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let zero = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        // SAFETY: a plain query into our structures.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return None;
        }
        // The system's kernel time counts its idle time too.
        let now = (t(kernel) + t(user), t(idle));
        let before = self.last.replace(now)?;
        let total = now.0.saturating_sub(before.0).max(1) as f64;
        let idle = now.1.saturating_sub(before.1) as f64;
        Some((1.0 - idle / total).clamp(0.0, 1.0))
    }
}

/// The PC's memory: physical total and free, and commit (RAM and page file)
/// left, in bytes.
pub(crate) fn memory() -> Option<[u64; 3]> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a plain query into our structure, its length set as asked.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then_some([
            m.ullTotalPhys,
            m.ullAvailPhys,
            m.ullAvailPageFile + crate::page_file::held(),
        ])
    }
}

/// Bytes as GB.
pub(super) fn gb(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_system_library_has_a_version_and_a_missing_one_none() {
        let v = dll_version("kernel32.dll").expect("kernel32 is loaded and versioned");
        assert!(v[0] >= 6, "{v:?}");
        assert_eq!(dll_version("not_a_loaded_library_leonida.dll"), None);
    }

    #[test]
    fn provider_names_read_as_versions() {
        assert_eq!(provider_version("3.1.5"), Some([3, 1, 5, 0]));
        assert_eq!(provider_version("4.0.2"), Some([4, 0, 2, 0]));
        assert_eq!(provider_version("?"), None);
        assert_eq!(provider_version(""), None);
        assert_eq!(provider_version("1.2.3.4.5"), None);
    }

    #[test]
    fn the_processors_use_comes_from_the_second_sample_on() {
        let mut cpu = Cpu::default();
        assert!(cpu.sample().is_none());
        let mut spin = 0u64;
        for i in 0..5_000_000u64 {
            spin = spin.wrapping_add(i * i);
        }
        std::hint::black_box(spin);
        assert!((0.0..=1.0).contains(&cpu.sample().unwrap()));
    }

    #[test]
    fn the_pc_has_memory() {
        let [total, free, _] = memory().unwrap();
        assert!(total > free && total > 1 << 30);
    }
}
