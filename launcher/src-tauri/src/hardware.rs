use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub platform: &'static str,
    pub gpu: Option<String>,
    /// The card's PCI vendor (0x10de: NVIDIA): what the interface goes by, as a name can be anything.
    vendor: Option<u32>,
    /// The series of an NVIDIA card whose name does not say it ([`series`]).
    series: Option<u32>,
    vram_bytes: Option<usize>,
    /// A Mac's memory, which is the card's too: how large a game it has room for. None on a PC.
    memory_bytes: Option<u64>,
    logical_cores: usize,
    os: String,
    /// The display driver's version: NVIDIA's own numbering (572.16) on NVIDIA cards, Windows' user-mode driver
    /// version (a.b.c.d) on the others.
    driver: Option<String>,
    /// Resizable BAR (`rebar.rs`); none for a card nothing is known of.
    rebar: Option<crate::rebar::State>,
    /// The card's vendor and device ids and Windows' user-mode driver version, as the game names the folder of the
    /// card's pipeline blobs (stats.rs `Card`); not sent to the interface.
    #[serde(skip)]
    ids: Option<(u32, u32, u64)>,
}

/// The GeForce RTX series (20 to 50) of an NVIDIA card by its PCI device number, where `name` names no NVIDIA card: some
/// tools scramble it. The game's ranges (`classify_device` in crates/leonida-gpu/src/mfg.rs): change both together.
fn series(name: &str, vendor: u32, device: u32) -> Option<u32> {
    let name = name.to_ascii_uppercase();
    if vendor != 0x10de || ["RTX", "GTX", "GEFORCE", "QUADRO", "TITAN", "NVIDIA"].iter().any(|word| name.contains(word)) {
        return None;
    }
    match device {
        0x2b80..=0x2dff | 0x2f00..=0x2f7f => Some(50),
        0x2680..=0x28ff => Some(40),
        0x2200..=0x227f | 0x2400..=0x25ff => Some(30),
        0x1e00..=0x1f7f => Some(20),
        _ => None,
    }
}

/// The driver version as the card's maker numbers it, from Windows' user-mode driver version.
pub(crate) fn driver_text(vendor: u32, umd: u64) -> String {
    if vendor == 0x10de {
        let (major, minor) = crate::pcsetup::nvidia_version(umd);
        format!("{major}.{minor:02}")
    } else {
        format!("{}.{}.{}.{}", umd >> 48, (umd >> 32) & 0xffff, (umd >> 16) & 0xffff, umd & 0xffff)
    }
}

impl Hardware {
    /// The card's own memory in bytes, when the adapter said.
    pub fn vram(&self) -> Option<usize> {
        self.vram_bytes
    }

    /// Windows' name and version, as the rail shows it.
    pub fn os(&self) -> &str {
        &self.os
    }

    /// The display driver's version, when it could be read.
    pub fn driver(&self) -> Option<&str> {
        self.driver.as_deref()
    }

    /// The card's vendor and device ids and its user-mode driver version, when they could be read.
    pub fn ids(&self) -> Option<(u32, u32, u64)> {
        self.ids
    }
}

/// The build of Windows; `None` where it is not told.
#[cfg(windows)]
pub fn windows_build() -> Option<u32> {
    version().map(|version| version.dwBuildNumber)
}

#[cfg(not(windows))]
pub fn windows_build() -> Option<u32> {
    None
}

#[cfg(windows)]
fn version() -> Option<windows::Win32::System::SystemInformation::OSVERSIONINFOW> {
    use windows::{Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW};
    let mut version = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    // SAFETY: ntdll fills the sized version structure.
    unsafe { RtlGetVersion(&mut version) }.is_ok().then_some(version)
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
                IDXGIFactory6,
            },
        },
        core::Interface,
    };

    // DXGI fills the adapter descriptor.
    let adapter = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .and_then(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                (0..)
                    .map_while(|index| {
                        preferred
                            .as_ref()
                            .map_or_else(
                                || factory.EnumAdapters1(index),
                                |factory| {
                                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                        index,
                                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                    )
                                },
                            )
                            .ok()
                    })
                    .filter_map(|adapter| adapter.GetDesc1().ok().map(|desc| (adapter, desc)))
                    .find(|(_, desc)| desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
            })
    };
    // The user-mode driver version DXGI reports for the device interface.
    let umd = adapter.as_ref().and_then(|(adapter, _)| {
        unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .ok()
            .map(|umd| umd as u64)
    });
    let adapter = adapter.map(|(_, desc)| desc);
    let driver = adapter.as_ref().zip(umd).map(|(desc, umd)| driver_text(desc.VendorId, umd));
    let ids = adapter.as_ref().zip(umd).map(|(desc, umd)| (desc.VendorId, desc.DeviceId, umd));
    let os = if let Some(version) = version() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    let rebar = adapter.as_ref().and_then(|desc| {
        crate::rebar::state(desc.VendorId, desc.DeviceId, desc.DedicatedVideoMemory as f64 / f64::from(1 << 30), windows_build())
    });
    let gpu = adapter.as_ref().map(|desc| {
        String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .to_owned()
    });
    Hardware {
        platform: std::env::consts::OS,
        series: adapter
            .as_ref()
            .and_then(|desc| series(gpu.as_deref().unwrap_or_default(), desc.VendorId, desc.DeviceId)),
        gpu,
        vendor: adapter.as_ref().map(|desc| desc.VendorId),
        vram_bytes: adapter.map(|desc| desc.DedicatedVideoMemory),
        memory_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
        driver,
        rebar,
        ids,
    }
}

#[cfg(target_os = "linux")]
pub fn detect() -> Hardware {
    let gpus = crate::linux::detect_gpus();
    let primary = gpus.into_iter().next();
    let (gpu, vendor, series, vram_bytes, driver, ids) = match primary {
        Some(card) => {
            let s = self::series(&card.name, card.vendor, card.device);
            let ids = (card.vendor != 0).then_some((card.vendor, card.device, card.driver_id));
            (Some(card.name), Some(card.vendor), s, card.vram_bytes, card.driver, ids)
        }
        None => (None, None, None, None, None, None),
    };
    // (No version of Windows to ask for, as in pcsetup.rs.)
    let gb = vram_bytes.unwrap_or(0) as f64 / f64::from(1 << 30);
    let rebar = ids.and_then(|(vendor, device, _)| crate::rebar::state(vendor, device, gb, None));
    Hardware {
        platform: std::env::consts::OS,
        gpu,
        vendor,
        series,
        vram_bytes,
        memory_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: crate::linux::detect_os(),
        driver,
        rebar,
        ids,
    }
}

/// (The card's memory is the Mac's, and no figure to choose a console by: none is said.)
#[cfg(target_os = "macos")]
pub fn detect() -> Hardware {
    let (chip, memory, system) = crate::mac::this_mac();
    Hardware {
        platform: std::env::consts::OS,
        gpu: chip.clone(),
        vendor: None,
        series: None,
        vram_bytes: None,
        memory_bytes: (*memory > 0).then_some(*memory),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: system.clone(),
        driver: None,
        rebar: None,
        ids: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn driver_versions_read_as_their_maker_numbers_them() {
        // 32.0.15.7216: NVIDIA 572.16
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(driver_text(0x10de, umd), "572.16");
        // Only a name that says nothing needs the number.
        assert_eq!(super::series("1wtIRo5E UdiDAR", 0x10de, 0x2489), Some(30));
        assert_eq!(super::series("1wtIRo5E UdiDAR", 0x10de, 0x2820), Some(40));
        assert_eq!(super::series("1wtIRo5E UdiDAR", 0x10de, 0x2b85), Some(50));
        assert_eq!(super::series("1wtIRo5E UdiDAR", 0x10de, 0x2184), None);
        assert_eq!(super::series("1wtIRo5E UdiDAR", 0x1002, 0x2489), None);
        assert_eq!(super::series("NVIDIA GeForce RTX 3060 Ti", 0x10de, 0x2489), None);
        assert_eq!(driver_text(0x1002, (31u64 << 48) | (24 << 16) | 30011), "31.0.24.30011");
    }
}
