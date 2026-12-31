//! The trainer's World page: how fast the world goes (SET_TIME_SCALE), and streets without people or cars.
//!
//! The densities at 0 alone change nothing to see (tried in game on 12/11): the title's scripts set theirs too. The
//! streets are emptied as the autopilot mod's benchmark does (`mods/autopilot/main.lua`, `bench_no_npc`, counted in
//! game: 240 peds before, 10 to 30 after): the roads' population off, the densities at 0 and the place cleared
//! around the player, at every update. A clear of 500 m, or DISABLE_AMBIENT_ROAD_POPULATION(1, 1), ended the title.
//!
//! A guest of an online session, whose streets are the host's, has their own kept from filling again the same way, without
//! the clearing: it would take the host's cars too, and the session takes away the guest's own by itself.
//!
//! The hashes are those of modpapi/scripthook-vi's native database (CC BY 4.0).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use leonida_menu::model::Value;

use super::{Game, log};

const SET_TIME_SCALE: u64 = 0xAF7A_B7A9_697D_509F;
const SET_PED_DENSITY: u64 = 0x20E1_0293_D13A_DD21;
const SET_SCENARIO_PED_DENSITY: u64 = 0x5E3F_C767_85AA_9EBC;
const SET_AMBIENT_PED_DENSITY: u64 = 0x1DF5_91DA_54F2_AAC0;
const SET_VEHICLE_DENSITY: u64 = 0x03D8_4ECC_9F9C_8B14;
const SET_RANDOM_VEHICLE_DENSITY: u64 = 0x6F1E_15F3_E06E_2BBB;
const SET_PARKED_VEHICLE_DENSITY: u64 = 0xC729_E2B5_0120_5689;
/// Each takes one float and holds for one update.
const DENSITIES: [u64; 6] = [
    SET_PED_DENSITY,
    SET_SCENARIO_PED_DENSITY,
    SET_AMBIENT_PED_DENSITY,
    SET_VEHICLE_DENSITY,
    SET_RANDOM_VEHICLE_DENSITY,
    SET_PARKED_VEHICLE_DENSITY,
];
/// (BOOL, BOOL), and what takes it back.
const DISABLE_ROAD_POPULATION: u64 = 0x577D_A37A_3923_3D5C;
const ENABLE_ROAD_POPULATION: u64 = 0x1ADD_715E_436F_420B;
/// (place, float radius, int flags): these flags take peds and vehicles, not the one the player is in.
const CLEAR_AREA: u64 = 0x1588_2A4E_C477_D569;
const CLEAR_FLAGS: u64 = 0x0B5C_0583;
const CLEAR_RADIUS: f32 = 150.0;

/// In the order of the menu's `SPEEDS`.
const SPEEDS: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

static SPEED: AtomicUsize = AtomicUsize::new(0);
static PAUSED: AtomicBool = AtomicBool::new(false);
static EMPTY: AtomicBool = AtomicBool::new(false);
/// Whether the roads' population is off by us: given back once.
static EMPTIED: AtomicBool = AtomicBool::new(false);
/// Whether the title's speed is ours now: given back once.
static SLOWED: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);

fn natives(id: &str) -> Option<Vec<u64>> {
    Some(match id {
        "world.speed" | "world.pause" => vec![SET_TIME_SCALE],
        "world.empty" => {
            [&DENSITIES[..], &[DISABLE_ROAD_POPULATION, ENABLE_ROAD_POPULATION, CLEAR_AREA]].concat()
        }
        _ => return None,
    })
}

/// Whether the menu item `id` is done here, and if so whether it can be now.
pub(super) fn available(game: &Game, id: &str) -> Option<Result<(), String>> {
    let natives = natives(id)?;
    Some(game.ready(&[], true).and_then(|()| {
        natives.iter().all(|hash| game.natives.find(*hash).is_some()).then_some(()).ok_or_else(|| {
            "Not in this executable: the title's natives for it were not found.".to_owned()
        })
    }))
}

pub(super) fn value(id: &str) -> Option<Value> {
    Some(match id {
        "world.speed" => Value::Index(SPEED.load(Ordering::Relaxed)),
        "world.pause" => Value::Bool(PAUSED.load(Ordering::Relaxed)),
        "world.empty" => Value::Bool(EMPTY.load(Ordering::Relaxed)),
        _ => return None,
    })
}

pub(super) fn apply(id: &str, value: Value) -> Option<Result<Option<String>, String>> {
    let switch = |to: &AtomicBool, on: bool| {
        to.store(on, Ordering::Relaxed);
        Some(Ok(Some(if on { "On." } else { "Off." }.to_owned())))
    };
    match (id, value) {
        ("world.speed", Value::Index(i)) if i < SPEEDS.len() => {
            SPEED.store(i, Ordering::Relaxed);
            Some(Ok(None))
        }
        ("world.pause", Value::Bool(on)) => switch(&PAUSED, on),
        ("world.empty", Value::Bool(on)) => switch(&EMPTY, on),
        _ => None,
    }
}

/// The speed the world is to have.
fn speed() -> f32 {
    if PAUSED.load(Ordering::Relaxed) { 0.0 } else { SPEEDS[SPEED.load(Ordering::Relaxed) % SPEEDS.len()] }
}

/// Whether the title is not to fill its streets: the player's choice, or the host's streets are there.
fn unfilled() -> bool {
    EMPTY.load(Ordering::Relaxed) || leonida_hle::online::own_streets_away()
}

/// Whether the place around the player is cleared at this update. Not while the player is being taken somewhere (`travels`): what is around goes and comes by
/// itself then, and to clear it at the same time ended the title, which took a thing off a list that was not there any more (`+0x50b2645`).
fn clears(travels: impl FnOnce() -> bool) -> bool {
    EMPTY.load(Ordering::Relaxed) && !travels()
}

/// Whether there is something to give the title at this update.
pub(super) fn waits() -> bool {
    speed() != 1.0
        || SLOWED.load(Ordering::Relaxed)
        || unfilled()
        || EMPTIED.load(Ordering::Relaxed)
}

/// Gives the title what is not its own.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game) {
    let float = |v: f32| u64::from(v.to_bits());
    let mut calls: Vec<(u64, Vec<u64>)> = Vec::new();
    let speed = speed();
    if speed != 1.0 || SLOWED.load(Ordering::Relaxed) {
        SLOWED.store(speed != 1.0, Ordering::Relaxed);
        calls.push((SET_TIME_SCALE, vec![float(speed)]));
    }
    let unfilled = unfilled();
    if EMPTIED.swap(unfilled, Ordering::Relaxed) != unfilled {
        calls.push(if unfilled { (DISABLE_ROAD_POPULATION, vec![1, 0]) } else { (ENABLE_ROAD_POPULATION, vec![]) });
    }
    if unfilled {
        calls.extend(DENSITIES.map(|hash| (hash, vec![float(0.0)])));
    }
    // SAFETY: forwarded from this function's contract.
    if clears(|| unsafe { super::flight::under_way(game) }) {
        // SAFETY: as above.
        if let Some([x, y, z]) = unsafe { game.world_position() } {
            let place = [u64::from(x.to_bits()) | u64::from(y.to_bits()) << 32, float(z)];
            calls.push((CLEAR_AREA, vec![place[0], place[1], float(CLEAR_RADIUS), CLEAR_FLAGS]));
        }
    }
    for (hash, args) in calls {
        // SAFETY: each with the arguments its constant names.
        if let Err(why) = unsafe { game.native(hash, &args) }
            && !FAILED.swap(true, Ordering::Relaxed)
        {
            log(&format!("World: {why}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worlds_speed_is_given_while_it_is_not_the_titles_own() {
        assert!(!waits(), "nothing to do at the start");
        assert!(apply("world.speed", Value::Index(2)).is_some_and(|r| r.is_ok()));
        assert_eq!((speed(), value("world.speed")), (0.5, Some(Value::Index(2))));
        assert!(apply("world.pause", Value::Bool(true)).is_some_and(|r| r.is_ok()));
        assert!(speed() == 0.0 && waits(), "paused whatever the speed");
        apply("world.pause", Value::Bool(false));
        apply("world.speed", Value::Index(0));
        assert!(!waits());
        assert!(apply("world.speed", Value::Index(9)).is_none());
        assert!(value("world.fires").is_none());
        assert!(apply("world.empty", Value::Bool(true)).is_some_and(|r| r.is_ok()));
        assert!(waits() && value("world.empty") == Some(Value::Bool(true)));
        assert_eq!([clears(|| false), clears(|| true)], [true, false], "nothing is cleared while the player is taken somewhere");
        apply("world.empty", Value::Bool(false));
        assert!(!waits() && !clears(|| false));
    }
}
