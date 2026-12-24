// Leonida's part of the co-op engine's game-thread side, included into `hook.rs`: what the title has just made is finished
// once it is whole. Written for Leonida.
//
// The title brings its entities to the state asked of them, which is what gives them their parts, with a group of some 600
// tasks: one task of the frame starts it, a later one waits for it. Vehicles and characters that were asked for are finished
// by two loops of their own, one a kind, which may run between those two: put in the world, and handed to whoever asked. One
// that has not its state by then is brought there first, at once and alone, by the same group; that waits for the run under
// way. But a task does not start while one that uses the same data runs, and some of the group's use what the waiting one
// does: each waits for the other, and the main thread for both, for ever. The title also numbers the group's tasks anew
// before it waits, and one that ends in between reads a number of -1 (an access violation).
//
// Leaving that update out, as was done here first, is no better: the loop then goes on with an entity that has not its
// parts, while the group works on the same one. A game ended there again and again, a host's as a guest's, with a part of a
// character that was not there, and once a vehicle was read that lacked one.
//
// The title has the answer itself: a loop leaves alone whatever is not marked as ready, and looks at it again the next time.
// So, in a session, what has not its state yet is not ready ([`finishes`]): nothing of the title's is left out, nothing
// waits, and nobody meets a thing that is half made. Those that wait are followed until they have it, for the log to say so.
//
// A mark taken away and put back is safe for this: in the title's list of a frame's tasks each loop is one task, there once,
// and nothing else runs it, so there are never two at it. The list has them after the task that waits for the group, and the
// one that makes what was asked for, and marks it as ready, before the group's start. But the list is not the order they run
// in: of a game that stopped, one thread was starting the group for the frame, and another, in the vehicles' loop, for one
// vehicle. So nothing here goes by that order. Should a loop come to a thing that is not whole all the same, one marked as
// ready while it runs, the log says so ([`update_entity_now_detour`]): it is the title's to deal with then, as it always was.
//
// What is made at once, and not asked for, does not go through the loops: whoever makes it has the title bring it to its
// state there and then. The title does so for its own; here it is only done where the title's creation was not found, or for
// a player who changes who they are, and the log says each time ([`note_made_at_once`]).

/// `(entities, entity, info)`: brings one entity up to date at once. Nothing reads what it returns.
type UpdateNow = extern "system" fn(u64, u64, u64) -> u64;

pub(crate) const UPDATE_ENTITY_NOW_PROLOGUE: PrologueKey<15> = PrologueKey::new("update_entity_now", 0x0187_0510_21f1_278b);
static UPDATE_NOW_HOOK: Mutex<Option<ActiveInlineHookN<15>>> = Mutex::new(None);
static UPDATE_NOW_TRAMP: AtomicUsize = AtomicUsize::new(0);

/// In an entity: its id; and the state it has and the one asked for, two 16-bit numbers side by side ([`States`]).
const UPDATED_ID: usize = 0x9C;
const UPDATED_STATES: usize = 0xC0;
/// The entities followed at once, and the updates of the game after which one is said not to have come to its state.
const FOLLOWED: usize = 64;
const FOLLOWED_FOR: u64 = 600;

/// One of those two loops: the title's, and where a request has what it looks at.
struct Finishing<const N: usize> {
    key: PrologueKey<N>,
    hook: Mutex<Option<ActiveInlineHookN<N>>>,
    title: AtomicUsize,
    in_a_request: (usize, usize),
}

static VEHICLES_MADE: Finishing<16> = Finishing {
    key: PrologueKey::new("finish_vehicles", 0xa1f9_3b15_c423_ef14),
    hook: Mutex::new(None),
    title: AtomicUsize::new(0),
    in_a_request: OF_VEHICLES,
};
static CHARACTERS_MADE: Finishing<17> = Finishing {
    key: PrologueKey::new("finish_characters", 0x8864_f161_8933_17ed),
    hook: Mutex::new(None),
    title: AtomicUsize::new(0),
    in_a_request: OF_CHARACTERS,
};
/// In a request: its marks, and the number of the entity made for it.
const OF_VEHICLES: (usize, usize) = (0xB72, 0xB74);
const OF_CHARACTERS: (usize, usize) = (0x5C2, 0x5C4);

/// Among the marks of a request: its entity is made and waits to be finished.
const TO_BE_FINISHED: u16 = 0x40;
/// In what a loop goes over: how many requests, where they are, and how many go over them right now.
const REQUESTS: usize = 0x74;
const REQUESTS_AT: usize = 0x78;
const GONE_OVER_BY: usize = 0xA8;
/// More than there ever are.
const REQUESTS_MOST: u32 = 4_096;
/// In a character's part ([`RvaTable::fn_get_ped_player_comp`]): that it is being put in the world, and that it is there.
const IN_THE_WORLD: usize = 0x158;
const BEGUN: u8 = 1;
const DONE: u8 = 2;

/// The title's image and the table, for the loops: they run on the title's own threads.
static FINISHES_IN: OnceLock<(u64, RvaTable)> = OnceLock::new();

/// Goes over the requests as the title does (`title`), those whose entity is not whole (`is_whole`) not marked as ready
/// meanwhile. Gives back what the title did, and those that wait.
fn finishes(
    factory: usize,
    (marks, entity): (usize, usize),
    is_whole: impl Fn(u32) -> bool,
    title: impl FnOnce() -> u64,
) -> (u64, Vec<u32>) {
    let requests = || -> Vec<usize> {
        let count = trainer::safe_read::<u32>(factory + REQUESTS).unwrap_or(0).min(REQUESTS_MOST) as usize;
        let all = trainer::safe_read::<usize>(factory + REQUESTS_AT).filter(|at| count != 0 && *at > 0x10000);
        let one = |at: usize| (0..count).filter_map(move |i| trainer::safe_read::<usize>(at + 8 * i)).filter(|r| *r > 0x10000);
        all.map_or_else(Vec::new, |at| one(at).collect())
    };
    let number = |request: usize| trainer::safe_read::<u32>(request + entity);
    let ready = |request: usize| trainer::safe_read::<u16>(request + marks).is_some_and(|m| m & TO_BE_FINISHED != 0);
    // SAFETY: the marks of a request that is in the title's list, just read; the title's other threads change them so too.
    let marked = |request: usize| unsafe { std::sync::atomic::AtomicU16::from_ptr((request + marks) as *mut u16) };
    let waits = |request: &usize| ready(*request) && number(*request).is_some_and(|n| !is_whole(n));
    if !requests().iter().any(waits) {
        return (title(), Vec::new());
    }
    // Nobody takes one out of the list while somebody goes over it: said as the title says it.
    // SAFETY: a counter of the title's, in what it just gave its own function.
    let gone_over = unsafe { std::sync::atomic::AtomicU8::from_ptr((factory + GONE_OVER_BY) as *mut u8) };
    gone_over.fetch_add(1, Ordering::AcqRel);
    let held: Vec<(usize, u32)> = requests().into_iter().filter(waits).filter_map(|r| Some((r, number(r)?))).collect();
    held.iter().for_each(|h| _ = marked(h.0).fetch_and(!TO_BE_FINISHED, Ordering::AcqRel));
    let did = title();
    // (One taken back by whoever asked, meanwhile, may be another's request already.)
    let there = requests();
    for h in held.iter().filter(|h| there.contains(&h.0) && number(h.0) == Some(h.1)) {
        marked(h.0).fetch_or(TO_BE_FINISHED, Ordering::AcqRel);
    }
    gone_over.fetch_sub(1, Ordering::AcqRel);
    (did, held.into_iter().map(|h| h.1).collect())
}

/// Whether what the title made has the state asked of it, and nobody else is putting it in the world this moment. `part`: of
/// a character, the one that says so.
fn is_made_whole(entity: usize, part: Option<usize>) -> bool {
    let being_put = part.and_then(|part| trainer::safe_read::<u8>(part + IN_THE_WORLD)).is_some_and(|m| m & (BEGUN | DONE) == BEGUN);
    !being_put && updated_entity(entity).is_none_or(|e| e.has_its_state)
}

/// Of a character, the part that says whether it is in the world.
fn part_that_says(base: u64, rvas: &RvaTable, number: u32, character: bool) -> Option<usize> {
    if !character || rvas.fn_get_ped_player_comp == 0 {
        return None;
    }
    // SAFETY: the title's own look-up: it reads its tables.
    let of: extern "system" fn(u32) -> u64 = unsafe { std::mem::transmute((base + rvas.fn_get_ped_player_comp) as usize) };
    Some(of(number) as usize).filter(|part| *part > 0x10000)
}

/// In an entity: the title's kind of it. 3: a character.
const ENTITY_KIND: usize = 0x30;

/// How one that is followed is now: as the loops see it.
fn followed_entity(entity: usize) -> Option<UpdatedEntity> {
    let is = updated_entity(entity)?;
    let character = trainer::safe_read::<u8>(entity + ENTITY_KIND) == Some(3);
    let part = FINISHES_IN.get().and_then(|(base, rvas)| part_that_says(*base, rvas, is.id, character));
    Some(UpdatedEntity { has_its_state: is_made_whole(entity, part), ..is })
}

/// The entity of a number, in the title's table of its kind.
fn entity_of_number(base: u64, rvas: &RvaTable, pool: u64, number: u32) -> Option<u64> {
    let pool = trainer::safe_read::<u64>((base + pool) as usize).filter(|pool| *pool > 0x10000)?;
    let (place, places) = (number & 0x1_FFFF, trainer::safe_read::<u32>((pool + rvas.pool_max_count) as usize)?);
    let first = trainer::safe_read::<u64>((pool + rvas.pool_storage) as usize).filter(|first| *first > 0x10000)?;
    let each = trainer::safe_read::<u32>((pool + rvas.pool_elem_size) as usize)?;
    let entity = first + u64::from(place) * u64::from(each);
    (place < places && entity_number(rvas, entity) == number).then_some(entity)
}

/// Those that wait for their state in a loop, by their number: since which update.
static WAIT_IN_A_LOOP: Mutex<Vec<(u32, u64, u64)>> = Mutex::new(Vec::new());

/// Whether the title is to deal with one that waits, as it would without us: it waited for [`FOLLOWED_FOR`] updates, and the
/// group is not at work right now. A mission may stand and wait for its car. (The group may start just after that look, and
/// the two then stop the game: that is why it is not done before a thing has waited for so long.) Never one that has no state
/// and is asked for none: the title would bring it nowhere, and put it in the world without its parts. That is one it is
/// taking away: it goes by itself, and its request with it.
fn waited_long(
    held: &mut Vec<(u32, u64, u64)>,
    number: u32,
    tick: u64,
    states: Option<States>,
    group_runs: impl FnOnce() -> bool,
) -> bool {
    held.retain(|h| tick.saturating_sub(h.2) < FOLLOWED_FOR);
    let Some(h) = held.iter_mut().find(|h| h.0 == number) else {
        held.push((number, tick, tick));
        return false;
    };
    h.2 = tick;
    let waited = tick.saturating_sub(h.1);
    if states == Some(States { has: 0, asked: 0 }) {
        if waited != 0 && waited.is_multiple_of(FOLLOWED_FOR) {
            tracing::warn!("online: number {number:#x} waits for {waited} updates to be finished, and is asked for no state: it is left as it is");
        }
        return false;
    }
    waited >= FOLLOWED_FOR && !group_runs()
}

/// The title's thread that is in each of the loops now, the vehicles' and the characters'; 0: none.
static IN_A_LOOP: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// What a loop does in a session.
fn finishes_what_is_whole<const N: usize>(which: &'static Finishing<N>, characters: bool, factory: u64) -> u64 {
    // SAFETY: set before the hook was placed, to the loop as it was.
    let title: extern "system" fn(u64) -> u64 = unsafe { std::mem::transmute(which.title.load(Ordering::Acquire)) };
    let Some((base, rvas)) = FINISHES_IN.get().filter(|_| crate::coop::is_active()) else { return title(factory) };
    let pool = if characters { rvas.ped_pool } else { rvas.vehicle_pool };
    let is_whole = |number: u32| {
        // (One that is not there is left alone by the title too.)
        let Some(entity) = entity_of_number(*base, rvas, pool, number) else { return true };
        is_made_whole(entity as usize, part_that_says(*base, rvas, number, characters))
            || {
                let (tick, states) = (MAIN_TICKS.load(Ordering::Relaxed), States::of(entity as usize));
                let mut held = WAIT_IN_A_LOOP.lock().unwrap_or_else(|e| e.into_inner());
                waited_long(&mut held, number, tick, states, || the_group_runs(*base, rvas))
            }
    };
    let (did, wait) = finishes(factory as usize, which.in_a_request, is_whole, || {
        let here = &IN_A_LOOP[usize::from(characters)];
        // SAFETY: it only says which thread this is.
        here.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
        let did = title(factory);
        here.store(0, Ordering::Release);
        did
    });
    if !wait.is_empty() {
        let mut left_out = UPDATES_LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
        for number in wait {
            if let Some(entity) = entity_of_number(*base, rvas, pool, number) {
                left_out.add(entity as usize, number, MAIN_TICKS.load(Ordering::Relaxed));
            }
        }
    }
    did
}

extern "system" fn finish_vehicles_detour(factory: u64) -> u64 {
    finishes_what_is_whole(&VEHICLES_MADE, false, factory)
}

extern "system" fn finish_characters_detour(factory: u64) -> u64 {
    finishes_what_is_whole(&CHARACTERS_MADE, true, factory)
}

/// Hooks the two loops. False: one of them could not be, and none of them is to be counted on.
fn hook_the_finishing(base: u64, rvas: &RvaTable) -> bool {
    fn one<const N: usize>(base: u64, rvas: &RvaTable, which: &'static Finishing<N>, detour: usize) -> bool {
        let rva = rvas.leonida_rva(which.key.name);
        let mut slot = which.hook.lock().unwrap_or_else(|e| e.into_inner());
        rva != 0 && install_inline_hook_n((base + rva) as usize, &which.key, detour, &mut slot, &which.title).is_ok()
    }
    let _ = FINISHES_IN.set((base, rvas.clone()));
    one(base, rvas, &VEHICLES_MADE, finish_vehicles_detour as *const () as usize)
        && one(base, rvas, &CHARACTERS_MADE, finish_characters_detour as *const () as usize)
}

/// Hooks the loops, at the first step of a session; `LEONIDA_ONLINE_FORCED_UPDATES=1` leaves it all as the title has it. The
/// update itself is left out, as before, only where the loops are not where the table says, or with `0`, to compare.
fn ensure_update_entity_now_hook(base: u64, rvas: &RvaTable) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let asked = std::env::var("LEONIDA_ONLINE_FORCED_UPDATES").unwrap_or_default();
        if asked.trim() == "1" {
            tracing::info!("online: the update of one entity is left as the title has it (LEONIDA_ONLINE_FORCED_UPDATES=1)");
            return;
        }
        if asked.trim() != "0" && hook_the_finishing(base, rvas) {
            tracing::info!("online: what the title makes is finished once it is whole");
            LEFT_OUT.store(false, Ordering::Release);
        }
        let rva = rvas.leonida_rva("update_entity_now");
        if rva == 0 {
            return;
        }
        let mut slot = UPDATE_NOW_HOOK.lock().unwrap_or_else(|e| e.into_inner());
        let detour = update_entity_now_detour as *const () as usize;
        let at = (base + rva) as usize;
        if install_inline_hook_n(at, &UPDATE_ENTITY_NOW_PROLOGUE, detour, &mut slot, &UPDATE_NOW_TRAMP).is_ok() {
            if LEFT_OUT.load(Ordering::Acquire) {
                tracing::warn!("online: no entity is updated alone in a session: one may be met half made");
            }
        }
    });
}

/// Whether that update is left out: only where the loops could not be hooked, or to compare.
static LEFT_OUT: AtomicBool = AtomicBool::new(true);

/// In what the update takes first, the group of tasks; in the group, the tasks left to run (0: it is not running).
const UPDATE_GROUP: usize = 0x3960;
const GROUP_LEFT: usize = 0x48;

/// Whether the group of `entities` is running.
fn entities_are_updated_now(entities: usize) -> bool {
    trainer::safe_read::<usize>(entities + UPDATE_GROUP)
        .filter(|&group| group > 0x10000)
        .and_then(|group| trainer::safe_read::<u32>(group + GROUP_LEFT))
        .is_some_and(|left| left != 0)
}

/// `LEONIDA_ONLINE_UPDATES_TOLD=1`: the log says each time the title asks for that update.
fn updates_are_told() -> bool {
    static TOLD: OnceLock<bool> = OnceLock::new();
    *TOLD.get_or_init(|| switched("LEONIDA_ONLINE_UPDATES_TOLD", "1"))
}

/// The title has one entity brought to its state at once. In a loop that is not to be: said each time. For one that is made
/// at once it is; how often, and how often the group ran at that moment, is said now and then.
extern "system" fn update_entity_now_detour(entities: u64, entity: u64, info: u64) -> u64 {
    static AT_ONCE: AtomicU32 = AtomicU32::new(0);
    static OUTSIDE: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    let left_out = LEFT_OUT.load(Ordering::Acquire);
    if !crate::coop::is_active() {
        return update_entity_now_or_not(entities, entity, info, left_out);
    }
    // SAFETY: it only says which thread this is.
    let thread = unsafe { GetCurrentThreadId() };
    let runs = entities_are_updated_now(entities as usize);
    let others = AT_ONCE.fetch_add(1, Ordering::AcqRel);
    let what = || {
        let kind = trainer::safe_read::<u8>(entity as usize + ENTITY_KIND);
        let done = if left_out { "left out" } else { "let through" };
        format!("{done}: {entity:#x}, kind {kind:?} (2 vehicle, 3 character), the group running {runs}, {others} others at it, thread {thread}")
    };
    if !left_out && IN_A_LOOP.iter().any(|l| l.load(Ordering::Acquire) == thread) {
        tracing::warn!("online: a thing that is not whole was finished all the same, {}", what());
    } else {
        let ran = OUTSIDE[1].fetch_add(u32::from(runs), Ordering::Relaxed) + u32::from(runs);
        let n = OUTSIDE[0].fetch_add(1, Ordering::Relaxed) + 1;
        if updates_are_told() {
            tracing::info!("online: an update of one entity, {}", what());
        } else if n.is_power_of_two() {
            tracing::info!("online: {n} things made at once were brought to their state alone so far, the group running for {ran} of them");
        }
    }
    let did = update_entity_now_or_not(entities, entity, info, left_out);
    AT_ONCE.fetch_sub(1, Ordering::AcqRel);
    did
}

/// Whether the title is bringing its things to their state right now. (Yes, where the table does not know.)
fn the_group_runs(base: u64, rvas: &RvaTable) -> bool {
    let at = rvas.leonida_rva("entities_and_their_states");
    at == 0 || trainer::safe_read::<usize>((base + at) as usize).is_some_and(entities_are_updated_now)
}

/// At the beginning of the engine's own update, in a session: whether the group is at work then. The title runs that update
/// among its cheats, and nothing says when that is. Said at the first time it is, and every few minutes.
fn note_the_group(base: u64, rvas: &RvaTable) {
    static LOOKS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    let at = rvas.leonida_rva("entities_and_their_states");
    if at == 0 || !crate::coop::is_active() {
        return;
    }
    let runs = the_group_runs(base, rvas);
    let ran = LOOKS[1].fetch_add(u32::from(runs), Ordering::Relaxed) + u32::from(runs);
    let n = LOOKS[0].fetch_add(1, Ordering::Relaxed) + 1;
    if runs && ran == 1 || n.is_multiple_of(16_384) {
        tracing::info!("online: the title was bringing its things to their state at the beginning of {ran} of {n} updates of ours");
    }
}

/// The engine makes a character at once in a session, and does not have the title make it: said now and then.
fn note_made_at_once(why: &str) {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let n = MADE.fetch_add(1, Ordering::Relaxed) + 1;
    if crate::coop::is_active() && n.is_power_of_two() {
        tracing::warn!("online: {n} characters made at once so far, not by the title's own creation: {why}");
    }
}

fn update_entity_now_or_not(entities: u64, entity: u64, info: u64, left_out: bool) -> u64 {
    if left_out && crate::coop::is_active() {
        if let Some(seen) = updated_entity(entity as usize) {
            let mut left_out = UPDATES_LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
            left_out.add(entity as usize, seen.id, MAIN_TICKS.load(Ordering::Relaxed));
        }
        return 0;
    }
    // SAFETY: set before the hook was placed, to the function as it was.
    let original: UpdateNow = unsafe { std::mem::transmute(UPDATE_NOW_TRAMP.load(Ordering::Acquire)) };
    original(entities, entity, info)
}

/// Looks at the entities left out, once an update of the game.
fn step_updates_left_out(tick: u64) {
    let mut left_out = UPDATES_LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
    if left_out.waiting.is_empty() {
        return;
    }
    if left_out.look(tick, followed_entity) {
        let UpdatesLeftOut { waiting, asked, done, longest, gone, late, unseen } = &*left_out;
        let waiting = waiting.len();
        let things = done + gone + late + waiting as u64;
        tracing::info!(
            "online: {things} things the title made waited for their state so far, for {asked} looks in all: {done} have it, \
             {longest} updates of the game later at most, {waiting} to come, {gone} gone before, {late} not done after \
             {FOLLOWED_FOR}, {unseen} looks not followed"
        );
    }
}

/// What an entity says of itself, if it can be read.
#[derive(Clone, Copy)]
struct UpdatedEntity {
    id: u32,
    has_its_state: bool,
}

fn updated_entity(entity: usize) -> Option<UpdatedEntity> {
    let id = trainer::safe_read::<u32>(entity + UPDATED_ID)?;
    let states = States::of(entity)?;
    // (Asked for none and with none is not there: somebody had it taken away before it had its first.)
    Some(UpdatedEntity { id, has_its_state: states.has != 0 && states.asked == states.has })
}

/// The two states of an entity. This is the one place that reads them, so that nobody has them the wrong way round. Which is
/// which is seen from who writes them in the title: what makes an entity writes the one it was asked for in the second; as
/// it comes to its state the second is copied to the first; and what begins to take it away copies the first to the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct States {
    /// 0: none yet, and no parts.
    has: u16,
    asked: u16,
}

impl States {
    fn of(entity: usize) -> Option<Self> {
        let [has, asked] = trainer::safe_read::<[u16; 2]>(entity + UPDATED_STATES)?;
        Some(Self { has, asked })
    }
}

static UPDATES_LEFT_OUT: Mutex<UpdatesLeftOut> = Mutex::new(UpdatesLeftOut::NONE);

/// The updates left out, and what became of them.
struct UpdatesLeftOut {
    /// Address, id, and the update of the game each was left out in.
    waiting: Vec<(usize, u32, u64)>,
    asked: u64,
    done: u64,
    longest: u64,
    gone: u64,
    late: u64,
    /// Those asked for with [`FOLLOWED`] followed already.
    unseen: u64,
}

impl UpdatesLeftOut {
    const NONE: Self = Self { waiting: Vec::new(), asked: 0, done: 0, longest: 0, gone: 0, late: 0, unseen: 0 };

    fn add(&mut self, entity: usize, id: u32, tick: u64) {
        self.asked += 1;
        if self.waiting.iter().any(|w| (w.0, w.1) == (entity, id)) {
            return;
        }
        if self.waiting.len() < FOLLOWED {
            self.waiting.push((entity, id, tick));
        } else {
            self.unseen += 1;
        }
    }

    /// Takes out those that have their state, are gone, or took too long. Whether that is to be told: at the first, the
    /// second, the fourth... that has it, and at each that took too long.
    fn look(&mut self, tick: u64, read: impl Fn(usize) -> Option<UpdatedEntity>) -> bool {
        let (done, late) = (self.done, self.late);
        let mut waiting = std::mem::take(&mut self.waiting);
        waiting.retain(|&(entity, id, since)| {
            let waited = tick.saturating_sub(since);
            match read(entity) {
                Some(e) if e.id == id && e.has_its_state => {
                    self.done += 1;
                    self.longest = self.longest.max(waited);
                }
                Some(e) if e.id == id && waited < FOLLOWED_FOR => return true,
                Some(e) if e.id == id => self.late += 1,
                _ => self.gone += 1,
            }
            false
        });
        self.waiting = waiting;
        self.late != late || self.done.checked_ilog2() != done.checked_ilog2()
    }
}

#[cfg(test)]
mod leonida_updates_tests {
    use super::*;

    /// A factory of the title's and its requests, where the title has them: (marks, the number of the entity).
    struct Factory {
        own: Box<[u64; 32]>,
        requests: Vec<Box<[u64; 0x200]>>,
        list: Vec<u64>,
    }

    impl Factory {
        fn new(requests: &[(u16, u32)]) -> Self {
            let mut f = Self { own: Box::new([0; 32]), requests: Vec::new(), list: Vec::new() };
            for (marks, number) in requests {
                let mut r = Box::new([0u64; 0x200]);
                let at = r.as_mut_ptr() as usize;
                assert!(trainer::safe_write::<u16>(at + OF_VEHICLES.0, *marks) && trainer::safe_write::<u32>(at + OF_VEHICLES.1, *number));
                f.list.push(at as u64);
                f.requests.push(r);
            }
            let (at, list) = (f.at(), f.list.as_ptr() as u64);
            assert!(trainer::safe_write::<u32>(at + REQUESTS, requests.len() as u32) && trainer::safe_write::<u64>(at + REQUESTS_AT, list));
            f
        }

        fn at(&self) -> usize {
            self.own.as_ptr() as usize
        }

        fn marks(&self) -> Vec<u16> {
            self.list.iter().map(|r| trainer::safe_read::<u16>(*r as usize + OF_VEHICLES.0).unwrap()).collect()
        }

        /// The title's loop, as it is: whatever is ready is finished. One that has not its state would wait there for a group
        /// of tasks that waits for it, for ever; left out, it would be met half made.
        fn finishes(&self, whole: &[u32]) -> u64 {
            for r in &self.list {
                let (marks, number) = (*r as usize + OF_VEHICLES.0, trainer::safe_read::<u32>(*r as usize + OF_VEHICLES.1).unwrap());
                let had = trainer::safe_read::<u16>(marks).unwrap();
                if had & TO_BE_FINISHED != 0 {
                    assert!(whole.contains(&number), "{number}: the title stops here for ever, or goes on with half of it");
                    assert!(trainer::safe_write::<u16>(marks, had & !0xC0 | 0x80));
                }
            }
            7
        }
    }

    #[test]
    fn what_has_not_its_state_is_finished_later_and_the_rest_now() {
        let f = Factory::new(&[(0x43, 1), (0x41, 2), (0x01, 3), (0x40, 4)]);
        let pass = |whole: &[u32]| finishes(f.at(), OF_VEHICLES, |n| whole.contains(&n), || f.finishes(whole));
        assert_eq!(pass(&[1]), (7, vec![2, 4]));
        assert_eq!(f.marks(), [0x83, 0x41, 0x01, 0x40], "those that wait are as they were");
        assert_eq!(pass(&[1, 4]), (7, vec![2]));
        assert_eq!(pass(&[1, 2, 4]), (7, vec![]));
        assert_eq!(f.marks(), [0x83, 0x81, 0x01, 0x80]);
        assert_eq!(trainer::safe_read::<u8>(f.at() + GONE_OVER_BY), Some(0));
        // Nothing asked for, and a list that is not there.
        assert_eq!(finishes(Factory::new(&[]).at(), OF_VEHICLES, |_| false, || 5), (5, vec![]));
        assert_eq!(finishes(0, OF_VEHICLES, |_| false, || 5), (5, vec![]));
    }

    #[test]
    fn a_request_taken_back_meanwhile_is_not_marked_again() {
        let f = Factory::new(&[(0x40, 1), (0x40, 2), (0x40, 3)]);
        // Whoever asked takes the first back, and its place in memory is another's; the last leaves the list.
        let (_, wait) = finishes(f.at(), OF_VEHICLES, |_| false, || {
            assert_eq!(trainer::safe_read::<u8>(f.at() + GONE_OVER_BY), Some(1), "somebody goes over the list");
            assert!(trainer::safe_write::<u32>(f.list[0] as usize + OF_VEHICLES.1, 9));
            u64::from(trainer::safe_write::<u32>(f.at() + REQUESTS, 2))
        });
        assert_eq!((wait, f.marks()), (vec![1, 2, 3], vec![0, 0x40, 0]));
    }

    #[test]
    fn an_entity_is_whole_with_its_state_and_nobody_at_it() {
        let (mut entity, mut part) = ([0u8; 0x100], [0u8; 0x160]);
        let mut whole = |states: [u8; 2], marks: Option<u8>| {
            (entity[UPDATED_STATES], entity[UPDATED_STATES + 2]) = (states[0], states[1]);
            part[IN_THE_WORLD] = marks.unwrap_or(0) | 0xF0;
            is_made_whole(entity.as_ptr() as usize, marks.map(|_| part.as_ptr() as usize))
        };
        assert_eq!([whole([5, 5], None), whole([5, 6], None)], [true, false]);
        // New; and new as somebody had it taken away: the same two, and nothing there.
        assert_eq!([whole([0, 5], None), whole([0, 0], None), whole([0, 0], Some(BEGUN | DONE))], [false; 3]);
        // A character: not yet in the world, on the way there by another of the title's threads, there.
        assert_eq!([0, BEGUN, BEGUN | DONE].map(|m| whole([5, 5], Some(m))), [true, false, true]);
        assert!(!whole([5, 6], Some(BEGUN | DONE)));
    }

    #[test]
    fn what_never_comes_to_its_state_goes_back_to_the_title() {
        let mut held = Vec::new();
        let on_its_way = Some(States { has: 0, asked: 12 });
        let mut given = |number, tick, runs: bool| waited_long(&mut held, number, tick, on_its_way, || runs);
        assert!((0..FOLLOWED_FOR).all(|tick| !given(7, 10 + tick, false)));
        // Not while the group is at work, whatever it takes; and then at once.
        assert!((0..50).all(|i| !given(7, 10 + FOLLOWED_FOR + i, true)));
        assert!(given(7, 700, false) && !given(8, 700, false), "each by itself");
        // One not seen for as long begins anew: the number may be another's.
        assert!(!given(7, 700 + 2 * FOLLOWED_FOR, false));
        // One that is asked for no state is not given back, however long it waits.
        let none = Some(States { has: 0, asked: 0 });
        assert!((0..5 * FOLLOWED_FOR).all(|tick| !waited_long(&mut held, 9, tick, none, || false)));
    }

    /// The one that is followed counts as done when the loops would finish it, not as soon as it has its state.
    #[test]
    fn a_character_on_the_way_into_the_world_is_still_followed() {
        let t = fake_title::title();
        let ped = t.make(fake_title::Kind::Ped, [10.0, 100.0, 20.0]);
        let car = t.make(fake_title::Kind::Vehicle, [10.0, 100.0, 20.0]);
        let part = part_that_says(fake_title::BASE, &t.table, fake_title::number(ped), true).unwrap();
        assert_eq!(part_that_says(fake_title::BASE, &t.table, fake_title::number(car), false), None);
        let was = trainer::safe_read::<u8>(part + IN_THE_WORLD).unwrap();
        for (marks, whole) in [(0, true), (BEGUN, false), (BEGUN | DONE, true)] {
            assert!(trainer::safe_write::<u8>(part + IN_THE_WORLD, marks));
            assert_eq!(is_made_whole(ped as usize, Some(part)), whole);
        }
        assert!(trainer::safe_write::<u8>(part + IN_THE_WORLD, was));
        assert_eq!(followed_entity(car as usize).map(|e| (e.id, e.has_its_state)), Some((fake_title::number(car), true)));
    }

    #[test]
    fn a_group_runs_while_it_has_tasks_left() {
        let mut group = [0u32; 32];
        let mut entities = vec![0usize; 0x4000 / 8];
        let mut running = |group_at: usize, left: u32| {
            group[GROUP_LEFT / 4] = left;
            entities[UPDATE_GROUP / 8] = if group_at == 1 { group.as_ptr() as usize } else { group_at };
            entities_are_updated_now(entities.as_ptr() as usize)
        };
        assert_eq!([running(1, 617), running(1, 0x8000_0001), running(1, 0)], [true, true, false]);
        assert_eq!([running(0, 617), running(0x7FFF_FFFF_0000, 617)], [false, false]);
        assert!(!entities_are_updated_now(0));
    }

    #[test]
    fn a_number_leads_to_the_entity_that_has_it_and_to_no_other() {
        let mut rvas = RvaTable::default();
        (rvas.pool_storage, rvas.pool_elem_size, rvas.pool_max_count) = (0, 8, 0x10);
        rvas.ped_entity_id = UPDATED_ID as u64;
        let mut entities = vec![0u32; 4 * 0x40];
        let of = |place: u32, given: u32| given << 22 | 2 << 17 | place;
        (0..4).for_each(|i| entities[i * 0x40 + UPDATED_ID / 4] = of(i as u32, 3));
        let pool = [entities.as_ptr() as u64, 0x100, 4];
        let pointer = pool.as_ptr() as u64;
        let found = |number| entity_of_number(&raw const pointer as u64, &rvas, 0, number);
        assert_eq!(found(of(2, 3)), Some(entities.as_ptr() as u64 + 0x200));
        assert_eq!([found(of(2, 4)), found(of(4, 3)), found(u32::MAX)], [None; 3]);
    }

    #[test]
    fn an_entity_left_out_is_followed_until_it_has_its_state() {
        let mut l = UpdatesLeftOut::NONE;
        for (entity, tick) in [(0x1000, 10), (0x2000, 10), (0x2000, 11), (0x3000, 11), (0x4000, 11)] {
            l.add(entity, entity as u32, tick);
        }
        assert_eq!((l.asked, l.waiting.len()), (5, 4), "one asked for twice is followed once");
        let read = |has: &'static [usize]| {
            move |entity: usize| match entity {
                0x3000 => Some(UpdatedEntity { id: 7, has_its_state: true }), // another entity has its place
                _ => Some(UpdatedEntity { id: entity as u32, has_its_state: has.contains(&entity) }),
            }
        };
        assert!(l.look(12, read(&[0x1000])), "the first is told");
        assert_eq!((l.done, l.longest, l.gone, l.late, l.waiting.len()), (1, 2, 1, 0, 2));
        assert!(!l.look(13, read(&[])), "nothing new, nothing told");
        assert!(l.look(14, read(&[0x2000])));
        assert_eq!((l.done, l.longest, l.waiting.len()), (2, 4, 1));
        assert!(!l.look(610, read(&[])));
        assert!(l.look(611, read(&[])), "one that never comes to its state is told");
        assert_eq!((l.done, l.gone, l.late, l.waiting.len()), (2, 1, 1, 0));
        (0..FOLLOWED + 3).for_each(|i| l.add(0x1_0000 + i, 1, 700));
        assert_eq!((l.waiting.len(), l.unseen), (FOLLOWED, 3), "those past what is followed are counted");
    }

    #[test]
    fn the_states_are_read_side_by_side_and_no_memory_is_no_entity() {
        let mut entity = [0u8; 0x100];
        entity[UPDATED_ID] = 9;
        entity[UPDATED_STATES] = 0xC;
        let seen = |entity: &[u8]| updated_entity(entity.as_ptr() as usize).map(|e| (e.id, e.has_its_state));
        assert_eq!(seen(&entity), Some((9, false)));
        // The first is the one it has: a new one has none, and is asked for one.
        assert_eq!(States::of(entity.as_ptr() as usize), Some(States { has: 0xC, asked: 0 }));
        entity[UPDATED_STATES + 2] = 0xC;
        assert_eq!(seen(&entity), Some((9, true)));
        assert!(updated_entity(0).is_none());
    }

    /// The place in the player's title: `LEONIDA_TITLE_EXE` names it (it is only read).
    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_function_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let rva = RvaTable::leonida_embedded().leonida_rva("update_entity_now");
        assert_eq!(place_hook_tests::in_file(&file, rva, &UPDATE_ENTITY_NOW_PROLOGUE), Ok(()));
        let table = RvaTable::leonida_embedded();
        assert_eq!(place_hook_tests::in_file(&file, table.leonida_rva("finish_vehicles"), &VEHICLES_MADE.key), Ok(()));
        assert_eq!(place_hook_tests::in_file(&file, table.leonida_rva("finish_characters"), &CHARACTERS_MADE.key), Ok(()));
    }
}
