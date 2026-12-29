//! This PC as the recommended settings see it (`leonida_hle::settings::recommend`,
//! `leonida recommend`), read without making a D3D12 device: the card the
//! layer would take (its name, maker and own memory), the system memory, the
//! logical processors, the system (Windows 10 or 11, Wine or Proton, a Steam
//! Deck) and the desktop's display (size, refresh rate, HDR).
//!
//! Reads only. A read that fails leaves its field at "not known": an empty
//! name, zero, `None` or [`Vendor::Other`].
//!
//! The native engine's menu builds this file too (`native/crates/leonida-native-menu/src/lib.rs`): what is asked of
//! `crate` here has to be there as well.

/// The card's maker, by its PCI vendor id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl Vendor {
    pub const fn of(id: u32) -> Self {
        match id {
            0x10DE => Self::Nvidia,
            0x1002 | 0x1022 => Self::Amd,
            0x8086 => Self::Intel,
            _ => Self::Other,
        }
    }

    /// Its name in `leonida recommend`'s JSON.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Nvidia => "nvidia",
            Self::Amd => "amd",
            Self::Intel => "intel",
            Self::Other => "other",
        }
    }
}

/// The system leonida.exe runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows10,
    Windows11,
    /// Wine or Proton on Linux.
    Proton,
    /// Proton on a Steam Deck (its `SteamDeck=1`).
    SteamDeck,
    /// Wine on a Mac, whose card D3DMetal gives as an AMD one of no known model.
    Mac,
}

impl Os {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Windows10 => "Windows 10",
            Self::Windows11 => "Windows 11",
            Self::Proton => "Linux (Wine/Proton)",
            Self::SteamDeck => "Steam Deck",
            Self::Mac => "macOS",
        }
    }
}

/// The desktop's display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Display {
    pub width: u32,
    pub height: u32,
    /// 0 when not known.
    pub refresh_hz: u32,
    /// Windows' HDR is on for it.
    pub hdr: bool,
}

/// This PC, as far as it could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hardware {
    /// The card's name as its driver gives it; empty when none was found.
    pub gpu: String,
    pub vendor: Vendor,
    /// The card's own memory in MiB (0: not known, or none of its own).
    pub vram_mb: u64,
    /// The system memory in GiB, to the nearest (0: not known).
    pub ram_gb: u64,
    /// Logical processors (0: not known).
    pub threads: u32,
    pub os: Os,
    pub display: Option<Display>,
}

/// GiB of system memory from its bytes: the firmware keeps a little back,
/// so 16 GiB installed reads as 15.9 and is rounded up again.
pub const fn ram_gb_of(bytes: u64) -> u64 {
    (bytes + (1 << 29)) >> 30
}

/// Windows 11 by its build number (22000 and later).
pub const fn windows_of(build: u32) -> Os {
    if build >= 22000 {
        Os::Windows11
    } else {
        Os::Windows10
    }
}

#[cfg(windows)]
fn ram_bytes() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a zeroed MEMORYSTATUSEX with its length set, as the call asks.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `status` outlives the call.
    if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
        status.ullTotalPhys
    } else {
        0
    }
}

#[cfg(windows)]
fn os() -> Os {
    if crate::host::on_mac() {
        return Os::Mac;
    }
    if crate::host::on_wine() {
        let deck = std::env::var("SteamDeck").is_ok_and(|v| v.trim() == "1");
        return if deck { Os::SteamDeck } else { Os::Proton };
    }
    windows_build().map_or(Os::Windows10, windows_of)
}

/// Whether this is Windows 11, by its build number; false where that is not told.
#[cfg(windows)]
pub(crate) fn windows_11() -> bool {
    windows_build().is_some_and(|build| windows_of(build) == Os::Windows11)
}

/// The build number of Windows (Wine's own under Wine), `None` if it is not told.
#[cfg(windows)]
fn windows_build() -> Option<u32> {
    #[repr(C)]
    struct VersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut VersionInfo) -> i32;
    }
    let mut info = VersionInfo {
        size: size_of::<VersionInfo>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    // SAFETY: an OSVERSIONINFOW with its size set, only filled by the call.
    (unsafe { RtlGetVersion(&mut info) } == 0).then_some(info.build)
}

/// Asks Direct3D 12 for `GPU_UPLOAD` heaps where Windows does not offer them by itself: before
/// 11 24H2. Called before any device is made. Agility SDK 1.615 and later offer them there only
/// after this experimental feature is asked for; 1.614 did wherever developer mode was on. So a
/// PC with an older Windows, Resizable BAR and developer mode had none with the runtime we carry,
/// and every write in place in card memory took its slower way. Without developer mode Windows
/// refuses the ask and nothing changes. `system_runtime`: Windows' own D3D12 runtime was chosen,
/// which knows no such feature. What was answered, for one line at the start: nothing where it
/// was not asked.
/// Adapted from a GPL-3.0-or-later port (docs/credits.md).
#[cfg(windows)]
pub fn ask_for_upload_heaps(system_runtime: bool) -> Option<String> {
    use windows::Win32::Graphics::Direct3D12::D3D12EnableExperimentalFeatures;
    /// `D3D12GPUUploadHeapsOnUnsupportedOS` of `d3d12.h`.
    const ON_UNSUPPORTED_OS: windows::core::GUID = windows::core::GUID::from_u128(0x45dc51f3_767f_4588_b206_0baa2b16fbae);
    let build = windows_build()?;
    if !asks_for_upload_heaps(build, crate::host::on_wine(), system_runtime) {
        return None;
    }
    // SAFETY: one feature id, which takes no configuration.
    let asked = unsafe { D3D12EnableExperimentalFeatures(1, &ON_UNSUPPORTED_OS, None, None) };
    Some(match asked {
        Ok(()) => format!("D3D12 runtime: GPU upload heaps asked for (Windows build {build})"),
        Err(e) => format!(
            "D3D12 runtime: no GPU upload heaps on Windows build {build} ({:#010x}): they need developer mode there",
            e.code().0
        ),
    })
}

/// Whether [`ask_for_upload_heaps`] asks: on Windows itself before build 26100 (11 24H2), with the
/// runtime we carry.
fn asks_for_upload_heaps(build: u32, wine: bool, system_runtime: bool) -> bool {
    build < 26_100 && !wine && !system_runtime
}

/// A display's mode, by its GDI name (`\\.\DISPLAY2`), the primary one's
/// without: width, height and refresh rate (0 when not known; Windows gives
/// 1 for "the hardware's default").
#[cfg(windows)]
fn display_mode(device: Option<&str>) -> Option<(u32, u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    // SAFETY: a zeroed DEVMODEW with its size set, filled by the call.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = size_of::<DEVMODEW>() as u16;
    let name: Option<Vec<u16>> = device.map(|name| name.encode_utf16().chain([0]).collect());
    let name = name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr());
    // SAFETY: a name that ends with its zero, or null for the primary display; it and `mode` outlive the call.
    if unsafe { EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode) } == 0 {
        return None;
    }
    let hz = if mode.dmDisplayFrequency > 1 {
        mode.dmDisplayFrequency
    } else {
        0
    };
    (mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0).then_some((
        mode.dmPelsWidth,
        mode.dmPelsHeight,
        hz,
    ))
}

/// The primary display's mode, width and height in its own pixels (a mode
/// is not scaled by the desktop's DPI): the monitor a window opens on where
/// nothing says another (`crate::windowplace::opening_size`). `None` where it
/// cannot be read.
#[cfg(windows)]
pub fn primary_display_size() -> Option<(u32, u32)> {
    display_mode(None).map(|(w, h, _)| (w, h))
}

/// The same of the display with the GDI name `device`.
#[cfg(windows)]
pub(crate) fn display_size(device: &str) -> Option<(u32, u32)> {
    display_mode(Some(device)).map(|(w, h, _)| (w, h))
}

#[cfg(not(windows))]
pub fn primary_display_size() -> Option<(u32, u32)> {
    None
}

/// The card the layer would take (the high-performance one first, as the
/// host device picks it, so a laptop's own card and not its processor's),
/// and the desktop's display.
#[cfg(windows)]
fn card() -> Option<(String, Vendor, u64, Option<Display>)> {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_REMOTE,
        DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1,
        IDXGIFactory1, IDXGIFactory6, IDXGIOutput6,
    };
    use windows::core::Interface;

    // SAFETY: a DXGI factory, asked for its adapters and their descriptions only.
    let factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok()?;
    let mut adapters: Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = Vec::new();
    if let Ok(six) = factory.cast::<IDXGIFactory6>() {
        for i in 0..32 {
            // SAFETY: indices in order on a live factory.
            let Ok(a) = (unsafe {
                six.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    i,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            }) else {
                break;
            };
            // SAFETY: a live adapter.
            if let Ok(d) = unsafe { a.GetDesc1() } {
                // (Not as a frame generation tool has it: what is advised goes by the card.)
                adapters.push((a, crate::real_card::of(d)));
            }
        }
    }
    if adapters.is_empty() {
        for i in 0..32 {
            // SAFETY: indices in order on a live factory.
            let Ok(a) = (unsafe { factory.EnumAdapters1(i) }) else {
                break;
            };
            // SAFETY: a live adapter.
            if let Ok(d) = unsafe { a.GetDesc1() } {
                // (Not as a frame generation tool has it: what is advised goes by the card.)
                adapters.push((a, crate::real_card::of(d)));
            }
        }
    }
    let skip = (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32;
    let (_, desc) = adapters.iter().find(|(_, d)| d.Flags & skip == 0)?;
    let end = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..end])
        .trim()
        .to_owned();
    // The display: the first output found, whichever card drives it (a
    // laptop's panel hangs on its processor's graphics).
    let display = adapters.iter().find_map(|(a, _)| {
        // SAFETY: a live adapter's first output, and its description.
        let output = unsafe { a.EnumOutputs(0) }.ok()?;
        let d = unsafe { output.cast::<IDXGIOutput6>().ok()?.GetDesc1() }.ok()?;
        let r = d.DesktopCoordinates;
        // The mode's own size where it can be read: DXGI's is scaled by the
        // desktop's text size for a process that is not DPI-aware.
        let (width, height, refresh_hz) = display_mode(None).unwrap_or((
            (r.right - r.left).unsigned_abs(),
            (r.bottom - r.top).unsigned_abs(),
            0,
        ));
        Some(Display {
            width,
            height,
            refresh_hz,
            hdr: d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
        })
    });
    Some((
        name,
        Vendor::of(desc.VendorId),
        (desc.DedicatedVideoMemory as u64) >> 20,
        display,
    ))
}

/// This PC. Cheap (one DXGI factory) and never fails: what cannot be read
/// is left at "not known".
#[cfg(windows)]
pub fn detect() -> Hardware {
    let (gpu, vendor, vram_mb, display) = card().unwrap_or((String::new(), Vendor::Other, 0, None));
    Hardware {
        gpu,
        vendor,
        vram_mb,
        ram_gb: ram_gb_of(ram_bytes()),
        threads: std::thread::available_parallelism().map_or(0, |n| n.get() as u32),
        os: os(),
        display,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: String::new(),
        vendor: Vendor::Other,
        vram_mb: 0,
        ram_gb: 0,
        threads: std::thread::available_parallelism().map_or(0, |n| n.get() as u32),
        os: Os::Proton,
        display: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makers_by_their_pci_id() {
        assert_eq!(Vendor::of(0x10DE), Vendor::Nvidia);
        assert_eq!(Vendor::of(0x1002), Vendor::Amd);
        assert_eq!(Vendor::of(0x8086), Vendor::Intel);
        assert_eq!(Vendor::of(0x1414), Vendor::Other);
    }

    /// GPU upload heaps are asked for only where Windows itself, before 11 24H2, runs the
    /// D3D12 runtime we carry.
    #[test]
    fn upload_heaps_are_asked_for_on_an_older_windows_only() {
        for build in [19_045, 22_631, 26_099] {
            assert!(asks_for_upload_heaps(build, false, false), "{build}");
            assert!(!asks_for_upload_heaps(build, true, false), "{build}: Wine");
            assert!(!asks_for_upload_heaps(build, false, true), "{build}: Windows' own runtime");
        }
        for build in [26_100, 26_200, 28_000] {
            assert!(!asks_for_upload_heaps(build, false, false), "{build}: offered already");
        }
    }

    /// Windows reports a little under what is installed: the nearest GiB is
    /// the size the player knows.
    #[test]
    fn system_memory_rounds_to_what_is_installed() {
        assert_eq!(ram_gb_of(0), 0);
        assert_eq!(ram_gb_of(15_900 << 20), 16);
        assert_eq!(ram_gb_of(32_700 << 20), 32);
        assert_eq!(ram_gb_of(7_600 << 20), 7);
        assert_eq!(ram_gb_of(8_100 << 20), 8);
    }

    #[test]
    fn windows_11_from_build_22000() {
        assert_eq!(windows_of(19045), Os::Windows10);
        assert_eq!(windows_of(22000), Os::Windows11);
        assert_eq!(windows_of(26100), Os::Windows11);
    }

    #[test]
    fn reading_this_pc_does_not_fail() {
        let h = detect();
        assert!(h.threads >= 1);
        assert!(!h.gpu.contains('\0'));
    }
}
