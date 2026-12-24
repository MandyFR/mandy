//! Get all weapons: every weapon of the menu's own list, added to the player's inventory by the title's own
//! inventory functions, as a pickup adds one (1.0.2.1 only).
//!
//! The title's registry has more, some of which may come with an edition of the title or be kept apart by a shop, and says
//! nothing of that: they are given to nobody, by the menu or by a friend, and named in the log ([`listed`]).
//!
//! The give natives cannot be called from the game-actions update: `VI_GIVE_ITEM_TO_PED_ASYNC` wants a task type
//! of a calling script program and ends the title without one, and `_GIVE_WEAPON_COLLECTION_TO_PED` replaces what
//! the player carries with a mission loadout. Under those natives the title adds a weapon with plain functions,
//! which need no script context: the player's inventory by entity id, the weapon's info by item hash, whether the
//! inventory can take it (no when that kind is full), and its give of an item to a ped, given a request as a pickup
//! fills it. The give is the add and what the title does after it: the add only opens an inventory transaction, and
//! the give hands the transaction to the inventory's owner to be finished. Weapons added without that step were
//! reported carried but not usable, later adds failing (Pooldead's runs on #3391); with the give the title shows its
//! pickup notice for each weapon. The give's place, its arguments and the title's id of no transaction were read
//! from this build's code (the add's callers), not from El1xr's map.
//!
//! The functions' places, the request's layout and the item registry's are kylepelham/El1xr's `modmenu/weapons.rs`
//! (GPL-3.0), which takes them from VIper's map of 1.0.2.1 (Ancient-Souzou/Whiplash-Contribution, LGPL-2.1). Each
//! function's first bytes are compared with this build's before it is called.

use std::sync::Mutex;

use leonida_core::title_code::Code;

use crate::player::mem;

use super::Game;

/// HAS_PED_GOT_WEAPON (Ped, Hash, int, BOOL) and SET_CURRENT_PED_WEAPON (Ped, Hash, BOOL now, int, BOOL, BOOL, int).
pub(super) const HAS_PED_GOT_WEAPON: u64 = 0x770B_D743_7213_4FD0;
const SET_CURRENT_PED_WEAPON: u64 = 0xAB68_83F3_5209_6D4D;
const MAKE_PED_DROP_WEAPON: u64 = 0x1AFD_2C98_310B_39A2;

/// A weapon whose place is taken: one of those carried there is taken in hand, put down, and the new one given.
/// The title drops only the weapon in hand, and takes its time to bring it there.
struct Swap {
    wanted: u32,
    rounds: u32,
    /// Those that may go, in order, and the one in hand now.
    others: Vec<u32>,
    /// What comes next, and at which of the title's updates.
    next: Next,
    at: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Next {
    Equip,
    Drop,
    Give,
}

static SWAP: Mutex<Option<Swap>> = Mutex::new(None);
/// The title's updates between two steps: the weapon comes to the hand, or its place is seen free.
const TO_HAND: u64 = 150;
const TO_GROUND: u64 = 90;

/// Those of `carried` that share a place with `wanted`: the title carries two small guns (pistols, submachine
/// guns) and two large ones. The same kind comes first.
fn in_its_place(wanted: u32, carried: &[u32]) -> Vec<u32> {
    let kind_of = |hash: u32| {
        leonida_menu::weapons::KINDS.iter().position(|(_, all)| all.iter().any(|w| w.hash == hash))
    };
    // 0 small, 1 large, 2 thrown.
    let size = |kind: usize| match leonida_menu::weapons::KINDS[kind].0 {
        "Pistols" | "Submachine guns" => 0,
        "Thrown" => 2,
        _ => 1,
    };
    let Some(mine) = kind_of(wanted) else { return Vec::new() };
    let mut others: Vec<(bool, u32)> = carried
        .iter()
        .filter_map(|&hash| kind_of(hash).map(|kind| (kind, hash)))
        .filter(|&(kind, hash)| hash != wanted && size(kind) == size(mine) && size(kind) != 2)
        .map(|(kind, hash)| (kind != mine, hash))
        .collect();
    others.sort_by_key(|&(other_kind, _)| other_kind);
    others.into_iter().map(|(_, hash)| hash).collect()
}

/// The weapons of the menu's list the player carries.
unsafe fn carried(game: &Game) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for weapon in leonida_menu::weapons::KINDS.iter().flat_map(|(_, all)| *all) {
        // SAFETY: forwarded from this function's contract.
        if unsafe { carries(game, weapon.hash) }? {
            out.push(weapon.hash);
        }
    }
    Ok(out)
}

/// Whether the player carries this weapon, in the hand or not.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn carries(game: &Game, weapon: u32) -> Result<bool, String> {
    // SAFETY: forwarded from this function's contract.
    let [p0, p1] = unsafe { game.player_ref() }?;
    // SAFETY: the ped, a hash, an int and a BOOL.
    let has = unsafe { game.native(HAS_PED_GOT_WEAPON, &[p0, p1, u64::from(weapon), 0, 0]) }?;
    Ok(has[0] & 0xFF != 0)
}

/// Whether a swap has a step to take at this update.
pub(super) fn waits(frame: u64) -> bool {
    SWAP.try_lock().is_ok_and(|s| s.as_ref().is_some_and(|s| frame >= s.at))
}

/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    let mut swap = SWAP.lock().unwrap_or_else(|e| e.into_inner());
    let Some(now) = swap.as_mut().filter(|s| frame >= s.at) else { return };
    let done = match now.next {
        Next::Equip if now.others.is_empty() => Some(Err("no place made for it".to_owned())),
        Next::Equip => {
            let args = [u64::from(now.others[0]), 1, 0, 0, 0, 0];
            (now.next, now.at) = (Next::Drop, frame + TO_HAND);
            // SAFETY: the ped, a hash, and what the native takes after it.
            unsafe { game.on_player(SET_CURRENT_PED_WEAPON, &args) }.err().map(Err)
        }
        Next::Drop => {
            (now.next, now.at) = (Next::Give, frame + TO_GROUND);
            // SAFETY: the ped, a BOOL, an int and two BOOLs.
            unsafe { game.on_player(MAKE_PED_DROP_WEAPON, &[1, 0, 0, 0]) }.err().map(Err)
        }
        // SAFETY: forwarded from this function's contract.
        Next::Give => match unsafe { give(game, &[now.wanted], now.rounds) } {
            Ok((1, _)) => Some(Ok(())),
            Ok(_) => {
                now.others.remove(0);
                (now.next, now.at) = (Next::Equip, frame);
                None
            }
            Err(why) => Some(Err(why)),
        },
    };
    if let Some(done) = done {
        match done {
            Ok(()) => super::log(&format!("weapon {:08x}: given in another's place", now.wanted)),
            Err(why) => {
                super::log(&format!("weapon {:08x}: not given: {why}", now.wanted));
                leonida_menu::knobs::tell(NO_ROOM, true);
            }
        }
        *swap = None;
    }
}

const NO_ROOM: &str = "You carry this weapon already, or have no room for its kind.";

/// The functions called, by their place in the image, and the code each starts with on 1.0.2.1.
const INVENTORY_OF: usize = 0x050A_B0D0;
const WEAPON_INFO: usize = 0x0008_1790;
const CAN_ADD: usize = 0x02EC_72C0;
const GIVE: usize = 0x0192_D2A0;
const PROLOGUES: [(usize, Code); 4] = [
    (INVENTORY_OF, Code::new(12, 0xd145_4c1e_aba2_d3f8)),
    (WEAPON_INFO, Code::new(13, 0x3a84_471f_c598_bf40)),
    (CAN_ADD, Code::new(12, 0xc8b2_cfc7_6f04_33c0)),
    (GIVE, Code::new(12, 0xf399_7dbc_9349_b838)),
];

/// The title's id of no transaction (a u32 it sets at start), which the give leaves when nothing was added.
const NO_TRANSACTION: usize = 0x0AB3_CD80;

/// The player's entity id in its ped.
const ENTITY_ID: usize = 0x9C;
/// Where in what [`INVENTORY_OF`] gives the inventory the add functions take is.
const INVENTORY_PART: usize = 0x190;

/// The item registry (a pointer): its records at +0x58, their count (u16) at +0x60; a record is 104 bytes from +8
/// on, with the item's hash at +0x08 and its type at +0x10.
const REGISTRY: usize = 0x0ABB_75A0;
const RECORDS: usize = 0x58;
const RECORD_COUNT: usize = 0x60;
const RECORD_LEN: usize = 104;
const RECORD_FIRST: usize = 8;
const RECORD_HASH: usize = 0x08;
const RECORD_TYPE: usize = 0x10;
/// joaat("weapon"): the type of a weapon item.
const WEAPON_TYPE: u32 = 0xE68A_4A98;
/// Weapon items the title keeps out of the player's reach (El1xr's list).
const HIDDEN: [u32; 3] = [0x86C4_F67D, 0x0621_0773, 0x3858_6BE1];

/// The add request: 0x88 bytes, the weapon at +0x64, where it comes from at +0x70 (a pickup), its rounds at +0x74
/// and the slot asked at +0x78 ([`ANY_SLOT`]: the title picks).
const REQUEST_LEN: usize = 0x88;
const REQUEST_WEAPON: usize = 0x64;
const REQUEST_SOURCE: usize = 0x70;
const REQUEST_AMMO: usize = 0x74;
const REQUEST_SLOT: usize = 0x78;
const FROM_PICKUP: u32 = 0xBC93_F7C8;
const ANY_SLOT: u32 = 0xA121_2100;
/// The rounds the menu gives with a weapon.
pub(super) const AMMO: u32 = 9999;

/// A block handed to the title, aligned as its own structures are.
#[repr(C, align(16))]
struct Block<const N: usize>([u8; N]);

/// The weapons of the menu's list among `items`, and the others.
fn listed(items: Vec<u32>) -> (Vec<u32>, Vec<u32>) {
    items.into_iter().partition(|hash| leonida_menu::weapons::named(*hash).is_some())
}

/// Every weapon item of the registry, in its order.
fn weapon_items(base: usize) -> Result<Vec<u32>, String> {
    let ptr = |at: usize| {
        mem::read_u64(at)
            .map(|v| v as usize)
            .filter(|&v| v >= 0x1_0000)
    };
    let registry = ptr(base + REGISTRY).ok_or("the item registry is not there yet")?;
    let records = ptr(registry + RECORDS).ok_or("the item registry has no records")?;
    let count = mem::read_vec(registry + RECORD_COUNT, 2)
        .map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let count = count.ok_or("the item registry is unreadable")?;
    let all = mem::read_vec(records, RECORD_FIRST + count * RECORD_LEN)
        .ok_or("the item records are unreadable")?;
    Ok(weapons_of(&all, count))
}

/// The weapon items among `count` records read from the registry's records pointer on.
fn weapons_of(all: &[u8], count: usize) -> Vec<u32> {
    let word = |at: usize| u32::from_le_bytes([all[at], all[at + 1], all[at + 2], all[at + 3]]);
    (0..count)
        .map(|i| RECORD_FIRST + i * RECORD_LEN)
        .filter(|&at| word(at + RECORD_TYPE) == WEAPON_TYPE)
        .map(|at| word(at + RECORD_HASH))
        .filter(|hash| !HIDDEN.contains(hash))
        .collect()
}

/// Gives the player every weapon of the list the inventory can take, with ammunition.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn give_all(game: &Game) -> Result<String, String> {
    let (items, others) = listed(weapon_items(game.base)?);
    if !others.is_empty() {
        let names: Vec<String> = others.iter().map(|hash| format!("{hash:08x}")).collect();
        super::log(&format!("{} weapons of the title's are not on the list and are not given: {}", others.len(), names.join(" ")));
    }
    // SAFETY: forwarded from this function's contract.
    let (given, full) = unsafe { give(game, &items, AMMO) }?;
    let all = items.len();
    Ok(format!("{given} of {all} weapons given ({full} not taken: carried, or that kind full)"))
}

/// Gives the player one weapon of the list, with so many rounds: what the menu names, or what a friend gives.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn give_one(game: &Game, hash: u32, rounds: u32) -> Result<(bool, String), String> {
    if leonida_menu::weapons::named(hash).is_none() {
        tracing::info!("weapon {hash:08x} is not on the menu's list: refused");
        leonida_menu::knobs::tell("This weapon cannot be given.", true);
        return Err(format!("weapon {hash:08x} is not on the menu's list: refused"));
    }
    if !weapon_items(game.base)?.contains(&hash) {
        leonida_menu::knobs::tell("The game does not have this weapon.", true);
        return Err(format!("weapon {hash:08x} is not in the registry"));
    }
    // SAFETY: forwarded from this function's contract.
    let (given, full) = unsafe { give(game, &[hash], rounds) }?;
    if given == 0 {
        // SAFETY: as above.
        let carried = unsafe { carried(game) }?;
        let others = in_its_place(hash, &carried);
        if carried.contains(&hash) || others.is_empty() {
            leonida_menu::knobs::tell(NO_ROOM, true);
            return Ok((false, format!("weapon {hash:08x}: carried already, or no place to make for it")));
        }
        // SAFETY: as above.
        let in_car = unsafe { game.vehicle_ref() }.is_ok();
        if in_car {
            leonida_menu::knobs::tell("Get out of the vehicle to change weapons.", true);
            return Ok((false, format!("weapon {hash:08x}: no change of weapons in a vehicle")));
        }
        *SWAP.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Swap { wanted: hash, rounds, others, next: Next::Equip, at: 0 });
        return Ok((true, format!("weapon {hash:08x}: its place is taken, making room")));
    }
    Ok((true, format!("weapon {hash:08x}: {given} given, {full} not taken")))
}

/// Gives `items` one after the other, each with `rounds`: how many were added, and how many the inventory did not take.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn give(game: &Game, items: &[u32], rounds: u32) -> Result<(usize, usize), String> {
    if !super::effects::known_build(game) {
        return Err("Not this build: the inventory's places are known on 1.0.2.1 only.".into());
    }
    for (rva, code) in PROLOGUES {
        if !mem::read_vec(game.base + rva, code.length()).is_some_and(|found| code.is(&found)) {
            return Err(format!(
                "Not this build: the title's function at +{rva:#x} is not the one expected."
            ));
        }
    }
    let ped = game.ped().ok_or("no player yet")?;
    // SAFETY: forwarded from this function's contract.
    let player = unsafe { game.player_ref() }?;
    let id =
        mem::read_vec(ped + ENTITY_ID, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let id = id.ok_or("the player's entity id is unreadable")?;

    // SAFETY: the title's functions, checked above, called on its thread as its give natives call them.
    unsafe {
        let inventory_of: unsafe extern "win64" fn(u32) -> usize =
            std::mem::transmute(game.base + INVENTORY_OF);
        let weapon_info: unsafe extern "win64" fn(u32) -> usize =
            std::mem::transmute(game.base + WEAPON_INFO);
        let can_add: unsafe extern "win64" fn(usize, usize, u64) -> u8 =
            std::mem::transmute(game.base + CAN_ADD);
        // The transaction's id out, the ped's reference (two slots, as PLAYER_PED_ID gives it), a u32
        // out, the request.
        let give: unsafe extern "win64" fn(
            *mut u32,
            *const [u64; 2],
            *mut u32,
            *mut Block<REQUEST_LEN>,
        ) = std::mem::transmute(game.base + GIVE);
        let none = mem::read_vec(game.base + NO_TRANSACTION, 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or("the title's id of no transaction is unreadable")?;

        let inventory = inventory_of(id);
        if inventory < 0x1_0000 {
            return Err(format!("no inventory for the player's entity {id:#x}"));
        }
        let inventory = inventory + INVENTORY_PART;
        let (mut given, mut full) = (0, 0);
        for hash in items {
            let info = weapon_info(*hash);
            if info == 0 {
                super::log(&format!("weapon {hash:08x}: the title has no information loaded for it"));
                continue;
            }
            if can_add(inventory, info, 0) == 0 {
                full += 1;
                continue;
            }
            let mut request = Block([0u8; REQUEST_LEN]);
            for (at, value) in [
                (REQUEST_WEAPON, *hash),
                (REQUEST_SOURCE, FROM_PICKUP),
                (REQUEST_AMMO, rounds),
                (REQUEST_SLOT, ANY_SLOT),
            ] {
                request.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            let (mut transaction, mut owner) = (none, 0u32);
            give(&mut transaction, &player, &mut owner, &mut request);
            if transaction != none {
                given += 1;
            }
        }
        Ok((given, full))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable); skipped without.
    #[test]
    fn the_functions_called_are_the_builds() {
        let Some(file) = leonida_core::title_code::player_copy() else { return };
        for (rva, code) in PROLOGUES {
            let found = leonida_core::title_code::in_file(&file, rva, code.length());
            assert!(found.is_some_and(|found| code.is(found)), "title+{rva:#x}");
        }
    }

    #[test]
    fn a_weapon_takes_the_place_of_one_its_size() {
        let hash = |label: &str| {
            let all = leonida_menu::weapons::KINDS.iter().flat_map(|(_, all)| *all);
            all.into_iter().find(|w| w.label == label).unwrap().hash
        };
        let carried = ["Zhang Wu Type 9", "Duke 1922", "Kozlov Hind", "Molotov"].map(hash);
        assert_eq!(in_its_place(hash("Duke Mustang .357"), &carried), [carried[1], carried[0]]);
        assert_eq!(in_its_place(hash("Hillinger Boomer"), &carried), [carried[2]]);
        assert!(in_its_place(hash("Frag Grenade"), &carried).is_empty(), "thrown ones are not swapped");
        assert!(in_its_place(carried[2], &carried).is_empty(), "not its own place");
    }

    #[test]
    fn weapon_type_is_the_hash_of_weapon() {
        assert_eq!(super::super::joaat("weapon"), WEAPON_TYPE);
    }

    #[test]
    fn only_weapons_not_hidden_are_kept_in_order() {
        let records = [
            (0x11, WEAPON_TYPE),
            (0x22, 0x1234),
            (HIDDEN[0], WEAPON_TYPE),
            (0x33, WEAPON_TYPE),
        ];
        let mut all = vec![0xEEu8; RECORD_FIRST + records.len() * RECORD_LEN];
        for (i, (hash, kind)) in records.iter().enumerate() {
            let at = RECORD_FIRST + i * RECORD_LEN;
            all[at + RECORD_HASH..at + RECORD_HASH + 4].copy_from_slice(&hash.to_le_bytes());
            all[at + RECORD_TYPE..at + RECORD_TYPE + 4].copy_from_slice(&kind.to_le_bytes());
        }
        assert_eq!(weapons_of(&all, records.len()), [0x11, 0x33]);
        assert_eq!(weapons_of(&all, 0), [] as [u32; 0]);
    }

    /// Whatever else the title has, and whoever gives it.
    #[test]
    fn only_the_weapons_of_the_list_are_given() {
        let all: Vec<u32> = leonida_menu::weapons::KINDS.iter().flat_map(|(_, all)| *all).map(|w| w.hash).collect();
        assert_eq!(all.len(), 56);
        // The last of these is the long revolver a paid edition brings.
        let title_has = vec![all[3], 0x11, all[0], 0x796A_1F2A];
        assert_eq!(listed(title_has), (vec![all[3], all[0]], vec![0x11, 0x796A_1F2A]));
        assert!(HIDDEN.iter().all(|hash| leonida_menu::weapons::named(*hash).is_none()));
        // A friend's gift: said no to before anything is asked of the title.
        let game = super::super::online::tests::title_without(&[]);
        // SAFETY: nothing of the title's is called for one that is not on the list.
        let refused = unsafe { give_one(&game, 0x11, 60) };
        assert_eq!(refused, Err("weapon 00000011 is not on the menu's list: refused".to_owned()));
    }
}
