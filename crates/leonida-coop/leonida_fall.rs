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
    watch_a_fall(base, rvas, (peer_id, ped), f, falling, now_ms);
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
            if let Some(fell) = fallen().iter_mut().find(|fell| fell.peer_id == peer_id) {
                fell.put += 1;
            }
        }
        Falls::Over => {
            all.swap_remove(i);
            return false;
        }
    }
    true
}

// The log of falls: one line for each, with what the title itself had the character do.

const TASKS_OF: PrologueKey<34> = PrologueKey::new("ped_tasks_of", 0x118c_535d_efcd_e978);
const FIND_TASK: PrologueKey<34> = PrologueKey::new("find_task", 0x96e9_5025_58b1_d9a4);
/// In the part of a character with its tasks, those among which a fall is; the number of that task; and its state, in seven
/// bits from the nineteenth on.
const TASKS_ANSWERED: u64 = 0x668;
const FALL_TASK: u32 = 0x1B6;
const TASK_STATE: u64 = 0xD0;
/// The title's own mark of a character that falls, among those of a jump (`read_ped_slot25_words`), and of a great fall.
const MARK_FALLS: u64 = 1 << 3;
const MARK_FALLS_FAR: u64 = 1 << 30;

/// The state of the title's fall of a character: 0 begins, 1 falls, 2 falls far with a loose body, 3 lands, 4 under a
/// parachute. `None`: it does not fall, or cannot be asked.
fn fall_state(base: u64, rvas: &RvaTable, ped: u64) -> Option<u8> {
    type TasksOf = extern "system" fn(u32) -> u64;
    type FindTask = extern "system" fn(u64, u32) -> u64;
    let find = || {
        let at = |key: &PrologueKey<34>| {
            let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            known.then_some(at)
        };
        // SAFETY: the title's own look-ups, their first bytes just compared; or functions of the tests.
        let calls = (at(&TASKS_OF)?, at(&FIND_TASK)?);
        Some(unsafe { (std::mem::transmute::<usize, TasksOf>(calls.0), std::mem::transmute::<usize, FindTask>(calls.1)) })
    };
    #[cfg(not(test))]
    let calls = {
        static FOUND: std::sync::OnceLock<Option<(TasksOf, FindTask)>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(find)
    };
    #[cfg(test)]
    let calls = find();
    let (tasks_of, find_task) = calls?;
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).filter(|n| *n != 0)?;
    // (The title looks at neither of the two before it goes on.)
    let part = Some(tasks_of(number)).filter(|part| *part > 0x10000)?;
    let tasks = trainer::safe_read::<u64>((part + TASKS_ANSWERED) as usize).filter(|tasks| *tasks > 0x10000)?;
    let task = Some(find_task(tasks, FALL_TASK)).filter(|task| *task > 0x10000)?;
    trainer::safe_read::<u32>((task + TASK_STATE) as usize).map(|word| (word >> 18 & 0x7F) as u8)
}

/// A fall, as it is said in the log once it is over.
#[derive(Clone, Debug)]
struct Fell {
    peer_id: u32,
    ped: u64,
    began_ms: u64,
    from_z: f32,
    /// How often the character was put where its player was, and how far off their height it was at most.
    put: u32,
    off_m: f32,
    /// The states of the title's own fall, one after the other, and whether it marked one, and a great one.
    states: Vec<Option<u8>>,
    marks: u64,
    /// When its player was down, and when the character last went down.
    down_ms: Option<u64>,
    went_ms: u64,
}

static FELL: Mutex<Vec<Fell>> = Mutex::new(Vec::new());
/// What the title does as a character lands is looked at for so long.
const LOOKS_ON_MS: u64 = 1_500;
const FALLS_SAID: u32 = 60;

fn fallen() -> std::sync::MutexGuard<'static, Vec<Fell>> {
    FELL.lock().unwrap_or_else(|e| e.into_inner())
}

fn watch_a_fall(base: u64, rvas: &RvaTable, (peer_id, ped): (u32, u64), f: &Falling, falling: bool, now_ms: u64) {
    let mut all = fallen();
    all.retain(|x| x.peer_id != peer_id || x.ped == ped);
    let i = match all.iter().position(|x| x.peer_id == peer_id) {
        Some(i) => i,
        None if !falling => return,
        None => {
            let (states, down_ms, went_ms) = (vec![None], None, now_ms);
            all.push(Fell { peer_id, ped, began_ms: now_ms, from_z: f.is[2], put: 0, off_m: 0.0, states, marks: 0, down_ms, went_ms });
            all.len() - 1
        }
    };
    let fell = &mut all[i];
    let state = fall_state(base, rvas, ped);
    if fell.states.last() != Some(&state) && fell.states.len() < 12 {
        fell.states.push(state);
    }
    if let Some((marks, far)) = read_ped_slot25_words(base, rvas, ped) {
        fell.marks |= marks & MARK_FALLS | far & MARK_FALLS_FAR;
    }
    if f.goes[2] < -1.0 {
        fell.went_ms = now_ms;
    }
    if falling {
        fell.down_ms = None;
        fell.off_m = fell.off_m.max((f.to[2] - f.is[2]).abs());
        return;
    }
    let down = *fell.down_ms.get_or_insert(now_ms);
    if now_ms.saturating_sub(down) < LOOKS_ON_MS {
        return;
    }
    let line = fall_line(fell, f.is[2], f.to[2]);
    all.swap_remove(i);
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < FALLS_SAID {
        tracing::info!("{line}");
    }
    #[cfg(test)]
    SAID_LAST.lock().unwrap().push(line);
}

#[cfg(test)]
static SAID_LAST: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The character is at the height `is_z` by now, and its player at `to_z`.
fn fall_line(fell: &Fell, is_z: f32, to_z: f32) -> String {
    let down = fell.down_ms.unwrap_or(fell.began_ms);
    let states: Vec<_> = fell
        .states
        .iter()
        .skip(1)
        .map(|state| match state {
            None => "over".to_owned(),
            Some(0) => "begins".to_owned(),
            Some(1) => "falls".to_owned(),
            Some(2) => "falls far".to_owned(),
            Some(3) => "lands".to_owned(),
            Some(n) => n.to_string(),
        })
        .collect();
    let states = if states.is_empty() { "none".to_owned() } else { states.join(", ") };
    let marks = match (fell.marks & MARK_FALLS != 0, fell.marks & MARK_FALLS_FAR != 0) {
        (false, false) => "no mark",
        (true, false) => "marked as falling",
        (_, true) => "marked as falling far",
    };
    let late = if (is_z - to_z).abs() < 0.7 {
        let when = if fell.went_ms < down { "before" } else { "after" };
        format!("down {} ms {when} them", fell.went_ms.abs_diff(down))
    } else {
        format!("still {:.1} m from their height", is_z - to_z)
    };
    format!(
        "online: player {:08x} fell {:.1} m in {} ms: their character {late}, {:.1} m off their height at most, put by hand {} \
         times; the title's own fall: {states} ({marks})",
        fell.peer_id,
        fell.from_z - to_z,
        down - fell.began_ms,
        fell.off_m,
        fell.put,
    )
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

// Getting up. All a character did was taken from it, and it stood at once. The title gets a loose body up by itself when
// what keeps it loose is over: so it is told once more to be loose, for no time at all, and then left to it.

/// Loose for so long at the least and at the most, in milliseconds: over at once.
const LOOSE_NO_MORE_MS: (i32, i32) = (0, 60);
/// One that is still loose by then is stood up as before.
const GETS_UP_MS: u64 = 2_000;

/// The characters whose players got up: whose, the character, and since when.
static GETTING_UP: Mutex<Vec<(u32, u64, u64)>> = Mutex::new(Vec::new());

fn getting_up() -> std::sync::MutexGuard<'static, Vec<(u32, u64, u64)>> {
    GETTING_UP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The player of this character tumbles, or gets up again.
fn tumbles_or_gets_up(base: u64, rvas: &RvaTable, (peer_id, ped): (u32, u64), tumbles: bool, now_ms: u64) {
    getting_up().retain(|g| g.0 != peer_id);
    let by_itself = falls_are_shown() && rvas.fn_give_ped_nm_message != 0 && rvas.nm_relax_task_hash != 0;
    if tumbles || !by_itself || !read_ped_ragdoll_active(base, rvas, ped) {
        apply_remote_ped_ragdoll(base, rvas, ped, tumbles);
        return;
    }
    trigger_ped_nm_ragdoll(base, rvas, ped, LOOSE_NO_MORE_MS.0, LOOSE_NO_MORE_MS.1);
    getting_up().push((peer_id, ped, now_ms));
}

/// Whether a character is on its way up from the ground: nothing else is asked of it until then.
fn is_getting_up(base: u64, rvas: &RvaTable, (peer_id, ped): (u32, u64), now_ms: u64) -> bool {
    let mut all = getting_up();
    let Some(i) = all.iter().position(|g| (g.0, g.1) == (peer_id, ped)) else { return false };
    let took = now_ms.saturating_sub(all[i].2);
    let loose = read_ped_ragdoll_active(base, rvas, ped);
    if loose && took < GETS_UP_MS {
        return true;
    }
    all.swap_remove(i);
    drop(all);
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Ordering::Relaxed) < FALLS_SAID {
        let how = if loose { "is stood up: it was still loose" } else { "gets up by the title's own way" };
        tracing::info!("online: player {peer_id:08x}'s character {how} after {took} ms");
    }
    if loose {
        apply_remote_ped_ragdoll(base, rvas, ped, false);
    }
    false
}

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
        t.has_falls();
        fallen().clear();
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
            fake_title::set_fall(ped, fake_title::place(ped)[2] > floor(fake_title::place(ped)) + 0.01);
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
        // What the log says of it (the tests' title has it fall while it is off its floor).
        let line = SAID_LAST.lock().unwrap().pop();
        if mended {
            let line = line.expect("one line");
            let number = |after: &str| -> f32 { line.split(after).nth(1).unwrap().split(' ').next().unwrap().parse().unwrap() };
            // (Over the ledge by itself it had begun before it was looked at.)
            assert!((number("fell ") - high).abs() < if stops { 0.2 } else { 1.0 }, "{line}");
            assert!(number("character down ").abs() < 120.0, "{line}");
            assert!(line.contains("put by hand 0 times") && line.contains("falls, lands, over (marked as falling)"), "{line}");
            println!("{line}");
        }
        assert!(SAID_LAST.lock().unwrap().is_empty() && fallen().is_empty());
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

    /// One that something holds up here, and that the title has not fall at all: the log says both.
    #[test]
    fn the_log_says_what_did_not_go_as_it_should() {
        let mut t = title();
        t.can_walk();
        t.player([0.0; 3]);
        t.ground(Some(0.0));
        FALLS.lock().unwrap().clear();
        fallen().clear();
        SAID_LAST.lock().unwrap().clear();
        let ped = t.make(Kind::Ped, [50.0, 0.0, 21.0]);
        for tick in 0..240u64 {
            let s = tick as f32 / 60.0;
            let z = (21.0 - 4.905 * s * s).max(1.0);
            let vel = [0.0, 0.0, if z > 1.0 { -9.81 * s } else { 0.0 }];
            // (It hangs where it is, whatever speed it is given.)
            fake_title::set_speed_of(ped, [0.0; 3]);
            let f = Falling { is: fake_title::place(ped), goes: [0.0; 3], to: [50.0, 0.0, z], vel };
            falls_with_its_player(BASE, &t.table, (9, ped), &f, 0.0, 1_000 + tick * 1_000 / 60);
        }
        let said = std::mem::take(&mut *SAID_LAST.lock().unwrap());
        assert!(said.len() == 1 && said[0].contains("the title's own fall: none (no mark)"), "{said:?}");
        let times: u32 = said[0].split("put by hand ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!((3..=12).contains(&times), "{said:?}");
        FALLS.lock().unwrap().clear();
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
        for key in [BODY_PART_START, TASKS_OF, FIND_TASK] {
            let rva = RvaTable::leonida_embedded().leonida_rva(key.name);
            assert!(place_hook_tests::bytes_in_file::<34>(&file, rva).is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
    }

    #[test]
    fn who_was_knocked_down_gets_up_by_the_titles_own_way() {
        let mut t = title();
        t.has_bodies();
        getting_up().clear();
        let ped = t.make(Kind::Ped, [0.0; 3]);
        let who = (7, ped);
        tumbles_or_gets_up(BASE, &t.table, who, true, 1_000);
        assert!(read_ped_ragdoll_active(BASE, &t.table, ped) && !is_getting_up(BASE, &t.table, who, 1_100));
        t.did();
        // Its player gets up: it is loose for a moment more, and nothing takes what it does from it.
        tumbles_or_gets_up(BASE, &t.table, who, false, 3_000);
        assert!(is_getting_up(BASE, &t.table, who, 3_050));
        fake_title::set_body(ped, 2);
        assert!(!is_getting_up(BASE, &t.table, who, 3_100) && getting_up().is_empty());
        assert_eq!(t.did(), [Did::Loose(0, 60)]);
        // One the title keeps loose is stood up in the end.
        tumbles_or_gets_up(BASE, &t.table, who, true, 5_000);
        tumbles_or_gets_up(BASE, &t.table, who, false, 6_000);
        assert!(is_getting_up(BASE, &t.table, who, 7_999) && !is_getting_up(BASE, &t.table, who, 8_000));
        assert_eq!(t.did().last(), Some(&Did::StoodUp));
        // And one that is not loose at all, at once.
        fake_title::set_body(ped, 2);
        tumbles_or_gets_up(BASE, &t.table, who, false, 9_000);
        assert_eq!(t.did(), [Did::StoodUp]);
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
