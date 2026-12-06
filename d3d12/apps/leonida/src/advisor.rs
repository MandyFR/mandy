// Portions copied from larp (https://github.com/gamingwithhomie/larp), commit 5b171e5, GPL-3.0-or-later, by its contributors; modified 2026-12-06 for Mandy.
//! Advice at the start, read-only: two settings of the PC that are known to hurt the game, said in the log.
//!
//! 1. An NVIDIA driver that leaves the game's exe at its default shader heap (512 MiB): the device losses of
//!    `0x887A0005` that `leonida nvprofile --install` cures (`leonida_gpu::nvprofile`).
//! 2. Memory that runs below the speed its modules are rated for (the firmware's XMP or EXPO profile left off),
//!    read from the SMBIOS memory device records.
//!
//! Nothing is changed. `LEONIDA_NO_ADVISOR=1` skips both.

/// `LEONIDA_NO_ADVISOR=1`: no advice at the start.
pub const NO_ADVISOR_ENV: &str = "LEONIDA_NO_ADVISOR";

/// Whether [`NO_ADVISOR_ENV`]'s value silences the advice: `1`.
fn silenced(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Says in the log what the checks find. Sub-millisecond, no administrator rights.
#[cfg(windows)]
pub fn check() {
    if silenced(std::env::var(NO_ADVISOR_ENV).ok().as_deref()) {
        return;
    }
    let exes = leonida_gpu::nvprofile::exe_names(&[]);
    // No NVIDIA driver (or its settings unreadable): nothing to say.
    if let Ok(Some((exe, heap))) = leonida_gpu::nvprofile::first_unraised(&exes) {
        crate::out::say_err!(
            "advice: the NVIDIA shader heap of {exe} is {} (the driver's 512 MiB unless set); device losses \
             (0x887A0005) are known with it. `leonida nvprofile --install` raises it ({NO_ADVISOR_ENV}=1 hides this)",
            leonida_gpu::nvprofile::describe(heap)
        );
    }
    if let Some((configured, rated)) = memory_below_rated() {
        crate::out::say_err!(
            "advice: the memory runs at {configured} MT/s, below the {rated} MT/s its modules are rated for (the \
             firmware's XMP or EXPO profile is off); the game is CPU- and memory-bound ({NO_ADVISOR_ENV}=1 hides this)"
        );
    }
}

#[cfg(not(windows))]
pub fn check() {}

/// The slowest populated module running below its rating, from the firmware's SMBIOS tables.
#[cfg(windows)]
fn memory_below_rated() -> Option<(u16, u16)> {
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemFirmwareTable(provider: u32, id: u32, buffer: *mut u8, size: u32) -> u32;
    }
    // SAFETY: a size query, nothing written.
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if !(16..=4 << 20).contains(&size) {
        return None;
    }
    let mut table = vec![0u8; size as usize];
    // SAFETY: `table` holds `size` bytes.
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, table.as_mut_ptr(), size) };
    if !(16..=size).contains(&got) {
        return None;
    }
    // The raw data's header (8 bytes), then the structures.
    slowest_below_rated(&table[8..got as usize])
}

/// SMBIOS memory device (type 17): its size, its rated speed and the speed it is configured at.
const MEMORY_DEVICE: u8 = 17;
const SIZE_AT: usize = 0x0C;
const RATED_AT: usize = 0x15;
const CONFIGURED_AT: usize = 0x20;

/// In the SMBIOS structures `data`, the populated module with the lowest configured speed among those running
/// more than 200 MT/s below their rating, as (configured, rated).
fn slowest_below_rated(data: &[u8]) -> Option<(u16, u16)> {
    let word = |at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
    let mut slowest: Option<(u16, u16)> = None;
    let mut at = 0usize;
    while at + 4 <= data.len() {
        let kind = data[at];
        let length = usize::from(data[at + 1]);
        if length < 4 || at + length > data.len() {
            break;
        }
        if kind == MEMORY_DEVICE && length >= CONFIGURED_AT + 2 {
            let size = word(at + SIZE_AT);
            let rated = word(at + RATED_AT);
            let configured = word(at + CONFIGURED_AT);
            let populated = size != 0 && size != 0xFFFF;
            if populated && (2400..20000).contains(&rated) && configured >= 1600 && configured + 200 < rated {
                slowest = match slowest {
                    Some(found) if found.0 <= configured => Some(found),
                    _ => Some((configured, rated)),
                };
            }
        }
        // The structure's strings end at two zero bytes.
        let Some(end) = data[at + length..].windows(2).position(|pair| pair == [0, 0]) else {
            break;
        };
        at += length + end + 2;
    }
    slowest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(size: u16, rated: u16, configured: u16, strings: &[u8]) -> Vec<u8> {
        let mut record = vec![0u8; 0x28];
        record[0] = MEMORY_DEVICE;
        record[1] = record.len() as u8;
        record[SIZE_AT..SIZE_AT + 2].copy_from_slice(&size.to_le_bytes());
        record[RATED_AT..RATED_AT + 2].copy_from_slice(&rated.to_le_bytes());
        record[CONFIGURED_AT..CONFIGURED_AT + 2].copy_from_slice(&configured.to_le_bytes());
        record.extend_from_slice(strings);
        record.extend_from_slice(if strings.is_empty() { &[0, 0] } else { &[0] });
        record
    }

    #[test]
    fn the_slowest_module_below_its_rating_is_found() {
        let mut data = vec![0, 8, 0, 0, 0, 0, 0, 0];
        data.extend_from_slice(b"FW\0\0");
        data.extend_from_slice(&device(16384, 3200, 3200, b"A1\0"));
        assert_eq!(slowest_below_rated(&data), None);
        data.extend_from_slice(&device(16384, 3600, 2666, b"A2\0"));
        data.extend_from_slice(&device(16384, 3200, 2133, b"B2\0"));
        assert_eq!(slowest_below_rated(&data), Some((2133, 3200)));
    }

    #[test]
    fn empty_and_unknown_slots_are_left_out() {
        let mut data = device(0, 3200, 2133, &[]);
        data.extend_from_slice(&device(0xFFFF, 3200, 2133, &[]));
        assert_eq!(slowest_below_rated(&data), None);
    }

    #[test]
    fn broken_tables_end_the_walk() {
        assert_eq!(slowest_below_rated(&[]), None);
        assert_eq!(slowest_below_rated(&[MEMORY_DEVICE, 2, 0, 0]), None);
        assert_eq!(slowest_below_rated(&[MEMORY_DEVICE, 0x28, 0, 0, 0, 0]), None);
        let mut unterminated = device(16384, 3200, 2133, &[]);
        unterminated.pop();
        assert_eq!(slowest_below_rated(&unterminated), Some((2133, 3200)));
    }

    #[test]
    fn only_one_silences() {
        assert!(!silenced(None));
        assert!(!silenced(Some("0")));
        assert!(silenced(Some(" 1 ")));
    }
}
