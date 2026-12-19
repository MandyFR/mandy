//! The free flight, the super jump, and the arrival of a teleport: the player (or the vehicle driven) is held frozen at
//! its new place until the title has the ground there, so that nobody falls through a city not loaded yet.
//!
//! All of it runs on the title's thread, from the deferred call. Which way to fly is `leonida_menu::flight`'s; the way
//! the camera looks is from the camera to the player. The flight and the jump follow ViceHook's menu (MIT,
//! (c) 2026 Ethan Aldrich; `docs/credits.md`), which tried them in game.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use leonida_menu::flight::Wish;

use super::effects::{FREEZE_ENTITY_POSITION, SET_ENTITY_COLLISION, SET_ENTITY_VELOCITY, float, set_place, value};
use super::{GET_ENTITY_COORDS, Game, log};

/// GET_GAMEPLAY_CAM_COORD () -> Vector3.
pub(super) const GET_GAMEPLAY_CAM_COORD: u64 = 0xF467_A691_A6AC_DFDF;
/// SET_ENTITY_COORDS_NO_OFFSET (Entity, Vector3, BOOL, BOOL, BOOL, float): the entity's own place, where
/// SET_ENTITY_COORDS takes its feet's.
pub(super) const SET_ENTITY_COORDS_NO_OFFSET: u64 = 0x53E2_5C7A_DC65_CCAE;
/// IS_PED_JUMPING (Ped) -> BOOL.
pub(super) const IS_PED_JUMPING: u64 = 0xFF5F_4068_3125_43A6;

/// Metres a second, and with Faster held.
const SPEED: f32 = 15.0;
const FASTER: f32 = 60.0;
/// The longest step, in seconds: after a pause nobody is thrown far.
const STEP: f32 = 0.1;
/// The super jump, metres a second ahead and up (some 8 metres high).
const JUMP: [f32; 2] = [5.0, 12.5];

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn slots([x, y, z]: [f32; 3]) -> [u64; 2] {
    [u64::from(x.to_bits()) | u64::from(y.to_bits()) << 32, u64::from(z.to_bits())]
}

/// A vector as a native gives it; none that is not a place in the world.
fn place(out: [u64; 4]) -> Option<[f32; 3]> {
    let at = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32].map(f32::from_bits);
    at.iter().all(|c| c.is_finite() && c.abs() < 1.0e6).then_some(at)
}

/// What flies, and when it was last moved.
static FLYING: Mutex<Option<([u64; 2], Instant)>> = Mutex::new(None);

/// Whether the toggle `id` is on.
fn on(id: &str) -> bool {
    value(id) == Some(true)
}

/// Frozen and through walls, or as its other toggles say again.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn hold(game: &Game, [e0, e1]: [u64; 2], held: bool) -> Result<(), String> {
    let solid = !held && !on("player.no_collision");
    // SAFETY: FREEZE_ENTITY_POSITION takes the entity and a BOOL, SET_ENTITY_COLLISION the entity and three BOOLs.
    unsafe {
        game.native(FREEZE_ENTITY_POSITION, &[e0, e1, u64::from(held || on("player.freeze"))])?;
        game.native(SET_ENTITY_COLLISION, &[e0, e1, u64::from(solid), u64::from(solid), 0])?;
    }
    Ok(())
}

/// The free flight at each update while it is on, and once as it goes off.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn fly(game: &Game, flying: bool) -> Result<(), String> {
    let mut held = locked(&FLYING);
    if !flying {
        return match held.take() {
            // SAFETY: forwarded from this function's contract.
            Some((entity, _)) => unsafe { hold(game, entity, false) },
            None => Ok(()),
        };
    }
    // SAFETY: forwarded from this function's contract.
    let car = unsafe { game.vehicle_ref() }.ok();
    let entity = match car {
        Some(car) => car,
        // SAFETY: as above.
        None => unsafe { game.player_ref() }?,
    };
    let now = Instant::now();
    let seconds = match *held {
        Some((was, at)) if was == entity => (now - at).as_secs_f32().min(STEP),
        // Got in or out of a vehicle: the one before is let go.
        Some((was, _)) => {
            // SAFETY: as above.
            let _ = unsafe { hold(game, was, false) };
            0.0
        }
        None => 0.0,
    };
    *held = Some((entity, now));
    // SAFETY: as above; GET_ENTITY_COORDS with the entity and its flag, the camera's takes nothing.
    let (here, camera) = unsafe {
        hold(game, entity, true)?;
        (game.native(GET_ENTITY_COORDS, &[entity[0], entity[1], 1])?, game.native(GET_GAMEPLAY_CAM_COORD, &[])?)
    };
    let (here, camera) = (place(here).ok_or("no place")?, place(camera).ok_or("no camera")?);
    // A teleport on its way holds its own place.
    if locked(&ARRIVING).is_some() {
        return Ok(());
    }
    let Some(to) = flown(here, camera, leonida_menu::flight::wish(car.is_some()), seconds) else { return Ok(()) };
    let [a, b] = slots(to);
    // SAFETY: as above; the entity, the place's two slots, three BOOLs and a float.
    unsafe { game.native(SET_ENTITY_COORDS_NO_OFFSET, &[entity[0], entity[1], a, b, 0, 0, 0, 0]) }.map(|_| ())
}

/// Where a flight from `here`, seen from `camera`, is after `seconds`; none when nothing is asked.
fn flown(here: [f32; 3], camera: [f32; 3], wish: Wish, seconds: f32) -> Option<[f32; 3]> {
    let look: [f32; 3] = std::array::from_fn(|i| here[i] - camera[i]);
    let flat = look[0].hypot(look[1]);
    let far = flat.hypot(look[2]);
    if (wish.ahead, wish.right, wish.up) == (0.0, 0.0, 0.0) || seconds <= 0.0 {
        return None;
    }
    let mut way = [0.0, 0.0, wish.up];
    // A camera in the player's eyes or right above it says no way: up and down only.
    if far > 0.05 && flat > 0.01 {
        for (w, l) in way.iter_mut().zip(look) {
            *w += l / far * wish.ahead;
        }
        way[0] += look[1] / flat * wish.right;
        way[1] -= look[0] / flat * wish.right;
    }
    // Two ways at once are not faster than one.
    let len = way.iter().map(|w| w * w).sum::<f32>().sqrt();
    if len <= 0.0 {
        return None;
    }
    let step = if wish.faster { FASTER } else { SPEED } * seconds * len.min(1.0) / len;
    Some(std::array::from_fn(|i| here[i] + way[i] * step))
}

/// Whether the player was jumping at the last update.
static JUMPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The super jump: as a jump starts, the player is thrown higher.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn super_jump(game: &Game, on: bool) -> Result<(), String> {
    use std::sync::atomic::Ordering::Relaxed;
    if !on {
        JUMPING.store(false, Relaxed);
        return Ok(());
    }
    // SAFETY: forwarded from this function's contract; IS_PED_JUMPING takes the ped.
    let jumps = unsafe { game.native(IS_PED_JUMPING, &game.player_ref()?) }?[0] as u32 != 0;
    if JUMPING.swap(jumps, Relaxed) || !jumps {
        return Ok(());
    }
    let way = game.forward().unwrap_or_default();
    let [a, b] = slots([way[0] * JUMP[0], way[1] * JUMP[0], JUMP[1]]);
    // SAFETY: as above; the ped and a velocity of two slots.
    unsafe { game.on_player(SET_ENTITY_VELOCITY, &[a, b]) }
}

/// How long a teleport waits for the ground at the most, and at the least where it went far.
const GROUND_WAIT: Duration = Duration::from_secs(8);
const FAR_WAIT: Duration = Duration::from_millis(700);
const FAR: f32 = 200.0;

struct Arrival {
    to: [f32; 3],
    /// The height is not known: the ground's is taken once it is there.
    seeks: bool,
    /// What is held, and since when; none until the title's next update.
    held: Option<([u64; 2], Instant, bool)>,
}

static ARRIVING: Mutex<Option<Arrival>> = Mutex::new(None);

/// Sends the player (and the vehicle driven) to `to` at the title's next update and holds it there until the ground
/// is loaded; `seeks`: `to`'s height is only where to wait.
pub(super) fn arrive(to: [f32; 3], seeks: bool) {
    *locked(&ARRIVING) = Some(Arrival { to, seeks, held: None });
}

pub(super) fn waits() -> bool {
    ARRIVING.try_lock().is_ok_and(|a| a.is_some())
}

/// Whether an arrival held since `waited` ends now.
fn landed(ground: bool, far: bool, waited: Duration) -> bool {
    waited >= GROUND_WAIT || ground && (!far || waited >= FAR_WAIT)
}

/// The arrival going on, at each update.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn land(game: &Game) {
    let mut arriving = locked(&ARRIVING);
    let Some(going) = arriving.as_mut() else { return };
    // SAFETY: forwarded from this function's contract.
    match unsafe { land_step(game, going) } {
        Ok(None) => {}
        Ok(Some(line)) => {
            log(&line);
            *arriving = None;
        }
        Err(why) => {
            log(&format!("teleport: {why}"));
            *arriving = None;
        }
    }
}

/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn land_step(game: &Game, going: &mut Arrival) -> Result<Option<String>, String> {
    let Some((entity, since, far)) = going.held else {
        // SAFETY: forwarded from this function's contract.
        let entity = match unsafe { game.vehicle_ref() } {
            Ok(car) => car,
            // SAFETY: as above.
            Err(_) => unsafe { game.player_ref() }?,
        };
        // SAFETY: as above.
        let from = unsafe { game.world_position() }.ok_or("no player")?;
        let far = (0..3).any(|i| (going.to[i] - from[i]).abs() > FAR);
        // SAFETY: as above; FREEZE_ENTITY_POSITION takes the entity and a BOOL.
        unsafe {
            set_place(game, going.to)?;
            game.native(FREEZE_ENTITY_POSITION, &[entity[0], entity[1], 1])?;
        }
        going.held = Some((entity, Instant::now(), far));
        return Ok(None);
    };
    let [x, y, z] = going.to;
    // SAFETY: as above.
    let ground = unsafe { super::peds::ground(game, [x, y, if going.seeks { 1000.0 } else { z + 2.0 }]) };
    let waited = since.elapsed();
    if !landed(ground.is_some(), far, waited) {
        return Ok(None);
    }
    let moved = match ground {
        // SAFETY: as above.
        Some(g) if going.seeks => unsafe { set_place(game, [x, y, g + 0.2]) },
        _ => Ok(()),
    };
    // Let go whatever came of it, but for what holds it besides.
    let held = u64::from(on("player.fly") || on("player.freeze"));
    // SAFETY: as above.
    unsafe { game.native(FREEZE_ENTITY_POSITION, &[entity[0], entity[1], held]) }?;
    moved?;
    let ground = ground.map_or_else(|| "no ground known".into(), |g| format!("ground at {g:.1}"));
    Ok(Some(format!("teleport: arrived at ({x:.1}, {y:.1}, {z:.1}) after {:.1} s, {ground}", waited.as_secs_f32())))
}

/// The natives an arrival calls beyond a plain teleport's.
pub(super) fn can_arrive(game: &Game) -> bool {
    [FREEZE_ENTITY_POSITION, super::effects::GET_VEHICLE_PED_IS_USING].iter().all(|&hash| game.natives.find(hash).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Option<[f32; 3]>, b: [f32; 3]) -> bool {
        a.is_some_and(|a| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-3))
    }

    #[test]
    fn the_flight_goes_the_way_the_camera_looks() {
        // The camera 4 m south of the player: ahead is north, right is east.
        let (here, camera) = ([10.0, 20.0, 30.0], [10.0, 16.0, 30.0]);
        let ahead = Wish { ahead: 1.0, ..Wish::default() };
        let right = Wish { right: 1.0, ..Wish::default() };
        assert!(near(flown(here, camera, ahead, 0.1), [10.0, 21.5, 30.0]));
        assert!(near(flown(here, camera, right, 0.1), [11.5, 20.0, 30.0]));
        assert!(near(flown(here, camera, Wish { up: -1.0, faster: true, ..Wish::default() }, 0.1), [10.0, 20.0, 24.0]));
        // Looking down goes down too; both at once are as fast as one.
        let down = flown(here, [10.0, 16.0, 34.0], ahead, 0.1).unwrap();
        assert!(down[2] < 29.0 && down[1] > 21.0);
        let both = flown(here, camera, Wish { ahead: 1.0, right: 1.0, ..Wish::default() }, 0.1).unwrap();
        let gone = (both[0] - here[0]).hypot(both[1] - here[1]);
        assert!((gone - 1.5).abs() < 1.0e-3, "{gone}");
        // Half a stick is half the speed.
        assert!(near(flown(here, camera, Wish { ahead: 0.5, ..Wish::default() }, 0.1), [10.0, 20.75, 30.0]));
        assert_eq!(flown(here, camera, Wish::default(), 0.1), None);
        assert_eq!(flown(here, here, ahead, 0.1), None, "a camera at the player's place says no way");
        assert!(near(flown(here, here, Wish { up: 1.0, ..ahead }, 0.1), [10.0, 20.0, 31.5]));
    }

    #[test]
    fn an_arrival_waits_for_the_ground_but_not_for_ever() {
        let s = Duration::from_secs_f32;
        assert!(landed(true, false, s(0.0)));
        assert!(!landed(true, true, s(0.3)), "far: what was loaded before may still answer");
        assert!(landed(true, true, s(0.8)));
        assert!(!landed(false, false, s(7.9)) && landed(false, true, s(8.0)));
    }

    #[test]
    fn a_vector_that_is_no_place_is_none() {
        let [a, b] = slots([1.0, -2.0, 3.0]);
        assert_eq!(place([a, b, 0, 0]), Some([1.0, -2.0, 3.0]));
        assert_eq!(place([u64::from(f32::NAN.to_bits()), 0, 0, 0]), None);
        assert_eq!(float(1.0), slots([1.0, 0.0, 0.0])[0]);
    }
}
