//! Resizable BAR: whether the processor reaches all of the card's memory at once. It is turned on in the PC's firmware,
//! nothing in Windows says that it is off, and the game then writes to the card by smaller steps and copies.
//!
//! Read from the memory windows Windows gave the card, as the Device Manager's "Resources" lists them: 256 MB without it,
//! the whole card's memory with it. No driver is asked, and no device is made. A card that never had it, or whose windows
//! are not clear, is not said to lack anything.

const MB: u64 = 1 << 20;
/// The window of a card without it, on every maker's cards since long before it.
const PLAIN: u64 = 256 * MB;
/// The first Windows on which the game can write in the card's memory by itself (leonida-gpu `hwinfo.rs`): 11 24H2.
const USED_FROM: u32 = 26_100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    On,
    /// On, and this Windows does not let the game use it.
    OldWindows,
    Off,
    Unknown,
}

/// The state for the card `vendor`:`device` with `vram_gb` of its own memory, on Windows `build`; `None` for a card that
/// has no Resizable BAR to turn on.
pub fn state(vendor: u32, device: u32, vram_gb: f64, build: Option<u32>) -> Option<State> {
    offers(vendor, device, vram_gb).then(|| of(&windows(vendor, device), build))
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

#[cfg(not(windows))]
fn windows(_vendor: u32, _device: u32) -> Vec<u64> {
    Vec::new()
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
        assert_eq!(state(0x10de, 0x1e84, 8.0, Some(26_300)), None);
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

    /// On this PC: it is asked without failing, and what it says is one of the four.
    #[cfg(windows)]
    #[test]
    fn this_pc_says_the_windows_of_its_card() {
        if let Some((vendor, device, _)) = crate::hardware::detect().ids() {
            let sizes: Vec<u64> = windows(vendor, device).into_iter().map(|size| size / MB).collect();
            println!("{vendor:04x}:{device:04x} {sizes:?} {:?}", state(vendor, device, 8.0, Some(26_300)));
        }
        assert!(windows(0xffff, 0xffff).is_empty());
    }
}
