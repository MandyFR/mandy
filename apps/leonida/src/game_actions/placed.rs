//! A vehicle spawned from the vehicle pages (F4, `spawn.v.*`) is stood where the player is, facing the player's
//! way and settled on the ground, once the title has made it: the title's own spawn puts it beside the player, at
//! whatever height and heading it takes.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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

/// How far ahead of the player a vehicle is stood when the player is not put in it, in metres.
const AHEAD: f32 = 4.0;

/// How the title counts a heading: 0 not known yet, 1 degrees, 2 radians.
static HEADING_UNIT: AtomicU8 = AtomicU8::new(0);

/// From the menu's thread: the vehicle the menu asks for next is stood where the player is.
pub(super) fn place_next() {
    MADE.store(false, Ordering::Release);
    {
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if !spawned.wanted {
            spawned.wanted = true;
            WANTED_HERE.store(true, Ordering::Relaxed);
        }
    }
    *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

/// On the title's thread: its spawn ran, the next vehicle read is the one it made.
pub(super) fn made() {
    MADE.store(true, Ordering::Release);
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

/// The unit a heading the title gave is in, from the way ahead it gave with it: 1 degrees, 2 radians, 0 neither.
fn heading_unit(ahead: [f32; 3], heading: f32) -> u8 {
    let degrees = (-ahead[0]).atan2(ahead[1]).to_degrees();
    let off = |a: f32| ((a - degrees).rem_euclid(360.0)).min((degrees - a).rem_euclid(360.0));
    if off(heading) < 5.0 {
        1
    } else if off(heading.to_degrees()) < 5.0 {
        2
    } else {
        0
    }
}

/// The player's heading as the title gives it; how the title counts headings is learnt from the way ahead the
/// first time.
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
    if HEADING_UNIT.load(Ordering::Relaxed) == 0 {
        let unit = heading_unit([ahead[0] / flat, ahead[1] / flat, 0.0], heading);
        if unit != 0 {
            log(&format!("headings are in {}", if unit == 1 { "degrees" } else { "radians" }));
            HEADING_UNIT.store(unit, Ordering::Relaxed);
        }
    }
    Some((heading, [ahead[0] / flat, ahead[1] / flat]))
}

/// Stands the vehicle a menu spawn made where the player is, facing as the player does, once it reads.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    let Some(asked) = *PLACE.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    if asked.elapsed() > GIVE_UP {
        done();
        log(&format!("update {frame}: spawn on the ground: the vehicle was not read in time"));
        return;
    }
    if !MADE.load(Ordering::Acquire) {
        return;
    }
    let car = {
        let spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if spawned.pending > 0 { None } else { spawned.reference }
    };
    let Some(car) = car else { return };
    let keep_wanted = super::effects::value("vehicle.spawn_inside") == Some(true);
    if keep_wanted {
        // "Spawn inside" reads the vehicle too: it lets `wanted` stay.
        WANTED_HERE.store(false, Ordering::Relaxed);
    }
    done();
    // SAFETY: forwarded from this function's contract.
    let (Some(here), Some((heading, ahead))) = (unsafe { game.world_position() }, unsafe { facing(game) }) else {
        log(&format!("update {frame}: spawn on the ground: the player's place does not read"));
        return;
    };
    // Where the player is when put in it ("Spawn inside"), else a few metres ahead, not on the player.
    let off = if keep_wanted { 0.0 } else { AHEAD };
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
    fn the_heading_unit_is_learnt_from_the_way_ahead() {
        // North (0, 1) is heading 0; west (-1, 0) is 90 degrees.
        assert_eq!(heading_unit([-1.0, 0.0, 0.0], 90.0), 1);
        assert_eq!(heading_unit([-1.0, 0.0, 0.0], 90f32.to_radians()), 2);
        assert_eq!(heading_unit([-1.0, 0.0, 0.0], 200.0), 0);
    }

    #[test]
    fn a_spawn_waits_until_placed() {
        place_next();
        assert!(waits() && !MADE.load(Ordering::Relaxed));
        assert!(SPAWNED.lock().unwrap().wanted);
        made();
        done();
        assert!(!waits() && !SPAWNED.lock().unwrap().wanted, "wanted let go once the vehicle is stood");
    }
}
