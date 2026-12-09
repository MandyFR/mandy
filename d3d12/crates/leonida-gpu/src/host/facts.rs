//! Leonida: what the styled F3 overlay (`super::hud`, `super::panel`) shows
//! beside the renderer's own counters, read from the system as it is: the
//! file versions of the DLSS and FidelityFX libraries loaded, the last
//! upscale's sizes, CPU use, the PC's memory, the processor's name and the
//! build. Nothing is guessed: what cannot be read is `None` and not shown.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use leonida_menu::hud::Tech;

/// The file version of the module `name` loaded in this process, or `None`
/// (not loaded, or no version resource).
pub(super) fn dll_version(name: &str) -> Option<[u16; 4]> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: plain queries into buffers of our own, as large as they say.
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
    Tech { family: "DLSS", version: kept(&V, "nvngx_dlss.dll") }
}

/// DLSS frame generation as loaded (`nvngx_dlssg.dll`, under Streamline).
pub(super) fn dlss_g() -> Tech {
    static V: OnceLock<[u16; 4]> = OnceLock::new();
    Tech { family: "DLSS", version: kept(&V, "nvngx_dlssg.dll") }
}

/// FSR frame generation as it runs: the version of the generator FidelityFX made ("3.1.5" on a card before
/// RDNA 4, "4.0.2" on RDNA 4), else the DLL's. The DLL (4.0.2 in AMD's SDK 2.4) holds both generators, so its
/// own version said FSR 4 on cards that run FSR 3.1.
pub(super) fn fsr_fg() -> Tech {
    static V: OnceLock<[u16; 4]> = OnceLock::new();
    let made = crate::fsr::generator_version().and_then(|name| provider_version(&name));
    Tech { family: "FSR", version: made.or_else(|| kept(&V, "amd_fidelityfx_framegeneration_dx12.dll")) }
}

/// "3.1.5" (a FidelityFX provider's version name) as `[3, 1, 5, 0]`; `None` for anything else.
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

/// Who made an upscale of ours (`crate::list::upscale`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ran {
    Dlss = 1,
    Stretch = 2,
    /// AMD's PC upscaler (`LEONIDA_UPSCALE=fsr4`).
    Fsr4 = 3,
}

/// The last upscale of ours: who made it ([`Ran`]), the scene's and the output's size. Noted only while F3 shows
/// something.
static UPSCALE: [AtomicU32; 5] = [const { AtomicU32::new(0) }; 5];
static WANTED: AtomicBool = AtomicBool::new(false);

/// Whether an upscale should note its sizes ([`note_upscale`]): one load.
#[inline]
pub(crate) fn upscale_wanted() -> bool {
    WANTED.load(Ordering::Relaxed)
}

pub(super) fn want_upscale(on: bool) {
    WANTED.store(on, Ordering::Relaxed);
}

/// An upscale was recorded by `by`, from `scene` to `output`.
pub(crate) fn note_upscale(by: Ran, scene: [u32; 2], output: [u32; 2]) {
    let values = [by as u32, scene[0], scene[1], output[0], output[1]];
    for (slot, v) in UPSCALE.iter().zip(values) {
        slot.store(v, Ordering::Relaxed);
    }
}

/// The last upscale noted: who made it, the scene's and the output's size. None: no upscale of ours (the title's
/// own runs), or none noted yet.
pub(super) fn upscale() -> Option<(Ran, [u32; 2], [u32; 2])> {
    let v: Vec<u32> = UPSCALE.iter().map(|a| a.load(Ordering::Relaxed)).collect();
    let by = match v[0] {
        1 => Ran::Dlss,
        2 => Ran::Stretch,
        3 => Ran::Fsr4,
        _ => return None,
    };
    Some((by, [v[1], v[2]], [v[3], v[4]]))
}

/// The version of the FSR provider AMD's PC upscaler runs (`[4, 1, 2, 0]`), once loaded.
pub(super) fn fsr4_version() -> Option<[u16; 4]> {
    crate::fsr4::picked().and_then(provider_version)
}

/// Whether a DLSS `preset` (`LEONIDA_DLSS_PRESET`) is one of DLSS 4.5's models (M, L).
pub(super) fn dlss_45(preset: &str) -> bool {
    matches!(preset.trim().to_ascii_uppercase().as_str(), "M" | "L")
}

/// Whether the title's own upscale is FidelityFX's FSR 3.1: on Series S, and on Series X when the launcher makes
/// the title upscale through it (`LEONIDA_FSR_UPSCALER=1`); else it is the title's own temporal upscaler.
pub(super) fn own_is_fsr(series_s: bool, fsr_upscaler: Option<&str>) -> bool {
    series_s || fsr_upscaler.is_some_and(|v| v.trim() == "1")
}

/// CPU use since the last call, as shares (0 to 1) of the whole PC: this
/// process's, and everything's.
#[derive(Default)]
pub(super) struct Cpu {
    last: Option<(u64, u64, u64)>,
}

impl Cpu {
    pub(super) fn sample(&mut self) -> Option<(f64, f64)> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut idle, mut kernel, mut user) = (zero, zero, zero);
        let (mut created, mut exited, mut pk, mut pu) = (zero, zero, zero, zero);
        // SAFETY: plain queries into our structures.
        let ok = unsafe {
            GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0
                && GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut pk, &mut pu) != 0
        };
        if !ok {
            return None;
        }
        // The system's kernel time counts its idle time too.
        let now = (t(kernel) + t(user), t(idle), t(pk) + t(pu));
        let before = self.last.replace(now)?;
        let total = now.0.saturating_sub(before.0).max(1) as f64;
        let busy = total - now.1.saturating_sub(before.1) as f64;
        let ours = now.2.saturating_sub(before.2) as f64;
        Some(((ours / total).clamp(0.0, 1.0), (busy / total).clamp(0.0, 1.0)))
    }
}

/// The PC's memory: physical total and free, and commit (RAM and page file) left, in bytes.
pub(super) fn memory() -> Option<[u64; 3]> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a plain query into our structure.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut m) != 0).then_some([m.ullTotalPhys, m.ullAvailPhys, m.ullAvailPageFile])
    }
}

/// The processor's name as Windows has it, and its logical processors.
pub(super) fn processor() -> &'static Option<(String, usize)> {
    static NAME: OnceLock<Option<(String, usize)>> = OnceLock::new();
    NAME.get_or_init(|| {
        use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
        let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (key, value) = (w("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w("ProcessorNameString"));
        let mut buffer = vec![0u16; 256];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: a plain query into our buffer of `bytes` bytes.
        let r = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if r != 0 {
            return None;
        }
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let name = String::from_utf16_lossy(&buffer[..len]).split_whitespace().collect::<Vec<_>>().join(" ");
        let threads = std::thread::available_parallelism().map_or(0, std::num::NonZero::get);
        Some((name, threads))
    })
}

/// The build: the branch and commit it was made from (`build.rs`), or the package's version.
pub(super) fn build() -> String {
    match option_env!("LEONIDA_BUILD_COMMIT").filter(|c| !c.is_empty()) {
        Some(commit) => commit.to_owned(),
        None => format!("v{}", env!("CARGO_PKG_VERSION")),
    }
}

/// Bytes as GB with one decimal.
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
    fn cpu_shares_come_from_the_second_sample_on() {
        let mut cpu = Cpu::default();
        assert!(cpu.sample().is_none());
        let mut spin = 0u64;
        for i in 0..5_000_000u64 {
            spin = spin.wrapping_add(i * i);
        }
        std::hint::black_box(spin);
        let (ours, all) = cpu.sample().unwrap();
        assert!((0.0..=1.0).contains(&ours) && (0.0..=1.0).contains(&all));
    }

    #[test]
    fn upscales_are_noted_as_given() {
        note_upscale(Ran::Fsr4, [1280, 720], [1920, 1080]);
        assert_eq!(upscale(), Some((Ran::Fsr4, [1280, 720], [1920, 1080])));
        note_upscale(Ran::Dlss, [1280, 720], [1920, 1080]);
        assert_eq!(upscale().map(|u| u.0), Some(Ran::Dlss));
        note_upscale(Ran::Stretch, [960, 540], [1920, 1080]);
        assert_eq!(upscale(), Some((Ran::Stretch, [960, 540], [1920, 1080])));
    }

    #[test]
    fn dlss_models_and_the_titles_own_upscaler_are_told_apart() {
        assert!(dlss_45("M") && dlss_45(" l ") && !dlss_45("K") && !dlss_45("") && !dlss_45("J"));
        assert!(own_is_fsr(true, None));
        assert!(own_is_fsr(false, Some("1")));
        assert!(!own_is_fsr(false, None) && !own_is_fsr(false, Some("0")));
    }

    #[test]
    fn the_pc_has_memory_and_a_processor() {
        let [total, free, _] = memory().unwrap();
        assert!(total > free && total > 1 << 30);
        assert!(processor().as_ref().is_some_and(|(n, t)| !n.is_empty() && *t > 0));
    }
}

#[cfg(test)]
mod fsr_version_tests {
    use super::provider_version;

    #[test]
    fn provider_names_read_as_versions() {
        assert_eq!(provider_version("3.1.5"), Some([3, 1, 5, 0]));
        assert_eq!(provider_version("4.0.2"), Some([4, 0, 2, 0]));
        assert_eq!(provider_version("?"), None);
        assert_eq!(provider_version(""), None);
        assert_eq!(provider_version("1.2.3.4.5"), None);
    }
}
