// A friend under a parachute: included into `hook.rs`. Written for Leonida.
//
// The title has characters of its own follow their leader out of an aeroplane: any of them can be told to jump, to open and
// where to steer, and makes the parachute, its opening and its landing by itself. So a friend's character is told to jump
// when they do, opens when theirs is open and steers to where they are going. Where it is, is seen to by the fall
// (`leonida_fall.rs`): it is given its player's speed.
//
// How a player is in the air is told beside how they look (`leonida-mp`'s `looks.rs`), as the title says it of its own.

use menyoo_mp_proto::looks::{AIR_FREE, AIR_LOST, AIR_NONE, AIR_OPEN, AIR_OPENS};

/// `LEONIDA_ONLINE_PARACHUTE=0`: a friend falls without one, and this player's is not told.
fn parachutes_are_shown() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LEONIDA_ONLINE_PARACHUTE").map_or(true, |v| v.trim() != "0"))
}

const PARACHUTE_STATE: PrologueKey<34> = PrologueKey::new("ped_parachute_state", 0x5044_c8b5_d837_acac);
const TASK_PARACHUTE: PrologueKey<34> = PrologueKey::new("task_parachute", 0x2c0d_d924_0c98_c8a3);
const FREE_FALL: PrologueKey<34> = PrologueKey::new("ped_set_free_fall", 0xdfae_22a4_c01b_5bd4);
const OPEN_PARACHUTE: PrologueKey<34> = PrologueKey::new("ped_open_parachute", 0xcb61_3219_09c1_f3e2);
const PARACHUTE_TARGET: PrologueKey<34> = PrologueKey::new("parachute_target", 0x0eae_4243_7552_ab2c);
const WEARS_PARACHUTE: PrologueKey<34> = PrologueKey::new("ped_wears_parachute", 0x9b20_84bf_b604_ef2b);
const PUT_ON_PARACHUTE: PrologueKey<34> = PrologueKey::new("ped_put_on_parachute", 0xf28c_0d04_e9f0_88cc);
const CARRIED_BY: PrologueKey<34> = PrologueKey::new("entity_carried_by", 0x2998_6e26_e0b0_4a1f);
const TAKE_OFF_PARACHUTE: PrologueKey<34> = PrologueKey::new("ped_take_off_parachute", 0x0eb9_bf6b_d3af_7927);
const WORN_PART: PrologueKey<34> = PrologueKey::new("ped_worn_part", 0x389e_0799_3bd2_4eea);
/// In the part of a character with what it wears: marks, the first of which has its parachute made to be seen; which sorts
/// of parachute it has; and the numbers of the one that opens and of the pack on its back, once each is there.
const WORN_MARKS: u64 = 0x10;
const PACK_IS_SHOWN: u32 = 1;
const WORN_SORTS: u64 = 0x7C;
const WORN_OPEN: u64 = 0x90;
const WORN_PACK: u64 = 0xA8;
const NOTHING_THERE: u32 = 0x1_FFFF;
/// Where the title has the functions of that task: what a task found is one of begins with it.
const PARACHUTE_TASK: &str = "parachute_task_table";

/// In the part of a character with its tasks: those it does now; and the number of the parachute's among them.
const TASKS_NOW: u64 = 0x660;
const IS_PARACHUTING: u32 = 0x44;
/// For as long as nobody says otherwise. (The title's scripts have a parachute opened for a moment, and say so again and
/// again: it is there only once it is loaded.)
const FOR_GOOD: u16 = 0xFFFF;
/// The sort the title lends its own characters for a jump, those who follow their leader and those its scripts have jump. It
/// is counted nowhere, and taken off them again once they stand; the player's own is another.
const LENT_SORT: u32 = 8;

/// The title's calls for it.
#[derive(Clone, Copy)]
struct AirCalls {
    /// -1 without one, 0 falling free, 1 opening, 2 open, 3 lost: of a character that has tasks.
    state: extern "system" fn(u64) -> i32,
    tasks_of: extern "system" fn(u32) -> u64,
    find: extern "system" fn(u64, u32) -> u64,
    jump: extern "system" fn(*const trainer::ScriptHandle),
    free: extern "system" fn(u64, u8, u16),
    open: extern "system" fn(u64, u8, u16),
    /// `(the task, whom to follow or 0, where to)`.
    steer: extern "system" fn(u64, u64, *const trainer::Vec4A),
    /// Whether the character of this number has a parachute on its back.
    wears: extern "system" fn(u32) -> u8,
    /// `(the character, whether another it has goes first, its looks or 0 for the usual, which)`.
    put_on: extern "system" fn(u64, u8, u32, u32),
    /// What the character of this number hangs on, or 0.
    carried_by: extern "system" fn(u32) -> u64,
    worn: extern "system" fn(u32) -> u64,
    /// `(the character, 1)`: as the title does it itself, wherever a jump is over.
    take_off: extern "system" fn(u64, u8),
    table: u64,
}

impl AirCalls {
    fn find(base: u64, rvas: &RvaTable) -> Option<Self> {
        let place = |name: &str| Some(rvas.leonida_rva(name)).filter(|rva| *rva != 0).map(|rva| base + rva);
        let at = |key: &PrologueKey<34>| {
            let at = place(key.name)? as usize;
            let known = cfg!(test) || trainer::safe_read::<[u8; 34]>(at).is_some_and(|code| key.matches(&code));
            if !known {
                tracing::warn!("online: {}: other code there; no parachutes are shown", key.name);
            }
            known.then_some(at)
        };
        // SAFETY: the title's own functions, the first bytes of each just compared; or those of the tests.
        unsafe {
            Some(Self {
                state: std::mem::transmute::<usize, extern "system" fn(u64) -> i32>(at(&PARACHUTE_STATE)?),
                tasks_of: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(at(&TASKS_OF)?),
                find: std::mem::transmute::<usize, extern "system" fn(u64, u32) -> u64>(at(&FIND_TASK)?),
                jump: std::mem::transmute::<usize, extern "system" fn(*const trainer::ScriptHandle)>(at(&TASK_PARACHUTE)?),
                free: std::mem::transmute::<usize, extern "system" fn(u64, u8, u16)>(at(&FREE_FALL)?),
                open: std::mem::transmute::<usize, extern "system" fn(u64, u8, u16)>(at(&OPEN_PARACHUTE)?),
                steer: std::mem::transmute::<usize, extern "system" fn(u64, u64, *const trainer::Vec4A)>(at(&PARACHUTE_TARGET)?),
                wears: std::mem::transmute::<usize, extern "system" fn(u32) -> u8>(at(&WEARS_PARACHUTE)?),
                put_on: std::mem::transmute::<usize, extern "system" fn(u64, u8, u32, u32)>(at(&PUT_ON_PARACHUTE)?),
                carried_by: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(at(&CARRIED_BY)?),
                worn: std::mem::transmute::<usize, extern "system" fn(u32) -> u64>(at(&WORN_PART)?),
                take_off: std::mem::transmute::<usize, extern "system" fn(u64, u8)>(at(&TAKE_OFF_PARACHUTE)?),
                table: place(PARACHUTE_TASK)?,
            })
        }
    }

    #[cfg(not(test))]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        static FOUND: std::sync::OnceLock<Option<AirCalls>> = std::sync::OnceLock::new();
        *FOUND.get_or_init(|| Self::find(base, rvas))
    }

    #[cfg(test)]
    fn of(base: u64, rvas: &RvaTable) -> Option<Self> {
        Self::find(base, rvas)
    }

    /// What a character does now; none has it that has no tasks, and the title does not look.
    fn tasks(&self, rvas: &RvaTable, ped: u64) -> Option<u64> {
        let number = trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).filter(|n| *n != 0)?;
        let part = Some((self.tasks_of)(number)).filter(|part| *part > 0x10000)?;
        trainer::safe_read::<u64>((part + TASKS_NOW) as usize).filter(|tasks| *tasks > 0x10000)
    }

    /// How a character is in the air, as it is told.
    fn air_of(&self, rvas: &RvaTable, ped: u64) -> u8 {
        if self.tasks(rvas, ped).is_none() {
            return AIR_NONE;
        }
        match (self.state)(ped) {
            0 => AIR_FREE,
            1 => AIR_OPENS,
            2 => AIR_OPEN,
            3 => AIR_LOST,
            _ => AIR_NONE,
        }
    }

    fn number_of(rvas: &RvaTable, ped: u64) -> Option<u32> {
        trainer::safe_read::<u32>((ped + rvas.ped_entity_id) as usize).filter(|n| *n != 0)
    }

    fn part_of(&self, rvas: &RvaTable, ped: u64) -> Option<u64> {
        Some((self.worn)(Self::number_of(rvas, ped)?)).filter(|part| *part > 0x10000)
    }

    /// Lends a character a parachute, pack and all, as the title does. That it has one is not enough: the title hangs it on
    /// the one that opens, makes that one for who has the pack on their back, and the pack for who is marked to show it and
    /// is lent one the way that has it made at once. (It had one and no pack in the game: fifteen seconds of free fall.) To
    /// be asked again costs nothing while the pack is loaded.
    fn lends_one(&self, rvas: &RvaTable, ped: u64) {
        if self.part_of(rvas, ped).is_none() {
            (self.put_on)(ped, 0, 0, LENT_SORT); // (The part is made with the first.)
        }
        let Some(part) = self.part_of(rvas, ped) else { return };
        let at = (part + WORN_MARKS) as usize;
        if let Some(marks) = trainer::safe_read::<u32>(at).filter(|marks| marks & PACK_IS_SHOWN == 0) {
            trainer::safe_write::<u32>(at, marks | PACK_IS_SHOWN);
        }
        if !self.worn_by(rvas, ped).pack {
            (self.put_on)(ped, 1, 0, LENT_SORT);
        }
    }

    fn worn_by(&self, rvas: &RvaTable, ped: u64) -> Worn {
        let there = |at: u64| {
            let number = self.part_of(rvas, ped).and_then(|part| trainer::safe_read::<u32>((part + at) as usize));
            number.is_some_and(|n| n & NOTHING_THERE != NOTHING_THERE)
        };
        Worn { pack: there(WORN_PACK), canopy: there(WORN_OPEN) }
    }

    /// For the log: how far the title is with it.
    fn how_far(&self, rvas: &RvaTable, ped: u64) -> String {
        let worn = self.worn_by(rvas, ped);
        let there = |is: bool| if is { "there" } else { "not there" };
        let word = |at: u64| self.part_of(rvas, ped).and_then(|part| trainer::safe_read::<u32>((part + at) as usize)).unwrap_or(0);
        let task = self.tasks(rvas, ped).map_or(0, |tasks| (self.find)(tasks, IS_PARACHUTING));
        let wears = Self::number_of(rvas, ped).is_some_and(|number| (self.wears)(number) != 0);
        format!(
            "wears one: {wears}, of sort {:#x}, marks {:#x}; pack {}, parachute {}; the title is {} it",
            word(WORN_SORTS),
            word(WORN_MARKS),
            there(worn.pack),
            there(worn.canopy),
            if task > 0x10000 { "at" } else { "not at" },
        )
    }

    /// Has a character under a parachute steer to a place.
    fn steers_to(&self, rvas: &RvaTable, ped: u64, to: [f32; 3]) {
        let Some(task) = self.tasks(rvas, ped).map(|tasks| (self.find)(tasks, IS_PARACHUTING)) else { return };
        if task > 0x10000 && trainer::safe_read::<u64>(task as usize) == Some(self.table) {
            (self.steer)(task, 0, &trainer::Vec4A([to[0], to[1], to[2], 0.0]));
        }
    }
}

/// What a character has on it by now: the pack, and the parachute that opens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Worn {
    pack: bool,
    canopy: bool,
}

/// The parachute that a character hangs on: it is that which moves, and the character with it. The title hangs it there a
/// moment before it opens.
fn hangs_on(base: u64, rvas: &RvaTable, ped: u64) -> Option<u64> {
    let calls = AirCalls::of(base, rvas).filter(|_| parachutes_are_shown())?;
    if calls.air_of(rvas, ped) == AIR_NONE {
        return None;
    }
    let on = Some((calls.carried_by)(AirCalls::number_of(rvas, ped)?)).filter(|on| *on > 0x10000)?;
    trainer::is_entity_live_in_pool(base, rvas, rvas.object_pool, on).then_some(on)
}

/// How this PC's player is in the air. Asked only from when they fall on, and until they are down.
fn own_air(base: u64, rvas: &RvaTable, ped: u64, on_foot: bool, vz: f32) -> u8 {
    static WAS: AtomicU8 = AtomicU8::new(AIR_NONE);
    let falls = on_foot && (vz < FALLS_FROM_MPS || WAS.load(Ordering::Relaxed) != AIR_NONE);
    let air = match AirCalls::of(base, rvas) {
        Some(calls) if falls && parachutes_are_shown() => calls.air_of(rvas, ped),
        _ => AIR_NONE,
    };
    if WAS.swap(air, Ordering::Relaxed) != air
        && let Some(calls) = AirCalls::of(base, rvas)
    {
        // (What the title does with its own player's is what a friend's character is to have as well.)
        tracing::info!("online: this player: parachute {} ({})", air_name(air), calls.how_far(rvas, ped));
    }
    air
}

/// What a friend's character is told next.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    Jump,
    Open,
    /// Cut away: it falls free again.
    Cut,
    /// Its player is down since long: whatever it still does is stopped.
    Stop,
    /// Its own does not open: it comes down upright beside its player, and does not fall free any longer.
    Upright,
    /// They stand since long, and it still has the pack on its back.
    Off,
}

/// A character with a parachute, or whose player has one.
#[derive(Clone, Copy, Debug)]
struct Canopy {
    peer_id: u32,
    ped: u64,
    /// What it was told last, and when; and how many times it was told something since its player last did another thing.
    told: Option<(Told, u64)>,
    times: u8,
    /// Whether its player's was open by then, if they had one, and since when.
    theirs_open: Option<bool>,
    since_ms: u64,
    /// The pack and the parachute that opens were there at the last update.
    ready: bool,
    upright: bool,
    /// How many times it was told to jump, to open or to cut, in all.
    in_all: u8,
    /// Its player has none since.
    down_ms: Option<u64>,
    steered_ms: u64,
    /// For the log.
    was: u8,
}

/// The same is not told again before this; and no more is told than this until its player does another thing: a character
/// whose jump did not last was told to jump and to open in turn, forty times in half a minute.
const TOLD_AGAIN_MS: u64 = 1_000;
const TOLD_MOST: u8 = 6;
const TOLD_IN_ALL: u8 = 40;
/// Its parachute is open so long after its player's, or it comes down upright without: a body fell free for two hundred
/// metres beside a player who came down slowly. What it lacks may still come: then it is told to jump and to open again.
const OPENS_WITHIN_MS: u64 = 4_000;
/// The title's own landing takes about this long.
const LANDS_MS: u64 = 3_000;
/// Lower than this over the ground nobody is told to jump any more: a character that landed a moment before its player would
/// set off again.
const JUMPS_FROM_M: f32 = 10.0;
/// It steers to where its player is in so many seconds, and is told so this often.
const STEERS_AHEAD_S: f32 = 3.0;
const STEERS_EVERY_MS: u64 = 100;

impl Canopy {
    fn of(peer_id: u32, ped: u64) -> Self {
        let (told, theirs_open, down_ms) = (None, None, None);
        let (ready, upright, times, in_all, since_ms, steered_ms, was) = (false, false, 0, 0, 0, 0, AIR_NONE);
        Self { peer_id, ped, told, times, theirs_open, since_ms, ready, upright, in_all, down_ms, steered_ms, was }
    }

    /// Its player is `theirs`, it is `is` and has `worn` on it; `high`: there is room under them for a jump.
    fn next(&mut self, theirs: u8, is: u8, worn: Worn, high: impl FnOnce() -> bool, now_ms: u64) -> Option<Told> {
        let is_open = |air| matches!(air, AIR_OPENS | AIR_OPEN);
        let theirs_open = (theirs != AIR_NONE).then(|| is_open(theirs));
        let ready = worn.pack && worn.canopy;
        let was_ready = std::mem::replace(&mut self.ready, ready);
        let came = ready && !was_ready && self.in_all < TOLD_IN_ALL;
        if theirs_open != self.theirs_open || came {
            (self.theirs_open, self.told, self.times) = (theirs_open, None, 0);
            (self.since_ms, self.upright) = (now_ms, false);
        }
        let what = if theirs == AIR_NONE {
            let since = *self.down_ms.get_or_insert(now_ms);
            let long = now_ms.saturating_sub(since) >= LANDS_MS;
            if is != AIR_NONE { long.then_some(Told::Stop) } else { (long && worn.pack).then_some(Told::Off) }
        } else {
            self.down_ms = None;
            let late = now_ms.saturating_sub(self.since_ms) >= OPENS_WITHIN_MS && (!ready || self.times >= TOLD_MOST);
            if is_open(theirs) && !is_open(is) && (self.upright || late || self.in_all >= TOLD_IN_ALL) {
                if !std::mem::replace(&mut self.upright, true) {
                    (self.told, self.times) = (None, 0);
                }
                // (One that has just come down, a moment before its player, is left to its landing.)
                (is != AIR_NONE || (self.told.is_none() && high())).then_some(Told::Upright)
            } else {
                match (is_open(theirs), is_open(is)) {
                    _ if is == AIR_NONE => high().then_some(Told::Jump),
                    (true, false) => Some(Told::Open),
                    (false, true) => Some(Told::Cut),
                    _ => None,
                }
            }
        };
        let what = what?;
        let soon = self.told.is_some_and(|(last, at)| last == what && now_ms.saturating_sub(at) < TOLD_AGAIN_MS);
        let moves = matches!(what, Told::Jump | Told::Open | Told::Cut);
        if soon || self.times >= TOLD_MOST || (moves && self.in_all >= TOLD_IN_ALL) {
            return None;
        }
        (self.told, self.times) = (Some((what, now_ms)), self.times + 1);
        self.in_all += u8::from(moves);
        Some(what)
    }
}

static CANOPIES: Mutex<Vec<Canopy>> = Mutex::new(Vec::new());

/// A friend's character does with its parachute what its player does with theirs.
fn glides_with_its_player(base: u64, rvas: &RvaTable, (peer_id, ped): (u32, u64), theirs: u8, f: &Falling, now_ms: u64) {
    let mut all = CANOPIES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|c| c.peer_id != peer_id || c.ped == ped);
    let at = all.iter().position(|c| c.peer_id == peer_id);
    if at.is_none() && theirs == AIR_NONE {
        return;
    }
    let Some(calls) = AirCalls::of(base, rvas) else { return };
    let i = at.unwrap_or_else(|| {
        all.push(Canopy::of(peer_id, ped));
        all.len() - 1
    });
    let (is, worn) = (calls.air_of(rvas, ped), calls.worn_by(rvas, ped));
    let c = &mut all[i];
    if is != c.was {
        let far = calls.how_far(rvas, ped);
        tracing::info!("online: player {peer_id:08x}'s character: parachute {} (theirs: {}; {far})", air_name(is), air_name(theirs));
        c.was = is;
    }
    let under = || worldprobe_raycast_ground(base, rvas, ped, f.to, [0.0, 0.0, -1.0], JUMPS_FROM_M);
    let high = || rvas.fn_worldprobe_raycast_sync == 0 || under().is_none();
    if let Some(what) = c.next(theirs, is, worn, high, now_ms) {
        let times = c.times;
        let far = calls.how_far(rvas, ped);
        tracing::info!("online: player {peer_id:08x}'s character is told: {what:?}, {times} by now (theirs: {}; {far})", air_name(theirs));
        match what {
            Told::Jump => {
                calls.lends_one(rvas, ped);
                if let Some(handle) = get_entity_script_handle(base, rvas, ped) {
                    (calls.jump)(&handle);
                    // (The title's command has it opened at once.)
                    (calls.open)(ped, 0, FOR_GOOD);
                }
            }
            Told::Open => {
                calls.lends_one(rvas, ped);
                (calls.open)(ped, 1, FOR_GOOD);
            }
            Told::Cut => (calls.open)(ped, 0, FOR_GOOD),
            Told::Off => (calls.take_off)(ped, 1),
            Told::Stop | Told::Upright => {
                (calls.free)(ped, 0, FOR_GOOD);
                (calls.open)(ped, 0, FOR_GOOD);
                if rvas.fn_clear_ped_tasks != 0 {
                    // SAFETY: the title's own task clear, called on the game's thread.
                    let clear: extern "system" fn(u64) =
                        unsafe { std::mem::transmute((base + rvas.fn_clear_ped_tasks) as usize) };
                    clear(ped);
                }
            }
        }
    }
    if is != AIR_NONE && theirs != AIR_NONE && now_ms.saturating_sub(c.steered_ms) >= STEERS_EVERY_MS {
        c.steered_ms = now_ms;
        calls.steers_to(rvas, ped, std::array::from_fn(|i| f.to[i] + f.vel[i] * STEERS_AHEAD_S));
    }
    if is == AIR_NONE && theirs == AIR_NONE && (!worn.pack || c.times >= TOLD_MOST) {
        all.swap_remove(i);
    }
}

fn air_name(air: u8) -> &'static str {
    ["none", "free fall", "opening", "open", "lost"].get(usize::from(air)).copied().unwrap_or("?")
}

fn forget_canopies() {
    CANOPIES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod leonida_parachute_tests {
    use super::fake_title::{self, BASE, Did, Kind, title};
    use super::*;

    const FRIEND: u32 = 0x5041_0001;
    const READY: Worn = Worn { pack: true, canopy: true };
    const BARE: Worn = Worn { pack: false, canopy: false };

    #[test]
    fn it_is_told_what_its_player_does_and_not_at_every_update() {
        let mut canopy = Canopy::of(1, 2);
        let mut next = |theirs, is, now_ms| canopy.next(theirs, is, READY, || true, now_ms);
        assert_eq!(next(AIR_FREE, AIR_NONE, 1_000), Some(Told::Jump));
        assert_eq!(next(AIR_FREE, AIR_NONE, 1_900), None, "it may take a moment");
        assert_eq!(next(AIR_FREE, AIR_NONE, 2_000), Some(Told::Jump), "told again");
        assert_eq!(next(AIR_FREE, AIR_FREE, 2_100), None);
        // Theirs opens; then it is open here as well.
        assert_eq!(next(AIR_OPENS, AIR_FREE, 3_000), Some(Told::Open));
        assert_eq!([AIR_OPENS, AIR_OPEN].map(|is| next(AIR_OPEN, is, 3_100)), [None, None]);
        // They cut it, and open again.
        assert_eq!(next(AIR_FREE, AIR_OPEN, 5_000), Some(Told::Cut));
        assert_eq!(next(AIR_OPEN, AIR_FREE, 5_500), Some(Told::Open), "another thing is told at once");
        // They are down: it lands by itself, and is stopped if it does not; and then the pack comes off.
        assert_eq!(next(AIR_NONE, AIR_OPEN, 9_000), None);
        assert_eq!(next(AIR_NONE, AIR_OPEN, 11_999), None);
        assert_eq!(next(AIR_NONE, AIR_OPEN, 12_000), Some(Told::Stop));
        assert_eq!(next(AIR_NONE, AIR_NONE, 12_016), Some(Told::Off));
        // (One whose pack the title took off by itself is told nothing.)
        let mut canopy = Canopy::of(1, 2);
        assert!((0..20_000).all(|ms| canopy.next(AIR_NONE, AIR_NONE, BARE, || true, ms).is_none()));
    }

    #[test]
    fn one_that_cannot_is_not_asked_for_ever() {
        for worn in [READY, BARE] {
            let told = |high: bool| {
                let mut c = Canopy::of(1, 2);
                let mut next = |ms: u64| c.next(AIR_OPEN, AIR_NONE, worn, || high, 1_000 + ms);
                (0..60_000u64).step_by(16).filter_map(|ms| next(ms)).collect::<Vec<_>>()
            };
            assert!(told(false).is_empty(), "it landed a moment before its player");
            let told = told(true);
            // (And in the end that it comes down as it is.)
            let (last, before) = told.split_last().unwrap();
            assert!(*last == Told::Upright && before.iter().all(|what| *what == Told::Jump), "{told:?}");
            assert!((4..=usize::from(TOLD_MOST)).contains(&before.len()), "{told:?}");
        }
    }

    /// What was seen in the title: its player's is open, its own never opens. It does not fall free beside them for longer
    /// than it takes to know; one that opens in time is left alone, and one that lacked something is told again once that is
    /// there.
    #[test]
    fn one_whose_parachute_does_not_open_comes_down_upright() {
        let mut c = Canopy::of(1, 2);
        let mut next = |is, worn, ms| c.next(AIR_OPEN, is, worn, || true, 1_000 + ms);
        assert_eq!(next(AIR_FREE, BARE, 0), Some(Told::Open));
        assert!((1..OPENS_WITHIN_MS).all(|ms| next(AIR_FREE, BARE, ms) != Some(Told::Upright)));
        assert_eq!(next(AIR_FREE, BARE, OPENS_WITHIN_MS), Some(Told::Upright));
        assert!((4_001..30_000).all(|ms| next(AIR_NONE, BARE, ms).is_none()), "and is not told to jump again");
        assert!(next(AIR_NONE, Worn { pack: true, canopy: false }, 30_000).is_none());
        assert_eq!(next(AIR_NONE, READY, 30_016), Some(Told::Jump), "now it can");
        assert_eq!(next(AIR_FREE, READY, 30_032), Some(Told::Open));
        assert!((30_048..60_000).all(|ms| next(AIR_OPEN, READY, ms).is_none()));
    }

    /// What was seen in the title: the jump takes at once and is over two thirds of a second later, again and again.
    #[test]
    fn one_whose_jump_does_not_last_is_told_a_few_times_and_no_more() {
        let (mut c, mut jumped, mut told) = (Canopy::of(1, 2), None, Vec::new());
        for ms in (0..24_000u64).step_by(16) {
            let is = match jumped {
                Some(at) if (50..650).contains(&(ms - at)) => AIR_FREE,
                _ => AIR_NONE,
            };
            if let Some(what) = c.next(AIR_OPEN, is, READY, || true, 1_000 + ms) {
                told.push(what);
                jumped = if what == Told::Jump { Some(ms) } else { jumped };
            }
        }
        // (Six, and then once that it comes down as it is.)
        assert_eq!(told.len(), usize::from(TOLD_MOST) + 1, "{told:?}");
        assert_eq!(told[..4], [Told::Jump, Told::Open, Told::Jump, Told::Open]);
        assert_eq!(told.last(), Some(&Told::Upright));
        // Its player cuts theirs: that is another thing.
        assert_eq!(c.next(AIR_FREE, AIR_NONE, READY, || true, 30_000), Some(Told::Jump));
    }

    /// Whatever comes and goes, there is an end to it: a title that makes and takes the parachute again and again, and a
    /// player who opens and cuts for ten minutes.
    #[test]
    fn there_is_an_end_to_what_one_is_told() {
        for theirs in [[AIR_OPEN, AIR_OPEN], [AIR_OPEN, AIR_FREE]] {
            let mut c = Canopy::of(1, 2);
            let told = (0..600_000u64).step_by(16).filter_map(|ms| {
                let (turn, worn) = ((ms / 700 % 2) as usize, if ms / 300 % 2 == 0 { READY } else { BARE });
                c.next(theirs[turn], AIR_NONE, worn, || true, 1_000 + ms)
            });
            let told: Vec<_> = told.collect();
            assert_eq!(told.iter().filter(|what| **what != Told::Upright).count(), 40, "{told:?}");
        }
    }

    /// The parachute a character hangs on is what is moved, by as much as the character is to be.
    #[test]
    fn who_hangs_on_a_parachute_is_moved_with_it() {
        let mut t = title();
        t.has_parachutes();
        let ped = t.make(Kind::Ped, [10.0, 0.0, 100.0]);
        let canopy = t.make(Kind::Object, [10.0, 0.5, 106.0]);
        let (is, to) = ([10.0, 0.0, 100.0], [12.0, 0.0, 97.0]);
        let moved = |t: &fake_title::Title| match t.did()[..] {
            [Did::Moved(who, at)] => (who, at.map(|v| (v * 100.0).round() / 100.0)),
            ref other => panic!("{other:?}"),
        };
        fake_title::set_air(ped, AIR_FREE);
        moves_to(BASE, &t.table, ped, is, to);
        assert_eq!(moved(&t), (ped, to), "it hangs on nothing yet");
        fake_title::hang(ped, canopy);
        for air in [AIR_FREE, AIR_OPENS, AIR_OPEN] {
            fake_title::set_place(canopy, [10.0, 0.5, 106.0]);
            fake_title::set_air(ped, air);
            moves_to(BASE, &t.table, ped, is, to);
            assert_eq!(moved(&t), (canopy, [12.0, 0.5, 103.0]));
        }
        fake_title::set_air(ped, AIR_NONE);
        assert_eq!(hangs_on(BASE, &t.table, ped), None, "it is down");
        // (What it hangs on is gone.)
        fake_title::set_air(ped, AIR_OPEN);
        fake_title::remove(canopy);
        assert_eq!(hangs_on(BASE, &t.table, ped), None);
    }

    /// What is being made or taken away has no body to move, whether it is the character or what it hangs on.
    #[test]
    fn who_is_being_taken_away_is_not_moved() {
        let mut t = title();
        t.has_parachutes();
        let ped = t.make(Kind::Ped, [10.0, 0.0, 100.0]);
        let canopy = t.make(Kind::Object, [10.0, 0.5, 106.0]);
        fake_title::hang(ped, canopy);
        for (torn, air) in [(ped, AIR_FREE), (canopy, AIR_OPEN)] {
            fake_title::set_air(ped, air);
            let body = (torn + t.table.entity_ph_inst) as usize;
            let was = trainer::safe_read::<u64>(body).unwrap();
            for (at, moved) in [(was, 1), (0x7FFF_0000_0000, 0), (was, 1)] {
                assert!(trainer::safe_write::<u64>(body, at));
                moves_to(BASE, &t.table, ped, [10.0, 0.0, 100.0], [12.0, 0.0, 97.0]);
                assert_eq!(t.did().iter().filter(|d| matches!(d, Did::Moved(..))).count(), moved);
            }
        }
    }

    /// What became of a jump: what the title did with its parachute and when; for how long the character fell free while its
    /// player hung under an open one; how long its own was open; and how far off its player it was at most, from a second on.
    #[derive(Debug)]
    struct Jump {
        did: Vec<(u64, &'static str)>,
        free_beside_ms: u64,
        open_ms: u64,
        off_m: f32,
    }

    /// The engine's own code for a friend's character, from two hundred metres to the ground, at `fps` updates a second: they
    /// fall free for three seconds, open, pull it up, cut it, open again and land. `is_such` says what the title is like.
    fn jump(fps: u64, is_such: impl FnOnce(&fake_title::Title)) -> Jump {
        let mut t = title();
        t.can_walk();
        t.has_parachutes();
        is_such(&t);
        FALLS.lock().unwrap().clear();
        forget_canopies();
        t.player([80.0, 100.0, 21.0]);
        t.ground(Some(20.0));
        let ped = t.make(Kind::Ped, [100.0, 100.0, 221.0]);
        fake_title::set_speed_of(ped, [0.0; 3]);
        t.did();
        let mut z = 221.0f32;
        let mut went = Jump { did: Vec::new(), free_beside_ms: 0, open_ms: 0, off_m: 0.0 };
        for tick in 1..32 * fps {
            let ms = tick * 1_000 / fps;
            let (air, vz) = match ms {
                0..3_000 => (AIR_FREE, -30.0),
                3_000..4_000 => (AIR_OPENS, -12.0),
                4_000..6_000 => (AIR_OPEN, -6.0),
                // (They pull it up: they hardly come down at all.)
                6_000..8_500 => (AIR_OPEN, -0.4),
                8_500..12_000 => (AIR_OPEN, -6.0),
                12_000..13_000 => (AIR_FREE, -12.0),
                _ if z > 21.0 => (AIR_OPEN, -6.0),
                _ => (AIR_NONE, 0.0),
            };
            z = (z + vz / fps as f32).max(21.0);
            crate::coop::leonida_air_said(FRIEND, air);
            HERE_IS_MS.store(50_000 + ms, Ordering::SeqCst);
            let (to, vel) = ([100.0, 100.0, z], [0.0, 0.0, vz]);
            drive_coop_peer_ped_locomotion(
                BASE, &t.table, FRIEND, ped, to, 0.0, vel, 0, 0, [0.0; 3], 0, tick, 1.0 / fps as f32,
            );
            fake_title::falls_for(ped, 1.0 / fps as f32, |_| 21.0);
            went.did.extend(t.did().into_iter().filter_map(|did| if let Did::Air(what) = did { Some((ms, what)) } else { None }));
            let theirs_is_open = matches!(air, AIR_OPENS | AIR_OPEN);
            match fake_title::air(ped) {
                AIR_FREE if theirs_is_open => went.free_beside_ms += 1_000 / fps,
                AIR_OPENS | AIR_OPEN => went.open_ms += 1_000 / fps,
                _ => {}
            }
            if air != AIR_NONE {
                assert!(!FALLS.lock().unwrap().is_empty(), "{ms} ms: it still flies");
                assert_eq!(fake_title::afresh(), 0, "{ms} ms: put somewhere the way that begins it anew: {went:?}");
                went.off_m = went.off_m.max(if ms > 1_000 { (fake_title::place(ped)[2] - z).abs() } else { 0.0 });
            }
        }
        assert!((fake_title::place(ped)[2] - 21.0).abs() < 0.35, "it is down: {went:?}");
        let to = fake_title::steered(ped);
        assert!((to[0] - 100.0).abs() < 0.01 && to[2] < 60.0, "to where they are going: {to:?}");
        assert!(CANOPIES.lock().unwrap().is_empty(), "{went:?}");
        HERE_IS_MS.store(0, Ordering::SeqCst);
        crate::coop::leonida_air_said(FRIEND, AIR_NONE);
        FALLS.lock().unwrap().clear();
        went
    }

    impl Jump {
        fn words(&self) -> Vec<&'static str> {
            self.did.iter().map(|did| did.1).collect()
        }

        fn when(&self, what: &str) -> u64 {
            self.did.iter().find(|did| did.1 == what).unwrap_or_else(|| panic!("{what}: {self:?}")).0
        }
    }

    #[test]
    fn a_friend_jumps_opens_cuts_and_lands() {
        for fps in [60, 20] {
            let went = jump(fps, |_| {});
            println!("{fps} a second: {went:?}");
            let all = ["is lent one", "jumps", "opens", "is cut", "opens", "lands", "is taken off"];
            assert_eq!(went.words(), all, "{went:?}");
            assert!(went.when("opens") - 3_000 <= 200 && went.when("is cut") - 12_000 <= 60, "{went:?}");
            // (No more off than they fall in one update, at thirty metres a second, and a hand.)
            assert!(went.free_beside_ms <= 400 && went.off_m < 30.0 / fps as f32 + 0.2, "{went:?}");
            assert!(went.when("is taken off") - went.when("lands") <= 4_000, "{went:?}");
        }
    }

    /// The ways in which the title may not do at once what it is told.
    #[test]
    fn it_opens_whatever_takes_its_time() {
        // Each takes nearly two seconds to load, one after the other, and theirs opens after three.
        let went = jump(60, |_| fake_title::loads_a_parachute_in(1_800.0));
        assert!(went.when("opens") < 4_000, "{went:?}");
        // They take so long that it comes down upright by then: it opens once they are there.
        let went = jump(60, |_| fake_title::loads_a_parachute_in(3_900.0));
        assert!((7_800..8_000).contains(&went.when("opens")), "{went:?}");
        assert!(went.free_beside_ms <= 8_000 && went.words().contains(&"stops"), "{went:?}");
        // The first two jumps are over by themselves, as was seen.
        let went = jump(60, |_| fake_title::ends_jumps(2));
        assert!(went.when("opens") < 5_000 && went.open_ms > 10_000, "{went:?}");
        // Nothing takes the speed it is given: it is taken along by hand, under the parachute by the parachute.
        let went = jump(60, |_| fake_title::takes_speed(false));
        assert!(went.when("opens") - 3_000 <= 200 && went.open_ms > 10_000 && went.off_m < 1.5, "{went:?}");
    }

    /// A title that makes no pack at all: nobody falls free for two hundred metres beside a player who comes down slowly.
    #[test]
    fn without_a_pack_it_comes_down_upright() {
        let went = jump(60, |_| fake_title::makes_packs(false));
        assert!(!went.words().contains(&"opens") && went.open_ms == 0, "{went:?}");
        // (Four seconds each time theirs is open, and theirs is so twice.)
        assert!(went.free_beside_ms <= 8_400 && went.off_m < 1.5, "{went:?}");
        assert!(went.words().iter().filter(|what| **what == "jumps").count() <= 3, "{went:?}");
    }

    #[test]
    fn this_player_is_asked_only_as_they_fall() {
        let mut t = title();
        let me = t.player([0.0, 0.0, 50.0]);
        assert_eq!(own_air(BASE, &t.table, me, true, -20.0), AIR_NONE, "a title without those calls");
        t.has_parachutes();
        fake_title::set_air(me, AIR_OPEN);
        assert_eq!(own_air(BASE, &t.table, me, true, -1.0), AIR_NONE, "who stands is not asked");
        assert_eq!(own_air(BASE, &t.table, me, true, -6.0), AIR_OPEN);
        assert_eq!(own_air(BASE, &t.table, me, true, -0.5), AIR_OPEN, "until they are down");
        fake_title::set_air(me, AIR_NONE);
        assert_eq!(own_air(BASE, &t.table, me, true, -0.5), AIR_NONE);
        fake_title::set_air(me, AIR_OPEN);
        assert_eq!(own_air(BASE, &t.table, me, false, -6.0), AIR_NONE, "in a vehicle");
    }

    #[test]
    #[ignore = "reads the player's own copy of the title"]
    fn the_title_has_the_parachutes_calls_where_the_table_says() {
        let Some(path) = std::env::var_os("LEONIDA_TITLE_EXE") else {
            println!("SKIP: LEONIDA_TITLE_EXE is not set");
            return;
        };
        let file = std::fs::read(path).expect("the title's executable");
        let table = RvaTable::leonida_embedded();
        let more = [PARACHUTE_TARGET, WEARS_PARACHUTE, PUT_ON_PARACHUTE, CARRIED_BY, WORN_PART, TAKE_OFF_PARACHUTE];
        for key in [PARACHUTE_STATE, TASK_PARACHUTE, FREE_FALL, OPEN_PARACHUTE, TASKS_OF, FIND_TASK].into_iter().chain(more) {
            let code = place_hook_tests::bytes_in_file::<34>(&file, table.leonida_rva(key.name));
            assert!(code.is_some_and(|code| key.matches(&code)), "{}", key.name);
        }
        // The task's own table has the call that steers it.
        let steer = place_hook_tests::bytes_in_file::<8>(&file, table.leonida_rva(PARACHUTE_TASK) + 0x500).expect("there");
        assert_eq!(u64::from_le_bytes(steer) & 0xFFFF_FFFF, 0x4000_0000 + table.leonida_rva(PARACHUTE_TARGET.name));
    }
}
