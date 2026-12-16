//! Get all weapons: every weapon item the title defines, added to the player's inventory by the title's own
//! inventory functions, as a pickup adds one (1.0.2.1 only).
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

use crate::player::mem;

use super::Game;

/// The functions called, by their place in the image, and the bytes each starts with on 1.0.2.1.
const INVENTORY_OF: usize = 0x050A_B0D0;
const WEAPON_INFO: usize = 0x0008_1790;
const CAN_ADD: usize = 0x02EC_72C0;
const GIVE: usize = 0x0192_D2A0;
const PROLOGUES: [(usize, &[u8]); 4] = [
    (
        INVENTORY_OF,
        &[
            0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x00, 0x00, 0x00, 0x48, 0x85, 0xC0,
        ],
    ),
    (
        WEAPON_INFO,
        &[
            0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x28,
        ],
    ),
    (
        CAN_ADD,
        &[
            0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xEC, 0x48,
        ],
    ),
    (
        GIVE,
        &[
            0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8, 0x01, 0x00, 0x00,
        ],
    ),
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
const AMMO: u32 = 9999;

/// A block handed to the title, aligned as its own structures are.
#[repr(C, align(16))]
struct Block<const N: usize>([u8; N]);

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

/// Gives the player every weapon the inventory can take, with ammunition.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn give_all(game: &Game) -> Result<String, String> {
    let items = weapon_items(game.base)?;
    // SAFETY: forwarded from this function's contract.
    let (given, full) = unsafe { give(game, &items) }?;
    let all = items.len();
    Ok(format!("{given} of {all} weapons given ({full} not taken: carried, or that kind full)"))
}

/// Gives the player one weapon, with ammunition.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn give_one(game: &Game, hash: u32) -> Result<String, String> {
    if !weapon_items(game.base)?.contains(&hash) {
        leonida_menu::knobs::tell("The game does not have this weapon.", true);
        return Err(format!("weapon {hash:08x} is not in the registry"));
    }
    // SAFETY: forwarded from this function's contract.
    let (given, full) = unsafe { give(game, &[hash]) }?;
    if given == 0 {
        leonida_menu::knobs::tell("You carry this weapon already, or have no room for its kind.", true);
    }
    Ok(format!("weapon {hash:08x}: {given} given, {full} not taken"))
}

/// Gives `items` one after the other: how many were added, and how many the inventory did not take.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn give(game: &Game, items: &[u32]) -> Result<(usize, usize), String> {
    if !super::effects::known_build(game) {
        return Err("Not this build: the inventory's places are known on 1.0.2.1 only.".into());
    }
    for (rva, code) in PROLOGUES {
        if mem::read_vec(game.base + rva, code.len()).as_deref() != Some(code) {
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
                (REQUEST_AMMO, AMMO),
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
}
