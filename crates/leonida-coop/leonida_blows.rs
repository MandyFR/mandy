// Blows, and who goes down by them: included into `hook.rs`. Written for Leonida.
//
// A friend who hit somebody of the streets made one move at the other's, for the ten of a fight: a player's place says that
// they are in one, not each blow. Of who was struck only the health was told, twice a second: they walked on with less of
// it, whether a fist or a car had thrown them over. And what a guest did to one was taken from the true one's health, by
// the host's own player, whom the street then ran from.
//
// The title has a number for each move, of who strikes and of who is struck, in the task that plays it
// ([`blow_of`]), and a call that has somebody make a given one ([`make_the_blow`]). So:
// - each move of a player's fight, and of the host's people around the players, is told and made again by who stands for
//   them ([`tell_blows`], [`make_blows`]);
// - a body that goes loose at the host's goes loose at the guest's in the same instant, is taken along where the true one
//   goes, and gets up by the title's own way when that one does ([`BodyTold`], [`Fallen`]);
// - whom a guest knocks down, by hand or with a car, goes down at the host's ([`tell_deeds`]);
// - a friend's blow made here at the host's true one hurts them by itself, and they fall and run by the title's own ways:
//   what the friend says that it took from them counts, once ([`Struck`]).

use crate::coop::{Blow, Down, SAID_AGAIN_AFTER_MS, SAID_SOON_UNTIL_MS, SAID_WITH_EACH_MS, Who as Fighter};

const MELEE_MOVE: PrologueKey<34> = PrologueKey::new("ped_melee_action", 0x1a2c_cc40_a89f_dbd8);
/// In the part of a character with its tasks, those that move the whole of it; the tasks of a fight and of one of its
/// moves; in the latter the move, and in that its key; in the former whom it is against, by the title's number.
const TASKS_OF_THE_BODY: u64 = 0x650;
const FIGHT_TASK: u32 = 0x89;
const MOVE_TASK: u32 = 0x8B;
const MOVE_OF: u64 = 0x128;
const KEY_OF_MOVE: u64 = 0x10;
const AGAINST: u64 = 0x1A0;

/// The moves of the host's people are looked at within this of a player, and their bodies within that.
const FIGHTS_WITHIN_M: f32 = 9.0;
const FALLS_WITHIN_M: f32 = 60.0;
/// A move is not begun later than this after it was told: the next is on its way.
const BLOW_WAITS_MS: u64 = 450;
/// Nobody walks on who made a move this lately, and after so long their fight is over.
const MOVES_FOR_MS: u64 = 700;
const FIGHTS_FOR_MS: u64 = 1_600;
/// What a blow made here takes from somebody is settled within this.
const SETTLED_MS: u64 = 1_500;
/// Said again this often while a body is loose.
const LOOSE_AGAIN_MS: u64 = 250;
/// Without a word for this long somebody is taken to be up again.
const LOOSE_WORD_MS: u64 = 1_300;
/// A body is let loose for four to six seconds at a time (`apply_remote_ped_ragdoll`).
const LOOSE_AGAIN_AFTER_MS: u64 = 3_500;
/// One that lies this far from the true one is taken along, by so much of the way in a second; farther than that, put there.
const LIES_APART_M: f32 = 0.45;
const LIES_AFTER: f32 = 7.0;
/// A guest's word that they knocked somebody down is taken from no farther than this.
const DEED_REACH_M: f32 = 30.0;

type TasksOf = extern "system" fn(u32) -> u64;
type FindTask = extern "system" fn(u64, u32) -> u64;
type MakeMove = extern "system" fn(u64, u32) -> u8;

/// The title's look-ups of what a character does, and the call that has it make a move, their first bytes compared.
#[derive(Clone, Copy)]
struct FightCalls {
    tasks_of: TasksOf,
    find: FindTask,
    make: MakeMove,
}

fn fight_calls(base: u64, rvas: &RvaTable) -> Option<FightCalls> {
    let find = || {
        let at = |key: &PrologueKey<34>| {
            let at = (base + Some(rvas.leonida_rva(key.name)).filter(|rva| *rva != 0)?) as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            if !known {
                tracing::warn!("online: {}: other code there; blows are not told one by one", key.name);
            }
            known.then_some(at)
        };
        let (tasks_of, find, make) = (at(&TASKS_OF)?, at(&FIND_TASK)?, at(&MELEE_MOVE)?);
        // SAFETY: the title's own functions, their first bytes just compared; or functions of the tests.
        Some(unsafe {
            FightCalls {
                tasks_of: std::mem::transmute::<usize, TasksOf>(tasks_of),
                find: std::mem::transmute::<usize, FindTask>(find),
                make: std::mem::transmute::<usize, MakeMove>(make),
            }
        })
    };
    #[cfg(not(test))]
    {
        static FOUND: std::sync::OnceLock<Option<FightCalls>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(find)
    }
    #[cfg(test)]
    find()
}

/// The task of that kind a character is at, if it is.
fn task_at(base: u64, rvas: &RvaTable, ped: u64, which: u32) -> Option<u64> {
    let calls = fight_calls(base, rvas)?;
    let number = Some(entity_number(rvas, ped)).filter(|n| *n != 0)?;
    // (The title looks at neither of the two before it goes on.)
    let part = Some((calls.tasks_of)(number)).filter(|part| *part > 0x10000)?;
    let tasks = trainer::safe_read::<u64>((part + TASKS_OF_THE_BODY) as usize).filter(|tasks| *tasks > 0x10000)?;
    Some((calls.find)(tasks, which)).filter(|task| *task > 0x10000)
}

/// The move of a fight a character makes now, whether it strikes or is struck, by the title's key.
fn blow_of(base: u64, rvas: &RvaTable, ped: u64) -> Option<u32> {
    let task = task_at(base, rvas, ped, MOVE_TASK)?;
    let of = trainer::safe_read::<u64>((task + MOVE_OF) as usize).filter(|of| *of > 0x10000)?;
    trainer::safe_read::<u32>((of + KEY_OF_MOVE) as usize).filter(|key| *key != 0)
}

/// Whom a character's fight is against, by the title's number.
fn fights_against(base: u64, rvas: &RvaTable, ped: u64) -> Option<u32> {
    let task = task_at(base, rvas, ped, FIGHT_TASK)?;
    trainer::safe_read::<u32>((task + AGAINST) as usize).filter(|number| *number != 0)
}

/// Has a character that is in a fight make this move; whether it does. The move comes from another PC: it is the title's
/// own key, for which there is no most and no least, and the title looks for it among those it has and does nothing with one
/// that is not there. 0 is none.
fn make_the_blow(base: u64, rvas: &RvaTable, ped: u64, blow: u32) -> bool {
    let Some(calls) = fight_calls(base, rvas).filter(|_| blow != 0 && has_a_body(rvas, ped)) else { return false };
    task_at(base, rvas, ped, FIGHT_TASK).is_some() && (calls.make)(ped, blow) != 0
}

// ---- Who there is ----

/// Somebody here, and whom they stand for.
#[derive(Clone, Copy, Debug)]
struct OneHere {
    is: Fighter,
    ped: u64,
    number: u32,
    at: [f32; 3],
}

/// The players here, this one first (player 0), and the host's people around them, true ones or those that stand for them.
struct Here {
    players: Vec<OneHere>,
    people: Vec<OneHere>,
}

impl Here {
    fn by_number(&self, number: u32) -> Option<Fighter> {
        self.players.iter().chain(&self.people).find(|o| o.number == number).map(|o| o.is)
    }

    fn find(&self, who: Fighter) -> Option<OneHere> {
        self.players.iter().chain(&self.people).find(|o| o.is == who).copied()
    }
}

/// `others`: the players' numbers and characters. `slots`: at a guest's, what stands for the host's people.
fn who_is_here(base: u64, rvas: &RvaTable, me: u64, others: &[(u32, u64)], slots: Option<&[CoopWorldSyncSlot]>) -> Here {
    let one = |is: Fighter, ped: u64| {
        let number = Some(entity_number(rvas, ped)).filter(|n| *n != 0)?;
        let there = trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped);
        let at = trainer::read_entity_basis_and_pos(ped, rvas).filter(|_| there)?.3;
        Some(OneHere { is, ped, number, at })
    };
    let mut players: Vec<OneHere> = one(Fighter::Player(0), me).into_iter().collect();
    players.extend(others.iter().filter_map(|&(peer, ped)| one(Fighter::Player(peer), ped)));
    let around = |o: &OneHere| players.iter().any(|p| near(p.at, o.at, FALLS_WITHIN_M));
    let people = match slots {
        Some(slots) => {
            let of = slots.iter().filter(|s| !s.is_veh && s.ent_ptr > 0x10000 && !s.is_mission);
            of.filter_map(|s| one(Fighter::Street(s.net_id), s.ent_ptr)).filter(around).collect()
        }
        // (Those the host tells of: looked for now and then, and read anew here.)
        None => {
            let of = people_of_the_street().into_iter().filter(|t| players.iter().any(|p| near(p.at, t.2, FALLS_WITHIN_M + 5.0)));
            let there = of.filter_map(|(ped, number, _)| one(Fighter::Street(number), ped).filter(|o| o.number == number));
            there.filter(around).collect()
        }
    };
    Here { players, people }
}

// ---- Telling ----

/// The move each was at when they were looked at last.
static LAST_MOVES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

/// Tells the moves that began since the last update: this player's, and as a host those of its people near the players.
fn tell_blows(base: u64, rvas: &RvaTable, here: &Here, host: bool) {
    let mut moves = LAST_MOVES.lock().unwrap_or_else(|e| e.into_inner());
    let mut now: Vec<(u32, u32)> = Vec::new();
    let near_a_player = |o: &&OneHere| here.players.iter().any(|p| near(p.at, o.at, FIGHTS_WITHIN_M));
    let own = here.players.iter().take_while(|p| p.is == Fighter::Player(0));
    let theirs = here.people.iter().filter(|_| host).filter(near_a_player);
    for one in own.chain(theirs) {
        let Some(blow) = blow_of(base, rvas, one.ped) else { continue };
        now.push((one.number, blow));
        if !moves.contains(&(one.number, blow)) {
            let whom = fights_against(base, rvas, one.ped).and_then(|number| here.by_number(number));
            crate::coop::leonida_tell_blow(one.is, whom, blow);
        }
    }
    *moves = now;
}

/// What was told last of how somebody's body is.
#[derive(Clone, Copy, Debug, Default)]
struct BodyTold {
    loose: bool,
    dead: bool,
    ms: u64,
}

impl BodyTold {
    /// For how long it is to be said from now on that they are as they `are`: loose, and dead.
    fn says(&mut self, (loose, dead): (bool, bool), now_ms: u64) -> Option<u64> {
        let changed = (loose, dead) != (self.loose, self.dead);
        let again = loose && !dead && now_ms.saturating_sub(self.ms) >= LOOSE_AGAIN_MS;
        if !changed && !again {
            return None;
        }
        let lasts = loose && !dead;
        // (While it is loose it is said again anyway: with each update at first, and then once each time.)
        let first_ms = if changed && lasts { SAID_WITH_EACH_MS - LOOSE_AGAIN_MS } else { 0 };
        *self = Self { loose, dead, ms: now_ms + first_ms };
        Some(match (lasts, changed) {
            (true, true) => SAID_WITH_EACH_MS,
            (true, false) => 0,
            (false, _) => SAID_SOON_UNTIL_MS,
        })
    }
}

static BODIES: Mutex<std::collections::BTreeMap<u32, BodyTold>> = Mutex::new(std::collections::BTreeMap::new());

/// As a host: whose body went loose, who is up again, who is dead.
fn tell_who_goes_down(base: u64, rvas: &RvaTable, here: &Here, now_ms: u64) {
    let mut bodies = BODIES.lock().unwrap_or_else(|e| e.into_inner());
    bodies.retain(|number, _| here.people.iter().any(|o| o.number == *number));
    for one in &here.people {
        let is = (body_tumbles(base, rvas, one.number), is_ped_dead_safe(base, rvas, one.ped));
        let told = bodies.entry(one.number).or_insert(BodyTold { dead: is.1, ..BodyTold::default() });
        if let Some(for_ms) = told.says(is, now_ms) {
            let vel = read_entity_velocity_direct(base, rvas, one.ped).unwrap_or([0.0; 3]);
            crate::coop::leonida_tell_down(Down { net_id: one.number, loose: is.0, dead: is.1, vel }, for_ms);
        }
    }
}

/// Those whose body was loose here at the last update.
static WERE_LOOSE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// As a guest: whom this player knocked down, by a blow, a round, or `drives`, how fast their vehicle goes.
fn tell_deeds(base: u64, rvas: &RvaTable, here: &Here, drives: Option<[f32; 3]>, now_ms: u64) {
    let mut were = WERE_LOOSE.lock().unwrap_or_else(|e| e.into_inner());
    let loose: Vec<&OneHere> = here.people.iter().filter(|o| body_tumbles(base, rvas, o.number)).collect();
    for one in loose.iter().filter(|o| !were.contains(&o.number)) {
        let by_the_host = who_lies().iter().any(|f| f.number == one.number);
        let deed = deeds().did(one.at, 1.2, now_ms);
        if let (false, Some(deed), Fighter::Street(net_id)) = (by_the_host, deed, one.is) {
            // (What they lose when they come down comes of it, though they lost nothing yet.)
            note_hurt_by_them(one.number, now_ms);
            let vel = drives.filter(|_| deed == Deed::Wheel).unwrap_or([0.0; 3]);
            crate::coop::leonida_tell_deed(Down { net_id, loose: true, dead: false, vel });
        }
    }
    *were = loose.iter().map(|o| o.number).collect();
}

// ---- Making them here ----

/// A move that was told and is to be made here.
#[derive(Clone, Copy, Debug)]
struct ToMake {
    ped: u64,
    number: u32,
    whom: Option<(u64, u32)>,
    blow: u32,
    since_ms: u64,
    /// They were put into a fight for it.
    asked: bool,
}

static TO_MAKE: Mutex<Vec<ToMake>> = Mutex::new(Vec::new());
/// Who made a move here for somebody else: the character, its number, and when.
static MADE: Mutex<Vec<(u64, u32, u64)>> = Mutex::new(Vec::new());

/// Whether a character is in the middle of a move it makes for somebody else: it is not sent on its way meanwhile.
fn makes_a_move(ped: u64, now_ms: u64) -> bool {
    let made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    made.iter().any(|m| m.0 == ped && now_ms.saturating_sub(m.2) < MOVES_FOR_MS)
}

/// Has them make the moves that were told: at once who is in a fight already, and else as soon as they are.
fn make_blows(base: u64, rvas: &RvaTable, here: &Here, heard: Vec<Blow>, host: bool, now_ms: u64) {
    let mut to_make = TO_MAKE.lock().unwrap_or_else(|e| e.into_inner());
    for one in heard {
        let Some(who) = here.find(one.who).filter(|w| w.is != Fighter::Player(0)) else { continue };
        let whom = one.whom.and_then(|whom| here.find(whom));
        // (The newest counts.)
        to_make.retain(|t| t.ped != who.ped);
        let (ped, number) = (who.ped, who.number);
        to_make.push(ToMake { ped, number, whom: whom.map(|w| (w.ped, w.number)), blow: one.blow, since_ms: now_ms, asked: false });
        if let (Fighter::Player(peer), Some(OneHere { is: Fighter::Street(_), ped, number, .. })) = (who.is, whom) {
            note_struck(base, rvas, (ped, number), (peer, who.ped), host, now_ms);
        }
    }
    to_make.retain_mut(|t| {
        let late = now_ms.saturating_sub(t.since_ms) >= BLOW_WAITS_MS;
        let there = still_stands(base, rvas, t.ped, t.number) && has_a_body(rvas, t.ped);
        if late || !there || is_ped_dead_safe(base, rvas, t.ped) {
            return false;
        }
        if make_the_blow(base, rvas, t.ped, t.blow) {
            let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
            made.retain(|m| m.0 != t.ped);
            made.push((t.ped, t.number, now_ms));
            return false;
        }
        // Not in a fight yet: put into one, against who it is with, unless that one lies there (the title would go down to
        // them, and stay there).
        let there = |w: &(u64, u32)| still_stands(base, rvas, w.0, w.1) && has_a_body(rvas, w.0);
        let whom = t.whom.filter(|w| there(w) && !body_tumbles(base, rvas, w.1));
        if let (false, Some(whom)) = (t.asked, whom)
            && let (Some(who), Some(whom)) =
                (get_entity_script_handle(base, rvas, t.ped), get_entity_script_handle(base, rvas, whom.0))
        {
            t.asked = invoke_put_ped_into_melee_coop(base, rvas, &who, &whom);
        }
        true
    });
}

/// Whose fight is over goes on with what they did. `fights`: whether a player says still that they are in one. Who is at
/// something else by then, as at a car's door, under a parachute or with somebody in their arms, is left at it.
fn end_fights(base: u64, rvas: &RvaTable, fights: impl Fn(u64) -> bool, now_ms: u64) {
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    made.retain(|&(ped, number, ms)| {
        if now_ms.saturating_sub(ms) < FIGHTS_FOR_MS || fights(ped) {
            return true;
        }
        let there = still_stands(base, rvas, ped, number) && !is_ped_dead_safe(base, rvas, ped);
        let in_it = there && !body_tumbles(base, rvas, number) && task_at(base, rvas, ped, FIGHT_TASK).is_some();
        if in_it && rvas.fn_clear_ped_tasks != 0 {
            // SAFETY: the title's own task clear, called on the game's thread, for a character that is there.
            let clear: extern "system" fn(u64) = unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
            clear(ped);
        }
        false
    });
}

// ---- What a friend's blow takes from somebody here ----

/// Somebody of the streets whom a friend's character struck here.
#[derive(Clone, Copy, Debug)]
struct Struck {
    ped: u64,
    number: u32,
    peer: u32,
    /// That friend's character, and whether it was at a move when it was looked at last.
    by: u64,
    strikes: bool,
    /// The health they had at first and at the last look; not a number at a guest's.
    had: f32,
    is: f32,
    /// What went by that friend's moves here, what the friend said they took, and what was taken for their word besides.
    took: f32,
    told: f32,
    besides: f32,
    /// Somebody else, a vehicle or a fire touched them: when it did last.
    others_ms: Option<u64>,
    /// Until when it is settled.
    until_ms: u64,
}

impl Struck {
    /// They have `is` now. What is gone since the last look went by the friend's move, if their character is at one and
    /// nobody else touched them just now; and by somebody else if not.
    fn look(&mut self, is: f32, strikes: bool, now_ms: u64) {
        let lost = self.is - is;
        if lost >= LOST_LEAST {
            if strikes && self.others_ms.is_none_or(|ms| now_ms.saturating_sub(ms) >= TOUCHED_FOR_MS) {
                self.took += lost;
            } else {
                self.others_ms = Some(now_ms);
            }
        }
        if lost >= LOST_LEAST || lost < 0.0 {
            self.is = is;
        }
    }
}

/// Less than this is added up until it is as much.
const LOST_LEAST: f32 = 0.5;
/// What goes so soon after somebody else touched them may be theirs.
const TOUCHED_FOR_MS: u64 = 250;

static STRUCK: Mutex<Vec<Struck>> = Mutex::new(Vec::new());
/// Whether there is anybody in that list.
static ANY_STRUCK: AtomicBool = AtomicBool::new(false);

fn struck() -> std::sync::MutexGuard<'static, Vec<Struck>> {
    STRUCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn note_struck(base: u64, rvas: &RvaTable, (ped, number): (u64, u32), (peer, by): (u32, u64), host: bool, now_ms: u64) {
    let Some((had, _)) = read_ped_health(base, rvas, ped) else { return };
    let mut all = struck();
    let until_ms = now_ms + SETTLED_MS;
    match all.iter_mut().find(|s| (s.ped, s.number, s.peer) == (ped, number, peer)) {
        Some(s) => (s.by, s.until_ms) = (by, until_ms),
        None => {
            // (At a guest's there is nothing to settle: only to wait for the host's word.)
            let had = if host { had } else { f32::NAN };
            let (took, told, besides) = (0.0, 0.0, 0.0);
            all.push(Struck { ped, number, peer, by, strikes: false, had, is: had, took, told, besides, others_ms: None, until_ms });
        }
    }
    ANY_STRUCK.store(true, Ordering::Release);
}

/// The title asks whether `attacker` may harm `victim`, on any thread: whoever else it is than the friend who struck them,
/// what they lose is not that friend's alone any more.
fn note_touched(attacker: u64, victim: u64) {
    if !ANY_STRUCK.load(Ordering::Acquire) || attacker <= 0x10000 || attacker == victim {
        return;
    }
    let now_ms = hook_monotonic_ms();
    for s in struck().iter_mut().filter(|s| s.ped == victim && s.by != attacker) {
        s.others_ms = Some(now_ms);
    }
}

/// At a guest's: whether a friend struck this one just now. What it did to them is the host's to say, and comes.
fn was_struck(ped: u64, now_ms: u64) -> bool {
    struck().iter().any(|s| s.ped == ped && now_ms < s.until_ms)
}

/// At the host's: what is still to be taken from `ped`, who has `is`, when `peer` says that they took `harm`: the blow that
/// was made here took some already. All of it when none was made.
fn still_to_take(ped: u64, peer: u32, harm: f32, is: f32, now_ms: u64) -> f32 {
    let mut all = struck();
    let mut left = harm;
    for s in all.iter_mut().filter(|s| s.ped == ped) {
        if s.peer != peer {
            s.others_ms = Some(now_ms);
        } else if now_ms < s.until_ms {
            s.look(is, s.strikes || makes_a_move(s.by, now_ms), now_ms);
            s.told += harm;
            left = (s.told - s.took - s.besides).clamp(0.0, harm);
            s.besides += left;
        }
    }
    all.iter_mut().filter(|s| s.ped == ped).for_each(|s| s.is = is - left);
    left
}

/// Whether somebody else than the friend who struck them is at them now: a fire, another friend, or whoever fights them.
fn others_are_at_them(base: u64, rvas: &RvaTable, here: &Here, s: &Struck, all: &[Struck]) -> bool {
    let another = || all.iter().any(|o| o.ped == s.ped && o.peer != s.peer);
    let at = here.people.iter().find(|o| o.ped == s.ped).map(|o| o.at);
    let mut around = here.players.iter().chain(&here.people).filter(|o| at.is_some_and(|at| near(o.at, at, FIGHTS_WITHIN_M)));
    let mut fought = || {
        around.any(|o| {
            let one = o.ped != s.by && o.ped != s.ped;
            one && blow_of(base, rvas, o.ped).is_some() && fights_against(base, rvas, o.ped) == Some(s.number)
        })
    };
    is_entity_on_fire_safe(base, rvas, s.ped) || another() || fought()
}

/// What a blow made here took beyond what its player says is given back, once all has been said: that and no more, and
/// nothing at all if anybody or anything else touched them meanwhile.
fn settle_blows(base: u64, rvas: &RvaTable, here: &Here, now_ms: u64) {
    // (Nothing is asked of the title with the list in hand: it asks of it in its turn, by `note_touched`.)
    let all = struck().clone();
    for one in all.iter().filter(|s| s.is.is_finite()) {
        let there = still_stands(base, rvas, one.ped, one.number) && !is_ped_dead_safe(base, rvas, one.ped);
        let Some((is, _)) = read_ped_health(base, rvas, one.ped).filter(|_| there) else { continue };
        let strikes = makes_a_move(one.by, now_ms) || blow_of(base, rvas, one.by).is_some();
        let others = others_are_at_them(base, rvas, here, one, &all);
        let mut now = struck();
        let Some(s) = now.iter_mut().find(|s| (s.ped, s.number, s.peer) == (one.ped, one.number, one.peer)) else { continue };
        if others {
            s.others_ms = Some(now_ms);
        }
        s.look(is, strikes, now_ms);
        s.strikes = strikes;
        let back = (s.took + s.besides - s.told).min(s.had - s.told - is);
        let gives = now_ms >= s.until_ms && s.others_ms.is_none() && back >= 1.0;
        drop(now);
        if gives {
            set_character_health(base, rvas, one.ped, is + back);
        }
    }
    let mut now = struck();
    now.retain(|s| now_ms < s.until_ms);
    ANY_STRUCK.store(!now.is_empty(), Ordering::Release);
}

/// Who did it, for the title: the friend's own character here, so that the street runs from them and the host's player has
/// no part in it. In a mission the host's, as its script counts.
fn who_did_it(base: u64, rvas: &RvaTable, whom: u64, peer: u32, others: &[(u32, u64)], host: u64) -> u64 {
    let theirs = others.iter().find(|o| o.0 == peer).map(|o| o.1);
    let theirs = theirs.filter(|ped| trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, *ped));
    match theirs {
        Some(ped) if crate::coop::leonida_blows_are_shown() && !is_mission_entity(base, rvas, whom) => ped,
        _ => host,
    }
}

// ---- Who goes down ----

/// Somebody who lies here as the host's does.
#[derive(Clone, Copy, Debug)]
struct Fallen {
    net_id: u32,
    ped: u64,
    number: u32,
    /// When the host last said so, and when the body was let loose last.
    word_ms: u64,
    loose_ms: Option<u64>,
    /// They get up since.
    up_ms: Option<u64>,
    dead: bool,
}

static WHO_LIES: Mutex<Vec<Fallen>> = Mutex::new(Vec::new());

fn who_lies() -> std::sync::MutexGuard<'static, Vec<Fallen>> {
    WHO_LIES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The host's word on who went down, for those who stand for them here.
fn go_down(base: u64, rvas: &RvaTable, slots: &mut [CoopWorldSyncSlot], downs: Vec<(u32, Down)>, now_ms: u64) {
    for (_, down) in downs {
        let Some(slot) = slots.iter_mut().find(|s| !s.is_veh && s.net_id == down.net_id && s.ent_ptr > 0x10000) else { continue };
        let (ped, number) = (slot.ent_ptr, entity_number(rvas, slot.ent_ptr));
        // (Nor whom somebody has in their arms.)
        let elsewhere = is_held(ped) || read_ped_vehicle_ptr(base, rvas, ped).is_some();
        if elsewhere || !trainer::is_entity_live_in_pool(base, rvas, rvas.ped_pool, ped) {
            continue;
        }
        let mut all = who_lies();
        let known = all.iter().position(|f| (f.ped, f.number) == (ped, number));
        if !down.loose && !down.dead {
            if let Some(f) = known.map(|i| &mut all[i]).filter(|f| f.up_ms.is_none() && !f.dead) {
                f.up_ms = Some(now_ms);
                trigger_ped_nm_ragdoll(base, rvas, ped, LOOSE_NO_MORE_MS.0, LOOSE_NO_MORE_MS.1);
            }
            continue;
        }
        let new = Fallen { net_id: down.net_id, ped, number, word_ms: now_ms, loose_ms: None, up_ms: None, dead: false };
        let i = known.unwrap_or_else(|| {
            all.push(new);
            all.len() - 1
        });
        let f = &mut all[i];
        // (Of one who is dead by the first word of it: said again, it has them neither thrown nor led about any longer.)
        if f.dead {
            continue;
        }
        f.word_ms = now_ms;
        // (Down again as they got up: let loose anew.)
        if f.up_ms.take().is_some() {
            f.loose_ms = None;
        }
        if f.loose_ms.is_none_or(|ms| now_ms.saturating_sub(ms) >= LOOSE_AGAIN_AFTER_MS) {
            f.loose_ms = Some(now_ms);
            apply_remote_ped_ragdoll(base, rvas, ped, true);
        }
        if down.dead {
            f.dead = true;
            if !slot.last_dead {
                let _ = apply_network_damage_to_ped(base, rvas, ped, 500.0, true);
                (slot.last_dead, slot.last_hp) = (true, 0.0);
                slot.dead_at = Some(Instant::now());
            }
        }
    }
}

/// Once an update: they lie where the true ones do, and get up when those do.
fn lie_as_theirs(base: u64, rvas: &RvaTable, slots: &[CoopWorldSyncSlot], dt_s: f32, now_ms: u64) {
    who_lies().retain_mut(|f| {
        let slot = slots.iter().find(|s| !s.is_veh && s.ent_ptr == f.ped && s.net_id == f.net_id);
        let Some(slot) = slot.filter(|_| still_stands(base, rvas, f.ped, f.number) && !is_held(f.ped)) else { return false };
        let since = now_ms.saturating_sub(f.word_ms);
        if let Some(up_ms) = f.up_ms {
            let took = now_ms.saturating_sub(up_ms);
            if took >= GETS_UP_MS && body_tumbles(base, rvas, f.number) {
                // (That can be refused without a word, and was asked for once: they lay there for good, and the true one had
                // long walked off.)
                if f.loose_ms.take().is_some() {
                    apply_remote_ped_ragdoll(base, rvas, f.ped, false);
                } else if took >= GETS_UP_MS + STANDS_WITHIN_MS {
                    stands_up_unasked(base, rvas, f.ped);
                }
            }
            return took < GETS_UP_MS || took < GETS_UP_MS + 4 * STANDS_WITHIN_MS && body_tumbles(base, rvas, f.number);
        }
        if f.dead {
            // (Thrown as they died they go on for a moment; a corpse is not moved about. They are kept in mind for as long as
            // it is said.)
            if since >= LOOSE_WORD_MS {
                return since < SAID_SOON_UNTIL_MS + LOOSE_WORD_MS;
            }
        } else if since >= LOOSE_WORD_MS {
            // The word that they are up was lost, all three times; or the host is gone.
            f.up_ms = Some(now_ms);
            trigger_ped_nm_ragdoll(base, rvas, f.ped, LOOSE_NO_MORE_MS.0, LOOSE_NO_MORE_MS.1);
            return true;
        }
        let Some((_, _, _, is)) = trainer::read_entity_basis_and_pos(f.ped, rvas) else { return true };
        let to = slot.target_pos;
        let off = dist3m(is, to);
        if off.is_finite() && off > LIES_APART_M {
            let part = if off > TOO_FAR_M { 1.0 } else { (LIES_AFTER * dt_s).clamp(0.0, 1.0) };
            moves_to(base, rvas, f.ped, is, std::array::from_fn(|i| is[i] + (to[i] - is[i]) * part));
        }
        true
    });
}

/// One that was told to stand up and is loose still after so long is stood up without being asked.
const STANDS_WITHIN_MS: u64 = 300;

/// As a host: whom the guests knocked down, when it was, and by whom.
static KNOCKED_DOWN: Mutex<Vec<(u32, u32, u64)>> = Mutex::new(Vec::new());

/// As a host: what the guests did to its people is done to them. They get up by themselves, and run or strike back as the
/// title has them.
fn go_down_by_a_guest(base: u64, rvas: &RvaTable, here: &Here, downs: Vec<(u32, Down)>, now_ms: u64) {
    let mut known = KNOCKED_DOWN.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|k| now_ms.saturating_sub(k.2) < SETTLED_MS);
    for (peer, down) in downs {
        let (Some(by), Some(whom)) = (here.find(Fighter::Player(peer)), here.find(Fighter::Street(down.net_id))) else { continue };
        // (Said three times over; and by who is there.)
        if known.iter().any(|k| (k.0, k.1) == (peer, down.net_id)) || !near(by.at, whom.at, DEED_REACH_M) {
            continue;
        }
        known.push((peer, down.net_id, now_ms));
        let lies = body_tumbles(base, rvas, whom.number) || is_ped_dead_safe(base, rvas, whom.ped);
        // (Whom they, or another, have in their arms stays there.)
        let elsewhere = is_held(whom.ped) || read_ped_vehicle_ptr(base, rvas, whom.ped).is_some();
        if lies || elsewhere || !down.loose || is_mission_entity(base, rvas, whom.ped) {
            continue;
        }
        // Thrown by a car they go its way first: a loose body takes nothing of a speed it is given.
        if down.vel != [0.0; 3] {
            set_entity_velocity_native(base, rvas, whom.ped, down.vel.map(|v| v * 0.6));
        }
        may_go_loose(base, rvas, whom.ped, true);
        trigger_ped_nm_ragdoll(base, rvas, whom.ped, KNOCKED_MS.0, KNOCKED_MS.1);
    }
}

/// Somebody a guest knocked down lies for so long, at the least and at the most.
const KNOCKED_MS: (i32, i32) = (700, 3_000);

/// Once an update of a session, after the players and the streets: blows, falls, and who carries whom. `others`: the
/// players' numbers, their characters, and whether each says to be in a fight. `drives`: how fast this player's vehicle
/// goes. `slots`: at a guest's, what stands for the host's streets.
#[allow(clippy::too_many_arguments)]
fn step_people(
    base: u64,
    rvas: &RvaTable,
    me: u64,
    others: &[(u32, u64, bool)],
    drives: Option<[f32; 3]>,
    slots: Option<&mut [CoopWorldSyncSlot]>,
    dt_s: f32,
    now_ms: u64,
) {
    let (blows, holds) = (crate::coop::leonida_blows_are_shown(), crate::coop::leonida_carrying_is_shown());
    if !blows && !holds && !crate::coop::leonida_pins_are_on() {
        return;
    }
    let host = crate::coop::is_world_sync_authority();
    let characters: Vec<(u32, u64)> = others.iter().map(|o| (o.0, o.1)).collect();
    let here = who_is_here(base, rvas, me, &characters, slots.as_deref().filter(|_| !host));
    find_pinned(base, rvas, &here, slots.as_deref().filter(|_| !host), now_ms);
    say_pinned(slots.as_deref().filter(|_| !host), now_ms);
    // (A guest whose list of the streets is in use just now has not put anybody down.)
    if holds && (host || slots.is_some()) {
        step_holds(base, rvas, &here, now_ms);
    }
    if !blows || fight_calls(base, rvas).is_none() {
        return;
    }
    tell_blows(base, rvas, &here, host);
    let (blows, downs) = crate::coop::leonida_take_blows();
    make_blows(base, rvas, &here, blows, host, now_ms);
    end_fights(base, rvas, |ped| others.iter().any(|o| o.1 == ped && o.2), now_ms);
    settle_blows(base, rvas, &here, now_ms);
    if host {
        go_down_by_a_guest(base, rvas, &here, downs, now_ms);
        tell_who_goes_down(base, rvas, &here, now_ms);
    } else if let Some(slots) = slots {
        tell_deeds(base, rvas, &here, drives, now_ms);
        go_down(base, rvas, slots, downs, now_ms);
        lie_as_theirs(base, rvas, slots, dt_s, now_ms);
        keep_the_street_on_its_feet(base, rvas, &here, slots, drives, now_ms); // (`leonida_feet.rs`.)
    }
}

/// The session is over: nobody is in anybody's fight any more.
pub(crate) fn leonida_forget_fights() {
    fn empty<T>(all: &Mutex<Vec<T>>) {
        all.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    empty(&LAST_MOVES);
    empty(&WERE_LOOSE);
    empty(&TO_MAKE);
    empty(&MADE);
    empty(&STRUCK);
    ANY_STRUCK.store(false, Ordering::Release);
    empty(&WHO_LIES);
    empty(&KNOCKED_DOWN);
    BODIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod leonida_blows_tests {
    use super::fake_title::{self, BASE, Did, Kind, Title, title};
    use super::*;

    const HERE: [f32; 3] = [100.0, 100.0, 20.0];
    pub(super) const FRIEND: u32 = 7;
    pub(super) const JAB: u32 = 0x1111;
    const HOOK: u32 = 0x2222;

    fn at(x: f32) -> [f32; 3] {
        [HERE[0] + x, HERE[1], HERE[2]]
    }

    /// Who is in a fight in the tests' title: their number, the move they make (0: none), and against whom.
    static FIGHTS: Mutex<Vec<(u32, u32, u32)>> = Mutex::new(Vec::new());

    pub(super) fn fights(number: u32, blow: u32, against: u32) {
        let mut all = FIGHTS.lock().unwrap();
        all.retain(|f| f.0 != number);
        all.push((number, blow, against));
    }

    fn block() -> &'static mut [u8; 0x700] {
        Box::leak(Box::new([0; 0x700]))
    }

    extern "system" fn tasks_of(number: u32) -> u64 {
        let (part, tasks) = (block(), block());
        tasks[..4].copy_from_slice(&number.to_le_bytes());
        part[0x650..0x658].copy_from_slice(&(tasks.as_ptr() as u64).to_le_bytes());
        part.as_ptr() as u64
    }

    extern "system" fn find(tasks: u64, which: u32) -> u64 {
        let number = trainer::safe_read::<u32>(tasks as usize).unwrap();
        let Some((_, blow, against)) = FIGHTS.lock().unwrap().iter().find(|f| f.0 == number).copied() else { return 0 };
        let (task, of) = (block(), block());
        of[0x10..0x14].copy_from_slice(&blow.to_le_bytes());
        let of = if blow == 0 { 0 } else { of.as_ptr() as u64 };
        task[0x128..0x130].copy_from_slice(&of.to_le_bytes());
        task[0x1A0..0x1A4].copy_from_slice(&against.to_le_bytes());
        if which == FIGHT_TASK || which == MOVE_TASK && blow != 0 { task.as_ptr() as u64 } else { 0 }
    }

    /// A move the tests' title does not have.
    const UNKNOWN: u32 = 0xDEAD_BEEF;
    static ASKED_TO_MAKE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

    extern "system" fn make(ped: u64, blow: u32) -> u8 {
        ASKED_TO_MAKE.lock().unwrap().push(blow);
        if blow == UNKNOWN {
            return 0;
        }
        fights(fake_title::number(ped), blow, 0);
        1
    }

    /// The tests' title with a player, a friend a metre from somebody of the streets, and that one.
    pub(super) fn street() -> (Title, [u64; 3]) {
        let mut t = title();
        for (name, call) in [("ped_tasks_of", tasks_of as *const ()), ("find_task", find as *const ()), ("ped_melee_action", make as *const ())] {
            t.table.leonida_set_rva(name, call as u64 - BASE);
        }
        t.has_bodies();
        FIGHTS.lock().unwrap().clear();
        leonida_forget_fights();
        let _ = (crate::coop::leonida_told_blows(), crate::coop::leonida_take_blows());
        let all = [t.player(HERE), t.make(Kind::Ped, at(4.0)), t.make(Kind::Ped, at(5.0))];
        all.iter().for_each(|ped| fake_title::set_body(*ped, MOVES));
        (t, all)
    }

    pub(super) fn slot(ped: u64) -> CoopWorldSyncSlot {
        let mut slot = leonida_streets_tests::slot(77, at(5.0));
        (slot.ent_ptr, slot.is_veh, slot.spawned_at_tick, slot.last_hp) = (ped, false, 1, 200.0);
        slot
    }

    /// `LEONIDA_TITLE_EXE`: the title's own program, whose code is compared and not kept.
    #[test]
    fn the_title_has_the_call_for_a_move_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        for key in [&MELEE_MOVE, &TASKS_OF, &FIND_TASK] {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
    }

    /// Ten moves of a fight are ten words, and a move that goes on is one.
    #[test]
    fn each_move_of_a_fight_is_told_once_with_whom_it_is_against() {
        let (t, [me, friend, somebody]) = street();
        let slots = [slot(somebody)];
        let look = || {
            let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(&slots));
            tell_blows(BASE, &t.table, &here, false);
            crate::coop::leonida_told_blows().0
        };
        assert!(look().is_empty());
        let (number, theirs) = (fake_title::number(me), fake_title::number(somebody));
        let mut told = Vec::new();
        for blow in [JAB, JAB, 0, JAB, HOOK, HOOK, 0] {
            fights(number, blow, theirs);
            told.extend(look());
        }
        let is = |b: &Blow, blow| (b.who, b.whom, b.blow) == (Fighter::Player(0), Some(Fighter::Street(77)), blow);
        assert!(told.len() == 3 && is(&told[0], JAB) && is(&told[1], JAB) && is(&told[2], HOOK), "{told:?}");
        // What a friend's character does here is theirs to tell, and what somebody of the streets does the host's.
        fights(fake_title::number(friend), HOOK, theirs);
        fights(theirs, HOOK, number);
        assert!(look().is_empty());
    }

    #[test]
    fn a_friends_move_is_made_by_their_character_as_soon_as_it_is_in_a_fight() {
        let (t, [me, friend, somebody]) = street();
        let slots = [slot(somebody)];
        let blow = Blow { seq: 1, who: Fighter::Player(FRIEND), whom: Some(Fighter::Street(77)), blow: HOOK };
        let step = |heard: Vec<Blow>, ms| {
            let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(&slots));
            make_blows(BASE, &t.table, &here, heard, false, ms);
            FIGHTS.lock().unwrap().iter().find(|f| f.0 == fake_title::number(friend)).map(|f| f.1)
        };
        assert_eq!(step(vec![blow], 1_000), None, "it is in no fight yet");
        assert!(was_struck(somebody, 1_100) && !was_struck(somebody, 1_000 + SETTLED_MS));
        fights(fake_title::number(friend), 0, 0);
        assert_eq!(step(vec![], 1_050), Some(HOOK));
        assert!(makes_a_move(friend, 1_100) && !makes_a_move(friend, 1_050 + MOVES_FOR_MS));
        // One that could not be made in time is not made late.
        FIGHTS.lock().unwrap().clear();
        assert_eq!(step(vec![Blow { seq: 2, blow: JAB, ..blow }], 5_000), None);
        fights(fake_title::number(friend), 0, 0);
        assert_eq!(step(vec![], 5_000 + BLOW_WAITS_MS), Some(0));
        // Nobody has this player's own character do anything.
        fights(fake_title::number(me), 0, 0);
        step(vec![Blow { seq: 3, who: Fighter::Player(0), ..blow }], 9_000);
        assert_eq!(blow_of(BASE, &t.table, me), None);
    }

    /// A move this title does not have is tried for a moment and let go; none is asked of a character without a body, nor
    /// the number that means none.
    #[test]
    fn a_move_from_another_pc_that_cannot_be_is_let_go() {
        let (t, who) = street();
        let here = all_here(who);
        let friend = who[1];
        let step = |heard: Vec<Blow>, ms| {
            make_blows(BASE, &t.table, &here, heard, false, ms);
            (std::mem::take(&mut *ASKED_TO_MAKE.lock().unwrap()), TO_MAKE.lock().unwrap().len())
        };
        let blow = |seq, blow| vec![Blow { seq, who: Fighter::Player(FRIEND), whom: Some(Fighter::Street(77)), blow }];
        fights(fake_title::number(friend), 0, 0);
        ASKED_TO_MAKE.lock().unwrap().clear();
        assert_eq!(step(blow(1, UNKNOWN), 1_000), (vec![UNKNOWN], 1));
        assert_eq!(step(vec![], 1_000 + BLOW_WAITS_MS), (vec![], 0));
        assert!(MADE.lock().unwrap().is_empty());
        assert_eq!(step(blow(2, 0), 2_000).0, []);
        assert_eq!(step(vec![], 2_000 + BLOW_WAITS_MS), (vec![], 0));
        let body = (friend + t.table.entity_ph_inst) as usize;
        let was = trainer::safe_read::<u64>(body).unwrap();
        assert!(trainer::safe_write::<u64>(body, 0x7FFF_0000_0000));
        assert_eq!(step(blow(3, HOOK), 3_000), (vec![], 0));
        assert!(!make_the_blow(BASE, &t.table, friend, HOOK) && ASKED_TO_MAKE.lock().unwrap().is_empty());
        assert!(trainer::safe_write::<u64>(body, was));
        assert_eq!(step(blow(4, HOOK), 4_000), (vec![HOOK], 0));
        leonida_forget_fights();
    }

    /// At the host's: a friend's character strikes somebody, who is watched from then on.
    fn a_friend_strikes(t: &Title, here: &Here, seq: u16, ms: u64) {
        let friend = here.find(Fighter::Player(FRIEND)).unwrap();
        fights(friend.number, 0, 0);
        let blow = Blow { seq, who: Fighter::Player(FRIEND), whom: Some(Fighter::Street(77)), blow: HOOK };
        make_blows(BASE, &t.table, here, vec![blow], true, ms);
        settle_blows(BASE, &t.table, here, ms);
    }

    fn all_here([me, friend, somebody]: [u64; 3]) -> Here {
        let one = |is, ped| OneHere { is, ped, number: fake_title::number(ped), at: fake_title::place(ped) };
        Here {
            players: vec![one(Fighter::Player(0), me), one(Fighter::Player(FRIEND), friend)],
            people: vec![one(Fighter::Street(77), somebody)],
        }
    }

    /// At the host's: the blow made here took 30, and its player says 20: they have lost 20, and not 50.
    #[test]
    fn what_a_friend_did_counts_once() {
        let (t, who) = street();
        let (somebody, here) = (who[2], all_here(who));
        let had = fake_title::health(somebody);
        a_friend_strikes(&t, &here, 1, 1_000);
        fake_title::set_health_to(somebody, had - 30.0);
        assert_eq!(still_to_take(somebody, FRIEND, 20.0, had - 30.0, 1_100), 0.0);
        settle_blows(BASE, &t.table, &here, 1_200);
        assert_eq!(fake_title::health(somebody), had - 30.0, "not before all is said");
        settle_blows(BASE, &t.table, &here, 1_000 + SETTLED_MS);
        assert_eq!(fake_title::health(somebody), had - 20.0);
        // It took less than they say: the rest is taken.
        a_friend_strikes(&t, &here, 2, 5_000);
        assert_eq!(still_to_take(somebody, FRIEND, 20.0, had - 25.0, 5_100), 15.0);
        fake_title::set_health_to(somebody, had - 40.0);
        settle_blows(BASE, &t.table, &here, 5_000 + SETTLED_MS);
        assert_eq!(fake_title::health(somebody), had - 40.0);
        // Another friend's round, or one with no blow made here: all of it.
        assert_eq!(still_to_take(somebody, FRIEND + 1, 20.0, had, 5_100), 20.0);
        assert_eq!(still_to_take(somebody, FRIEND, 20.0, had, 9_000), 20.0);
    }

    /// A friend's blow took 30 and they say 20; and somebody or something else took 40 of the same one before it is over.
    /// Nothing of that is given back, nor of the friend's.
    #[test]
    fn what_others_took_meanwhile_is_not_given_back() {
        let (t, who) = street();
        let [me, friend, somebody] = who;
        let here = all_here(who);
        let had = fake_title::health(somebody);
        let after = |others: &dyn Fn(u64)| {
            leonida_forget_fights();
            FIGHTS.lock().unwrap().clear();
            fake_title::set_health_to(somebody, had);
            a_friend_strikes(&t, &here, 1, 1_000);
            fake_title::set_health_to(somebody, had - 30.0);
            assert_eq!(still_to_take(somebody, FRIEND, 20.0, had - 30.0, 1_100), 0.0);
            others(1_300);
            fake_title::set_health_to(somebody, had - 70.0);
            settle_blows(BASE, &t.table, &here, 1_350);
            settle_blows(BASE, &t.table, &here, 1_000 + SETTLED_MS);
            assert!(struck().is_empty() && !ANY_STRUCK.load(Ordering::SeqCst));
            fake_title::health(somebody)
        };
        // Nobody else: by the friend's next move, which they have not told of.
        assert_eq!(after(&|_| {}), had - 20.0);
        // The friend's character is at nothing: a car, a fall.
        let idle = |_| {
            MADE.lock().unwrap().clear();
            fights(fake_title::number(friend), 0, 0);
        };
        assert_eq!(after(&idle), had - 70.0);
        // The title asked whether this player may harm them, with a bullet; and whether the friend's character may.
        assert_eq!(after(&|_| note_touched(me, somebody)), had - 70.0);
        assert_eq!(after(&|_| note_touched(friend, somebody)), had - 20.0);
        // This player strikes them as well.
        assert_eq!(after(&|_| fights(fake_title::number(me), JAB, fake_title::number(somebody))), had - 70.0);
        // Another friend says that they took it.
        assert_eq!(after(&|ms| assert_eq!(still_to_take(somebody, FRIEND + 1, 40.0, had - 30.0, ms), 40.0)), had - 70.0);
        // They burn.
        let burns = (somebody + ENTITY_BURNS.0) as usize;
        let marks = trainer::safe_read::<u8>(burns).unwrap();
        assert_eq!(after(&|_| assert!(trainer::safe_write::<u8>(burns, marks | ENTITY_BURNS.1))), had - 70.0);
        let _ = trainer::safe_write::<u8>(burns, marks);
        leonida_forget_fights();
    }

    /// Its last blow is long ago: a character still in that fight is taken out of it, and one that is at something else, as
    /// at a car's door, is left at it.
    #[test]
    fn who_is_at_something_else_is_not_stopped() {
        static CLEARED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
        extern "system" fn clear(ped: u64) {
            CLEARED.lock().unwrap().push(ped);
        }
        let (mut t, who) = street();
        t.table.fn_clear_ped_tasks = clear as *const () as u64 - BASE;
        let (friend, here) = (who[1], all_here(who));
        a_friend_strikes(&t, &here, 1, 1_000);
        end_fights(BASE, &t.table, |_| false, 1_000 + FIGHTS_FOR_MS - 1);
        assert!(CLEARED.lock().unwrap().is_empty());
        end_fights(BASE, &t.table, |_| false, 1_000 + FIGHTS_FOR_MS);
        assert_eq!(std::mem::take(&mut *CLEARED.lock().unwrap()), [friend]);
        a_friend_strikes(&t, &here, 2, 5_000);
        FIGHTS.lock().unwrap().clear();
        end_fights(BASE, &t.table, |_| false, 5_000 + FIGHTS_FOR_MS);
        assert!(CLEARED.lock().unwrap().is_empty() && MADE.lock().unwrap().is_empty());
        leonida_forget_fights();
    }

    #[test]
    fn who_goes_down_is_said_at_once_and_as_long_as_they_lie() {
        let mut told = BodyTold::default();
        assert_eq!(told.says((false, false), 1_000), None);
        let said: Vec<(u64, u64)> =
            (1_000..3_000).step_by(50).filter_map(|ms| Some((ms, told.says((ms < 2_100, false), ms)?))).collect();
        assert_eq!(said, [(1_000, 500), (1_500, 0), (1_750, 0), (2_000, 0), (2_100, 3_000)]);
        assert_eq!([told.says((true, true), 3_000), told.says((true, true), 9_000)], [Some(3_000), None]);
    }

    /// The host's lies, is thrown on for three metres, and gets up: so does the one here, and by itself when the word is lost.
    #[test]
    fn somebody_lies_here_where_they_do_at_the_hosts_and_gets_up_with_them() {
        let (t, [_, _, somebody]) = street();
        let mut slots = [slot(somebody)];
        let down = |loose| vec![(1, Down { net_id: 77, loose, ..Down::default() })];
        let loose = || body_tumbles(BASE, &t.table, fake_title::number(somebody));
        go_down(BASE, &t.table, &mut slots, down(true), 1_000);
        assert!(loose());
        slots[0].target_pos = at(8.0);
        for i in 1..30 {
            lie_as_theirs(BASE, &t.table, &slots, 0.033, 1_000 + i * 33);
        }
        assert!(near(fake_title::place(somebody), at(8.0), LIES_APART_M + 0.05), "{:?}", fake_title::place(somebody));
        go_down(BASE, &t.table, &mut slots, down(false), 2_000);
        assert!(who_lies()[0].up_ms == Some(2_000));
        // Thrown over again as they get up, and up again.
        fake_title::set_body(somebody, MOVES);
        go_down(BASE, &t.table, &mut slots, down(true), 2_300);
        assert!(loose() && who_lies()[0].up_ms.is_none());
        go_down(BASE, &t.table, &mut slots, down(false), 3_000);
        lie_as_theirs(BASE, &t.table, &slots, 0.033, 3_000 + GETS_UP_MS);
        assert!(who_lies().is_empty() && !loose());
        // The word that they are up never comes.
        go_down(BASE, &t.table, &mut slots, down(true), 10_000);
        lie_as_theirs(BASE, &t.table, &slots, 0.033, 10_000 + LOOSE_WORD_MS);
        assert!(who_lies()[0].up_ms.is_some());
        // Dead: so are they here, and nothing more is asked of it.
        go_down(BASE, &t.table, &mut slots, vec![(1, Down { net_id: 77, loose: true, dead: true, vel: [0.0; 3] })], 20_000);
        assert!(slots[0].last_dead && fake_title::health(somebody) <= 0.0);
        // Said for three seconds more: nothing is done to them again.
        t.did();
        let dead = || vec![(1, Down { net_id: 77, loose: true, dead: true, vel: [0.0; 3] })];
        for ms in (20_016..23_000).step_by(250) {
            go_down(BASE, &t.table, &mut slots, dead(), ms);
            lie_as_theirs(BASE, &t.table, &slots, 0.033, ms);
        }
        let did = t.did();
        assert!(did.iter().all(|did| !matches!(did, Did::Ragdoll(..) | Did::Loose(..) | Did::MayGoLoose(_))), "{did:?}");
        lie_as_theirs(BASE, &t.table, &slots, 0.033, 20_000 + SAID_SOON_UNTIL_MS + LOOSE_WORD_MS);
        assert!(who_lies().is_empty());
    }

    /// The host's is up again and walks off; the one here is at something that says no to standing up, without a word. They were
    /// told once and then forgotten, and lay there.
    #[test]
    fn who_is_not_let_up_does_not_lie_there_for_good() {
        let (t, [_, _, somebody]) = street();
        let mut slots = [slot(somebody)];
        let down = |loose| vec![(1, Down { net_id: 77, loose, ..Down::default() })];
        fake_title::stays_down(true);
        go_down(BASE, &t.table, &mut slots, down(true), 1_000);
        go_down(BASE, &t.table, &mut slots, down(false), 2_000);
        for ms in (2_000..2_000 + GETS_UP_MS + 1_000).step_by(33) {
            lie_as_theirs(BASE, &t.table, &slots, 0.033, ms);
        }
        assert!(!body_tumbles(BASE, &t.table, fake_title::number(somebody)));
        assert_eq!(body_state(BASE, &t.table, fake_title::number(somebody)), Some(2), "and may go loose again");
        assert!(who_lies().is_empty());
        fake_title::stays_down(false);
    }

    /// At the host's: a guest knocked them down, near by; one who is across the town did not.
    #[test]
    fn whom_a_guest_knocks_down_goes_down_here() {
        let (t, [me, friend, somebody]) = street();
        let here = |away: f32| {
            let one = |is, ped, at| OneHere { is, ped, number: fake_title::number(ped), at };
            let players = vec![one(Fighter::Player(0), me, HERE), one(Fighter::Player(FRIEND), friend, at(5.0 + away))];
            Here { players, people: vec![one(Fighter::Street(77), somebody, at(5.0))] }
        };
        let loose = || body_tumbles(BASE, &t.table, fake_title::number(somebody));
        let deed = vec![(FRIEND, Down { net_id: 77, loose: true, ..Down::default() })];
        go_down_by_a_guest(BASE, &t.table, &here(200.0), deed.clone(), 1_000);
        assert!(!loose());
        go_down_by_a_guest(BASE, &t.table, &here(1.0), deed.clone(), 2_000);
        assert!(loose());
        // Said again: they are not kept down by it.
        fake_title::set_body(somebody, MOVES);
        go_down_by_a_guest(BASE, &t.table, &here(1.0), deed, 2_045);
        assert!(!loose());
    }

    /// A guest's car throws somebody over: told with how fast it went. What nobody did, and what the host said, is not.
    #[test]
    fn only_what_this_player_did_is_told_as_their_deed() {
        let (t, [me, friend, somebody]) = street();
        let slots = [slot(somebody)];
        let look = |ms| {
            let here = who_is_here(BASE, &t.table, me, &[(FRIEND, friend)], Some(&slots));
            tell_deeds(BASE, &t.table, &here, Some([14.0, 0.0, 0.0]), ms);
            crate::coop::leonida_told_blows().1
        };
        *deeds() = Deeds::NONE;
        fake_title::set_body(somebody, TUMBLES);
        assert!(look(1_000).is_empty(), "nobody did it");
        fake_title::set_body(somebody, MOVES);
        assert!(look(1_050).is_empty());
        deeds().wheel = Some((1_100, at(3.0), 2.4, 14.0));
        fake_title::set_body(somebody, TUMBLES);
        assert_eq!(look(1_100), [Down { net_id: 77, loose: true, dead: false, vel: [14.0, 0.0, 0.0] }]);
        assert!(look(1_150).is_empty(), "once");
    }
}
