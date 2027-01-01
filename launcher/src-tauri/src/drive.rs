//! What kind of drive the game's folder is on. The game is made for a console's SSD: from a hard disk, or a slow drive at a
//! USB port, its files can come seconds late, and textures stay blurred, or the road is not there yet.
//!
//! Windows is asked about the drive under the folder, as its own defragmenter asks, and the kernel on Linux. No file of the
//! game is read and nothing is timed. A drive that does not say what it is counts as unknown, and nothing is said of it.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ssd,
    HardDisk,
    /// At a USB port, and not said to be a hard disk: anything from a fast SSD to a stick.
    Usb,
}

/// The drive `folder` is on.
pub fn kind(folder: &Path) -> Option<Kind> {
    let (turns, usb) = asked(folder)?;
    match turns {
        Some(true) => Some(Kind::HardDisk),
        _ if usb => Some(Kind::Usb),
        Some(false) => Some(Kind::Ssd),
        None => None,
    }
}

/// Whether the drive has to move a head to where it reads, where it says so, and whether it is at a USB port.
#[cfg(windows)]
fn asked(folder: &Path) -> Option<(Option<bool>, bool)> {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BusTypeUsb, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW},
        System::{
            IO::DeviceIoControl,
            Ioctl::{
                DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
                STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
            },
        },
    };
    use windows::core::PCWSTR;

    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    // (The folder may be on a drive that stands in a folder of another, without a letter of its own.)
    let mut mounted = vec![0u16; wide.len().max(260) + 1];
    let mut name = [0u16; 64];
    // SAFETY: strings that end, and rooms whose lengths go with them.
    unsafe {
        GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut mounted).ok()?;
        GetVolumeNameForVolumeMountPointW(PCWSTR(mounted.as_ptr()), &mut name).ok()?;
    }
    let end = name.iter().position(|&c| c == 0)?;
    let name = String::from_utf16(&name[..end]).ok()?;
    // (No right to read is asked for, so no administrator is needed.)
    let volume = std::fs::OpenOptions::new().access_mode(0).share_mode(7).open(name.trim_end_matches('\\')).ok()?;
    /// What the drive says of `property`, if it says all of it. `T` is one of Windows' plain structures.
    fn say<T: Default>(volume: &std::fs::File, property: STORAGE_PROPERTY_ID) -> Option<T> {
        let query = STORAGE_PROPERTY_QUERY { PropertyId: property, QueryType: PropertyStandardQuery, ..Default::default() };
        let mut answer = T::default();
        let mut written = 0u32;
        // SAFETY: a question and a room for its answer, each with its size, for a volume that is open. (A longer answer is cut to the room.)
        unsafe {
            DeviceIoControl(
                HANDLE(volume.as_raw_handle()),
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const query).cast()),
                size_of_val(&query) as u32,
                Some((&raw mut answer).cast()),
                size_of_val(&answer) as u32,
                Some(&mut written),
                None,
            )
            .ok()?;
        }
        (written as usize >= size_of_val(&answer)).then_some(answer)
    }
    let turns = say::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(&volume, StorageDeviceSeekPenaltyProperty).map(|a| a.IncursSeekPenalty);
    let usb = say::<STORAGE_DEVICE_DESCRIPTOR>(&volume, StorageDeviceProperty).is_some_and(|a| a.BusType == BusTypeUsb);
    Some((turns, usb))
}

#[cfg(target_os = "linux")]
fn asked(folder: &Path) -> Option<(Option<bool>, bool)> {
    use std::os::unix::fs::MetadataExt;
    let number = std::fs::metadata(folder).ok()?.dev();
    let (major, minor) = (number >> 8 & 0xfff, number & 0xff | number >> 12 & 0xfff00);
    let block = std::fs::canonicalize(format!("/sys/dev/block/{major}:{minor}")).ok()?;
    // (A partition's folder is in its drive's, which has the answer.)
    let said = [Some(block.as_path()), block.parent()].into_iter().flatten().find_map(|at| std::fs::read_to_string(at.join("queue/rotational")).ok())?;
    let usb = block.components().any(|part| part.as_os_str().to_string_lossy().starts_with("usb"));
    // (At a USB port the kernel says "turns" of whatever does not say otherwise.)
    let turns = match said.trim() {
        "0" => Some(false),
        "1" if !usb => Some(true),
        _ => None,
    };
    Some((turns, usb))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn asked(_: &Path) -> Option<(Option<bool>, bool)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_not_there_or_has_no_drive_says_nothing_and_does_not_fail() {
        assert_eq!(kind(Path::new("")), None);
        assert_eq!(kind(Path::new("\0")), None);
        #[cfg(windows)]
        assert_eq!(kind(Path::new(r"\\no-such-server\share\game")), None);
        #[cfg(target_os = "linux")]
        assert_eq!(kind(Path::new("/proc/self")), None, "no drive is under it");
    }

    #[test]
    #[ignore = "reads this PC"]
    fn the_drive_of_this_folder() {
        println!("{:?}", kind(&std::env::current_dir().unwrap()));
    }
}
