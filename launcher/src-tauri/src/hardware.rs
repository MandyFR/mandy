use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    /// The card's PCI vendor (0x10de: NVIDIA): what the interface goes by, as a name can be anything.
    vendor: Option<u32>,
    vram_bytes: Option<usize>,
    logical_cores: usize,
    os: String,
    /// The display driver's version: NVIDIA's own numbering (572.16) on NVIDIA cards, Windows' user-mode driver
    /// version (a.b.c.d) on the others.
    driver: Option<String>,
    /// The card's vendor and device ids and Windows' user-mode driver version, as the game names the folder of the
    /// card's pipeline blobs (stats.rs `Card`); not sent to the interface.
    #[serde(skip)]
    ids: Option<(u32, u32, u64)>,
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

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
                IDXGIFactory6,
            },
            System::SystemInformation::OSVERSIONINFOW,
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // DXGI fills the adapter descriptor and ntdll fills the sized version structure.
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
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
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
    Hardware {
        gpu: adapter.as_ref().map(|desc| {
            String::from_utf16_lossy(&desc.Description)
                .trim_end_matches('\0')
                .to_owned()
        }),
        vendor: adapter.as_ref().map(|desc| desc.VendorId),
        vram_bytes: adapter.map(|desc| desc.DedicatedVideoMemory),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
        driver,
        ids,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vendor: None,
        vram_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
        driver: None,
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
        assert_eq!(driver_text(0x1002, (31u64 << 48) | (24 << 16) | 30011), "31.0.24.30011");
    }
}
