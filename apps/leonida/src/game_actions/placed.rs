//! A vehicle spawned from the vehicle pages (F4, `spawn.v.*`) is stood ahead of the player, facing the player's way
//! and settled on the ground, once the title has made it: the title's own spawn puts it beside the player, at
//! whatever height and heading it takes. Spawned from the vehicle the menu gave before, with "Spawn inside", it takes
//! that one's place, heading and speed. Boats, trains and airliners keep the place the title gave them
//! ([`leonida_menu::vehicles::room`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::effects::SET_VEHICLE_FORWARD_SPEED;
use super::{GET_ENTITY_COORDS, Game, SET_ENTITY_COORDS, SPAWNED, log};

const GET_ENTITY_HEADING: u64 = 0x91D0_AAF8_3DCF_226A;
const GET_ENTITY_FORWARD_VECTOR: u64 = 0xA44F_6468_DBED_263F;
const SET_ENTITY_HEADING: u64 = 0xBA3B_9AE4_30D4_63F9;
const SET_VEHICLE_ON_GROUND_PROPERLY: u64 = 0xFE1F_80AD_8D9C_CCDA;
const GET_ENTITY_SPEED: u64 = 0x5ACC_207E_0494_5AEF;
/// GET_MODEL_DIMENSIONS (Hash, Vector3* minimum, Vector3* maximum).
const GET_MODEL_DIMENSIONS: u64 = 0x2FAB_5818_2347_222A;

/// A spawn that gives no vehicle in this long is given up (the model may stream in first).
const GIVE_UP: Duration = Duration::from_secs(30);

/// A spawn from the menu waiting for its vehicle, to stand it where the player is: when asked.
static PLACE: Mutex<Option<Instant>> = Mutex::new(None);

/// The title's spawn ran for the vehicle asked ([`made`]): until then the vehicle read is the one there was, which
/// is never moved (a spawn that fails leaves it where it is).
static MADE: AtomicBool = AtomicBool::new(false);

/// Whether this placing set [`SPAWNED`]'s `wanted`, so that it is let go once the vehicle is stood.
static WANTED_HERE: AtomicBool = AtomicBool::new(false);

/// How far ahead of the player the vehicle asked is stood, in metres; `None`: left where the title puts it.
static ROOM: Mutex<Option<f32>> = Mutex::new(None);

/// A vehicle just stood, its height read for some updates: the log says whether it stayed where it was put.
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

struct Watch {
    car: [u64; 2],
    heights: Vec<f32>,
}

/// How many updates the height of a vehicle just stood is read for.
const WATCHED: usize = 12;

/// Where the vehicle the player was in stood when the title's spawn was called, which takes away the one spawned
/// before: the new one takes its place. The player's own place is their seat, to one side of it (each spawn moved
/// the vehicle 40 cm, cpt13), and they fall while there is no vehicle.
static LEFT: Mutex<Option<Left>> = Mutex::new(None);

#[derive(Clone, Copy, Debug)]
struct Left {
    at: [f32; 3],
    heading: f32,
    ahead: [f32; 2],
    /// Its speed, in metres a second; 0 when slow.
    speed: f32,
    when: Instant,
}

/// How long the place of the vehicle left is good for, and how far from it the player may be by then, in metres.
const LEFT_LASTS: Duration = Duration::from_secs(4);
const LEFT_NEAR: f32 = 12.0;

/// Slower than this, in metres a second, a vehicle's speed is not given to the one after it (it may be backing up).
const SLOW: f32 = 5.0;

impl Left {
    /// Where it would be `after` it was left, going on at its speed, when the player at `here` is still about there.
    fn place(&self, after: Duration, here: [f32; 3]) -> Option<[f32; 3]> {
        let on = self.speed * after.as_secs_f32();
        let at = [self.at[0] + self.ahead[0] * on, self.at[1] + self.ahead[1] * on, self.at[2]];
        let far = ((at[0] - here[0]).powi(2) + (at[1] - here[1]).powi(2)).sqrt();
        (after < LEFT_LASTS && far < LEFT_NEAR + on).then_some(at)
    }
}

/// The model key of the vehicle the menu asked for: a spawn of another model that makes nothing (a script's) does
/// not end this placing.
static PLACE_KEY: AtomicU64 = AtomicU64::new(0);

/// How much further ahead it is stood when the player is in a vehicle that stays: that one's front, and a gap.
const PAST_THEIRS: f32 = 4.0;

/// From the menu's thread: the vehicle the menu asks for next is placed when made, `room` metres ahead (`None`:
/// where the title puts it).
pub(super) fn place_next(room: Option<f32>, key: u64) {
    MADE.store(false, Ordering::Release);
    PLACE_KEY.store(key, Ordering::Relaxed);
    *ROOM.lock().unwrap_or_else(|e| e.into_inner()) = room;
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = None;
    {
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if !spawned.wanted {
            spawned.wanted = true;
            WANTED_HERE.store(true, Ordering::Relaxed);
        }
    }
    *PLACE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

/// On the title's thread: its spawn made a vehicle, the next one read is it.
pub(super) fn made() {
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
    PLACE.try_lock().is_ok_and(|p| p.is_some()) || WATCH.try_lock().is_ok_and(|w| w.is_some())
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

/// An entity's heading as the title gives it (written back as read, in the title's own unit) and the way ahead.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn facing(game: &Game, [e0, e1]: [u64; 2]) -> Option<(f32, [f32; 2])> {
    // SAFETY: forwarded from this function's contract; each takes the entity's two slots.
    let ahead = vector(unsafe { game.native(GET_ENTITY_FORWARD_VECTOR, &[e0, e1]) }.ok()?)?;
    // SAFETY: as above.
    let heading = f32::from_bits(unsafe { game.native(GET_ENTITY_HEADING, &[e0, e1]) }.ok()?[0] as u32);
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

/// How far ahead of the player the vehicle is stood. `theirs`: the speed of the vehicle the player is in, when that
/// one stays (the one spawned before goes when a new one is made): the new one is stood past it, and a second's
/// drive further unless the player goes on in it at that speed. On foot, or once theirs is gone: `room` metres
/// ahead, or right where the player is when it is entered at once ("Spawn inside").
fn offset(room: f32, theirs: Option<f32>, inside: bool) -> f32 {
    match theirs {
        Some(speed) => room + PAST_THEIRS + if inside { 0.0 } else { speed.clamp(0.0, 40.0) },
        None if inside => 0.0,
        None => room,
    }
}

/// Where the ground is for a vehicle stood near a place at height `z`, `found` being the ground read under it: `None`
/// when it is not known, or so far down that the player is in the air, or on something the title does not count.
fn floor(z: f32, found: Option<f32>) -> Option<f32> {
    found.filter(|ground| (-FALL..=ABOVE + 1.0).contains(&(ground - z)))
}

/// Ground further down than this is not where the vehicle goes, in metres.
const FALL: f32 = 8.0;
/// How high above a place its ground is looked for from, in metres.
const ABOVE: f32 = 1.5;

/// How much higher a vehicle is to be put for its wheels to be at `asked`: nothing when the title's own native did it
/// (it puts the bottom of the model at the height asked, so its middle, `middle`, reads higher), else the height of
/// its middle, from the lowest point of its model.
fn raise(asked: f32, middle: f32, lowest: Option<f32>) -> f32 {
    if (middle - asked).abs() < 0.1 { lowest.map_or(0.6, |low| -low).clamp(0.1, 6.0) } else { 0.0 }
}

/// An entity's place in the world.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn place_of(game: &Game, [e0, e1]: [u64; 2]) -> Option<[f32; 3]> {
    // SAFETY: forwarded from this function's contract; GET_ENTITY_COORDS takes the entity's two slots and a flag.
    vector(unsafe { game.native(GET_ENTITY_COORDS, &[e0, e1, 1]) }.ok()?)
}

/// A vehicle's speed, 0 when it does not read.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn speed_of(game: &Game, car: [u64; 2]) -> f32 {
    // SAFETY: forwarded from this function's contract; GET_ENTITY_SPEED takes the vehicle's two slots.
    let speed = unsafe { game.native(GET_ENTITY_SPEED, &car) }.map_or(0.0, |out| f32::from_bits(out[0] as u32));
    if speed.is_finite() { speed } else { 0.0 }
}

/// The height of the lowest point of a model under its middle (below 0), as the title gives it.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn lowest_of(game: &Game, key: u64) -> Option<f32> {
    #[repr(C, align(16))]
    struct Slots([u64; 4]);
    let (mut low, mut high) = (Slots([0; 4]), Slots([0; 4]));
    // SAFETY: forwarded from this function's contract; a model, then two places of four slots each for what it writes.
    unsafe { game.native(GET_MODEL_DIMENSIONS, &[key, (&raw mut low.0) as u64, (&raw mut high.0) as u64]) }.ok()?;
    vector(low.0).map(|low| low[2]).filter(|z| *z < -0.05)
}

/// Before the title's spawn is called, which takes away the vehicle spawned before: where the player's vehicle is
/// ([`LEFT`]). On foot, the place kept by a spawn just before that was not finished stays.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn before_spawn(game: &Game) {
    // SAFETY: forwarded from this function's contract.
    let now = unsafe { game.vehicle_ref() }.ok().and_then(|car| {
        // SAFETY: as above, for the three.
        let (at, (heading, ahead), speed) =
            unsafe { (place_of(game, car)?, facing(game, car)?, speed_of(game, car)) };
        Some(Left { at, heading, ahead, speed: if speed < SLOW { 0.0 } else { speed }, when: Instant::now() })
    });
    let mut left = LEFT.lock().unwrap_or_else(|e| e.into_inner());
    *left = now.or_else(|| left.filter(|l| l.when.elapsed() < LEFT_LASTS));
}

/// Puts `car` at `to` with its wheels on the ground, turned to `heading`; what it did, for the log.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn stand(game: &Game, car: [u64; 2], to: [f32; 3], heading: f32) -> Result<String, String> {
    let put = |z: f32| {
        let [x, y, z] = [to[0], to[1], z].map(f32::to_bits);
        let args = [car[0], car[1], u64::from(x) | u64::from(y) << 32, u64::from(z), 0, 0, 0, 0, 0];
        // SAFETY: forwarded from this function's contract; SET_ENTITY_COORDS with its nine slots.
        unsafe { game.native(SET_ENTITY_COORDS, &args) }
    };
    // SAFETY: as above.
    let middle = || unsafe { place_of(game, car) }.map(|at| at[2]);
    // From a little above the place: the ground may rise on the way there.
    // SAFETY: as above.
    let found = unsafe { super::peds::ground(game, [to[0], to[1], to[2] + ABOVE]) };
    let ground = floor(to[2], found);
    let mut z = ground.map_or(to[2], |ground| ground + 0.03);
    put(z)?;
    let first = middle();
    if let Some(first) = first {
        // SAFETY: as above.
        let up = raise(z, first, unsafe { lowest_of(game, PLACE_KEY.load(Ordering::Relaxed)) });
        if up > 0.0 && ground.is_some() {
            z += up;
            put(z)?;
        }
    }
    // SAFETY: as above; the vehicle's two slots and a heading.
    unsafe { game.native(SET_ENTITY_HEADING, &[car[0], car[1], float(heading)]) }?;
    let stood = middle();
    // Laid on the slope by the title, where there is ground: a BOOL, an int and a BOOL after the vehicle.
    let mut settled = None;
    if ground.is_some() {
        // SAFETY: as above.
        settled = Some(unsafe { game.native(SET_VEHICLE_ON_GROUND_PROPERLY, &[car[0], car[1], 1, 0, 0]) }?[0] as u32 != 0);
    }
    let after = middle();
    if let (Some(stood), Some(after)) = (stood, after)
        && !(-0.6..0.3).contains(&(after - stood))
    {
        put(z)?;
    }
    Ok(format!(
        "stood at [{:.2}, {:.2}, {z:.2}], ground {found:?}, its middle {first:?} {stood:?}, settled {settled:?} {after:?}",
        to[0], to[1]
    ))
}

/// Reads the height of the vehicle just stood ([`WATCH`]).
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn watch(game: &Game, frame: u64) {
    let mut watched = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let Some(at) = watched.as_mut() else { return };
    // Gone or replaced since: its reference is no longer to be used.
    let there = {
        let spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        spawned.pending == 0 && spawned.reference == Some(at.car)
    };
    // SAFETY: forwarded from this function's contract; the vehicle is the one the title has now.
    let height = if there { unsafe { place_of(game, at.car) } } else { None };
    at.heights.extend(height.map(|place| place[2]));
    if height.is_none() || at.heights.len() >= WATCHED {
        log(&format!("update {frame}: spawn on the ground: its height since {:.2?}", at.heights));
        *watched = None;
    }
}

/// Stands the vehicle a menu spawn made ahead of the player, facing as the player does, once it reads.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    // SAFETY: forwarded from this function's contract.
    unsafe { watch(game, frame) };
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
    let left = LEFT.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(room) = *ROOM.lock().unwrap_or_else(|e| e.into_inner()) else {
        log(&format!("update {frame}: spawn on the ground: left where the title put it"));
        return;
    };
    // SAFETY: forwarded from this function's contract.
    let me = unsafe { game.player_ref() }.ok();
    // SAFETY: as above.
    let (Some(here), Some((heading, ahead))) =
        (unsafe { game.world_position() }, me.and_then(|me| unsafe { facing(game, me) }))
    else {
        log(&format!("update {frame}: spawn on the ground: the player's place does not read"));
        return;
    };
    // The vehicle the player is in, when it is still there: the one spawned before is gone by now.
    // SAFETY: as above, for both.
    let theirs = unsafe { game.vehicle_ref() }.ok().filter(|theirs| *theirs != car).map(|theirs| unsafe { speed_of(game, theirs) });
    let before = left.filter(|_| keep_wanted && theirs.is_none()).and_then(|l| Some((l.place(l.when.elapsed(), here)?, l)));
    let (to, heading, speed, how) = match before {
        Some((at, left)) => (at, left.heading, left.speed, "in place of the one before".to_owned()),
        None => {
            let off = offset(room, theirs, keep_wanted);
            (
                [here[0] + ahead[0] * off, here[1] + ahead[1] * off, here[2]],
                heading,
                theirs.filter(|_| keep_wanted).unwrap_or(0.0),
                format!("{off} m ahead of {here:.2?}{}", if theirs.is_some() { ", past the player's own vehicle" } else { "" }),
            )
        }
    };
    // SAFETY: as above.
    let done = unsafe { stand(game, car, to, heading) };
    if speed > 1.0 {
        // SAFETY: as above; the vehicle's two slots, a speed and a flag.
        let _ = unsafe { game.native(SET_VEHICLE_FORWARD_SPEED, &[car[0], car[1], float(speed), 0]) };
    }
    *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(Watch { car, heights: Vec::with_capacity(WATCHED) });
    log(&format!(
        "update {frame}: spawn on the ground: {}; {how}, {speed:.1} m/s",
        done.unwrap_or_else(|why| why)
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
    fn a_vehicle_is_stood_where_the_player_is_and_past_the_one_driven() {
        assert_eq!(offset(4.0, None, false), 4.0);
        assert_eq!(offset(4.0, None, true), 0.0, "entered at once: where the player is");
        assert_eq!(offset(4.0, Some(0.0), true), 8.0, "in a car that stays: not stood in it");
        assert_eq!(offset(4.0, Some(0.0), false), 8.0);
        assert_eq!(offset(4.0, Some(25.0), true), 8.0, "goes on at the speed of the one left");
        assert_eq!(offset(4.0, Some(25.0), false), 33.0, "standing on the road of the one driven");
        assert_eq!(offset(4.0, Some(500.0), false), 48.0);
    }

    #[test]
    fn a_vehicle_takes_the_place_of_the_one_left() {
        let left = Left { at: [10.0, 20.0, 5.0], heading: 90.0, ahead: [1.0, 0.0], speed: 0.0, when: Instant::now() };
        let soon = Duration::from_millis(200);
        assert_eq!(left.place(soon, [10.4, 20.2, 5.4]), Some([10.0, 20.0, 5.0]), "not where the seat is");
        assert_eq!(left.place(soon, [40.0, 20.0, 5.0]), None, "the player is elsewhere now");
        assert_eq!(left.place(LEFT_LASTS, [10.4, 20.2, 5.4]), None, "too long ago");
        let fast = Left { speed: 30.0, ..left };
        assert_eq!(fast.place(soon, [10.4, 20.2, 5.4]), Some([16.0, 20.0, 5.0]), "goes on");
    }

    #[test]
    fn a_vehicle_is_put_on_the_ground_near_the_place_only() {
        assert_eq!(floor(5.4, Some(4.9)), Some(4.9));
        assert_eq!(floor(5.4, Some(7.0)), Some(7.0), "the ground rises");
        assert_eq!(floor(300.0, Some(4.9)), None, "in the air: left at its height");
        assert_eq!(floor(5.4, None), None);
        // The title puts the bottom at the height asked: the middle reads higher, nothing to add.
        assert_eq!(raise(4.9, 5.5, Some(-0.6)), 0.0);
        assert_eq!(raise(4.9, 4.9, Some(-0.7)), 0.7);
        assert_eq!(raise(4.9, 4.9, None), 0.6);
    }

    #[test]
    fn a_spawn_waits_until_placed() {
        place_next(Some(4.0), 7);
        assert!(waits() && !MADE.load(Ordering::Relaxed));
        assert!(SPAWNED.lock().unwrap().wanted);
        made_nothing(8);
        assert!(waits(), "another model's spawn that made nothing (a script's) leaves the placing");
        made_nothing(7);
        assert!(!waits() && !SPAWNED.lock().unwrap().wanted, "a spawn that made nothing lets go too");
        place_next(Some(4.0), 7);
        made();
        done();
        assert!(!waits() && !SPAWNED.lock().unwrap().wanted, "wanted let go once the vehicle is stood");
    }
}
