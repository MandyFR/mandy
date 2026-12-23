// The small things that are seen of a player: the indicators of their vehicle, the weapon on their back, and what stands
// open of the vehicle they left. Included into `hook.rs`; what is said of the first two is in `leonida_looks.rs`. Written
// for Leonida.

/// The lamps that flash on the vehicle of a reference, and the call that has them flash: the title's own natives, which
/// the application calls (`leonida_hle::online::Title`).
type LampsOf = fn([u64; 2]) -> Option<u8>;
type SetLamps = fn([u64; 2], u8);
static LAMPS: std::sync::OnceLock<(LampsOf, SetLamps)> = std::sync::OnceLock::new();

pub fn leonida_lamps(of: LampsOf, set: SetLamps) {
    let _ = LAMPS.set((of, set));
}

/// A lamp seen dark between two flashes is still on.
const FLASHES_MS: u64 = 900;

/// The lamps of the vehicle this PC's player drives: when each was last lit.
#[derive(Clone, Copy, Default)]
struct Lit {
    veh: u64,
    at_ms: [u64; 2],
}

impl Lit {
    fn look(&mut self, veh: u64, lamps: u8, now_ms: u64) -> u8 {
        if self.veh != veh {
            *self = Self { veh, at_ms: [0; 2] };
        }
        let mut on = 0;
        for (i, at) in self.at_ms.iter_mut().enumerate() {
            if lamps & (1 << i) != 0 {
                *at = now_ms;
            }
            if *at != 0 && now_ms.saturating_sub(*at) < FLASHES_MS {
                on |= 1 << i;
            }
        }
        on
    }
}

static LIT: Mutex<Lit> = Mutex::new(Lit { veh: 0, at_ms: [0; 2] });

/// What the others are to see: `drives`, the vehicle this player drives; `chosen`, their weapon, and `said`, the one in
/// their hand; `air`, how they are in the air.
fn say_own_looks(
    base: u64,
    rvas: &RvaTable,
    tick: u64,
    drives: Option<u64>,
    (chosen, said): (u32, u32),
    air: impl FnOnce() -> u8,
) {
    if tick % 3 != 0 {
        return;
    }
    let lamps = drives.and_then(|veh| {
        let handle = get_entity_script_handle(base, rvas, veh)?;
        let lamps = LAMPS.get()?.0(handle.0)?;
        Some(LIT.lock().unwrap_or_else(|e| e.into_inner()).look(veh, lamps, hook_monotonic_ms()))
    });
    let away = if chosen == said || is_bare_hands(base, rvas, chosen) { 0 } else { chosen };
    if drives.is_none() {
        crate::coop::leonida_say_foot(0);
    }
    crate::coop::leonida_say_looks(away, lamps.unwrap_or(0), air());
}

/// The lamps told to a copy: whose, which vehicle, and what.
static LAMPS_TOLD: Mutex<Vec<(u32, u64, u8)>> = Mutex::new(Vec::new());

/// The copy of a player's vehicle has its lamps.
fn show_lamps(base: u64, rvas: &RvaTable, peer_id: u32, veh: u64) {
    let (Some((_, set)), Some((_, lamps))) = (LAMPS.get(), crate::coop::leonida_looks_of(peer_id)) else {
        return;
    };
    let mut told = LAMPS_TOLD.lock().unwrap_or_else(|e| e.into_inner());
    let was = told.iter().position(|t| t.0 == peer_id);
    // (A vehicle just made has none on.)
    if was.map_or(lamps == 0, |i| told[i] == (peer_id, veh, lamps)) {
        return;
    }
    let Some(handle) = get_entity_script_handle(base, rvas, veh) else {
        return;
    };
    set(handle.0, lamps);
    was.map(|i| told.remove(i));
    if told.len() >= 32 {
        told.remove(0);
    }
    told.push((peer_id, veh, lamps));
}

/// The weapons given to a character for its back: whose, the character, the weapon.
const ON_ONE_BACK: usize = 8;
static ON_BACKS: Mutex<Vec<(u32, u64, u32)>> = Mutex::new(Vec::new());

/// A player who joins with a gun on their back had bare hands here until they took it: their character is given it, once,
/// and goes on holding what they hold.
fn carries_on_their_back(base: u64, rvas: &RvaTable, peer_id: u32, ped: u64, holds: u32) {
    let Some((away, _)) = crate::coop::leonida_looks_of(peer_id).filter(|l| l.0 != 0 && l.0 != holds) else {
        return;
    };
    let given = (peer_id, ped, away);
    let mut all = ON_BACKS.lock().unwrap_or_else(|e| e.into_inner());
    if all.contains(&given) {
        return;
    }
    all.retain(|g| g.0 != peer_id || g.1 == ped);
    // (Nobody has more on their back than that, whatever they say.)
    if all.iter().filter(|g| g.0 == peer_id).count() >= ON_ONE_BACK {
        return;
    }
    all.push(given);
    drop(all);
    if rvas.fn_get_weapon_info == 0 || has_ped_got_weapon_native(base, rvas, ped, away) {
        return;
    }
    // SAFETY: the title's own look-up of a weapon by its key: null for one it does not know.
    let info: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_weapon_info) as usize) };
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
    if info(away) <= 0x10000 || number == 0 {
        return;
    }
    let added = [rvas.fn_get_ped_inv_alt, rvas.fn_get_ped_inventory].into_iter().filter(|f| *f != 0).any(|f| {
        // SAFETY: the title's own look-up of a character's inventory, by its number.
        let inventory: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + f) as usize) };
        let inventory = inventory(number);
        inventory > 0x10000 && add_weapon_via_wep_inv(base, rvas, inventory, away) != 0
    });
    if added {
        let _ = sync_coop_peer_weapon(base, rvas, ped, holds);
    }
}

/// The doors, bonnet and boot that stand open of the vehicle this player left: told while they are within twenty metres of
/// it. From farther they stay as they were told last: nothing said was all of them shut, and the boot closed at the
/// friends' as its owner walked away.
fn doors_of_the_vehicle_left(base: u64, rvas: &RvaTable, veh: u64, from: [f32; 3]) -> Option<u8> {
    const SEEN_FROM_M: f32 = 20.0;
    if veh <= 0x10000 {
        return None;
    }
    let near = trainer::is_entity_live_in_pool(base, rvas, rvas.vehicle_pool, veh)
        && trainer::read_entity_basis_and_pos(veh, rvas).is_some_and(|(_, _, _, at)| length(minus(at, from)) <= SEEN_FROM_M);
    if near { Some(read_vehicle_doors_open_mask(base, rvas, veh)) } else { crate::coop::local_veh_door_mask_override() }
}

#[cfg(test)]
mod leonida_lamps_tests {
    use super::fake_title::{self, Kind, title};
    use super::*;

    #[test]
    fn a_lamp_that_flashes_is_on_until_it_stays_dark() {
        let mut lit = Lit::default();
        assert_eq!(lit.look(7, 0, 1_000), 0);
        // Half a second lit, half a second dark: the left one.
        for ms in (1_000..6_000).step_by(100) {
            assert_eq!(lit.look(7, u8::from(ms / 500 % 2 == 0), ms), 1, "at {ms}");
        }
        assert_eq!(lit.look(7, 2, 6_100), 3);
        assert_eq!((lit.look(7, 0, 6_900), lit.look(7, 0, 7_100)), (2, 0));
        assert_eq!((lit.look(7, 3, 8_000), lit.look(8, 0, 8_036)), (3, 0), "another vehicle");
    }

    #[test]
    fn a_boot_left_open_stays_open_as_its_owner_walks_away() {
        use crate::coop::{DOOR_BIT_FL, set_local_veh_door_mask};
        let t = title();
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        let seen = |veh, from: [f32; 3]| doors_of_the_vehicle_left(fake_title::BASE, &t.table, veh, from);
        set_local_veh_door_mask(Some(DOOR_BIT_FL));
        assert_eq!(seen(car, [25.0, 0.0, 0.0]), Some(DOOR_BIT_FL), "as it was told last");
        fake_title::remove(car);
        assert_eq!(seen(car, [0.0; 3]), Some(DOOR_BIT_FL), "the title took it away here");
        assert_eq!(seen(0, [0.0; 3]), None, "there is none");
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        assert_eq!(seen(car, [10.0, 0.0, 0.0]), Some(0), "looked at from near by");
        set_local_veh_door_mask(None);
    }
}
