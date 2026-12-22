//! The card's memory asked of the system as this process's own (`LEONIDA_VRAM_RESERVE`).
//!
//! The system gives a process a budget of the card's memory and takes from it when other programs ask
//! for some; what the process holds past the budget it moves to the PC's memory, and does not always
//! bring back once there is room again: frames then stay slow until the title is started again. A
//! process may say how much of the card it cannot do without
//! (`IDXGIAdapter3::SetVideoMemoryReservation`): the system holds the budget at no less, and takes from
//! the others first. This is asked on a small card ([`super::small_card`]), for the budget the layer
//! plans with, as far as the system allows (`AvailableForReservation`: about half the card's memory
//! where no other program holds a reservation). It reserves nothing in the sense of an allocation: no
//! byte is taken from any program, and nothing drawn changes.
//!
//! From another port (docs/credits.md). Written here: asked through an adapter of this module's own,
//! outside the look's lock, and by the margin's line for a small card.

use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, IDXGIAdapter3, IDXGIFactory4,
};

/// How often the reservation is looked at.
const EVERY: Duration = Duration::from_secs(1);
/// The change that sets it again.
const STEP: u64 = 32 << 20;
/// The change that is said at info.
const SAID: u64 = 256 << 20;
/// Refusals in a row after which it is not asked again.
const TRIES: u32 = 5;

/// Whether the memory is reserved with `LEONIDA_VRAM_RESERVE` `asked`, on a card with `physical` bytes
/// of its own (0: not known) that shares the PC's memory or not (`uma`; `None`: not known): `0` (`off`,
/// `false`, `no`) never, `1` (`on`, `true`, `yes`) on any card with memory of its own, else on a small
/// one.
fn asked_on(asked: Option<&str>, physical: u64, uma: Option<bool>) -> bool {
    if uma == Some(true) {
        return false;
    }
    match asked.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("0" | "off" | "false" | "no") => false,
        Some("1" | "on" | "true" | "yes") => true,
        _ => uma == Some(false) && super::small_card(physical),
    }
}

/// What to reserve: the budget planned with, at most what the system says it can (`available`; asking
/// for more is refused). What it holds already (`held`) can be reserved again: should the system count
/// its room without it, the next target is not lower for that.
fn target(available: u64, held: u64, budget: u64) -> u64 {
    available.max(held).min(budget)
}

/// Whether the reservation is set for `target`: none was (`set`), or the target moved by [`STEP`] since,
/// or the system holds that much less (`held`). Nothing to reserve (0) leaves what is held.
fn due(target: u64, set: Option<u64>, held: u64) -> bool {
    target != 0 && set.is_none_or(|s| s.abs_diff(target) >= STEP || held.saturating_add(STEP) < target)
}

struct State {
    at: Option<Instant>,
    set: Option<u64>,
    refused: u32,
}

static STATE: Mutex<State> = Mutex::new(State { at: None, set: None, refused: 0 });

/// The host's adapter, for the one call the host has no use for otherwise.
fn adapter(host: &crate::host::Host) -> Option<&'static IDXGIAdapter3> {
    static ADAPTER: OnceLock<Option<IDXGIAdapter3>> = OnceLock::new();
    ADAPTER
        .get_or_init(|| {
            // SAFETY: plain object creation; a live device's identifier.
            unsafe {
                let factory = CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
                factory.EnumAdapterByLuid::<IDXGIAdapter3>(host.device.GetAdapterLuid()).ok()
            }
        })
        .as_ref()
}

/// Whether this run reserves ([`asked_on`]), decided once and said.
fn on(host: &crate::host::Host) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var("LEONIDA_VRAM_RESERVE").ok();
        let on = asked_on(asked.as_deref(), host.adapter_memory(), host.is_uma());
        tracing::info!(on, "card memory: reserved for this process (LEONIDA_VRAM_RESERVE; on for cards of 8 GB and less)");
        on
    })
}

/// Behind a look at the card's memory, outside its lock: once a second at most, the reservation for a
/// planned budget of `budget` bytes. A caller that finds another one here goes on.
pub(super) fn look(host: &crate::host::Host, budget: u64) {
    if !on(host) {
        return;
    }
    let mut state = match STATE.try_lock() {
        Ok(state) => state,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if state.refused >= TRIES || state.at.is_some_and(|at| at.elapsed() < EVERY) {
        return;
    }
    state.at = Some(Instant::now());
    let (Some([[_, used, available, held], _]), Some(adapter)) = (host.video_memory_groups(), adapter(host)) else {
        return;
    };
    let target = target(available, held, budget);
    if !due(target, state.set, held) {
        return;
    }
    // SAFETY: a live adapter, its one node, the card's own memory.
    match unsafe { adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, target) } {
        Ok(()) => {
            if state.set.is_none_or(|s| s.abs_diff(target) >= SAID) {
                tracing::info!(
                    "card memory: {} MB of the card's own reserved for this process, {} MB in use, planned budget {} MB, \
                     the system can reserve {} MB (LEONIDA_VRAM_RESERVE)",
                    target >> 20,
                    used >> 20,
                    budget >> 20,
                    available >> 20
                );
            }
            (state.set, state.refused) = (Some(target), 0);
        }
        Err(e) => {
            state.refused += 1;
            if state.refused == 1 || state.refused == TRIES {
                tracing::warn!(
                    refused = state.refused,
                    "card memory: the system refused to reserve {} MB of the card's own ({e}; it can reserve {} MB)",
                    target >> 20,
                    available >> 20
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    #[test]
    fn a_small_card_reserves_unless_told_not_to() {
        let own = Some(false);
        // (what drivers report for 8 GB and 12 GB cards)
        let (small, large) = (8188 * MB, 12_282 * MB);
        assert!(asked_on(None, small, own) && asked_on(Some(" "), small, own));
        assert!(!asked_on(None, large, own));
        assert!(!asked_on(None, 0, own), "the card's memory not known");
        assert!(!asked_on(None, small, None), "not known to be its own");
        for no in ["0", "off", " No ", "false"] {
            assert!(!asked_on(Some(no), small, own), "{no}");
        }
        for yes in ["1", "on", " Yes "] {
            assert!(asked_on(Some(yes), large, own), "{yes}");
            assert!(!asked_on(Some(yes), small, Some(true)), "a card that shares the PC's memory");
        }
    }

    #[test]
    fn what_is_reserved_is_the_planned_budget_as_far_as_the_system_allows() {
        assert_eq!(target(3900 * MB, 0, 6600 * MB), 3900 * MB);
        assert_eq!(target(7300 * MB, 0, 6600 * MB), 6600 * MB);
        // The system's room counted without what is held does not bring it down.
        assert_eq!(target(100 * MB, 3900 * MB, 6600 * MB), 3900 * MB);
        // A budget that fell does.
        assert_eq!(target(100 * MB, 6600 * MB, 6100 * MB), 6100 * MB);
    }

    #[test]
    fn it_is_set_again_only_where_it_moved() {
        assert!(due(3900 * MB, None, 0));
        assert!(!due(0, None, 0));
        assert!(!due(3900 * MB, Some(3900 * MB), 3900 * MB));
        assert!(!due(3920 * MB, Some(3900 * MB), 3900 * MB));
        assert!(due(3932 * MB, Some(3900 * MB), 3900 * MB));
        assert!(due(3868 * MB, Some(3900 * MB), 3900 * MB));
        assert!(due(3900 * MB, Some(3900 * MB), 3000 * MB), "the system holds less than was set");
    }

    /// On the default card: the reservation is taken, and read back as held.
    #[test]
    #[ignore = "requires a D3D12 device with memory of its own"]
    fn a_reservation_is_held() {
        let Some(host) = crate::host::host() else { return };
        let read = || host.video_memory_groups().expect("the system's figures")[0];
        let [budget, used, available, before] = read();
        let wanted = target(available, before, budget / 4);
        let adapter = adapter(host).expect("the host's adapter");
        // SAFETY: as in `look`.
        unsafe { adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, wanted) }.expect("reserved");
        let [_, _, left, held] = read();
        // SAFETY: as in `look`.
        unsafe { adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, before) }.expect("given back");
        println!(
            "vendor {:x?}: budget {} MB, used {} MB, can reserve {} MB, asked {} MB: held {} MB, can still reserve {} MB",
            host.adapter_ids(),
            budget >> 20,
            used >> 20,
            available >> 20,
            wanted >> 20,
            held >> 20,
            left >> 20
        );
        assert_eq!(held, wanted);
    }
}
