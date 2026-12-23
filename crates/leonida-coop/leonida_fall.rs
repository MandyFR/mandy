// A friend who falls: included into `hook.rs`. Written for Leonida.
//
// Their character was sent to walk where they went, and as soon as it was a metre away it was moved by hand at every
// update, or put where they were from two and a half metres of height on: 154 times in a fall of forty metres, in the
// posture of a walk. Now it goes over the ledge with them and falls by the title's own fall, at the speed they have: only
// that speed is given, never a place, unless something here holds it up.
//
// Nothing has to be told for that: a player's place has their speed, up and down as well, and whether there is ground
// under them is the same in every game.

/// `LEONIDA_ONLINE_FALLS=0`: the characters are put where their players are, as before.
fn falls_are_shown() -> bool {
    #[cfg(test)]
    if NOT_MENDED.load(Ordering::SeqCst) {
        return false;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_ONLINE_FALLS").map_or(true, |v| v.trim() != "0"))
}

/// The tests compare with what was there before.
#[cfg(test)]
static NOT_MENDED: AtomicBool = AtomicBool::new(false);

/// A friend falls from this speed on (a quarter of a second, 32 cm), and until they are slower than that.
const FALLS_FROM_MPS: f32 = -2.5;
const FALLS_UNTIL_MPS: f32 = -1.0;
/// Their character is brought up to them by so much a second of what it is away, at this speed at most.
const COMES_UP_BY: f32 = 7.0;
const COMES_UP_MPS: f32 = 5.0;
/// Farther away than this it is put beside them, once: they were not seen falling, or came from somewhere else.
const TOO_FAR_M: f32 = 6.0;
/// Held up by something this long, and by this much over them, it is put where they are.
const HELD_UP_MS: u64 = 200;
const HELD_UP_M: f32 = 0.8;
/// How long their character may take to come down once they are.
const LANDS_WITHIN_MS: u64 = 500;

/// A friend's character, as it falls with them.
#[derive(Clone, Copy, Debug)]
struct Fall {
    peer_id: u32,
    ped: u64,
    since_ms: u64,
    /// They are down since.
    down_ms: Option<u64>,
}

static FALLS: Mutex<Vec<Fall>> = Mutex::new(Vec::new());

/// Where a character is and how fast it goes, and the same of its player.
#[derive(Clone, Copy, Debug)]
struct Falling {
    is: [f32; 3],
    goes: [f32; 3],
    to: [f32; 3],
    vel: [f32; 3],
}

/// What is done with it now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Falls {
    /// It is given this speed.
    At([f32; 3]),
    /// It is put where its player is, at this speed.
    From([f32; 3]),
    /// It is down as well.
    Over,
}

fn falls(f: &Falling, fall: &Fall, now_ms: u64) -> Falls {
    let off = minus(f.to, f.is);
    let along = |most: f32| {
        let more = off.map(|o| o * COMES_UP_BY);
        let by = length(more);
        let part = if by > most { most / by } else { 1.0 };
        std::array::from_fn(|i| f.vel[i] + more[i] * part)
    };
    let speed: [f32; 3] = along(COMES_UP_MPS);
    let speed = [speed[0].clamp(-40.0, 40.0), speed[1].clamp(-40.0, 40.0), speed[2].clamp(-70.0, 12.0)];
    if let Some(down) = fall.down_ms {
        let lands = off[2] < -0.3 && f.goes[2] < -0.5 && now_ms.saturating_sub(down) < LANDS_WITHIN_MS;
        return if lands { Falls::At([speed[0], speed[1], f.goes[2].min(speed[2])]) } else { Falls::Over };
    }
    let held = now_ms.saturating_sub(fall.since_ms) >= HELD_UP_MS && off[2] < -HELD_UP_M && f.goes[2] > -0.5;
    if held || length(off) > TOO_FAR_M { Falls::From(f.vel) } else { Falls::At(speed) }
}

/// Whether a friend falls: nothing under them, and on their way down. `was`: they did at the last update.
fn is_falling(was: bool, vz: f32, floor: impl FnOnce() -> bool) -> bool {
    let from = if was { FALLS_UNTIL_MPS } else { FALLS_FROM_MPS };
    vz < from && (was || !floor())
}

/// A friend's character on foot whose player falls: true, it was seen to here, and nothing else moves it.
fn falls_with_its_player(
    base: u64,
    rvas: &RvaTable,
    (peer_id, ped): (u32, u64),
    f: &Falling,
    heading: f32,
    now_ms: u64,
) -> bool {
    if !falls_are_shown() {
        return false;
    }
    let mut all = FALLS.lock().unwrap_or_else(|e| e.into_inner());
    let at = all.iter().position(|x| (x.peer_id, x.ped) == (peer_id, ped));
    let was = at.is_some_and(|i| all[i].down_ms.is_none());
    let falling = is_falling(was, f.vel[2], || has_floor(base, rvas, ped, f.to));
    let i = match at {
        Some(i) => i,
        None if !falling => return false,
        None => {
            all.retain(|x| x.peer_id != peer_id);
            all.push(Fall { peer_id, ped, since_ms: now_ms, down_ms: None });
            stops_walking(base, rvas, peer_id, ped);
            all.len() - 1
        }
    };
    if falling {
        all[i].down_ms = None;
    } else {
        all[i].down_ms.get_or_insert(now_ms);
    }
    match falls(f, &all[i], now_ms) {
        Falls::At(speed) => set_entity_velocity_native(base, rvas, ped, speed),
        Falls::From(speed) => {
            let (right, forward, _) = build_basis_from_yaw_pitch_roll(heading, 0.0, 0.0);
            let _ = teleport_entity_native(base, rvas, ped, f.to, Some((right, forward)), false);
            set_entity_velocity_native(base, rvas, ped, speed);
            all[i].since_ms = now_ms;
        }
        Falls::Over => {
            all.swap_remove(i);
            return false;
        }
    }
    true
}

/// The time of an update of the game; in the tests the one they say.
fn fall_clock_ms() -> u64 {
    #[cfg(test)]
    if HERE_IS_MS.load(Ordering::SeqCst) != 0 {
        return HERE_IS_MS.load(Ordering::SeqCst);
    }
    hook_monotonic_ms()
}

#[cfg(test)]
static HERE_IS_MS: AtomicU64 = AtomicU64::new(0);

/// Lets go of the way a character was sent on.
fn stops_walking(base: u64, rvas: &RvaTable, peer_id: u32, ped: u64) {
    let walked = COOP_PEER_LOCO_STATE.try_lock().is_ok_and(|mut loco| {
        let mine = loco.iter_mut().find(|e| e.peer_id == peer_id);
        mine.is_some_and(|e| {
            (e.last_blend_tier, e.stationary_stuck_ticks) = (0, 0);
            std::mem::take(&mut e.was_moving)
        })
    });
    if walked && rvas.fn_clear_ped_tasks != 0 {
        // SAFETY: the title's own task clear, called on the game's thread as everywhere above.
        let clear: extern "system" fn(u64) = unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
        clear(ped);
    }
}

/// A tumbling character farther than this from its player is brought to them, this often: a push at every update would
/// hold its arms and legs.
const TUMBLES_APART_M: f32 = 0.35;
const TUMBLE_EVERY: u64 = 6;

/// The part of a character with its body, and in it the state of that body, as the title itself asks whether it tumbles.
const BODY_PART_START: PrologueKey<34> = PrologueKey::new("body_component_of", 0xe579_28a8_584f_5b9c);
const BODY_STATE: u64 = 0x4AC;
const TUMBLES: u32 = 6;

/// Whether a character's body is left to gravity and blows. The mark that was asked for before is of another part.
fn body_tumbles(base: u64, rvas: &RvaTable, number: u32) -> bool {
    type PartOf = extern "system" fn(u32) -> u64;
    let find = || {
        let at = (base + Some(rvas.leonida_rva(BODY_PART_START.name)).filter(|rva| *rva != 0)?) as usize;
        let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| BODY_PART_START.matches(&code));
        // SAFETY: the title's own look-up, its first bytes just compared; or a function of the tests.
        known.then(|| unsafe { std::mem::transmute::<usize, PartOf>(at) })
    };
    #[cfg(not(test))]
    let part_of = {
        static FOUND: std::sync::OnceLock<Option<PartOf>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(find)
    };
    #[cfg(test)]
    let part_of = find();
    let Some(part) = part_of.map(|f| f(number)).filter(|part| *part > 0x10000) else { return false };
    trainer::safe_read::<u32>((part + BODY_STATE) as usize).is_some_and(|state| state & 0xF == TUMBLES)
}

/// The speed that brings a tumbling character to its player, who tumbles at `vel`; none while it is near enough.
fn tumbles_at(is: [f32; 3], to: [f32; 3], vel: [f32; 3], tick: u64) -> Option<[f32; 3]> {
    let off = minus(to, is);
    let away = length(off);
    let due = tick % TUMBLE_EVERY == 0 && away.is_finite() && (TUMBLES_APART_M..TOO_FAR_M).contains(&away);
    due.then(|| {
        let part = (4.0f32).min(COMES_UP_MPS / away);
        std::array::from_fn(|i| (vel[i] + off[i] * part).clamp(-60.0, 60.0))
    })
}

#[cfg(test)]
mod leonida_fall_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;
    use menyoo_mp_proto::PoseSnapshot;
    use menyoo_mp_proto::course::{Course, ON_FOOT};

    /// A player who runs off a roof at 3 m/s, `high` above the street, half a second after the start: where they are and
    /// how fast at `s` seconds.
    fn off_a_roof(high: f32, s: f32) -> ([f32; 3], [f32; 3]) {
        let fell = (s - 0.5).max(0.0);
        let took = (2.0 * high / GRAVITY_MPS2).sqrt();
        let down = fell.min(took);
        let z = 20.0 + high - GRAVITY_MPS2 / 2.0 * down * down;
        let vz = if fell > 0.0 && fell < took { -GRAVITY_MPS2 * fell } else { 0.0 };
        // (They stand where they come down.)
        let x = 100.0 + 3.0 * s.min(0.5 + took);
        let vx = if fell < took { 3.0 } else { 0.0 };
        ([x, 100.0, z + 1.0], [vx, 0.0, vz])
    }

    /// What a friend sees of it.
    #[derive(Debug, Default)]
    struct Seen {
        /// How far over or under their player the character is at most, and in the mean, while they fall.
        most_m: f32,
        mean_m: f32,
        /// How often it is put somewhere, and the greatest step it makes in one update beyond its speed.
        put: usize,
        leap_m: f32,
        /// How much later it is down, in seconds.
        late_s: f32,
    }

    /// The engine's own code for a friend's character on foot, at 60 updates a second, in the tests' title with gravity
    /// and a roof. Their place comes as in a session: 60 times a second, 40 ms late, foreseen by their course.
    /// `stops`: the title's walk ends at the ledge; or it goes over it, as it was sent beyond.
    fn seen_from_below(high: f32, mended: bool, stops: bool) -> Seen {
        let mut t = title();
        t.can_walk();
        FALLS.lock().unwrap().clear();
        t.player([80.0, 100.0, 21.0]);
        let ped = t.make(Kind::Ped, off_a_roof(high, 0.0).0);
        fake_title::set_speed_of(ped, [0.0, 0.0, -2.0]);
        assert_eq!(read_entity_velocity_direct(BASE, &t.table, ped), Some([0.0, 0.0, -2.0]), "as the engine asks for it");
        fake_title::set_speed_of(ped, [0.0; 3]);
        let edge = off_a_roof(high, 0.5).0[0];
        let floor = move |at: [f32; 3]| if at[0] <= edge { 21.0 + high } else { 21.0 };
        t.ground(Some(20.0));
        NOT_MENDED.store(!mended, Ordering::SeqCst);
        COOP_PEER_LOCO_STATE.lock().unwrap().clear();
        COOP_PEER_JUMP_STATE.lock().unwrap().clear();
        let mut course = Course::new();
        let (dt, took) = (1.0 / 60.0, (2.0 * high / GRAVITY_MPS2).sqrt());
        let (mut seen, mut n, mut last, mut down) = (Seen::default(), 0u32, fake_title::place(ped), None);
        for tick in 1..((took + 2.5) * 60.0) as u64 {
            let s = tick as f32 * dt;
            let now_ms = 10_000 + (s * 1000.0) as u32;
            if s > 0.04 {
                let (pos, vel) = off_a_roof(high, s - 0.04);
                let place = PoseSnapshot { stamp_ms: now_ms - 40, pos, vel, yaw_deg: -90.0, ..PoseSnapshot::default() };
                course.hear(place, now_ms, &ON_FOOT);
            }
            let Some(at) = course.look(now_ms, &ON_FOOT, 0.0).map(|s| s.pose) else { continue };
            // (The engine's own clock is the PC's: here an update takes no time.)
            HERE_IS_MS.store(u64::from(now_ms), Ordering::SeqCst);
            drive_coop_peer_ped_locomotion(
                BASE, &t.table, 5, ped, at.pos, -90.0, at.vel, crate::coop::ACT_RUN, 0, [0.0; 3], 0, tick, dt,
            );
            let put = t.did().iter().filter(|d| matches!(d, Did::Moved(..))).count();
            seen.put += if s > 0.5 && s < 0.5 + took { put } else { 0 };
            // The title's walk, on the ground; and it does not leave the ground by a speed given while it walks.
            let mut speed = fake_title::speed(ped);
            let is = fake_title::place(ped);
            let walk = fake_title::walks_at(ped);
            if is[2] <= floor(is) + 0.01 && walk != 0.0 {
                let at_the_ledge = stops && is[0] > edge - 0.3 && is[0] <= edge && is[2] > 21.5;
                speed[0] = if at_the_ledge { 0.0 } else { walk };
                fake_title::set_speed_of(ped, speed);
            }
            fake_title::falls_for(ped, dt, floor);
            let (is, theirs) = (fake_title::place(ped), off_a_roof(high, s));
            let step = (is[2] - last[2]).abs() - fake_title::speed(ped)[2].abs().max(speed[2].abs()) * dt;
            seen.leap_m = seen.leap_m.max(step);
            last = is;
            if s > 0.5 && s < 0.5 + took {
                let off = (is[2] - theirs.0[2]).abs();
                (seen.most_m, seen.mean_m, n) = (seen.most_m.max(off), seen.mean_m + off, n + 1);
            }
            if down.is_none() && s > 0.5 && is[2] < 21.05 {
                down = Some(s - 0.5 - took);
            }
        }
        HERE_IS_MS.store(0, Ordering::SeqCst);
        seen.mean_m /= n.max(1) as f32;
        seen.late_s = down.expect("it comes down");
        NOT_MENDED.store(false, Ordering::SeqCst);
        FALLS.lock().unwrap().clear();
        seen
    }

    #[test]
    fn a_friend_who_falls_is_seen_falling() {
        for (high, stops) in [(3.0, true), (10.0, true), (40.0, true), (3.0, false), (10.0, false), (40.0, false)] {
            let (before, now) = (seen_from_below(high, false, stops), seen_from_below(high, true, stops));
            let what = format!("{high} m, {}", if stops { "stopped by the ledge" } else { "over the ledge" });
            println!("{what}, before: {before:.2?}\n{what}, now: {now:.2?}");
            // (Once, by a few centimetres: they are over the ledge and not known to fall yet.)
            assert!(now.put <= 2, "{what}: {now:?}");
            assert!(now.most_m < 0.8 && now.mean_m < 0.35 && now.leap_m < 0.1, "{what}: {now:?}");
            assert!(now.late_s.abs() < 0.12, "{what}: {now:?}");
        }
    }

    #[test]
    fn down_a_stair_or_a_hill_nobody_falls() {
        let floor = |there: bool| move || there;
        assert!(!is_falling(false, -3.0, floor(true)), "there is ground under them");
        assert!(!is_falling(false, -2.0, floor(false)) && is_falling(false, -2.6, floor(false)));
        assert!(is_falling(true, -1.5, floor(true)) && !is_falling(true, -0.5, floor(false)));
        assert!(!is_falling(false, f32::NAN, floor(false)));
    }

    #[test]
    fn a_character_held_up_by_something_is_put_beside_its_player() {
        let fall = Fall { peer_id: 1, ped: 2, since_ms: 1_000, down_ms: None };
        let vel = [3.0, 0.0, -4.0];
        let stands = Falling { is: [0.0, 0.0, 5.0], goes: [0.0; 3], to: [0.5, 0.0, 4.0], vel };
        assert!(matches!(falls(&stands, &fall, 1_100), Falls::At(_)), "it may still go over the ledge");
        assert_eq!(falls(&stands, &fall, 1_200), Falls::From(vel));
        // On its way it is only given a speed, and never more than a little over theirs.
        let Falls::At(speed) = falls(&Falling { goes: [3.0, 0.0, -3.0], ..stands }, &fall, 1_200) else { panic!() };
        assert!(length(minus(speed, vel)) <= COMES_UP_MPS + 0.01 && speed[2] < vel[2]);
        // They are down: it comes down too, and is let go.
        let down = Fall { down_ms: Some(2_000), ..fall };
        let still_up = Falling { is: [0.5, 0.0, 5.0], goes: [0.0, 0.0, -6.0], to: [0.5, 0.0, 4.0], vel: [0.0; 3] };
        assert!(matches!(falls(&still_up, &down, 2_100), Falls::At(v) if v[2] <= -6.0));
        assert_eq!(falls(&still_up, &down, 2_600), Falls::Over);
        assert_eq!(falls(&Falling { is: [0.5, 0.0, 4.1], ..still_up }, &down, 2_100), Falls::Over);
    }

    #[test]
    fn who_tumbles_is_known_by_the_state_of_their_body() {
        let mut t = title();
        let ped = t.make(Kind::Ped, [0.0; 3]);
        assert!(!read_ped_ragdoll_active(BASE, &t.table, ped), "no such look-up");
        t.has_bodies();
        for (state, tumbles) in [(2, false), (6, true), (0x56, true), (5, false), (0, false)] {
            fake_title::set_body(ped, state);
            assert_eq!(read_ped_ragdoll_active(BASE, &t.table, ped), tumbles, "{state:#x}");
        }
        let car = t.make(Kind::Vehicle, [0.0; 3]);
        fake_title::set_body(ped, 6);
        assert!(!read_ped_ragdoll_active(BASE, &t.table, car));
    }

    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_look_up_of_a_body_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let rva = RvaTable::leonida_embedded().leonida_rva(BODY_PART_START.name);
        assert!(place_hook_tests::bytes_in_file::<34>(&file, rva).is_some_and(|code| BODY_PART_START.matches(&code)));
    }

    #[test]
    fn a_tumbling_character_is_pushed_now_and_then() {
        let (vel, is) = ([5.0, 0.0, -2.0], [0.0; 3]);
        assert_eq!(tumbles_at(is, [0.2, 0.0, 0.0], vel, 6), None, "near enough");
        assert_eq!(tumbles_at(is, [1.0, 0.0, 0.0], vel, 7), None, "not at every update");
        let speed = tumbles_at(is, [1.0, 0.0, 0.0], vel, 6).unwrap();
        assert!((speed[0] - 9.0).abs() < 0.01 && speed[2] == -2.0);
        assert!(tumbles_at(is, [5.0, 0.0, 0.0], vel, 6).unwrap()[0] <= 10.01);
        assert_eq!(tumbles_at(is, [f32::NAN, 0.0, 0.0], vel, 6), None);
    }
}
