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

/// START_PLAYER_TELEPORT (a byte: 0 is the player's ped; Vector3, float heading in radians, five BOOLs, the first: with the
/// vehicle), IS_PLAYER_TELEPORT_ACTIVE () -> BOOL and STOP_PLAYER_TELEPORT (): the title's own way to take the player far, as
/// its missions do. Read in their handlers; the native engine's benchmark goes by the first two.
const START_PLAYER_TELEPORT: u64 = 0xA122_59A4_2077_DD3A;
const IS_PLAYER_TELEPORT_ACTIVE: u64 = 0x787C_014A_F7A1_1514;
const STOP_PLAYER_TELEPORT: u64 = 0xB99F_E417_F7A7_479E;

/// Farther than this, in metres along the ground, the title's own teleport takes the player: what is around has to be
/// loaded anew then. To set the entity's place across the map from a script's update hung or crashed the title now and then.
const ACROSS: f32 = 150.0;

pub(super) fn across(from: [f32; 3], to: [f32; 3]) -> bool {
    away(from, to) > ACROSS
}

fn away(from: [f32; 3], to: [f32; 3]) -> f32 {
    (from[0] - to[0]).hypot(from[1] - to[1])
}

/// The title's own teleport, under way.
#[derive(Clone, Copy, Default)]
struct Travel {
    /// How long it has taken, and when it was asked for last. (A menu over the world is none of its time.)
    took: Duration,
    asked: Duration,
    /// The title said that it is under way.
    begun: bool,
    /// The title's update before this one.
    seen: Option<Instant>,
}

/// What to do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Wait,
    Ask,
    There,
    Lost,
}

impl Travel {
    /// How long it may take, and after how long without a beginning it is asked for again.
    const LONGEST: Duration = Duration::from_secs(30);
    const AGAIN: Duration = Duration::from_secs(2);
    /// So near to the place counts as there, in metres.
    const NEAR: f32 = 15.0;

    /// `active`: the title says it is under way; `away`: how far from the place the player is; `took`: so far. (While it is
    /// under way the player can be at the place and be put back again: that is not there yet.)
    fn next(&mut self, active: bool, away: f32, took: Duration) -> Next {
        self.took = took;
        self.begun |= active;
        let there = away <= Self::NEAR;
        if took >= Self::LONGEST {
            return if there { Next::There } else { Next::Lost };
        }
        if active {
            return Next::Wait;
        }
        if there {
            return Next::There;
        }
        if took.saturating_sub(self.asked) < Self::AGAIN {
            return Next::Wait;
        }
        (self.asked, self.begun) = (took, false);
        Next::Ask
    }
}

/// `LEONIDA_TELEPORT_BY_TITLE=0`: a far teleport sets the entity's place, as a near one does.
fn by_title(game: &Game) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on_by_default("LEONIDA_TELEPORT_BY_TITLE"))
        && [START_PLAYER_TELEPORT, IS_PLAYER_TELEPORT_ACTIVE, STOP_PLAYER_TELEPORT].iter().all(|&hash| game.natives.find(hash).is_some())
}

/// Has the title take the player to `to`, in the vehicle if there is one, facing as before.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn travel(game: &Game, to: [f32; 3]) -> Result<(), String> {
    // SAFETY: forwarded from this function's contract.
    let car = unsafe { game.vehicle_ref() }.is_ok();
    let heading = game.forward().map_or(0.0, |way| (-way[0]).atan2(way[1]));
    let [a, b] = slots(to);
    // SAFETY: as above; its nine slots.
    unsafe { game.native(START_PLAYER_TELEPORT, &[0, a, b, float(heading), u64::from(car), 0, 0, 0, 0]) }.map(|_| ())
}

struct Arrival {
    to: [f32; 3],
    /// The title's own teleport is under way.
    travel: Option<Travel>,
    /// It is over: what is left is a small move at the place.
    travelled: bool,
    /// The height is not known: the ground's is taken once it is there.
    seeks: bool,
    /// What is held, and since when; none until the title's next update.
    held: Option<([u64; 2], Instant, bool)>,
}

static ARRIVING: Mutex<Option<Arrival>> = Mutex::new(None);

/// Sends the player (and the vehicle driven) to `to` at the title's next update and holds it there until the ground
/// is loaded; `seeks`: `to`'s height is only where to wait.
pub(super) fn arrive(to: [f32; 3], seeks: bool) {
    *locked(&ARRIVING) = Some(Arrival { to, travel: None, travelled: false, seeks, held: None });
}

pub(super) fn waits() -> bool {
    ARRIVING.try_lock().is_ok_and(|a| a.is_some())
}

/// Whether the player is being taken somewhere: by the menu, or by the title's own teleport as its missions have it.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn under_way(game: &Game) -> bool {
    let titles = || {
        game.natives.find(IS_PLAYER_TELEPORT_ACTIVE).is_some()
            // SAFETY: forwarded from this function's contract; it takes nothing.
            && unsafe { game.native(IS_PLAYER_TELEPORT_ACTIVE, &[]) }.is_ok_and(|said| said[0] & 0xFF != 0)
    };
    waits() || titles()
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
    if let Some(mut travel) = going.travel {
        let now = Instant::now();
        // (Its time stands still with the world's.)
        let step = travel.seen.replace(now).map_or(Duration::ZERO, |seen| now - seen);
        let step = if leonida_menu::knobs::title_menu_shown() { Duration::ZERO } else { step.min(Duration::from_millis(250)) };
        // SAFETY: forwarded from this function's contract; IS_PLAYER_TELEPORT_ACTIVE takes nothing.
        let (active, here) = unsafe { (game.native(IS_PLAYER_TELEPORT_ACTIVE, &[])?[0] & 0xFF != 0, game.world_position()) };
        let next = travel.next(active, here.map_or(f32::MAX, |here| away(here, going.to)), travel.took + step);
        going.travel = Some(travel);
        let (took, begun) = (travel.took.as_secs_f32(), travel.begun);
        match next {
            Next::Wait => {}
            Next::Ask => {
                log(&format!("teleport: the title's own is asked for again after {took:.1} s"));
                // SAFETY: as above.
                unsafe { self::travel(game, going.to) }?;
            }
            Next::There => {
                log(&format!("teleport: the title's own is over after {took:.1} s (begun: {begun})"));
                (going.travel, going.travelled) = (None, true);
            }
            Next::Lost => {
                // SAFETY: as above; it takes nothing.
                unsafe { game.native(STOP_PLAYER_TELEPORT, &[]) }?;
                return Err(format!("the title's own did not come to its place in {took:.0} s (begun: {begun})"));
            }
        }
        return Ok(None);
    }
    let Some((entity, since, far)) = going.held else {
        // SAFETY: forwarded from this function's contract.
        let entity = match unsafe { game.vehicle_ref() } {
            Ok(car) => car,
            // SAFETY: as above.
            Err(_) => unsafe { game.player_ref() }?,
        };
        // SAFETY: as above.
        let from = unsafe { game.world_position() }.ok_or("no player")?;
        if !going.travelled && across(from, going.to) && by_title(game) {
            // SAFETY: as above.
            unsafe { travel(game, going.to) }?;
            going.travel = Some(Travel { seen: Some(Instant::now()), ..Travel::default() });
            return Ok(None);
        }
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
    fn the_titles_teleport_is_over_when_it_says_so_and_the_player_is_there() {
        let ms = Duration::from_millis;
        let mut t = Travel::default();
        // At the place and put back again while it is under way.
        for (at, active, away, next) in [
            (16, false, 4800.0, Next::Wait),
            (32, true, 4800.0, Next::Wait),
            (900, true, 2.0, Next::Wait),
            (2500, true, 4800.0, Next::Wait),
            (4000, false, 3.0, Next::There),
        ] {
            assert_eq!(t.next(active, away, ms(at)), next, "{at}");
        }
        assert!(t.begun);
        // It never begins: asked again every two seconds, and given up at last.
        let mut t = Travel::default();
        let said = [1999, 2000, 2016, 4000, 29_999, 30_000].map(|at| t.next(false, 4800.0, ms(at)));
        assert_eq!(said, [Next::Wait, Next::Ask, Next::Wait, Next::Ask, Next::Ask, Next::Lost]);
        // It says for ever that it is under way.
        let late = |away| Travel::default().next(true, away, ms(30_000));
        assert_eq!([late(1.0), late(900.0)], [Next::There, Next::Lost]);
        assert!(across([-2765.0, 1098.0, 0.0], [-793.0, 5525.0, 0.0]) && !across([0.0; 3], [5.0, 0.0, 800.0]));
    }

    #[test]
    fn a_vector_that_is_no_place_is_none() {
        let [a, b] = slots([1.0, -2.0, 3.0]);
        assert_eq!(place([a, b, 0, 0]), Some([1.0, -2.0, 3.0]));
        assert_eq!(place([u64::from(f32::NAN.to_bits()), 0, 0, 0]), None);
        assert_eq!(float(1.0), slots([1.0, 0.0, 0.0])[0]);
    }
}
