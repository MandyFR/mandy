//! How much of the card's memory the game may take, and what goes beside it when that is not enough (`docs/PC_RENDER.md`, "A limit for the card's
//! memory").
//!
//! Windows says what it gives us of the card. The player may want less than all of it in use ([`set_most`]): of the whole card, as the system's own tools
//! show it, so what other programs hold comes off it ([`others_hold`]); a card of 12 GB with 8 asked for had 8.9 in use else. And with [`set_beside`] the textures of the
//! files go into ordinary memory where the card would come nearer than a tenth to that: the card reads them there over the bus, which is slow, but
//! what it draws into and its structures for rays keep their places. (Without it Windows chooses what goes, and brings it back late.)
use std::sync::OnceLock;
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
/// On a Mac this part of its memory is, if that is more: macOS packs memory up, and unpacks it again, long before nothing is free. (WinMac saw it do so
/// all the time with 14 % free of 24 GB.)
const OTHERS_OF_A_MAC: u64 = 8;

/// Macs with no more memory than this have half of it for the card where the player says nothing. D3DMetal gives the card four fifths of any Mac's memory, but the
/// game's own has to go there as well, some 8 GiB. A game that begins with less also wants less of the world at once (`system::small_card`). It has to be so
/// from the start: what D3DMetal once had it keeps (WinMac's docs/macos.md).
const SMALL_MAC: u64 = 18 << 30;

fn for_a_small_mac(all: u64) -> Option<u64> {
    (all <= SMALL_MAC).then_some(all / 2)
}

/// The limit that counts: the `player`'s, else a `small_mac`'s (0: none).
fn most_of(player: u64, small_mac: u64) -> u64 {
    if player == 0 { small_mac } else { player }
}

fn most() -> u64 {
    most_of(MOST.load(Relaxed), small_macs())
}

/// Whether this is a Mac with little memory, whatever limit the player sets.
pub(super) fn on_a_small_mac() -> bool {
    small_macs() != 0
}

/// What such a Mac has for the card; 0: this is none.
fn small_macs() -> u64 {
    static SMALL: OnceLock<u64> = OnceLock::new();
    let small = || {
        // (`LEONIDA_NATIVE_MAC_GIB`: as if the Mac had so much memory, to try on a large one what a small one does.)
        let said = std::env::var("LEONIDA_NATIVE_MAC_GIB").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|gib| gib << 30);
        let all = said.or_else(|| of_the_pc().map(|all| all.ullTotalPhys));
        let small = crate::panels::on_mac().then_some(all).flatten().and_then(for_a_small_mac).unwrap_or(0);
        if small != 0 {
            tracing::info!("PC renderer: the card's memory: {} MiB at the most, as this Mac has {} GiB in all", small >> 20, all.unwrap_or(0) >> 30);
        }
        small
    };
    *SMALL.get_or_init(small)
}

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

/// Whether there is one: the player's, or a small Mac's.
pub(crate) fn is_set() -> bool {
    most() != 0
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
    match most() {
        0 => bytes,
        most => bytes.min(ours(most, HELD.load(Relaxed))),
    }
}

/// What the game may have of the card's memory, with `used` that it has and `given` by Windows ([`set_most`]). On a Mac less, as the Mac's memory fills up.
pub(super) fn room([used, given]: [u64; 2]) -> u64 {
    static MAC: OnceLock<bool> = OnceLock::new();
    let given = of(given);
    match MAC.get_or_init(crate::panels::on_mac).then(of_the_pc).flatten() {
        Some(mac) => of_a_macs(given, used, mac.ullAvailPhys, mac.ullTotalPhys),
        None => given,
    }
}

/// The same on a Mac with `free` of `all` its memory. The card has none of its own there: what the game's own memory takes, and other programs, is gone for
/// the card too, and the driver's figure (28 of 36 GiB, whatever happens) knows nothing of it.
fn of_a_macs(given: u64, used: u64, free: u64, all: u64) -> u64 {
    given.min((used + free).saturating_sub(OTHERS.max(all / OTHERS_OF_A_MAC)))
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

/// How many bytes of the PC's memory nobody has, for the tests. (Wine on a Mac counts as vm_stat does: what is free and what is inactive, and what the card has is neither.)
#[cfg(test)]
pub(super) fn free() -> Option<u64> {
    of_the_pc().map(|all| all.ullAvailPhys)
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

    /// A Mac with 16 or 18 GB says it has more for the card than it can do without; the larger ones are left as they are.
    #[test]
    fn a_small_mac_has_half_its_memory_for_the_card() {
        const GIB: u64 = 1 << 30;
        assert_eq!([8, 16, 18].map(|all| for_a_small_mac(all * GIB)), [4, 8, 9].map(|card| Some(card * GIB)));
        assert_eq!([24, 32, 36, 128].map(|all| for_a_small_mac(all * GIB)), [None; 4]);
        // (Windows' count of the memory may be a little less than there is.)
        assert_eq!(for_a_small_mac(16 * GIB - 1), Some(8 * GIB - 1));
        assert_eq!([most_of(0, 8 * GIB), most_of(20 * GIB, 8 * GIB), most_of(6 * GIB, 0), most_of(0, 0)], [8 * GIB, 20 * GIB, 6 * GIB, 0], "what the player says counts");
    }

    /// A Mac's card has no memory of its own: what the game's own memory and other programs take is not there for the card either.
    #[test]
    fn a_macs_card_may_have_what_nobody_else_has() {
        const GIB: u64 = 1 << 30;
        // Plenty is free: as much as the driver gives.
        assert_eq!(of_a_macs(24 * GIB, GIB, 30 * GIB, 32 * GIB), 24 * GIB);
        // It has 12 GiB, and 6 are free: it may have 2 more, and an eighth of the Mac's 32 is left to others.
        assert_eq!(of_a_macs(24 * GIB, 12 * GIB, 6 * GIB, 32 * GIB), 14 * GIB);
        // A small Mac leaves them 2 GiB all the same.
        assert_eq!(of_a_macs(6 * GIB, 3 * GIB, 3 * GIB, 8 * GIB), 4 * GIB);
        // Less is free than they are left: it has too much already.
        assert_eq!(of_a_macs(24 * GIB, 12 * GIB, GIB, 32 * GIB), 9 * GIB);
        assert_eq!(of_a_macs(24 * GIB, GIB, GIB, 32 * GIB), 0);
    }
}
