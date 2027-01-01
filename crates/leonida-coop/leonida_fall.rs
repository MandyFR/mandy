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
/// One that goes less than half of the way its speed would take it, for so long and at so many updates in a row, is taken
/// along by hand for the rest of the fall, a step at every update. In the game most of them hung where they were, whatever
/// speed they were given, until they were six metres off and put there: up to four times in 40 m, and 98 times under a
/// parachute. (Who still stands on the ledge gets over it by their speed within less.)
const HANGS_FOR_MS: u64 = 150;
const HANGS_FOR: u8 = 3;

/// `LEONIDA_ONLINE_FALLS_BY_HAND=0`: they are only ever given a speed.
fn some_fall_by_hand() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_ONLINE_FALLS_BY_HAND").map_or(true, |v| v.trim() != "0"))
}

/// A friend's character, as it falls with them.
#[derive(Clone, Copy, Debug)]
struct Fall {
    peer_id: u32,
    ped: u64,
    since_ms: u64,
    /// They are down since.
    down_ms: Option<u64>,
    along: Along,
}

/// Whether a character goes at the speed it is given.
#[derive(Clone, Copy, Debug, Default)]
struct Along {
    /// Where it was, or was put by hand, the speed it was given there, and when.
    last: Option<([f32; 3], [f32; 3], u64)>,
    /// So many updates in a row it hardly moved, and since when.
    hangs: u8,
    since_ms: u64,
    by_hand: bool,
}

impl Along {
    /// The character is at `is` now.
    fn sees(&mut self, is: [f32; 3], now_ms: u64) {
        let Some((was, speed, ms)) = self.last.filter(|_| !self.by_hand) else { return };
        let way = speed[2] * now_ms.saturating_sub(ms).min(100) as f32 / 1000.0;
        // (Of a few centimetres nothing can be said.)
        if way > -0.03 {
            return;
        }
        if is[2] - was[2] <= way * 0.5 {
            self.hangs = 0;
            return;
        }
        if self.hangs == 0 {
            self.since_ms = ms;
        }
        self.hangs = self.hangs.saturating_add(1);
        let long = now_ms.saturating_sub(self.since_ms) >= HANGS_FOR_MS;
        self.by_hand = long && self.hangs >= HANGS_FOR && some_fall_by_hand();
    }

    /// Where it would be by now at the speed of its player, and the speed it had: one that is taken along by hand is where
    /// it was taken to, whatever its body did since.
    fn seen(&self, f: &Falling, now_ms: u64) -> Falling {
        match self.last.filter(|_| self.by_hand) {
            Some((was, goes, ms)) => {
                let s = now_ms.saturating_sub(ms).min(100) as f32 / 1000.0;
                Falling { is: std::array::from_fn(|i| was[i] + f.vel[i] * s), goes, ..*f }
            }
            None => *f,
        }
    }

    /// Where it is taken to now, at this speed; and no lower than its player is, once they are down.
    fn goes(&self, speed: [f32; 3], down_at: Option<f32>, now_ms: u64) -> Option<[f32; 3]> {
        let (was, _, ms) = self.last.filter(|_| self.by_hand)?;
        let s = now_ms.saturating_sub(ms).min(100) as f32 / 1000.0;
        let mut to: [f32; 3] = std::array::from_fn(|i| was[i] + speed[i] * s);
        if let Some(z) = down_at {
            to[2] = to[2].max(z.min(was[2]));
        }
        Some(to)
    }
}

/// Puts a character somewhere and lets it go on with what it does; under a parachute, that with it. The title's own way
/// (`teleport_entity_native`) has it begin anew: it stands a character up whose body is loose, and can take its parachute.
fn moves_to(base: u64, rvas: &RvaTable, ped: u64, is: [f32; 3], to: [f32; 3]) {
    // (The title's call follows the body without a look at it.)
    if !has_a_body(rvas, ped) {
        return;
    }
    let (who, to): (u64, [f32; 3]) = match hangs_on(base, rvas, ped) {
        Some(on) => match trainer::read_entity_basis_and_pos(on, rvas) {
            Some((_, _, _, at)) => (on, std::array::from_fn(|i| at[i] + to[i] - is[i])),
            None => return,
        },
        None => (ped, to),
    };
    if !has_a_body(rvas, who) || !to.iter().all(|v| v.is_finite() && v.abs() < 100_000.0) {
        return;
    }
    let calls = trainer::safe_read::<u64>(who as usize).filter(|calls| *calls > 0x10000);
    let set = calls.and_then(|calls| trainer::safe_read::<u64>((calls + 0x178) as usize)).filter(|set| *set > 0x10000);
    let Some(set) = set else { return };
    // SAFETY: the entity's own `SetPosition`, as the engine calls it for one that walks, its body with it.
    let set: extern "system" fn(u64, *const trainer::Vec4A, u8, u8, u8) = unsafe { std::mem::transmute(set as usize) };
    set(who, &trainer::Vec4A([to[0], to[1], to[2], 0.0]), 1, 0, 0);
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
    let air = if parachutes_are_shown() { crate::coop::leonida_air_of(peer_id) } else { 0 };
    let mut all = FALLS.lock().unwrap_or_else(|e| e.into_inner());
    // One not looked at for longer than it takes to land (their body loose, swimming, climbing, in a car) is over: where
    // it was then says nothing of where it is now.
    all.retain(|x| x.along.last.is_none_or(|(_, _, ms)| now_ms.saturating_sub(ms) <= LANDS_WITHIN_MS));
    let at = all.iter().position(|x| (x.peer_id, x.ped) == (peer_id, ped));
    let was = at.is_some_and(|i| all[i].down_ms.is_none());
    // (Under a parachute they may come down as slowly as they like.)
    let floor = || has_floor(base, rvas, ped, f.to);
    let falling = (air != 0 && (was || !floor())) || is_falling(was, f.vel[2], floor);
    watch_a_fall(base, rvas, (peer_id, ped), f, falling, now_ms);
    if at.is_none() && falling {
        all.retain(|x| x.peer_id != peer_id);
        all.push(Fall { peer_id, ped, since_ms: now_ms, down_ms: None, along: Along::default() });
        stops_walking(base, rvas, peer_id, ped);
    }
    glides_with_its_player(base, rvas, (peer_id, ped), air, f, now_ms); // (`leonida_parachute.rs`)
    let i = match at {
        Some(i) => i,
        None if !falling => return false,
        None => all.len() - 1,
    };
    if falling {
        all[i].down_ms = None;
    } else {
        all[i].down_ms.get_or_insert(now_ms);
    }
    let fall = &mut all[i];
    fall.along.sees(f.is, now_ms);
    let seen = fall.along.seen(f, now_ms);
    match falls(&seen, fall, now_ms) {
        Falls::At(speed) => {
            let to = fall.along.goes(speed, fall.down_ms.map(|_| f.to[2]), now_ms);
            if let Some(to) = to {
                moves_to(base, rvas, ped, f.is, to);
            }
            set_entity_velocity_native(base, rvas, hangs_on(base, rvas, ped).unwrap_or(ped), speed);
            fall.along.last = Some((to.unwrap_or(f.is), speed, now_ms));
            if let Some(fell) = fallen().iter_mut().find(|fell| fell.peer_id == peer_id) {
                fell.given = Some(speed[2]);
                fell.by_hand += u32::from(to.is_some());
            }
        }
        Falls::From(speed) => {
            if air != 0 {
                moves_to(base, rvas, ped, f.is, f.to);
            } else {
                let (right, forward, _) = build_basis_from_yaw_pitch_roll(heading, 0.0, 0.0);
                let _ = teleport_entity_native(base, rvas, ped, f.to, Some((right, forward)), false);
            }
            set_entity_velocity_native(base, rvas, hangs_on(base, rvas, ped).unwrap_or(ped), speed);
            fall.since_ms = now_ms;
            fall.along.last = Some((f.to, speed, now_ms));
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
/// The title's own marks of a character that falls, among those of a jump (`read_ped_slot25_words`): the first as it begins,
/// the second again at every update of either fall.
const MARK_FALLS: u64 = 1 << 3;
const MARK_FALLS_NOW: u64 = 1 << 30;
/// For the log, a state beside those of [`fall_state`]: the body is loose.
const FALLS_LOOSE: u8 = 9;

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
    /// How often the character was put where its player was, and how far off their height it was at most; at how many
    /// updates it was taken along by hand; and the states its body was in, a bit for each.
    put: u32,
    off_m: f32,
    by_hand: u32,
    bodies: u16,
    /// The speed down it was given last; how far from that it went at the next look, in all, and how many looks.
    given: Option<f32>,
    amiss: (f32, u32),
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
            let (began_ms, from_z, given, amiss) = (now_ms, f.is[2], None, (0.0, 0));
            let (put, off_m, by_hand, bodies, marks) = (0, 0.0, 0, 0, 0);
            all.push(Fell { peer_id, ped, began_ms, from_z, put, off_m, by_hand, bodies, given, amiss, states, marks, down_ms, went_ms });
            all.len() - 1
        }
    };
    let fell = &mut all[i];
    // (The title has two falls: one it moves the character by, and one that leaves the body loose.)
    let state = fall_state(base, rvas, ped).or_else(|| read_ped_ragdoll_active(base, rvas, ped).then_some(FALLS_LOOSE));
    if let Some(given) = fell.given.take().filter(|_| falling) {
        fell.amiss = (fell.amiss.0 + (f.goes[2] - given).abs(), fell.amiss.1 + 1);
    }
    if fell.states.last() != Some(&state) && fell.states.len() < 12 {
        fell.states.push(state);
    }
    if let Some((marks, far)) = read_ped_slot25_words(base, rvas, ped) {
        fell.marks |= marks & MARK_FALLS | far & MARK_FALLS_NOW;
    }
    if f.goes[2] < -1.0 {
        fell.went_ms = now_ms;
    }
    if falling {
        let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
        fell.bodies |= body_state(base, rvas, number).map_or(0, |state| 1 << state);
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
            Some(FALLS_LOOSE) => "loose".to_owned(),
            Some(n) => n.to_string(),
        })
        .collect();
    let states = if states.is_empty() { "none".to_owned() } else { states.join(", ") };
    let marks = if fell.marks == 0 { "it had it fall at no time" } else { "it had it fall" };
    let amiss = match fell.amiss {
        (_, 0) => "it was given no speed".to_owned(),
        (all, n) => format!("{:.1} m/s off the speed it was given", all / n as f32),
    };
    let late = if (is_z - to_z).abs() < 0.7 {
        let when = if fell.went_ms < down { "before" } else { "after" };
        format!("down {} ms {when} them", fell.went_ms.abs_diff(down))
    } else {
        format!("still {:.1} m from their height", is_z - to_z)
    };
    let bodies: Vec<_> = (0..16).filter(|bit| fell.bodies >> bit & 1 != 0).map(|bit: u32| bit.to_string()).collect();
    let bodies = if bodies.is_empty() { "not known".to_owned() } else { bodies.join(", ") };
    format!(
        "online: player {:08x} fell {:.1} m in {} ms: their character {late}, {:.1} m off their height at most, put by hand {} \
         times, {amiss}; the title's own fall: {states} ({marks}); taken along by hand at {} updates, its body in the \
         states {bodies}",
        fell.peer_id,
        fell.from_z - to_z,
        down - fell.began_ms,
        fell.off_m,
        fell.put,
        fell.by_hand,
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
/// One that is still loose by then is stood up as before; and the way up from the ground takes about as long again.
const GETS_UP_MS: u64 = 2_000;
const STANDS_MS: u64 = 4_000;
/// It is up when its middle is no lower than this under its player's.
const IS_UP_M: f32 = 0.35;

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

/// Whether a character is on its way up from the ground, `low_m` lower than its player: nothing else is asked of it until
/// then. Who lay there was taken for one who stood under a ledge, and lifted onto nothing again and again: in the game they
/// knelt a foot over the street for as long as they were getting up. One that this game alone had go loose is left to it too.
fn is_getting_up(base: u64, rvas: &RvaTable, (peer_id, ped): (u32, u64), low_m: f32, now_ms: u64) -> bool {
    let mut all = getting_up();
    let loose = read_ped_ragdoll_active(base, rvas, ped);
    let i = match all.iter().position(|g| (g.0, g.1) == (peer_id, ped)) {
        Some(i) => i,
        None if !loose || !falls_are_shown() => return false,
        None => {
            all.retain(|g| g.0 != peer_id);
            all.push((peer_id, ped, now_ms));
            all.len() - 1
        }
    };
    let took = now_ms.saturating_sub(all[i].2);
    if (loose && took < GETS_UP_MS) || (!loose && low_m > IS_UP_M && took < STANDS_MS) {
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
    body_state(base, rvas, number) == Some(TUMBLES)
}

/// How a character's body is: 0 it does as it is told and cannot go loose, 2 the same and it can, 6 loose.
fn body_state(base: u64, rvas: &RvaTable, number: u32) -> Option<u32> {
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
    let part = part_of.map(|f| f(number)).filter(|part| *part > 0x10000)?;
    trainer::safe_read::<u32>((part + BODY_STATE) as usize).map(|state| state & 0xF)
}

// A friend's character goes loose when its player does, and not else. The title has any character but its own player fall
// with a loose body, arms and legs about, and of the speed such a one is given it takes nothing: in the game it fell from a
// standstill each time it was put where its player was, six metres behind again before long, seven times in forty metres.
// And a car, a blow or a step here threw down a friend who stood on their feet at home.

const MAY_GO_LOOSE: PrologueKey<34> = PrologueKey::new("ped_may_go_loose", 0xd88e_4649_b2c4_3210);
const HELD: u32 = 0;
const MOVES: u32 = 2;

/// `LEONIDA_ONLINE_FEET=0`: a friend's character goes loose whenever this game has it so.
fn feet_are_kept() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_ONLINE_FEET").map_or(true, |v| v.trim() != "0"))
}

/// The characters that were kept from going loose, by the title's number of each.
static KEPT_ON_FEET: Mutex<Vec<(u64, u32)>> = Mutex::new(Vec::new());

/// Whether a character may go loose from now on.
fn may_go_loose(base: u64, rvas: &RvaTable, ped: u64, may: bool) {
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
    let asked = match (number, body_state(base, rvas, number), may) {
        (0, _, _) => return,
        (_, Some(MOVES), false) if feet_are_kept() => 0u8,
        (_, Some(HELD), true) => 1,
        _ => return,
    };
    let at = (base + rvas.leonida_rva(MAY_GO_LOOSE.name)) as usize;
    let known = at as u64 != base && (cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| MAY_GO_LOOSE.matches(&code)));
    if !known {
        return;
    }
    // SAFETY: the title's own function, its first bytes just compared, for a character that is there; or one of the tests.
    let set: extern "system" fn(u64, u8) = unsafe { std::mem::transmute(at) };
    set(ped, asked);
    let mut kept = KEPT_ON_FEET.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| k.0 != ped);
    if kept.len() >= 256 {
        kept.retain(|k| entity_number(rvas, k.0) == k.1);
    }
    if !may && kept.len() < 512 {
        kept.push((ped, number));
    }
}

/// Has one whose body is loose stand, whatever holds it down. The order to leave everything and stand up is put to each thing
/// a character does, which may say no, and nobody hears of it; the title's own way to keep one from going loose takes the
/// body back first and asks nobody. They may go loose again at once.
fn stands_up_unasked(base: u64, rvas: &RvaTable, ped: u64) {
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
    let is_loose = |state: u32| state > MOVES && state < 8;
    if number == 0 || !has_a_body(rvas, ped) || !body_state(base, rvas, number).is_some_and(is_loose) {
        return;
    }
    let at = (base + rvas.leonida_rva(MAY_GO_LOOSE.name)) as usize;
    let known = at as u64 != base && (cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| MAY_GO_LOOSE.matches(&code)));
    if known {
        // SAFETY: as in [`may_go_loose`].
        let set: extern "system" fn(u64, u8) = unsafe { std::mem::transmute(at) };
        set(ped, 0);
        set(ped, 1);
    }
}

/// A character that stays here once it stands for nobody any more: it is the title's again.
fn may_go_loose_again(base: u64, rvas: &RvaTable, ped: u64) {
    let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).unwrap_or(0);
    let kept = KEPT_ON_FEET.lock().unwrap_or_else(|e| e.into_inner()).contains(&(ped, number));
    if kept {
        may_go_loose(base, rvas, ped, true);
    }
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
        SAID_LAST.lock().unwrap().clear();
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
            assert!(line.contains("put by hand 0 times") && line.contains("falls, lands, over (it had it fall)"), "{line}");
            // (It is stopped by the ground a little before its player is.)
            assert!(number("0 times, ") < 1.6, "it goes at the speed it is given: {line}");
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

    /// What was seen in the title: a character that hangs where it is, whatever speed it is given. From 40 m, and under a
    /// parachute from 100 m, at 20 and at 60 updates a second: it comes down with its player, and nothing begins it anew.
    #[test]
    fn one_that_takes_no_speed_is_taken_along() {
        for (high, open, fps) in [(40.0f32, false, 60u64), (40.0, false, 20), (100.0, true, 60), (100.0, true, 20)] {
            let mut t = title();
            t.can_walk();
            t.has_bodies();
            t.has_parachutes();
            t.player([0.0; 3]);
            t.ground(Some(0.0));
            FALLS.lock().unwrap().clear();
            fallen().clear();
            forget_canopies();
            SAID_LAST.lock().unwrap().clear();
            let ped = t.make(Kind::Ped, [50.0, 0.0, 1.0 + high]);
            fake_title::takes_speed(false);
            crate::coop::leonida_air_said(9, if open { AIR_OPEN } else { AIR_NONE });
            let what = format!("{high} m, open: {open}, {fps} a second");
            let (mut last, mut most, mut leap) = (1.0 + high, 0.0f32, 0.0f32);
            for tick in 0..fps * if open { 22 } else { 6 } {
                let s = tick as f32 / fps as f32;
                let (fell, vz) = if open { (5.0 * s, -5.0) } else { (4.905 * s * s, -9.81 * s) };
                let z = (1.0 + high - fell).max(1.0);
                let down = z <= 1.0;
                if down && open {
                    crate::coop::leonida_air_said(9, AIR_NONE);
                }
                let vel = [0.0, 0.0, if down { 0.0 } else { vz }];
                let f = Falling { is: fake_title::place(ped), goes: [0.0; 3], to: [50.0, 0.0, z], vel };
                falls_with_its_player(BASE, &t.table, (9, ped), &f, 0.0, 1_000 + tick * 1_000 / fps);
                let is = fake_title::place(ped)[2];
                assert!(is > 0.9, "{what}: through the ground: {is}");
                leap = leap.max((last - is) - vz.abs() / fps as f32);
                last = is;
                if !down {
                    most = most.max((is - z).abs());
                }
            }
            assert_eq!(fake_title::afresh(), 0, "{what}: put there the way that begins it anew");
            assert!(most < 1.2 && leap < 0.6, "{what}: {most} m off, a step of {leap} m");
            assert!((last - 1.0).abs() < 0.31, "{what}: it is down: {last}");
            let said = std::mem::take(&mut *SAID_LAST.lock().unwrap());
            assert!(said.len() == 1 && said[0].contains("put by hand 0 times"), "{what}: {said:?}");
            assert!(!said[0].contains("at 0 updates"), "{what}: {said:?}");
            crate::coop::leonida_air_said(9, AIR_NONE);
            FALLS.lock().unwrap().clear();
            forget_canopies();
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
        assert!(said.len() == 1 && said[0].contains("the title's own fall: none (it had it fall at no time)"), "{said:?}");
        assert!(!said[0].contains("0.0 m/s off") && !said[0].contains("no speed"), "it took none of what it was given: {said:?}");
        let number = |after: &str| -> u32 { said[0].split(after).nth(1).unwrap().split(' ').next().unwrap().parse().unwrap() };
        assert!(number("put by hand ") == 0 && number("along by hand at ") > 80, "{said:?}");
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
        let fall = Fall { peer_id: 1, ped: 2, since_ms: 1_000, down_ms: None, along: Along::default() };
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
        for key in [BODY_PART_START, TASKS_OF, FIND_TASK, MAY_GO_LOOSE] {
            let rva = RvaTable::leonida_embedded().leonida_rva(key.name);
            assert!(place_hook_tests::bytes_in_file::<34>(&file, rva).is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
    }

    #[test]
    fn a_character_goes_loose_when_its_player_does_and_not_else() {
        let mut t = title();
        t.has_bodies();
        let ped = t.make(Kind::Ped, [0.0; 3]);
        fake_title::set_body(ped, MOVES);
        may_go_loose(BASE, &t.table, ped, false);
        may_go_loose(BASE, &t.table, ped, false);
        assert_eq!(t.did(), [Did::MayGoLoose(false)], "once");
        may_go_loose(BASE, &t.table, ped, true);
        assert_eq!(t.did(), [Did::MayGoLoose(true)]);
        // One that is loose is left as it is; one that stays here is as it was.
        fake_title::set_body(ped, TUMBLES);
        may_go_loose(BASE, &t.table, ped, false);
        assert_eq!(t.did(), []);
        fake_title::set_body(ped, MOVES);
        may_go_loose(BASE, &t.table, ped, false);
        may_go_loose_again(BASE, &t.table, ped);
        may_go_loose_again(BASE, &t.table, ped);
        assert_eq!(t.did(), [Did::MayGoLoose(false), Did::MayGoLoose(true)]);
    }

    #[test]
    fn who_was_knocked_down_gets_up_by_the_titles_own_way() {
        let mut t = title();
        t.has_bodies();
        getting_up().clear();
        let ped = t.make(Kind::Ped, [0.0; 3]);
        let who = (7, ped);
        tumbles_or_gets_up(BASE, &t.table, who, true, 1_000);
        assert!(read_ped_ragdoll_active(BASE, &t.table, ped));
        t.did();
        // Its player gets up: it is loose for a moment more, and nothing takes what it does from it.
        tumbles_or_gets_up(BASE, &t.table, who, false, 3_000);
        let up = |low_m, ms| !is_getting_up(BASE, &t.table, who, low_m, ms);
        assert!(!up(0.8, 3_050));
        // Its body does as it is told again: it is still on its way until it stands.
        fake_title::set_body(ped, 2);
        assert!(!up(0.8, 3_100) && !up(0.5, 4_500) && up(0.2, 4_600) && getting_up().is_empty());
        assert_eq!(t.did(), [Did::MayGoLoose(true), Did::Loose(0, 60)][1..]);
        // One the title keeps loose is stood up in the end.
        tumbles_or_gets_up(BASE, &t.table, who, true, 5_000);
        tumbles_or_gets_up(BASE, &t.table, who, false, 6_000);
        assert!(!up(0.8, 7_999) && up(0.8, 8_000));
        assert_eq!(t.did().last(), Some(&Did::StoodUp));
        // And one that is not loose at all, at once.
        fake_title::set_body(ped, 2);
        tumbles_or_gets_up(BASE, &t.table, who, false, 9_000);
        assert_eq!(t.did(), [Did::StoodUp]);
        // One that this game alone threw down is left to it, but not for ever.
        assert!(up(0.8, 10_000));
        fake_title::set_body(ped, 6);
        assert!(!up(0.8, 10_100));
        fake_title::set_body(ped, 2);
        assert!(!up(0.8, 14_000) && up(0.8, 14_100));
    }

    /// Who dies falls, though they were kept on their feet, and so does whoever is told to go loose: what was asked of the title
    /// for it was about something else, and it had a mark set by which nobody is any looser.
    #[test]
    fn who_was_kept_on_their_feet_goes_down_when_they_are_to() {
        let mut t = title();
        t.has_bodies();
        for dies in [true, false] {
            let ped = t.make(Kind::Ped, [0.0; 3]);
            fake_title::set_model(ped, 14);
            fake_title::set_health_to(ped, 100.0);
            fake_title::set_body(ped, MOVES);
            may_go_loose(BASE, &t.table, ped, false);
            assert_eq!(body_state(BASE, &t.table, entity_number(&t.table, ped)), Some(HELD));
            t.did();
            if dies {
                assert!(apply_network_damage_to_ped(BASE, &t.table, ped, 500.0, true));
            } else {
                trigger_ped_nm_ragdoll(BASE, &t.table, ped, 700, 3_000);
            }
            let did = t.did();
            assert!(did.contains(&Did::MayGoLoose(true)), "{did:?}");
            assert!(!did.iter().any(|did| matches!(did, Did::Ragdoll(..))), "{did:?}");
            assert_ne!(body_state(BASE, &t.table, entity_number(&t.table, ped)), Some(HELD));
        }
    }

    /// A player who is brought far away on foot and held there meanwhile has no mark of theirs changed.
    #[test]
    fn who_is_held_after_a_journey_keeps_their_weight() {
        let t = title();
        let me = t.player([0.0; 3]);
        engage_wp_settle_freeze(BASE, &t.table, me);
        release_wp_settle_freeze(BASE, &t.table);
        assert!(!t.did().iter().any(|did| matches!(did, Did::Ragdoll(..))));
    }

    /// The engine's own code for a friend's character that lies on the ground beside its player, who stands: it is not
    /// lifted while it gets up.
    #[test]
    fn who_gets_up_is_not_lifted_off_the_ground() {
        let mut t = title();
        t.can_walk();
        t.has_bodies();
        t.player([80.0, 100.0, 21.0]);
        t.ground(Some(20.0));
        FALLS.lock().unwrap().clear();
        getting_up().clear();
        let ped = t.make(Kind::Ped, [100.0, 100.0, 20.2]);
        fake_title::set_speed_of(ped, [0.0; 3]);
        fake_title::set_body(ped, TUMBLES);
        t.did();
        let mut lifted = Vec::new();
        for tick in 1..180u64 {
            let ms = 5_000 + tick * 1_000 / 60;
            HERE_IS_MS.store(ms, Ordering::SeqCst);
            // Loose for a third of a second, then a second and a half on its way up.
            if tick == 20 {
                fake_title::set_body(ped, MOVES);
            }
            let z = 20.2 + 0.8 * ((tick as f32 - 20.0) / 90.0).clamp(0.0, 1.0);
            let to = [100.0, 100.0, 21.0];
            drive_coop_peer_ped_locomotion(BASE, &t.table, 9, ped, to, 0.0, [0.0; 3], 0, 0, [0.0; 3], 0, tick, 1.0 / 60.0);
            lifted.extend(t.did().into_iter().filter(|d| matches!(d, Did::Moved(_, at) if at[2] > z + 0.1)).map(|d| (tick, d)));
            fake_title::set_place(ped, [100.0, 100.0, z]);
        }
        HERE_IS_MS.store(0, Ordering::SeqCst);
        assert!(lifted.is_empty(), "{} times: {:?}", lifted.len(), lifted.first());
        assert!(getting_up().is_empty());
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
