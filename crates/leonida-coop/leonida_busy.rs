// The host's people do at a guest's what they do where they stand at the host's: included into `hook.rs`. Written for
// Leonida.
//
// Who sits on a bench, leans on a wall or sells something does what the title calls a scenario: a kind of it, by a key, at a
// point of the map or anywhere, turned a certain way. A guest was told the place alone, and whoever sat at the host's stood
// on that bench there.
//
// The title has a part for whoever does one, with a mark that they are at it, the kind and the point ([`what_they_do`]). The
// host looks at its people twice a second and says what is new (`leonida_busy_net.rs`). The guest has the title give the one
// here the same, by the call its own scripts make ([`ScenarioCalls::start`]), those near the player first, and leaves them to it:
// nobody is moved who is at one ([`is_busy_here`]). It ends when the host says so, or when theirs goes. One that does not
// begin within a moment stands there as before, and is not asked again for a while.
//
// Nobody is touched who is not all there (`leonida_all_there.rs`). The title takes them by a script's reference: each of the
// host's people has one already, and none is made for this.

use crate::coop::Busy;

/// In the part of who does one: its marks, of which the lowest says that they are at it.
const SCENARIO_MARKS: u64 = 0x10;
const AT_IT: u8 = 1;
/// What the title answers for a kind it does not know.
const NO_KIND: u32 = 0x6C85_55B7;

/// The host goes through its people this often, a few of them at an update, for so many microseconds of it.
const BUSY_LOOKED_AT_MS: u64 = 400;
const BUSY_LOOKED_AT_US: f32 = 150.0;
/// The point is theirs if they are this near to it: who walks there is told of once there.
const AT_THE_POINT_M: f32 = 2.5;
/// Told of from the guest's side: given to those this near to the player, so many at an update.
const BUSY_FROM_M: f32 = 40.0;
const BUSY_AT_ONCE: usize = 2;
/// The slots are gone through at one update of so many.
const BUSY_TURN: u32 = 4;
/// The one here is this near to where the host's is.
const BUSY_WITH_M: f32 = 3.0;
/// The title begins within this, or not at all; then it is asked again after the second.
const BEGINS_WITHIN_MS: u64 = 3_000;
const NOT_AGAIN_MS: u64 = 60_000;
/// Whoever goes this fast at the host's does nothing where they stand.
const STANDS_THERE_MPS: f32 = 0.35;
/// Whoever was here and was heard to begin this lately sits down before the player's eyes; the others sit there at once.
const BEGAN_JUST_NOW_MS: u64 = 1_500;

/// `(the entity's number)`, 0: none.
const SCENARIO_PART: PrologueKey<34> = PrologueKey::new("scenario_part_of", 0x90ab_24ca_0797_f9b0);
const SCENARIO_KIND: PrologueKey<34> = PrologueKey::new("scenario_kind_of", 0xf87b_69de_4249_b597);
const SCENARIO_POINT: PrologueKey<34> = PrologueKey::new("scenario_point_of", 0x5e81_a1cd_3978_638a);
const SCENARIO_PLACE: PrologueKey<34> = PrologueKey::new("scenario_place_of", 0x8556_c827_defe_9c40);
const SCENARIO_TURNED: PrologueKey<34> = PrologueKey::new("scenario_turned_of", 0x996d_deb1_a36c_b928);
const SCENARIO_START: PrologueKey<34> = PrologueKey::new("task_start_scenario_at_position", 0x98a3_2e4b_ff99_291d);
const SCENARIO_END: PrologueKey<34> = PrologueKey::new("scenario_ends", 0x52ad_23ad_4b6b_b13c);
const SCENARIO_END_NOW: PrologueKey<34> = PrologueKey::new("scenario_ends_now", 0xf03e_8edc_9881_897f);

/// `(who, the kind, where, turned, for how long (less than nothing: without an end), whether they are seen to begin, whether
/// they are put there at once, a condition by its key (0: none), a number more (less than nothing: none), and a mark more)`.
type StartScenario = extern "system" fn(*const trainer::ScriptHandle, u32, *const trainer::Vec4A, f32, i32, u8, u8, u32, f32, u8);

#[derive(Clone, Copy)]
struct ScenarioCalls {
    part: extern "system" fn(u32) -> u64,
    kind: extern "system" fn(u64) -> u32,
    point: extern "system" fn(u64, u8) -> u64,
    /// `(where to, the point, 0)`, and `(the point, 0)`.
    place: extern "system" fn(*mut trainer::Vec4A, u64, u8),
    turned: extern "system" fn(u64, u8) -> f32,
    start: StartScenario,
    end: extern "system" fn(u64),
    end_now: extern "system" fn(u64),
}

impl ScenarioCalls {
    fn find(base: u64, rvas: &RvaTable) -> Option<Self> {
        let at = |key: &PrologueKey<34>| {
            let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            if !known {
                tracing::warn!("online: {}: other code there; people stand where the host's sit", key.name);
            }
            known.then_some(at)
        };
        let (part, kind, point) = (at(&SCENARIO_PART)?, at(&SCENARIO_KIND)?, at(&SCENARIO_POINT)?);
        let (place, turned, start) = (at(&SCENARIO_PLACE)?, at(&SCENARIO_TURNED)?, at(&SCENARIO_START)?);
        let (end, end_now) = (at(&SCENARIO_END)?, at(&SCENARIO_END_NOW)?);
        // SAFETY: the title's own functions, their first bytes just compared; or functions of the tests.
        Some(unsafe {
            Self {
                part: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(part),
                kind: std::mem::transmute::<usize, extern "system" fn(u64) -> u32>(kind),
                point: std::mem::transmute::<usize, extern "system" fn(u64, u8) -> u64>(point),
                place: std::mem::transmute::<usize, extern "system" fn(*mut trainer::Vec4A, u64, u8)>(place),
                turned: std::mem::transmute::<usize, extern "system" fn(u64, u8) -> f32>(turned),
                start: std::mem::transmute::<usize, StartScenario>(start),
                end: std::mem::transmute::<usize, extern "system" fn(u64)>(end),
                end_now: std::mem::transmute::<usize, extern "system" fn(u64)>(end_now),
            }
        })
    }

    #[cfg(not(test))]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        static FOUND: OnceLock<Option<ScenarioCalls>> = OnceLock::new();
        *FOUND.get_or_init(|| Self::find(base, rvas))
    }

    #[cfg(test)]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        Self::find(base, rvas)
    }

    /// The part of somebody who is at one right now.
    fn at_it(&self, number: u32) -> Option<u64> {
        let part = Some((self.part)(number)).filter(|part| *part > 0x10000)?;
        trainer::safe_read::<u8>((part + SCENARIO_MARKS) as usize).filter(|marks| marks & AT_IT != 0).map(|_| part)
    }
}

// ---- The host's side ----

/// What somebody does where they stand, if anything.
fn what_they_do(base: u64, rvas: &RvaTable, ped: u64, number: u32) -> Option<Busy> {
    let calls = ScenarioCalls::of(base, rvas)?;
    if !person_is_all_there(base, rvas, ped, number) || is_ped_dead_safe(base, rvas, ped) {
        return None;
    }
    let part = calls.at_it(number)?;
    let kind = Some((calls.kind)(ped)).filter(|kind| *kind != 0 && *kind != NO_KIND)?;
    let (_, ahead, _, at) = trainer::read_entity_basis_and_pos(ped, rvas)?;
    // (Without a point they do it where they are.)
    let point = Some((calls.point)(part, 0)).filter(|point| *point > 0x10000).and_then(|point| {
        let mut place = trainer::Vec4A([0.0; 4]);
        (calls.place)(&mut place, point, 0);
        let [x, y, z, _] = place.0;
        let turned = (calls.turned)(point, 0);
        let sound = near([x, y, z], at, AT_THE_POINT_M) && turned.is_finite();
        sound.then_some(([x, y, z], turned))
    });
    let (at, turned) = point.unwrap_or((at, (-ahead[0]).atan2(ahead[1])));
    Some(Busy { net_id: number, kind, at, turned })
}

/// One time through the host's people.
#[derive(Debug, Default)]
struct BusyRound {
    began_ms: u64,
    left: Vec<(u64, u32)>,
    many: usize,
    found: Vec<Busy>,
    takes: LookTakes,
    said_ms: u64,
    took_us: u128,
}

static BUSY_ROUND: Mutex<Option<BusyRound>> = Mutex::new(None);

impl BusyRound {
    /// Goes on with it, for as long as there is time at this update. What was found, once all were looked at.
    fn goes_on(&mut self, base: u64, rvas: &RvaTable, now_ms: u64) -> Option<Vec<Busy>> {
        let began = Instant::now();
        if self.left.is_empty() {
            if self.began_ms != 0 && now_ms.saturating_sub(self.began_ms) < BUSY_LOOKED_AT_MS {
                return None;
            }
            self.began_ms = now_ms.max(1);
            self.left = people_of_the_street().into_iter().map(|one| (one.0, one.1)).collect();
            (self.many, self.found) = (self.left.len(), Vec::new());
        }
        let mut first = true;
        while self.takes.has_time(began, std::mem::take(&mut first), BUSY_LOOKED_AT_US) {
            let Some((ped, number)) = self.left.pop() else { break };
            let since = Instant::now();
            self.found.extend(what_they_do(base, rvas, ped, number));
            self.takes.took(since);
        }
        self.took_us = self.took_us.max(began.elapsed().as_micros());
        self.left.is_empty().then(|| std::mem::take(&mut self.found))
    }
}

/// At each update of a host's with guests.
fn say_what_they_do(base: u64, rvas: &RvaTable) {
    if !crate::coop::somebody_is_there() || !crate::coop::leonida_busy_is_told() {
        return;
    }
    let now_ms = hook_monotonic_ms();
    let mut round = BUSY_ROUND.lock().unwrap_or_else(|e| e.into_inner());
    let round = round.get_or_insert_default();
    let Some(busy) = round.goes_on(base, rvas, now_ms) else { return };
    crate::coop::leonida_say_busy(&busy);
    if round.many != 0 && now_ms.saturating_sub(round.said_ms) >= WORLD_SAID_MS {
        let kinds: std::collections::BTreeSet<u32> = busy.iter().map(|one| one.kind).collect();
        tracing::info!(
            "online, what people do where they stand: {} of {}, of {} kinds; gone through in {} ms, {} us an update at most",
            busy.len(), round.many, kinds.len(), now_ms.saturating_sub(round.began_ms), round.took_us,
        );
        (round.said_ms, round.took_us) = (now_ms, 0);
    }
}

// ---- A guest's side ----

/// `LEONIDA_ONLINE_BUSY_HOW`, to compare: 0, at the place that was said, and seen to begin if theirs just did; 1, always
/// there at once; 2, at the point of the map that is nearest to it.
fn how_they_are_told() -> u8 {
    static HOW: OnceLock<u8> = OnceLock::new();
    *HOW.get_or_init(|| std::env::var("LEONIDA_ONLINE_BUSY_HOW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// One of the host's here who was given something to do.
#[derive(Clone, Copy, Debug)]
struct Occupied {
    number: u32,
    net_id: u32,
    is: Busy,
    since_ms: u64,
    /// They were seen at it.
    began: bool,
}

#[derive(Debug, Default)]
struct Occupations {
    all: std::collections::BTreeMap<u64, Occupied>,
    /// What the title did not begin: whose, which kind, and when it was asked.
    not_again: Vec<(u32, u32, u64)>,
    /// Who was here at the look before, by address, with their number, and since when.
    here: std::collections::BTreeMap<u64, (u32, u64)>,
    turn: u32,
    said_ms: u64,
    given: usize,
    did_not: usize,
    ended: usize,
    took_us: u128,
}

static OCCUPATIONS: Mutex<Option<Occupations>> = Mutex::new(None);

/// Whether one of the host's people here is at something, and is not to be moved.
fn is_busy_here(ped: u64) -> bool {
    OCCUPATIONS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|all| all.all.contains_key(&ped))
}

/// The session is over: whoever is at something is taken away with the rest.
pub(crate) fn leonida_forget_occupations() {
    *OCCUPATIONS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Has the title give somebody that to do: from its beginning if `just_now`, or as if they had been at it.
fn give_to_do(base: u64, rvas: &RvaTable, calls: &ScenarioCalls, ped: u64, is: &Busy, just_now: bool) -> bool {
    let Some(who) = get_entity_script_handle(base, rvas, ped) else { return false };
    // (The title's own call follows this part without a look.)
    let tasks = rvas.leonida_rva("ped_tasks_of");
    if tasks != 0 {
        // SAFETY: the title's own look-up by a number, which reads its tables.
        let of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + tasks) as usize) };
        if of(entity_number(rvas, ped)) <= 0x10000 {
            return false;
        }
    }
    let place = trainer::Vec4A([is.at[0], is.at[1], is.at[2], 0.0]);
    match how_they_are_told() {
        2 if rvas.fn_task_use_nearest_scenario_to_pos != 0 => {
            // SAFETY: the title's own call, as `issue_task_use_nearest_scenario` makes it.
            let nearest: extern "system" fn(*const trainer::ScriptHandle, *const trainer::Vec4A, f32, i32, u8, u8, u8, u8) =
                unsafe { std::mem::transmute((base + rvas.fn_task_use_nearest_scenario_to_pos) as usize) };
            nearest(&who, &place, 1.0, -1, 1, 0, 0, 0);
        }
        how => {
            let seen = just_now && how == 0;
            (calls.start)(&who, is.kind, &place, is.turned, -1, u8::from(seen), u8::from(!seen), 0, -1.0, 0);
        }
    }
    true
}

impl Occupations {
    /// The host does not say any more what its people do: whoever is at something here gets up, and goes where the host has
    /// them as before. Whether that was all.
    fn all_end(&mut self, base: u64, rvas: &RvaTable) -> bool {
        self.all.retain(|ped, one| still_stands(base, rvas, *ped, one.number));
        let Some(calls) = ScenarioCalls::of(base, rvas) else { return true };
        let all: Vec<u64> = self.all.keys().copied().collect();
        all.into_iter().for_each(|ped| self.ends(base, rvas, &calls, ped, false));
        self.all.is_empty()
    }

    /// The one here stops, by itself or at once. (Not while the title is at them: it is then asked for at the next look.)
    fn ends(&mut self, base: u64, rvas: &RvaTable, calls: &ScenarioCalls, ped: u64, at_once: bool) {
        let Some(one) = self.all.get(&ped).filter(|one| person_is_all_there(base, rvas, ped, one.number)) else { return };
        if calls.at_it(one.number).is_some() {
            (if at_once { calls.end_now } else { calls.end })(ped);
        }
        self.all.remove(&ped);
        self.ended += 1;
    }

    fn step(&mut self, base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3], now_ms: u64) {
        let Some(calls) = ScenarioCalls::of(base, rvas) else { return };
        self.all.retain(|ped, one| still_stands(base, rvas, *ped, one.number) && !read_ped_ragdoll_active(base, rvas, *ped));
        self.not_again.retain(|one| now_ms.saturating_sub(one.2) < NOT_AGAIN_MS);
        let mut waits: Vec<(f32, u64, Busy, bool)> = Vec::new();
        let before = std::mem::take(&mut self.here);
        for slot in slots.iter().filter(|s| !s.is_veh && !s.is_mission && s.ent_ptr > 0x10000) {
            let ped = slot.ent_ptr;
            let number = entity_number(rvas, ped);
            let here_ms = before.get(&ped).filter(|was| was.0 == number).map(|was| was.1);
            self.here.insert(ped, (number, here_ms.unwrap_or(now_ms)));
            let goes = slot.last_vel[0].hypot(slot.last_vel[1]).max(slot.last_disp_speed) > STANDS_THERE_MPS;
            let says = crate::coop::leonida_what_they_do(slot.net_id).filter(|_| !slot.last_dead);
            // (Who began before they were here, or before this guest was, sits there already.)
            let began = says.and_then(|says| says.1).filter(|ago_ms| *ago_ms < BEGAN_JUST_NOW_MS);
            let just_now = began.is_some_and(|ago_ms| here_ms.is_some_and(|here_ms| now_ms.saturating_sub(here_ms) >= ago_ms));
            let is = says.map(|says| says.0).filter(|is| !goes && near(is.at, slot.target_pos, BUSY_WITH_M));
            match (self.all.get(&ped).copied(), is) {
                (Some(one), Some(is)) if one.net_id == slot.net_id && one.is.kind == is.kind && near(one.is.at, is.at, 1.0) => {
                    let at_it = calls.at_it(one.number).is_some();
                    if at_it && !one.began {
                        self.all.insert(ped, Occupied { began: true, ..one });
                    } else if !at_it && now_ms.saturating_sub(one.since_ms) >= BEGINS_WITHIN_MS {
                        // (It did not begin, or something of this game ended it.)
                        self.all.remove(&ped);
                        self.not_again.push((slot.net_id, is.kind, now_ms));
                        self.did_not += usize::from(!one.began);
                    }
                }
                (Some(_), _) => self.ends(base, rvas, &calls, ped, goes || slot.last_dead),
                (None, Some(is)) if !self.not_again.iter().any(|one| (one.0, one.1) == (slot.net_id, is.kind)) => {
                    let away = on_the_map(slot.target_pos, player);
                    if away <= BUSY_FROM_M {
                        // (Not one who is still out of sight, or was made for it.)
                        let is_there = trainer::read_entity_basis_and_pos(ped, rvas).is_some_and(|b| near(b.3, is.at, BUSY_WITH_M));
                        waits.push((away, ped, is, is_there && just_now));
                    }
                }
                _ => {}
            }
        }
        waits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let may = |ped: u64| {
            person_is_all_there(base, rvas, ped, entity_number(rvas, ped))
                && made_here(rvas, ped)
                // (Who sits in a vehicle, or is in a player's arms, is where that is.)
                && read_ped_vehicle_ptr(base, rvas, ped).is_none()
                && !is_held(ped)
                && !is_ped_dead_safe(base, rvas, ped)
                && !read_ped_ragdoll_active(base, rvas, ped)
                && !makes_a_move(ped, now_ms)
        };
        for (_, ped, is, just_now) in waits.into_iter().filter(|one| may(one.1)).take(BUSY_AT_ONCE) {
            if give_to_do(base, rvas, &calls, ped, &is, just_now) {
                let number = entity_number(rvas, ped);
                self.all.insert(ped, Occupied { number, net_id: is.net_id, is, since_ms: now_ms, began: false });
                self.given += 1;
            }
        }
    }

    /// A line every ten seconds.
    fn say(&mut self, now_ms: u64) {
        if self.given + self.ended + self.all.len() == 0 || now_ms.saturating_sub(self.said_ms) < WORLD_SAID_MS {
            return;
        }
        tracing::info!(
            "online, the host's people at what they do there: {} are, of {} who were given it; since the last line {} were, {} \
             did not begin and {} ended; {} us an update at most",
            self.all.values().filter(|one| one.began).count(), self.all.len(), self.given, self.did_not, self.ended, self.took_us,
        );
        (self.said_ms, self.given, self.did_not, self.ended, self.took_us) = (now_ms, 0, 0, 0, 0);
    }
}

/// At each update of a guest's: the host's people here do what they do there.
fn occupy_the_hosts_people(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], player: [f32; 3]) {
    let (now_ms, began) = (hook_monotonic_ms(), Instant::now());
    // (While the title loads nobody is given anything to do, nor taken from it.)
    if COOP_TRANSITION_SETTLE_TICKS.load(Ordering::Relaxed) == 45 {
        return;
    }
    let tells = crate::coop::leonida_named_by_the_host() && crate::coop::leonida_busy_is_told();
    let mut all = OCCUPATIONS.lock().unwrap_or_else(|e| e.into_inner());
    if !tells {
        // (In a mission that is shared the host names nobody. Who sat stayed there for all of it: nobody is moved who is at
        // something.)
        if all.as_mut().is_some_and(|all| all.all_end(base, rvas)) {
            *all = None;
        }
        return;
    }
    let all = all.get_or_insert_default();
    all.turn = all.turn.wrapping_add(1);
    if all.turn % BUSY_TURN == 1 {
        all.step(base, rvas, slots, player, now_ms);
        all.took_us = all.took_us.max(began.elapsed().as_micros());
        all.say(now_ms);
    }
}

#[cfg(test)]
mod leonida_busy_tests {
    use super::fake_title::{self, BASE, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    const BENCH: u32 = 0xBE7C;
    /// A kind this title takes and does nothing with.
    const NOTHING_OF_IT: u32 = 0x0BAD;

    /// Who is at what, by their number: the kind, where and turned which way; the title's part of each; and what was asked
    /// of the title, `true` for a beginning.
    type Doing = std::collections::BTreeMap<u32, (u32, [f32; 3], f32)>;
    static DOES: Mutex<Doing> = Mutex::new(Doing::new());
    static ASKED_OF_IT: Mutex<Vec<(u32, bool)>> = Mutex::new(Vec::new());
    /// Whether the last one was seen to begin.
    static SEEN_TO: AtomicBool = AtomicBool::new(false);

    extern "system" fn part(number: u32) -> u64 {
        let does = DOES.lock().unwrap().contains_key(&number);
        let part = Box::leak(Box::new([0u64; 16]));
        part[2] = u64::from(does);
        part[8] = u64::from(number);
        part.as_ptr() as u64
    }
    extern "system" fn kind(ped: u64) -> u32 {
        DOES.lock().unwrap().get(&fake_title::number(ped)).map_or(NO_KIND, |is| is.0)
    }
    extern "system" fn point(part: u64, _: u8) -> u64 {
        part
    }
    extern "system" fn place(to: *mut trainer::Vec4A, point: u64, _: u8) {
        let [x, y, z] = DOES.lock().unwrap()[&trainer::safe_read::<u32>(point as usize + 0x40).unwrap()].1;
        // SAFETY: where the title is told to put it.
        unsafe { *to = trainer::Vec4A([x, y, z, 0.0]) };
    }
    extern "system" fn turned(point: u64, _: u8) -> f32 {
        DOES.lock().unwrap()[&trainer::safe_read::<u32>(point as usize + 0x40).unwrap()].2
    }
    #[allow(clippy::too_many_arguments)]
    extern "system" fn start(
        who: *const trainer::ScriptHandle, kind: u32, at: *const trainer::Vec4A, turned: f32, lasts: i32, seen: u8, put: u8, when: u32, more: f32, last: u8,
    ) {
        assert_eq!((lasts, seen + put, when, more, last), (-1, 1, 0, -1.0, 0));
        SEEN_TO.store(seen == 1, Ordering::SeqCst);
        // SAFETY: what the title is given.
        let (ped, at) = unsafe { ((*who).0[0], (*at).0) };
        assert!(fake_title::has_all_parts(ped), "the title follows them without looking");
        ASKED_OF_IT.lock().unwrap().push((fake_title::number(ped), true));
        if kind != NOTHING_OF_IT {
            DOES.lock().unwrap().insert(fake_title::number(ped), (kind, [at[0], at[1], at[2]], turned));
        }
    }
    extern "system" fn end(ped: u64) {
        DOES.lock().unwrap().remove(&fake_title::number(ped));
        ASKED_OF_IT.lock().unwrap().push((fake_title::number(ped), false));
    }

    fn street() -> Title {
        let mut t = title();
        for (key, call) in [
            (&SCENARIO_PART, part as *const ()),
            (&SCENARIO_KIND, kind as *const ()),
            (&SCENARIO_POINT, point as *const ()),
            (&SCENARIO_PLACE, place as *const ()),
            (&SCENARIO_TURNED, turned as *const ()),
            (&SCENARIO_START, start as *const ()),
            (&SCENARIO_END, end as *const ()),
            (&SCENARIO_END_NOW, end as *const ()),
        ] {
            t.table.leonida_set_rva(key.name, call as u64 - BASE);
        }
        (DOES.lock().unwrap().clear(), ASKED_OF_IT.lock().unwrap().clear());
        SEEN_TO.store(true, Ordering::SeqCst);
        (COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst), *HELD_BY_ME.lock().unwrap() = None);
        leonida_forget_occupations();
        crate::coop::leonida_forget_busy_for_tests();
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        crate::coop::leonida_named_for_tests(&[], &[]);
        t
    }

    fn over() {
        leonida_forget_occupations();
        crate::coop::leonida_forget_busy_for_tests();
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        crate::coop::leonida_forget_named_for_tests();
    }

    fn at(away: f32) -> [f32; 3] {
        [HERE[0] + away, HERE[1], HERE[2]]
    }

    fn somebody(t: &Title, net_id: u32, away: f32) -> CoopWorldSyncSlot {
        let mut slot = leonida_streets_tests::slot(net_id, at(away));
        (slot.is_veh, slot.last_vel, slot.last_disp_speed) = (false, [0.0; 3], 0.0);
        slot.ent_ptr = t.make(Kind::Ped, at(away));
        fake_title::set_model(slot.ent_ptr, 14);
        note_made(&t.table, slot.ent_ptr);
        slot
    }

    fn says(net_id: u32, kind: u32, away: f32) {
        crate::coop::leonida_busy_for_tests(Busy { net_id, kind, at: at(away), turned: 1.25 }, false);
    }

    /// Four updates: the slots are gone through once.
    fn look(t: &Title, slots: &[CoopWorldSyncSlot]) {
        (0..BUSY_TURN).for_each(|_| occupy_the_hosts_people(BASE, &t.table, slots, HERE));
    }

    /// As the host's title has it: who sits on a bench, at the bench's own place, is said to; who walks, or is still being
    /// made, is not.
    #[test]
    fn who_sits_at_the_hosts_is_said_to() {
        let t = street();
        let [sits, walks, made] = [10.0, 20.0, 30.0].map(|m| {
            let ped = t.make(Kind::Ped, at(m));
            fake_title::set_model(ped, 14);
            ped
        });
        for one in [sits, made] {
            DOES.lock().unwrap().insert(fake_title::number(one), (BENCH, [fake_title::place(one)[0], HERE[1] + 0.4, HERE[2]], 1.25));
        }
        fake_title::take_parts(made);
        let of = |ped| what_they_do(BASE, &t.table, ped, fake_title::number(ped));
        let is = of(sits).unwrap();
        assert_eq!((is.kind, is.at, is.turned), (BENCH, [110.0, 100.4, 20.0], 1.25));
        assert!(of(walks).is_none() && of(made).is_none());
        // Their point is where they go, not where they are: they do it at their own place.
        DOES.lock().unwrap().insert(fake_title::number(walks), (BENCH, [0.0; 3], 0.0));
        assert_eq!(of(walks).unwrap().at, at(20.0));
        over();
    }

    /// A whole street of the host's is gone through in some updates, each of them within its time, and all who are at
    /// something are said at once at the end.
    #[test]
    fn the_host_goes_through_its_people_a_few_at_a_time() {
        let t = street();
        let mut round = BusyRound::default();
        for i in 0..120 {
            let ped = t.make(Kind::Ped, at(i as f32));
            fake_title::set_model(ped, 14);
            round.left.push((ped, fake_title::number(ped)));
            if i % 3 == 0 {
                DOES.lock().unwrap().insert(fake_title::number(ped), (BENCH, at(i as f32), 0.0));
            }
        }
        let updates = (1..=121).find_map(|n| {
            let left = round.left.len();
            // (As if each took more than there is: however fast this PC is, an update has time for one.)
            round.takes.one_us = 1e6;
            let found = round.goes_on(BASE, &t.table, 5_000);
            assert!(round.left.len() < left, "each update gets on with it");
            found.map(|found| (n, found.len()))
        });
        assert_eq!(updates, Some((120, 40)));
        over();
    }

    /// The one here is given the same, is left to it, and gets up when theirs does.
    #[test]
    fn they_sit_here_too_and_get_up_when_theirs_does() {
        let t = street();
        t.player(HERE);
        let mut slots = [somebody(&t, 1, 10.0), somebody(&t, 2, 12.0), somebody(&t, 3, 90.0), somebody(&t, 4, 14.0)];
        says(1, BENCH, 10.0);
        says(3, BENCH, 90.0);
        says(4, BENCH, 14.0);
        fake_title::take_seating_part(slots[3].ent_ptr);
        let sits = fake_title::number(slots[0].ent_ptr);
        (0..5).for_each(|_| look(&t, &slots));
        assert_eq!(*ASKED_OF_IT.lock().unwrap(), [(sits, true)], "once; not who is far off, nor who is still being made");
        let ped = slots[0].ent_ptr;
        assert!(is_busy_here(ped) && !is_busy_here(slots[1].ent_ptr));
        assert_eq!(DOES.lock().unwrap()[&sits], (BENCH, at(10.0), 1.25));
        assert!(!SEEN_TO.load(Ordering::SeqCst), "they sat there before");
        // Theirs walks off, before the host's word of it.
        slots[0].last_vel = [1.2, 0.0, 0.0];
        look(&t, &slots);
        assert!(!is_busy_here(ped) && DOES.lock().unwrap().is_empty());
        // And sits again somewhere else, before the player's eyes, and then does something else there.
        (slots[0].last_vel, slots[0].target_pos) = ([0.0; 3], at(20.0));
        fake_title::set_place(ped, at(19.0));
        crate::coop::leonida_busy_for_tests(Busy { net_id: 1, kind: BENCH, at: at(20.0), turned: 1.25 }, true);
        look(&t, &slots);
        assert!(is_busy_here(ped) && SEEN_TO.load(Ordering::SeqCst));
        says(1, BENCH + 1, 20.0);
        (0..2).for_each(|_| look(&t, &slots));
        assert_eq!(DOES.lock().unwrap()[&sits].0, BENCH + 1);
        says(1, 0, 20.0);
        look(&t, &slots);
        assert!(!is_busy_here(ped) && DOES.lock().unwrap().is_empty());
        over();
    }

    /// Somebody made here only now, for one who was heard to sit down a moment ago, sits there at once.
    #[test]
    fn who_is_only_just_made_here_does_not_sit_down_before_the_player() {
        let t = street();
        t.player(HERE);
        let slots = [somebody(&t, 1, 10.0)];
        crate::coop::leonida_busy_for_tests(Busy { net_id: 1, kind: BENCH, at: at(10.0), turned: 1.25 }, true);
        look(&t, &slots);
        assert!(is_busy_here(slots[0].ent_ptr) && !SEEN_TO.load(Ordering::SeqCst));
        over();
    }

    /// Who sits in a vehicle or is in a player's arms has nothing to do on a bench, nor has anybody while the title loads.
    /// And whom the title is at just then gets up once it is done with them.
    #[test]
    fn nobody_sits_down_out_of_a_car_or_out_of_somebodys_arms() {
        let mut t = street();
        t.seats_people(0);
        t.player(HERE);
        let slots = [somebody(&t, 1, 10.0), somebody(&t, 2, 12.0), somebody(&t, 3, 14.0)];
        [(1, 10.0), (2, 12.0), (3, 14.0)].into_iter().for_each(|(id, away)| says(id, BENCH, away));
        let car = t.make(Kind::Vehicle, at(10.0));
        t.seats(car, 4);
        t.sit(slots[0].ent_ptr, car, 0);
        *HELD_BY_ME.lock().unwrap() = Some((slots[1].ent_ptr, fake_title::number(slots[1].ent_ptr)));
        COOP_TRANSITION_SETTLE_TICKS.store(45, Ordering::SeqCst);
        (0..3).for_each(|_| look(&t, &slots));
        assert!(ASKED_OF_IT.lock().unwrap().is_empty(), "the title loads");
        COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst);
        (0..3).for_each(|_| look(&t, &slots));
        assert_eq!(slots.each_ref().map(|s| is_busy_here(s.ent_ptr)), [false, false, true]);
        *HELD_BY_ME.lock().unwrap() = None;
        look(&t, &slots);
        let sits = slots[1].ent_ptr;
        assert!(is_busy_here(sits));
        // Theirs gets up while the title is at the one here.
        says(2, 0, 12.0);
        fake_title::take_seating_part(sits);
        look(&t, &slots);
        assert!(DOES.lock().unwrap().contains_key(&fake_title::number(sits)));
        fake_title::give_seating_part(sits);
        look(&t, &slots);
        assert!(!DOES.lock().unwrap().contains_key(&fake_title::number(sits)) && !is_busy_here(sits));
        over();
    }

    /// The host's list stops, as in a mission that is shared: who sat here gets up, and is walked about as before.
    #[test]
    fn when_the_hosts_list_stops_they_get_up() {
        let t = street();
        t.player(HERE);
        let slots = [somebody(&t, 1, 10.0), somebody(&t, 2, 12.0)];
        [(1, 10.0), (2, 12.0)].into_iter().for_each(|(id, away)| says(id, BENCH, away));
        look(&t, &slots);
        assert!(slots.iter().all(|s| is_busy_here(s.ent_ptr)));
        crate::coop::leonida_the_hosts_streets_for_tests(false);
        COOP_TRANSITION_SETTLE_TICKS.store(45, Ordering::SeqCst);
        look(&t, &slots);
        assert_eq!(DOES.lock().unwrap().len(), 2, "not while the title loads the mission");
        COOP_TRANSITION_SETTLE_TICKS.store(0, Ordering::SeqCst);
        look(&t, &slots);
        assert!(slots.iter().all(|s| !is_busy_here(s.ent_ptr)) && DOES.lock().unwrap().is_empty());
        // It is back, and they sit again.
        crate::coop::leonida_the_hosts_streets_for_tests(true);
        look(&t, &slots);
        assert!(slots.iter().all(|s| is_busy_here(s.ent_ptr)));
        over();
    }

    /// A kind this title does nothing with, or that it ends by itself: they stand there and go on as before, and are not
    /// asked again at every look.
    #[test]
    fn what_does_not_begin_is_given_up() {
        let t = street();
        t.player(HERE);
        let slots = [somebody(&t, 1, 10.0)];
        says(1, NOTHING_OF_IT, 10.0);
        look(&t, &slots);
        assert!(is_busy_here(slots[0].ent_ptr));
        OCCUPATIONS.lock().unwrap().as_mut().unwrap().all.values_mut().for_each(|one| one.since_ms = 0);
        // (The clock begins with the program: a test that comes first waits for it.)
        while hook_monotonic_ms() < BEGINS_WITHIN_MS {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        (0..5).for_each(|_| look(&t, &slots));
        assert!(!is_busy_here(slots[0].ent_ptr) && ASKED_OF_IT.lock().unwrap().len() == 1);
        assert_eq!(OCCUPATIONS.lock().unwrap().as_ref().unwrap().did_not, 1, "and that is said");
        over();
    }

    /// `LEONIDA_ONLINE_BUSY=0`: whatever was heard, nobody is given anything to do.
    #[test]
    fn turned_off_they_stand_there_as_before() {
        let t = street();
        t.player(HERE);
        let slots = [somebody(&t, 1, 10.0)];
        says(1, BENCH, 10.0);
        SAY_NO.with_borrow_mut(|all| all.push("LEONIDA_ONLINE_BUSY"));
        (0..5).for_each(|_| look(&t, &slots));
        assert!(!is_busy_here(slots[0].ent_ptr) && ASKED_OF_IT.lock().unwrap().is_empty());
        SAY_NO.take();
        look(&t, &slots);
        assert!(is_busy_here(slots[0].ent_ptr), "it was that alone");
        over();
    }

    /// Not a test: how long the host's look at a full street takes, and a guest's.
    #[test]
    #[ignore = "a measure"]
    fn how_long_a_street_that_sits_takes() {
        let t = street();
        t.player(HERE);
        let slots: Vec<_> = (1..=300).map(|id| somebody(&t, id, id as f32)).collect();
        for slot in &slots {
            says(slot.net_id, BENCH, slot.net_id as f32);
            DOES.lock().unwrap().insert(fake_title::number(slot.ent_ptr), (BENCH, slot.target_pos, 0.0));
        }
        let began = Instant::now();
        let busy = slots.iter().filter_map(|s| what_they_do(BASE, &t.table, s.ent_ptr, fake_title::number(s.ent_ptr))).count();
        println!("host: {busy} looked at in {} us", began.elapsed().as_micros());
        let began = Instant::now();
        (0..200).for_each(|_| look(&t, &slots));
        println!("guest: {} us a look, one in {BUSY_TURN} updates", began.elapsed().as_micros() / 200);
        over();
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_its_scenarios_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let keys =
            [&SCENARIO_PART, &SCENARIO_KIND, &SCENARIO_POINT, &SCENARIO_PLACE, &SCENARIO_TURNED, &SCENARIO_START, &SCENARIO_END, &SCENARIO_END_NOW];
        for key in keys {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
    }
}
