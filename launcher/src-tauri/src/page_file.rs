//! Whether Windows can give the game its memory: RAM and the page files together, all it can promise to every program at
//! once. Past that an allocation fails, and the game loses its scenery, freezes or closes.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::pcsetup::{MEMORY_KEY, Pagefile, parse_pagefile, reg_value};

const GB: u64 = 1 << 30;
/// What a game needs of both, from the lines `process commit … system commit … of …` of ten players' and our own logs:
/// up to 24 GB for the game and 12 for Windows and the rest, and 3 to spare (under 2 the game warns by itself,
/// `low_commit.rs`). Two players with 36 GB were down to 1 or 2 and the game closed; with 43 GB it kept 9.
/// PC SETUP asks for more (`COMMIT_NEEDED_GB`): that is comfort, this is where games are lost.
const NEEDED: u64 = 39 * GB;
/// Windows does not fill a drive to the last byte for its page file.
const DISK_SPARE: u64 = GB;

/// A page file as Windows runs it now, in bytes.
#[derive(Clone, Debug, PartialEq)]
struct PageFile {
    /// `C:`
    drive: String,
    size: u64,
    /// The most Windows lets it grow to.
    most: u64,
    /// The free space of its drive, and the drive's size.
    free: u64,
    total: u64,
}

/// What is in the way, and so what the player can do.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// The page file is off, or its size is fixed too low: PC SETUP puts it right.
    Setting,
    /// It was put right, and Windows was not restarted since.
    Restart,
    /// Windows sets its size, and cannot make it larger on this drive.
    Drive,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Short {
    pub why: Why,
    /// RAM and the page files at their largest, in bytes, and what the game needs of them.
    pub has: u64,
    pub needed: u64,
    /// The drive of the largest page file, or Windows' own.
    pub drive: String,
}

#[cfg(test)]
impl Short {
    pub(crate) fn sample(why: Why, drive: &str) -> Self {
        Self { why, has: 23 * GB, needed: NEEDED, drive: drive.into() }
    }
}

/// What this PC lacks for a game; `None` when it has enough, or when Windows does not say.
pub fn short() -> Option<Short> {
    let (ram, files) = now()?;
    let setting = reg_value(MEMORY_KEY, "PagingFiles").map(|data| parse_pagefile(&data));
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let total = crate::selfinstall::drive_space(format!("{system}\\").as_ref()).map_or(0, |(_, total)| total);
    short_of(ram, &files, setting.as_ref(), (&system, total))
}

/// `system` is Windows' drive and its size: where it puts the page file it looks after.
fn short_of(ram: u64, files: &[PageFile], setting: Option<&Pagefile>, system: (&str, u64)) -> Option<Short> {
    // What the files of one drive can still grow, by drive: its free space is there once for all of them.
    let mut grows: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for file in files {
        grows.entry(&file.drive).or_insert((0, file.free)).0 += file.most.saturating_sub(file.size);
    }
    let grown: u64 = grows.values().map(|&(grow, free)| grow.min(free.saturating_sub(DISK_SPARE))).sum();
    let has = ram + files.iter().map(|file| file.size).sum::<u64>() + grown;
    if has >= NEEDED {
        return None;
    }
    let (drive, total) = files.iter().max_by_key(|file| file.most).map_or(system, |file| (&file.drive, file.total));
    let most: u64 = files.iter().map(|file| file.most).sum();
    // The setting is read by Windows as it starts: a larger one than what runs was made since.
    let set = match setting {
        Some(Pagefile::Managed) => managed(ram, total),
        Some(Pagefile::Custom(mb)) => mb << 20,
        Some(Pagefile::None) | None => 0,
    };
    let why = if most + GB < set && ram + set >= NEEDED {
        Why::Restart
    } else if setting == Some(&Pagefile::Managed) {
        Why::Drive
    } else {
        Why::Setting
    };
    Some(Short { why, has, needed: NEEDED, drive: drive.to_owned() })
}

/// The most Windows gives a page file it looks after: three times the RAM, at least 4 GB, and an eighth of the drive at
/// most (Microsoft's "Introduction to the page file").
fn managed(ram: u64, drive: u64) -> u64 {
    (3 * ram).max(4 * GB).min(drive / 8)
}

/// The RAM and the page files as they are now.
#[cfg(windows)]
fn now() -> Option<(u64, Vec<PageFile>)> {
    use windows::Win32::System::SystemInformation::{GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};

    /// `SYSTEM_PAGEFILE_INFORMATION_EX`, sizes in pages.
    #[repr(C)]
    struct Entry {
        next: u32,
        size: u32,
        in_use: u32,
        peak: u32,
        name_bytes: u16,
        name_room: u16,
        name: *const u16,
        least: u32,
        most: u32,
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(class: u32, to: *mut std::ffi::c_void, bytes: u32, written: *mut u32) -> i32;
    }
    const PAGE_FILES_EX: u32 = 144;

    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mut system = SYSTEM_INFO::default();
    // Room for a hundred files; u64s, for the pointers in it.
    let mut buffer = vec![0u64; 512];
    let mut written = 0u32;
    // SAFETY: plain queries into this frame's locals, each given its size.
    let status = unsafe {
        GlobalMemoryStatusEx(&mut memory).ok()?;
        GetSystemInfo(&mut system);
        NtQuerySystemInformation(PAGE_FILES_EX, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &mut written)
    };
    let (page, written) = (u64::from(system.dwPageSize), written as usize);
    if status != 0 || page == 0 {
        return None;
    }
    let (mut files, mut at) = (Vec::new(), 0);
    // (No page file at all: nothing is written.)
    while at + size_of::<Entry>() <= written {
        // SAFETY: a whole entry lies there, and entries are aligned as their pointers are.
        let entry = unsafe { &*buffer.as_ptr().cast::<u8>().add(at).cast::<Entry>() };
        let name = if entry.name.is_null() {
            String::new()
        } else {
            // SAFETY: the name Windows points to, in the same buffer, of the length it says.
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(entry.name, usize::from(entry.name_bytes) / 2) })
        };
        // `\??\C:\pagefile.sys`
        let drive: String = name.trim_start_matches(r"\??\").chars().take(2).collect::<String>().to_uppercase();
        let (free, total) = crate::selfinstall::drive_space(format!("{drive}\\").as_ref()).unwrap_or_default();
        files.push(PageFile { drive, size: u64::from(entry.size) * page, most: u64::from(entry.most) * page, free, total });
        if entry.next == 0 {
            break;
        }
        at += entry.next as usize;
    }
    Some((memory.ullTotalPhys, files))
}

#[cfg(not(windows))]
fn now() -> Option<(u64, Vec<PageFile>)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAM_32: u64 = 32_616 << 20;
    const RAM_16: u64 = 16_200 << 20;

    fn file(drive: &str, size: u64, most: u64, free: u64, total: u64) -> PageFile {
        PageFile { drive: drive.into(), size: size * GB, most: most * GB, free: free * GB, total: total * GB }
    }

    fn why(ram: u64, files: &[PageFile], setting: Option<Pagefile>) -> Option<Why> {
        short_of(ram, files, setting.as_ref(), ("C:", 1000 * GB)).map(|short| short.why)
    }

    /// The players whose game closed, and those whose game had room.
    #[test]
    fn what_players_had_is_told_from_what_was_enough() {
        let fixed = |ram: u64, mb: u64| {
            let files = [PageFile { size: mb << 20, most: mb << 20, ..file("C:", 0, 0, 300, 1000) }];
            why(ram, &files, Some(Pagefile::Custom(mb)))
        };
        // 36,671 MB in all: 1.0 GB left, then 0xC0000005. 16 GB of RAM and 5 or 6 of page file: 1.9 GB left in the menu.
        for (ram, mb) in [(RAM_32, 4_055), (RAM_16, 5 << 10), (RAM_16, 6 << 10), (RAM_32, 0)] {
            assert_eq!(fixed(ram, mb), Some(Why::Setting), "{mb}");
        }
        // 44,392 MB (six logs of one player, 9 to 10 GB left), 65,045 MB (ours), and 8 GB beside 32.
        for (ram, mb) in [(RAM_32, 11_776), (40_469 << 20, 24_576), (RAM_32, 8_192), (64 * GB, 0)] {
            assert_eq!(fixed(ram, mb), None, "{mb}");
        }
        assert_eq!(why(RAM_32, &[], Some(Pagefile::None)), Some(Why::Setting));
        assert_eq!(why(64 * GB, &[], Some(Pagefile::None)), None);
    }

    #[test]
    fn a_page_file_that_can_grow_counts_with_what_its_drive_has_free() {
        // Windows', small now: it grows as the game asks.
        assert_eq!(why(RAM_16, &[file("C:", 3, 47, 300, 1000)], Some(Pagefile::Managed)), None);
        // On a full drive it cannot; nor past an eighth of a small one.
        let full = short_of(RAM_16, &[file("C:", 3, 47, 5, 1000)], Some(&Pagefile::Managed), ("C:", 1000 * GB)).unwrap();
        assert_eq!((full.why, full.drive.as_str(), full.has), (Why::Drive, "C:", RAM_16 + 7 * GB));
        assert_eq!(why(RAM_16, &[file("C:", 3, 15, 60, 120)], Some(Pagefile::Managed)), Some(Why::Drive));
        // Two files on one drive share its free space, two drives have their own.
        let two = |other: &str| why(RAM_16, &[file("C:", 1, 13, 13, 1000), file(other, 1, 13, 13, 1000)], Some(Pagefile::Custom(26 << 10)));
        assert_eq!((two("C:"), two("D:")), (Some(Why::Setting), None));
    }

    #[test]
    fn a_change_that_waits_for_windows_to_restart_is_told_apart() {
        let old = [file("C:", 5, 5, 300, 1000)];
        assert_eq!(why(RAM_16, &old, Some(Pagefile::Managed)), Some(Why::Restart), "PC SETUP's fix");
        assert_eq!(why(RAM_16, &old, Some(Pagefile::Custom(40 << 10))), Some(Why::Restart), "made by hand");
        assert_eq!(why(RAM_16, &[], Some(Pagefile::Managed)), Some(Why::Restart), "it was off");
        // Changed, and still too small.
        assert_eq!(why(RAM_16, &old, Some(Pagefile::Custom(9 << 10))), Some(Why::Setting));
        assert_eq!(why(RAM_16, &old, None), Some(Why::Setting), "a setting that cannot be read");
    }

    #[test]
    fn the_window_reads_it() {
        let short = Short { why: Why::Setting, has: 36 * GB, needed: NEEDED, drive: "C:".into() };
        let json = serde_json::to_string(&short).unwrap();
        assert_eq!(json, r#"{"why":"setting","has":38654705664,"needed":41875931136,"drive":"C:"}"#);
    }

    #[cfg(windows)]
    #[test]
    fn this_pc_says_its_memory_and_page_files() {
        let (ram, files) = now().unwrap();
        assert!(ram > GB, "{ram}");
        for file in &files {
            assert!(file.drive.len() == 2 && file.drive.ends_with(':'), "{file:?}");
            assert!(file.size <= file.most && file.total > file.free, "{file:?}");
        }
        println!("{ram} {files:?} {:?}", short());
    }
}
