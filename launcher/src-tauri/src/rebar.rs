//! Resizable BAR: whether the processor reaches all of the card's memory at once. It is turned on in the PC's firmware,
//! nothing in Windows says that it is off, and the game then writes to the card by smaller steps and copies.
//!
//! Read from the memory windows Windows gave the card, as the Device Manager's "Resources" lists them (on Linux, those the
//! kernel lists): 256 MB without it, the whole card's memory with it. No driver is asked, and no device is made. A card made before it is
//! said to have none: the game runs on it, and a player who reads elsewhere that it is needed should know where they
//! stand. A card whose windows are not clear is not said to lack anything.

const MB: u64 = 1 << 20;
/// The window of a card without it, on every maker's cards since long before it.
const PLAIN: u64 = 256 * MB;
/// The first Windows on which the game can write in the card's memory by itself (leonida-gpu `hwinfo.rs`): 11 24H2.
const USED_FROM: u32 = 26_100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    On,
    /// On, and this Windows does not let the game use it.
    OldWindows,
    Off,
    /// Made before Resizable BAR, and without it: nothing to turn on.
    Never,
    Unknown,
}

/// The state for the card `vendor`:`device` with `vram_gb` of its own memory, on Windows `build`; `None` for a graphics
/// part of the processor and for a card this does not know.
pub fn state(vendor: u32, device: u32, vram_gb: f64, build: Option<u32>) -> Option<State> {
    if offers(vendor, device, vram_gb) {
        return Some(of(&windows(vendor, device), build));
    }
    before(vendor, device).then(|| of_older(&windows(vendor, device), build))
}

/// What they say of a card made before it: a few have it all the same, by a changed firmware.
fn of_older(windows: &[u64], build: Option<u32>) -> State {
    match of(windows, build) {
        on @ (State::On | State::OldWindows) => on,
        _ => State::Never,
    }
}

/// What the sizes of the card's memory windows say.
fn of(windows: &[u64], build: Option<u32>) -> State {
    match windows.iter().max() {
        Some(&largest) if largest > PLAIN => {
            if build.is_some_and(|build| build < USED_FROM) { State::OldWindows } else { State::On }
        }
        Some(&PLAIN) => State::Off,
        // Smaller ones alone: the large one is not among those Windows tells of.
        _ => State::Unknown,
    }
}

/// The cards with Resizable BAR, by their PCI numbers: GeForce RTX 30, 40 and 50 and the workstation cards of their time,
/// Radeon RX 6000 and later, Intel's Arc cards. Never a graphics part of the processor, whose window stays small.
fn offers(vendor: u32, device: u32, vram_gb: f64) -> bool {
    let known = match vendor {
        0x10de => matches!(device, 0x2200..=0x25ff | 0x2680..=0x28ff | 0x2b80..=0x2fff),
        0x1002 => matches!(device, 0x73a0..=0x73ff | 0x7440..=0x749f | 0x7540..=0x75ff),
        0x8086 => matches!(device, 0x5690..=0x56bf | 0xe200..=0xe22f),
        _ => false,
    };
    known && vram_gb > 3.0
}

/// The cards made before it that run the game, by their PCI numbers: GeForce RTX 20 and GTX 16. Nothing is said of older
/// ones, nor of Radeons before the RX 6000: nobody here knows that the game runs on them.
fn before(vendor: u32, device: u32) -> bool {
    vendor == 0x10de && matches!(device, 0x1e00..=0x21ff)
}

/// The sizes of the memory windows of the card's PCI device; none when Windows does not say. With two cards of one model,
/// those of both.
#[cfg(windows)]
fn windows(vendor: u32, device: u32) -> Vec<u64> {
    use windows::{
        Win32::Devices::DeviceAndDriverInstallation::{
            ALLOC_LOG_CONF, CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_Free_Log_Conf_Handle,
            CM_Free_Res_Des_Handle, CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_Get_First_Log_Conf,
            CM_Get_Next_Res_Des, CM_Get_Res_Des_Data, CM_Get_Res_Des_Data_Size, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
            CR_SUCCESS, ResType_All, ResType_Mem, ResType_MemLarge,
        },
        core::{HSTRING, w},
    };
    let filter = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut list = Vec::new();
    let mut length = 0;
    // SAFETY: the list has the length Windows asked for.
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut length, w!("PCI"), filter) != CR_SUCCESS {
            return Vec::new();
        }
        list.resize(length as usize, 0u16);
        if CM_Get_Device_ID_ListW(w!("PCI"), &mut list, filter) != CR_SUCCESS {
            return Vec::new();
        }
    }
    let list = String::from_utf16_lossy(&list);
    let model = format!("PCI\\VEN_{vendor:04X}&DEV_{device:04X}&");
    let mut sizes = Vec::new();
    for id in list.split('\0').filter(|id| id.to_ascii_uppercase().starts_with(&model)) {
        let id = HSTRING::from(id);
        let mut node = 0;
        let mut conf = 0usize;
        // SAFETY: handles of this call, each given back once; the data has the size Windows says, and is read as bytes.
        unsafe {
            if CM_Locate_DevNodeW(&mut node, &id, CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS
                || CM_Get_First_Log_Conf(Some(&mut conf), node, ALLOC_LOG_CONF) != CR_SUCCESS
            {
                continue;
            }
            let mut at = conf;
            loop {
                let (mut next, mut kind) = (0usize, ResType_All);
                let found = CM_Get_Next_Res_Des(&mut next, at, ResType_All, Some(&mut kind), 0) == CR_SUCCESS;
                if at != conf {
                    let _ = CM_Free_Res_Des_Handle(at);
                }
                if !found {
                    break;
                }
                at = next;
                let mut size = 0;
                if [ResType_Mem, ResType_MemLarge].contains(&kind) && CM_Get_Res_Des_Data_Size(&mut size, at, 0) == CR_SUCCESS {
                    let mut data = vec![0u8; size as usize];
                    if CM_Get_Res_Des_Data(at, data.as_mut_ptr().cast(), size, 0) == CR_SUCCESS {
                        sizes.extend(span(&data));
                    }
                }
            }
            let _ = CM_Free_Log_Conf_Handle(conf);
        }
    }
    sizes
}

/// On Linux the kernel lists them for each PCI device, for every user to read.
#[cfg(target_os = "linux")]
fn windows(vendor: u32, device: u32) -> Vec<u64> {
    listed(std::path::Path::new("/sys/bus/pci/devices"), vendor, device)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn windows(_vendor: u32, _device: u32) -> Vec<u64> {
    Vec::new()
}

/// The sizes of the memory windows of the devices `vendor`:`device` under `devices`, one folder each.
#[cfg(target_os = "linux")]
fn listed(devices: &std::path::Path, vendor: u32, device: u32) -> Vec<u64> {
    let number = |text: &str| u64::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok();
    let read = |file: std::path::PathBuf| std::fs::read_to_string(file).unwrap_or_default();
    std::fs::read_dir(devices)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| {
            number(&read(dir.join("vendor"))) == Some(vendor.into()) && number(&read(dir.join("device"))) == Some(device.into())
        })
        .flat_map(|dir| read(dir.join("resource")).lines().filter_map(memory_window).collect::<Vec<_>>())
        .collect()
}

/// The size of a window of memory as a line of the kernel's `resource` file says it: its first address, its last one and its
/// kind. None for the ports, and for a window the card does not have (all zeros).
#[cfg(target_os = "linux")]
fn memory_window(line: &str) -> Option<u64> {
    const IORESOURCE_MEM: u64 = 0x200;
    let mut numbers = line.split_whitespace().map(|text| u64::from_str_radix(text.trim_start_matches("0x"), 16).ok());
    let (first, last, kind) = (numbers.next()??, numbers.next()??, numbers.next()??);
    (kind & IORESOURCE_MEM != 0 && last > first).then(|| last - first + 1)
}

/// The bytes a memory resource spans: `MEM_DES` and `MEM_LARGE_DES` begin with two 32-bit numbers, then the first address
/// and the last one.
fn span(data: &[u8]) -> Option<u64> {
    let address = |at: usize| data.get(at..at + 8).map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()));
    address(16)?.checked_sub(address(8)?)?.checked_add(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_window_says_it() {
        let new = Some(26_300);
        // An RTX 4070 Laptop with it on, read on the PC of one of us: 16, 8192 and 32 MB.
        assert_eq!(of(&[16 * MB, 8192 * MB, 32 * MB], new), State::On);
        assert_eq!(of(&[16 * MB, 8192 * MB, 32 * MB], Some(22_631)), State::OldWindows);
        assert_eq!(of(&[16 * MB, 256 * MB, 32 * MB], new), State::Off);
        assert_eq!(of(&[16 * MB, 256 * MB, 32 * MB], Some(19_045)), State::Off, "off comes before the age of Windows");
        // The large window not told, no window at all, one of a size nobody makes: not known, never "off".
        for unclear in [&[16 * MB, 32 * MB][..], &[], &[128 * MB]] {
            assert_eq!(of(unclear, new), State::Unknown, "{unclear:?}");
        }
        assert_eq!(of(&[512 * MB], None), State::On);
    }

    #[test]
    fn only_a_card_that_has_it_is_asked_about() {
        for (vendor, device) in [(0x10de, 0x2489), (0x10de, 0x2786), (0x10de, 0x2b85), (0x1002, 0x73df), (0x1002, 0x7550), (0x8086, 0xe20b)] {
            assert!(offers(vendor, device, 8.0), "{vendor:04x}:{device:04x}");
        }
        // An RTX 2070 SUPER, a GTX 1660, a Radeon RX 5700, the graphics of a processor, a card without memory of its own.
        for (vendor, device) in [(0x10de, 0x1e84), (0x10de, 0x2184), (0x1002, 0x731f), (0x8086, 0x7d55), (0x1414, 0x8c)] {
            assert!(!offers(vendor, device, 8.0), "{vendor:04x}:{device:04x}");
        }
        assert!(!offers(0x1002, 0x73ff, 0.5));
    }

    #[test]
    fn a_card_made_before_it_has_none() {
        // An RTX 2070 SUPER, an RTX 2060, a GTX 1660 Ti, a GTX 1650.
        for device in [0x1e84, 0x1f08, 0x2182, 0x1f82] {
            assert!(before(0x10de, device) && !offers(0x10de, device, 6.0), "{device:04x}");
        }
        // Cards that have it, older ones nobody knows the game to run on, graphics parts of a processor.
        for (vendor, device) in [(0x10de, 0x2489), (0x10de, 0x1b80), (0x1002, 0x73df), (0x1002, 0x731f), (0x1002, 0x163f), (0x8086, 0x7d55)] {
            assert!(!before(vendor, device), "{vendor:04x}:{device:04x}");
        }
        let new = Some(26_300);
        for windows in [&[16 * MB, 256 * MB, 32 * MB][..], &[16 * MB], &[]] {
            assert_eq!(of_older(windows, new), State::Never, "{windows:?}");
        }
        assert_eq!(of_older(&[16 * MB, 8192 * MB, 32 * MB], new), State::On, "a changed firmware gives it to some");
    }

    #[test]
    fn a_memory_resource_is_read_by_its_two_addresses() {
        let mut data = vec![0u8; 36];
        data[8..16].copy_from_slice(&0x40_0000_0000_u64.to_le_bytes());
        data[16..24].copy_from_slice(&0x41_ffff_ffff_u64.to_le_bytes());
        assert_eq!(span(&data), Some(8192 * MB));
        assert_eq!(span(&data[..20]), None);
        data[16..24].copy_from_slice(&0_u64.to_le_bytes());
        assert_eq!(span(&data), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_lists_the_windows_of_each_device() {
        let devices = tempfile::tempdir().unwrap();
        let device = |name: &str, ids: [&str; 2], resource: &str| {
            let dir = devices.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            for (file, text) in [("vendor", ids[0]), ("device", ids[1]), ("resource", resource)] {
                std::fs::write(dir.join(file), text).unwrap();
            }
        };
        // An RTX 3060 with it on, as Linux 7.4 lists it: 16 MB, 16 GB, none, 32 MB, none, its ports, its ROM.
        let on = "0x00000000fb000000 0x00000000fbffffff 0x0000000000040200\n\
                  0x0000001400000000 0x00000017ffffffff 0x000000000014220c\n\
                  0x0000000000000000 0x0000000000000000 0x0000000000000000\n\
                  0x00000013fe000000 0x00000013ffffffff 0x000000000014220c\n\
                  0x0000000000000000 0x0000000000000000 0x0000000000000000\n\
                  0x000000000000e000 0x000000000000e07f 0x0000000000040101\n\
                  0x00000000000c0000 0x00000000000dffff 0x0000000000000212\n";
        device("0000:0c:00.0", ["0x10de\n", "0x2504\n"], on);
        device("0000:0c:00.1", ["0x10de\n", "0x228e\n"], "0x00000000fc080000 0x00000000fc083fff 0x0000000000040200\n");
        let off = "0x00000000e0000000 0x00000000efffffff 0x000000000014220c\n";
        device("0000:0d:00.0", ["0x1002\n", "0x73df\n"], off);
        // One that says nothing that can be read.
        device("0000:0e:00.0", ["0x10de\n", "0x2786\n"], "?\n");
        let sizes = |vendor, device| listed(devices.path(), vendor, device);
        assert_eq!(sizes(0x10de, 0x2504), [16 * MB, 16384 * MB, 32 * MB, 128 << 10]);
        assert_eq!(of(&sizes(0x10de, 0x2504), None), State::On);
        assert_eq!(of(&sizes(0x1002, 0x73df), None), State::Off);
        assert_eq!(of(&sizes(0x10de, 0x2786), None), State::Unknown);
        assert!(sizes(0x10de, 0x9999).is_empty());
        assert!(listed(&devices.path().join("none"), 0x10de, 0x2504).is_empty());
    }

    /// On this PC: it is asked without failing, and what it says is one of the four.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_pc_says_the_windows_of_its_card() {
        if let Some((vendor, device, _)) = crate::hardware::detect().ids() {
            let sizes: Vec<u64> = windows(vendor, device).into_iter().map(|size| size / MB).collect();
            println!("{vendor:04x}:{device:04x} {sizes:?} {:?}", state(vendor, device, 8.0, Some(26_300)));
        }
        assert!(windows(0xffff, 0xffff).is_empty());
    }
}
