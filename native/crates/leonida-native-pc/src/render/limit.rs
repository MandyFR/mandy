//! How much of the card's memory the game may take, and what goes beside it when that is not enough (`docs/PC_RENDER.md`, "A limit for the card's
//! memory").
//!
//! Windows says what it gives us of the card. The player may want less than all of it in use ([`set_most`]): of the whole card, as the system's own tools
//! show it, so what other programs hold comes off it ([`others_hold`]); a card of 12 GB with 8 asked for had 8.9 in use else. And with [`set_beside`] the textures of the
//! files go into ordinary memory where the card would come nearer than a tenth to that: the card reads them there over the bus, which is slow, but
//! what it draws into and its structures for rays keep their places. (Without it Windows chooses what goes, and brings it back late.)
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Bytes the player wants in use on the card at the most (0: what Windows gives).
static MOST: AtomicU64 = AtomicU64::new(0);
/// Bytes of the card that other programs hold, as last taken.
static HELD: AtomicU64 = AtomicU64::new(0);
/// They follow by steps of this at the least: what others hold goes up and down a little all the time.
const STEP: u64 = 128 << 20;
static BESIDE: AtomicBool = AtomicBool::new(false);
/// So much stays free under the limit at the least.
const FREE: u64 = 512 << 20;
/// So much of the PC's memory, and of what Windows can promise of it, is left to others.
const OTHERS: u64 = 2 << 30;

/// No more than so many MiB of the card's memory are to be in use; none: what Windows gives the game. Counts at once.
pub(crate) fn set_most(mib: Option<u64>) {
    let bytes = mib.unwrap_or(0) << 20;
    if MOST.swap(bytes, Relaxed) != bytes {
        tracing::info!("PC renderer: the card's memory: {}", mib.map_or("as much as Windows gives".into(), |mib| format!("{mib} MiB at the most")));
    }
}

/// Textures of the files go into ordinary memory when the card's comes near its limit. Counts at once.
pub(crate) fn set_beside(on: bool) {
    if BESIDE.swap(on, Relaxed) != on {
        tracing::info!("PC renderer: textures go beside the card when its memory comes near the limit: {}", if on { "yes" } else { "no" });
    }
}

pub(crate) fn beside() -> bool {
    BESIDE.load(Relaxed)
}

/// Whether the player has set one.
pub(crate) fn is_set() -> bool {
    MOST.load(Relaxed) != 0
}

/// Other programs hold so many bytes of the card now.
pub(crate) fn others_hold(bytes: u64) {
    let was = HELD.load(Relaxed);
    if bytes.abs_diff(was) < STEP {
        return;
    }
    HELD.store(bytes, Relaxed);
    if is_set() {
        tracing::info!("PC renderer: the card's memory: other programs hold {} MiB, {} are the game's", bytes >> 20, of(u64::MAX) >> 20);
    }
}

/// Of so many bytes that there are, those the game may have.
pub(crate) fn of(bytes: u64) -> u64 {
    match MOST.load(Relaxed) {
        0 => bytes,
        most => bytes.min(ours(most, HELD.load(Relaxed))),
    }
}

/// The game's part of `most` bytes for the whole card: less what `others` hold, an eighth at the most: what does not fit is taken
/// from the textures alone, which were at their coarsest with a quarter.
fn ours(most: u64, others: u64) -> u64 {
    most - others.min(most / 8)
}

/// What is left until textures go beside the card (below nought: what is over), with `used` bytes of a limit of `room`.
pub(super) fn left([used, room]: [u64; 2]) -> i64 {
    let line = room.saturating_sub((room / 10).max(FREE));
    line as i64 - used as i64
}

/// Memory of the PC's own that only the card uses.
pub(super) fn ordinary() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    }
}

fn of_the_pc() -> Option<MEMORYSTATUSEX> {
    // SAFETY: a plain question with a structure that says how large it is.
    unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut all) != 0).then_some(all)
    }
}

/// How many bytes Windows can still promise anybody.
pub(super) fn commit_left() -> Option<u64> {
    of_the_pc().map(|all| all.ullAvailPageFile)
}

/// Whether the PC has so many bytes of its memory for the card, with enough left for everybody else.
pub(super) fn ordinary_has(bytes: u64) -> bool {
    of_the_pc().is_some_and(|all| all.ullAvailPhys.min(all.ullAvailPageFile) >= bytes + OTHERS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_gets_what_others_leave_and_seven_eighths_at_the_least() {
        const MIB: u64 = 1 << 20;
        assert_eq!([0, 900, 3000].map(|others| ours(8192 * MIB, others * MIB) / MIB), [8192, 7292, 7168]);
    }

    #[test]
    fn a_tenth_stays_free_and_half_a_gigabyte_at_the_least() {
        const GIB: u64 = 1 << 30;
        assert_eq!(left([4 * GIB, 10 * GIB]), 5 * GIB as i64);
        assert_eq!(left([4 * GIB, 4 * GIB]), -(FREE as i64));
        assert_eq!(left([GIB, 0]), -(GIB as i64));
    }
}
