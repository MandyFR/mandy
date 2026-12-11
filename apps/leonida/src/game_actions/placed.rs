//! A road vehicle spawned from the vehicle pages (F4, `spawn.v.*`: cars, motorcycles, bicycles) is stood ahead of
//! the player, facing the player's way and settled on the ground, once the title has made it: the title's own spawn
//! puts it beside the player, at whatever height and heading it takes. Larger ones (buses, planes, trains...) and
//! any spawned while the player is in a vehicle keep the place the title gave them.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Game, SET_ENTITY_COORDS, SPAWNED, log};

const GET_ENTITY_HEADING: u64 = 0x91D0_AAF8_3DCF_226A;
const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F_6468_DBED_263F;
const SET_ENTITY_HEADING: u64 = 0xBA3B_9AE4_30D4_63F9;
const SET_VEHICLE_ON_GROUND_PROPERLY: u64 = 0xFE1F_80AD_8D9C_CCDA;

/// A spawn that gives no vehicle in this long is given up (the model may stream in first).
const GIVE_UP: Duration = Duration::from_secs(30);

/// A spawn from the menu waiting for its vehicle, to stand it where the player is: when asked.
static PLACE: Mutex<Option<Instant>> = Mutex::new(None);

/// The title's spawn ran for the vehicle asked ([`made`]): until then the vehicle read is the one there was, which
/// is never moved (a spawn that fails leaves it where it is).
static MADE: AtomicBool = AtomicBool::new(false);

/// Whether this placing set [`SPAWNED`]'s `wanted`, so that it is let go once the vehicle is stood.
static WANTED_HERE: AtomicBool = AtomicBool::new(false);

/// Whether the vehicle asked is one stood ahead of the player (a road vehicle of a car's size or less).
static STAND: AtomicBool = AtomicBool::new(false);

/// Whether the player was in a vehicle when the title's spawn ran: then the new one is not moved.
static WAS_IN: AtomicBool = AtomicBool::new(false);

/// The model key of the vehicle the menu asked for: a spawn of another model that makes nothing (a script's) does
/// not end this placing.
static PLACE_KEY: AtomicU64 = AtomicU64::new(0);

/// How far ahead of the player a vehicle is stood when the player is not put in it, in metres.
const AHEAD: f32 = 4.0;

/// From the menu's thread: the vehicle the menu asks for next is placed when made; `stand` for a road vehicle.
pub(super) fn place_next(stand: bool, key: u64) {
    MADE.store(false, Ordering::Release);
    PLACE_KEY.store(key, Ordering::Relaxed);
    STAND.store(stand, Ordering::Relaxed);
    {
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if !spawned.wanted {
            spawned.wanted = true;
            WANTED_HERE.store(true, Ordering::Relaxed);
        }
    }
    *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

/// On the title's thread: its spawn made a vehicle, the next one read is it; `was_in` when the player was in one.
pub(super) fn made(was_in: bool) {
    WAS_IN.store(was_in, Ordering::Relaxed);
    MADE.store(true, Ordering::Release);
}

/// On the title's thread: its spawn of `key` made nothing, the vehicle there was is left alone; the placing ends
/// when it waited for that model.
pub(super) fn made_nothing(key: u64) {
    let placing = PLACE.lock().unwrap_or_else(|e| e.into_inner()).is_some();
    if placing && PLACE_KEY.load(Ordering::Relaxed) == key {
        done();
    }
}

/// The placing is over (done or given up): the vehicle is no longer read for it.
fn done() {
    *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if WANTED_HERE.swap(false, Ordering::Relaxed) {
        // Read again by a script or by "Spawn inside" as soon as either asks.
        SPAWNED.lock().unwrap_or_else(|e| e.into_inner()).wanted = false;
    }
}

/// Whether the title's thread has a spawned vehicle to stand this frame.
pub(super) fn waits() -> bool {
    PLACE.try_lock().is_ok_and(|p| p.is_some())
}

/// A vector a native gave: three floats packed in two slots (x and y in the first, z in the second), or one float
/// a slot, told apart by the second float's slot being empty in the latter.
fn vector(out: [u64; 4]) -> Option<[f32; 3]> {
    let packed = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32];
    let padded = [out[0] as u32, out[1] as u32, out[2] as u32];
    let v = if out[0] >> 32 == 0 && out[1] >> 32 == 0 && out[2] as u32 != 0 { padded } else { packed };
    let v = v.map(f32::from_bits);
    v.iter().all(|c| c.is_finite() && c.abs() < 1.0e6).then_some(v)
}

fn float(v: f32) -> u64 {
    u64::from(v.to_bits())
}

/// The player's heading as the title gives it (written back as read, in the title's own unit) and the way ahead.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn facing(game: &Game) -> Option<(f32, [f32; 2])> {
    // SAFETY: forwarded from this function's contract.
    let [p0, p1] = unsafe { game.player_ref() }.ok()?;
    // SAFETY: as above; each takes the ped's two slots.
    let ahead = vector(unsafe { game.native(GET_ENTITY_FORWARD_VECTOR, &[p0, p1]) }.ok()?)?;
    // SAFETY: as above.
    let heading = f32::from_bits(unsafe { game.native(GET_ENTITY_HEADING, &[p0, p1]) }.ok()?[0] as u32);
    let flat = (ahead[0] * ahead[0] + ahead[1] * ahead[1]).sqrt();
    if !(heading.is_finite() && flat > 0.1) {
        return None;
    }
    Some((heading, [ahead[0] / flat, ahead[1] / flat]))
}

/// What a waiting placing does this update.
#[derive(Debug, PartialEq)]
enum Next {
    /// Nothing yet: the spawn has not run, or its vehicle does not read yet.
    Wait,
    /// Waited too long: given up, nothing moved.
    GiveUp,
    /// The vehicle read is the spawn's.
    Place,
}

/// The placing's step from how long ago it was asked, whether the title's spawn made a vehicle, the spawns still
/// queued and whether the spawned vehicle reads.
fn next(waited: Duration, made: bool, pending: u32, reads: bool) -> Next {
    if waited > GIVE_UP {
        Next::GiveUp
    } else if made && pending == 0 && reads {
        Next::Place
    } else {
        Next::Wait
    }
}

/// How far ahead of the player the vehicle is stood, or `None` to leave it where the title put it: only road
/// vehicles, never when the player was in a vehicle (it would be stood in that one), on the player when it is
/// entered at once ("Spawn inside").
fn offset(stand: bool, was_in: bool, inside: bool) -> Option<f32> {
    (stand && !was_in).then_some(if inside { 0.0 } else { AHEAD })
}

/// Stands the vehicle a menu spawn made ahead of the player, facing as the player does, once it reads.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    let Some(asked) = *PLACE.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    let (pending, car) = {
        let spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        (spawned.pending, spawned.reference)
    };
    match next(asked.elapsed(), MADE.load(Ordering::Acquire), pending, car.is_some()) {
        Next::Wait => return,
        Next::GiveUp => {
            done();
            log(&format!("update {frame}: spawn on the ground: the vehicle was not read in time"));
            return;
        }
        Next::Place => {}
    }
    let Some(car) = car else { return };
    let keep_wanted = super::effects::value("vehicle.spawn_inside") == Some(true);
    if keep_wanted {
        // "Spawn inside" reads the vehicle too: it lets `wanted` stay.
        WANTED_HERE.store(false, Ordering::Relaxed);
    }
    done();
    let Some(off) = offset(STAND.load(Ordering::Relaxed), WAS_IN.load(Ordering::Relaxed), keep_wanted) else {
        log(&format!("update {frame}: spawn on the ground: left where the title put it"));
        return;
    };
    // SAFETY: forwarded from this function's contract.
    let (Some(here), Some((heading, ahead))) = (unsafe { game.world_position() }, unsafe { facing(game) }) else {
        log(&format!("update {frame}: spawn on the ground: the player's place does not read"));
        return;
    };
    let to = [here[0] + ahead[0] * off, here[1] + ahead[1] * off, here[2] + 0.5];
    let [x, y, z] = to.map(f32::to_bits);
    // SAFETY: as above; SET_ENTITY_COORDS with its nine slots, then the heading, then the title's own settling.
    let done = unsafe {
        game.native(SET_ENTITY_COORDS, &[car[0], car[1], u64::from(x) | u64::from(y) << 32, u64::from(z), 0, 0, 0, 0, 0])
            .and_then(|_| game.native(SET_ENTITY_HEADING, &[car[0], car[1], float(heading)]))
            .and_then(|_| game.native(SET_VEHICLE_ON_GROUND_PROPERLY, &[car[0], car[1], 0, 0, 0]))
    };
    log(&format!(
        "update {frame}: spawn on the ground: {} at {to:?}",
        done.map_or_else(|why| why, |_| "stood".into())
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectors_read_packed_or_one_float_a_slot() {
        let (x, y, z) = (1.5f32.to_bits() as u64, 2.5f32.to_bits() as u64, 3.5f32.to_bits() as u64);
        assert_eq!(vector([x | y << 32, z, 0, 0]), Some([1.5, 2.5, 3.5]));
        assert_eq!(vector([x, y, z, 0]), Some([1.5, 2.5, 3.5]));
        assert_eq!(vector([f32::NAN.to_bits() as u64, 0, 0, 0]), None);
    }

    #[test]
    fn a_placing_moves_only_a_made_vehicle_that_reads() {
        let now = Duration::from_secs(1);
        assert_eq!(next(now, false, 0, true), Next::Wait, "the spawn has not run: the vehicle read is the old one");
        assert_eq!(next(now, true, 1, true), Next::Wait, "another spawn is queued");
        assert_eq!(next(now, true, 0, false), Next::Wait, "not read yet");
        assert_eq!(next(now, true, 0, true), Next::Place);
        assert_eq!(next(GIVE_UP + now, true, 0, true), Next::GiveUp);
        assert_eq!(next(GIVE_UP + now, false, 0, false), Next::GiveUp);
    }

    #[test]
    fn only_road_vehicles_are_stood_and_never_in_the_one_driven() {
        assert_eq!(offset(true, false, false), Some(AHEAD));
        assert_eq!(offset(true, false, true), Some(0.0));
        assert_eq!(offset(true, true, true), None, "in a car: the new one is not stood in it");
        assert_eq!(offset(true, true, false), None);
        assert_eq!(offset(false, false, false), None, "a bus, plane or train keeps the title's place");
    }

    #[test]
    fn a_spawn_waits_until_placed() {
        place_next(true, 7);
        assert!(waits() && !MADE.load(Ordering::Relaxed));
        assert!(SPAWNED.lock().unwrap().wanted);
        made_nothing(8);
        assert!(waits(), "another model's spawn that made nothing (a script's) leaves the placing");
        made_nothing(7);
        assert!(!waits() && !SPAWNED.lock().unwrap().wanted, "a spawn that made nothing lets go too");
        place_next(true, 7);
        made(false);
        done();
        assert!(!waits() && !SPAWNED.lock().unwrap().wanted, "wanted let go once the vehicle is stood");
    }
}
