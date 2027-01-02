//! The online session's place in the title's update (`leonida_hle::online`): the one of the game
//! actions, inside the title's own deferred call, at the end of its cheat input function.
//!
//! With the game actions on (the trainer menu, on at the start) their hook runs the session's step
//! too ([`super::frame_hook`]). Without them the title's call is untouched until the player hosts
//! or joins in F1; it is then made a call of [`update_hook`] while the title runs, in one exchange
//! of the 16 bytes that hold it (`leonida_loader::game_actions::install_live`), also where a mod has
//! put its own turn there before. The other players' characters are made there as with the menu, by
//! the title's own asynchronous creation: it is looked for then ([`MAKES`]).
//!
//! What else a session has the title do goes the same two ways, at the same place of the same call: the
//! doors and the indicators ([`known`]), what a friend gives and the menu's Together page
//! ([`super::together`]). `LEONIDA_ONLINE_WITHOUT_MENU=0` leaves these to who has the menu.

use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};

use leonida_loader::LoadedImage;

use super::*;

/// What the title's call named that is ours now, and its deferred call, once this hook is in.
#[derive(Clone, Copy)]
struct Update {
    pressed: places::Pressed,
    defer: unsafe extern "win64" fn(u32, *const Closure),
}

/// (Set at each try: after one that failed, a mod may have made the call its own.)
static UPDATE: RwLock<Option<Update>> = RwLock::new(None);
/// How often the title's update came by here, from 1 on.
static UPDATES: AtomicU64 = AtomicU64::new(0);
/// What makes the session's characters without the trainer menu, and what the others are told and given goes by: the title's
/// natives and [`Part`]'s places, looked for once, at the first session, on its thread. Not [`super::GAME`]: that one is
/// there with the menu alone, and says that it is.
static MAKES: OnceLock<Game> = OnceLock::new();
/// It failed once: from then on the engine makes them itself.
static MAKES_NO_MORE: AtomicBool = AtomicBool::new(false);
/// The gifts and the page failed once: they are left alone from then on.
static GIVES_NO_MORE: AtomicBool = AtomicBool::new(false);

/// What a session has the title do besides the characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// This player is seen getting into a vehicle from the press of the key on, and out of it while the door is open; and a
    /// friend is not thrown out of theirs.
    Doors,
    /// The indicators of this player's vehicle are told, and those of a friend's shown.
    Lamps,
    /// What a friend gives is there.
    Gifts,
}

impl Part {
    const ALL: [Part; 3] = [Part::Doors, Part::Lamps, Part::Gifts];

    fn name(self) -> &'static str {
        match self {
            Part::Doors => "getting in and out",
            Part::Lamps => "the indicators",
            Part::Gifts => "what a friend gives",
        }
    }

    /// The title's natives it goes by, and the other places of the title ([`places`]).
    fn needs(self) -> (&'static [(u64, &'static str)], &'static [(Site, &'static str)]) {
        const ME: (u64, &str) = (super::PLAYER_PED_ID, "PLAYER_PED_ID");
        const USING: (u64, &str) = (super::effects::GET_VEHICLE_PED_IS_USING, "GET_VEHICLE_PED_IS_USING");
        // (Its code says how an entity is looked up, and where the lights are.)
        const LOOK_UP: (u64, &str) = (super::IS_VEHICLE_SIREN_ON, "IS_VEHICLE_SIREN_ON");
        const PLAYER: (Site, &str) = (Site::PlayerPed, "the player");
        match self {
            Part::Doors => (
                &[
                    ME,
                    USING,
                    LOOK_UP,
                    (GET_VEHICLE_PED_IS_ENTERING, "GET_VEHICLE_PED_IS_ENTERING"),
                    (GET_SEAT_PED_IS_TRYING_TO_ENTER, "GET_SEAT_PED_IS_TRYING_TO_ENTER"),
                    (IS_PED_EXITING_TRANSPORT, "IS_PED_EXITING_TRANSPORT"),
                ],
                &[PLAYER],
            ),
            Part::Lamps => (
                &[LOOK_UP, (super::effects::SET_VEHICLE_INDICATOR_LIGHTS, "SET_VEHICLE_INDICATOR_LIGHTS")],
                &[PLAYER, (Site::VehTransmission, "a vehicle's gearbox"), (Site::VehDrive, "a vehicle's drive")],
            ),
            Part::Gifts => (
                &[ME, USING, (super::weapons::HAS_PED_GOT_WEAPON, "HAS_PED_GOT_WEAPON")],
                &[PLAYER, (Site::CheatDispatch, "the title's cheats"), (Site::CheatTable, "their table")],
            ),
        }
    }

    /// What of it `game` does not have.
    fn missing(self, game: &Game) -> Vec<&'static str> {
        let (natives, sites) = self.needs();
        let natives = natives.iter().filter(|(hash, _)| game.natives.find(*hash).is_none()).map(|(_, name)| *name);
        let sites = sites.iter().filter(|(site, _)| game.sites.get(*site).is_none()).map(|(_, name)| *name);
        let build = (!super::effects::known_build(game)).then_some("the build these are known of");
        natives.chain(sites).chain(build).collect()
    }
}

/// The title for `part`: with the trainer menu the menu's, else the session's own, and that one only where all is there
/// that the part goes by. Nothing is asked of the title where this has none.
fn known(part: Part) -> Option<&'static Game> {
    let own = MAKES.get().filter(|_| leonida_hle::online::without_menu());
    one_of(super::GAME.get(), own, part)
}

fn one_of<'a>(menu: Option<&'a Game>, own: Option<&'a Game>, part: Part) -> Option<&'a Game> {
    match menu {
        Some(menu) => Some(menu).filter(|game| super::effects::known_build(game)),
        None => own.filter(|game| part.missing(game).is_empty()),
    }
}

/// The places [`Part`]s go by, for the look through the title's code.
fn places_needed() -> Vec<Site> {
    Part::ALL.iter().flat_map(|part| part.needs().1).map(|(site, _)| *site).collect()
}

/// For the log, once: what a session does without the menu in this game, and what it does not, and why. `took_ms`: how
/// long the look through the title's code took, on the thread that connects.
fn say_what_is_there(game: &Game, took_ms: u128) {
    if !leonida_hle::online::without_menu() {
        tracing::info!("online, without the F4 menu: only the characters (LEONIDA_ONLINE_WITHOUT_MENU=0)");
        return;
    }
    for part in Part::ALL {
        let missing = part.missing(game);
        if missing.is_empty() {
            tracing::info!("online, without the F4 menu: {} as with it (looked for in {took_ms} ms)", part.name());
        } else {
            tracing::warn!("online, without the F4 menu: not {}: not found in this game: {}", part.name(), missing.join(", "));
        }
    }
    if let Err(why) = game.entity_lookup() {
        tracing::warn!("online, without the F4 menu: getting in and this player's indicators are not told: {why}");
    }
}

/// Said once, the first time that something comes of a part.
fn say_first(said: &AtomicBool, what: &str) {
    if !said.swap(true, Ordering::Relaxed) {
        let how = if super::on() { "with" } else { "without" };
        tracing::info!("online, {how} the F4 menu: {what}");
    }
}

/// Tells `leonida_hle::online` where the title is, whether it is the build the session's addresses
/// are for, and how to hook its update when asked. Reads and changes nothing of the title.
pub fn provide(hash: &str, image: &Arc<LoadedImage>) {
    let mapped = Arc::downgrade(image);
    leonida_hle::online::provide(leonida_hle::online::Title {
        base: image.base(),
        size: image.info().size_of_image as usize,
        known: hash == crate::hooks::RETAIL_BUILD,
        hook: Box::new(move || hook(&mapped)),
        gets_into,
        gets_out,
        lamps,
        set_lamps,
    });
}

/// The indicators that are on of the vehicle `reference` names, for the others to see: 1 the left one, 2 the right one.
/// They are in the state word of its lights ([`Game::vehicle_dash`]).
fn lamps(reference: [u64; 2]) -> Option<u8> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let game = known(Part::Lamps)?;
    // SAFETY: on the title's thread, in its deferred call ([`step`]), with a reference the title made.
    let word = (unsafe { game.vehicle_dash(&reference) }.ok()?[3] >> 32) as u32;
    // (All ones: it was not read.)
    let lamps = (word != u32::MAX).then_some(u8::from(word & 0x8000 != 0) | u8::from(word & 0x4000 != 0) << 1)?;
    if lamps != 0 {
        say_first(&SAID, "the indicators of this player's vehicle are on, and told");
    }
    Some(lamps)
}

fn set_lamps(reference: [u64; 2], lamps: u8) {
    static SAID: AtomicBool = AtomicBool::new(false);
    let Some(game) = known(Part::Lamps) else {
        return;
    };
    say_first(&SAID, "the indicators of a friend's vehicle are shown");
    for (side, on) in [(1, lamps & 1 != 0), (0, lamps & 2 != 0)] {
        let args = [reference[0], reference[1], side, u64::from(on)];
        // SAFETY: as above; the native takes the vehicle's two slots, an int (0 right, 1 left) and a BOOL.
        let _ = unsafe { game.native(super::effects::SET_VEHICLE_INDICATOR_LIGHTS, &args) };
    }
}

/// GET_VEHICLE_PED_IS_ENTERING (Ped, BOOL) -> Vehicle, GET_SEAT_PED_IS_TRYING_TO_ENTER (Ped) -> int and
/// IS_PED_EXITING_TRANSPORT (Ped, Entity) -> BOOL, of the same database as [`super::effects`]'s.
const GET_VEHICLE_PED_IS_ENTERING: u64 = 0x27C8_5A03_06D9_6E51;
const GET_SEAT_PED_IS_TRYING_TO_ENTER: u64 = 0x29BE_432D_90B3_7A53;
const IS_PED_EXITING_TRANSPORT: u64 = 0x9FEA_8FB7_99F9_C643;

/// Whether the title's word that the player is on their way out is to be believed. Without it they are out once their
/// seat is empty, a second later; a word that makes no sense would have them stand beside a car they drive.
#[derive(Default)]
struct Word {
    /// It made no sense once: it is not asked any more.
    broken: bool,
    /// It was yes once, as it should.
    worked: bool,
    since_ms: Option<u64>,
    /// The vehicle they were in last, and until when that is asked about, on foot.
    last: [u64; 2],
    ask_until_ms: u64,
}

/// Nobody is on their way out for longer than this.
const OUT_AT_MOST_MS: u64 = 6_000;
/// On foot it is still yes for a moment, while the door is shut again; after that it has to be no.
const DOOR_SHUTS_MS: u64 = 2_500;
const ASKED_ON_FOOT_MS: u64 = 5_000;

impl Word {
    /// `yes`: what the title says of the player, who sits in a vehicle. Whether that is to be believed.
    fn seated(&mut self, vehicle: [u64; 2], yes: bool, now_ms: u64) -> bool {
        (self.last, self.ask_until_ms) = (vehicle, now_ms + ASKED_ON_FOOT_MS);
        if !yes || self.broken {
            self.since_ms = None;
            return false;
        }
        let since = *self.since_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(since) > OUT_AT_MOST_MS {
            self.breaks("yes for six seconds");
            return false;
        }
        if !std::mem::replace(&mut self.worked, true) {
            tracing::info!("online: the title says when this player gets out of a vehicle");
        }
        true
    }

    /// The vehicle to ask about for a player who is on foot, if there is one.
    fn to_ask_on_foot(&self, now_ms: u64) -> Option<[u64; 2]> {
        let left_ms = self.ask_until_ms.checked_sub(now_ms)?;
        (!self.broken && left_ms < ASKED_ON_FOOT_MS - DOOR_SHUTS_MS).then_some(self.last)
    }

    fn on_foot(&mut self, yes: bool) {
        self.since_ms = None;
        if yes {
            self.breaks("yes for a player on foot");
        }
    }

    fn breaks(&mut self, why: &str) {
        self.broken = true;
        tracing::warn!("online: the title's word on getting out makes no sense ({why}): it is told once the seat is empty");
    }
}

static WORD: Mutex<Word> =
    Mutex::new(Word { broken: false, worked: false, since_ms: None, last: [0; 2], ask_until_ms: 0 });

fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

/// Whether the title says `me` (a character's reference) is on their way out of `vehicle`.
///
/// # Safety
/// On the title's thread, in its deferred call, with references it has given.
unsafe fn says_exiting(game: &Game, me: &[u64; 4], vehicle: [u64; 2]) -> bool {
    // SAFETY: forwarded from this function's contract: the two slots of a character and of a vehicle.
    unsafe { game.native(IS_PED_EXITING_TRANSPORT, &[me[0], me[1], vehicle[0], vehicle[1]]) }
        .is_ok_and(|is| is[0] as u8 != 0)
}

/// Whether this PC's player is on their way out of the vehicle they are in: the title has them in it until the door is
/// shut again.
fn gets_out() -> bool {
    let Some(game) = known(Part::Doors) else {
        return false;
    };
    let mut word = WORD.lock().unwrap_or_else(|e| e.into_inner());
    if word.broken {
        return false;
    }
    // SAFETY: on the title's thread, in its deferred call ([`step`]), with what each of them takes: nothing, a
    // character's two slots and a BOOL, and what [`says_exiting`] asks for.
    unsafe {
        let Ok(me) = game.native(super::PLAYER_PED_ID, &[]) else {
            return false;
        };
        let Ok(of) = game.native(super::effects::GET_VEHICLE_PED_IS_USING, &[me[0], me[1], 0]) else {
            return false;
        };
        let vehicle = [of[0], of[1]];
        vehicle != [0; 2] && word.seated(vehicle, says_exiting(game, &me, vehicle), now_ms())
    }
}

/// The vehicle this PC's player is on their way into, from the press of the key on: the title names it as theirs only
/// once its door opens. Their character, the vehicle, and the seat (0 the wheel).
fn gets_into() -> Option<(u64, u64, i32)> {
    static SAID: AtomicBool = AtomicBool::new(false);
    let game = known(Part::Doors)?;
    // SAFETY: on the title's thread, in its deferred call ([`step`]), with what each of the three takes: nothing, a
    // character's two slots and a BOOL, a character's two slots.
    let (me, to, seat) = unsafe {
        let me = game.native(super::PLAYER_PED_ID, &[]).ok()?;
        let mut word = WORD.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(vehicle) = word.to_ask_on_foot(now_ms()) {
            word.on_foot(says_exiting(game, &me, vehicle));
        }
        drop(word);
        let to = game.native(GET_VEHICLE_PED_IS_ENTERING, &[me[0], me[1], 0]).ok()?;
        if to[..2] == [0; 2] {
            return None;
        }
        (me, to, game.native(GET_SEAT_PED_IS_TRYING_TO_ENTER, &me[..2]).ok()?[0])
    };
    // (The title counts seats from -1, and has -2 for any and -3 for none.)
    let seat = (seat as i32).checked_add(1).filter(|s| (0..16).contains(s))?;
    say_first(&SAID, "the title names the vehicle this player gets into");
    // SAFETY: on the title's thread, with references it has just given.
    unsafe { Some((game.object_of(&me)?, game.object_of(&to)?, seat)) }
}

/// Asked by one thread at a time, at the first session (`leonida_hle::online::go`), once more
/// after it failed.
fn hook(mapped: &Weak<LoadedImage>) -> Result<(), String> {
    if super::on() {
        return Ok(());
    }
    let image = mapped.upgrade().ok_or("the title is gone")?;
    let (base, info) = (image.base(), image.info());
    // SAFETY: the mapped title image; the runtime's own hooks went into its code before it ran,
    // and `update_hook` is a function of this program, callable from any thread.
    unsafe { hook_by(base, info, |keep| places::install_live(base, info, update_hook, keep)) }
}

/// [`hook`], with what makes the title's call one of ours as `place`: it is given whom to tell what the call named and where the
/// deferred call is, before the call changes.
///
/// # Safety
/// `info` describes the image mapped at `base`, whose code nothing else writes meanwhile; `place` names functions of the title's.
unsafe fn hook_by(
    base: usize,
    info: &leonida_pe::ImageInfo,
    place: impl FnOnce(&mut dyn FnMut(places::Pressed, usize)) -> Result<(), String>,
) -> Result<(), String> {
    // Before the call changes, so that no update finds the hook without the title's functions.
    let mut keep = |pressed: places::Pressed, defer: usize| {
        // SAFETY: the address of the title's function, found by its pattern.
        let defer = unsafe { std::mem::transmute::<usize, unsafe extern "win64" fn(u32, *const Closure)>(defer) };
        let started = std::time::Instant::now();
        let sites = if leonida_hle::online::without_menu() {
            // SAFETY: the mapped image; the title does not write its code, and the one change of ours comes after this.
            unsafe { places::find(base, info, Some(&places_needed())) }
        } else {
            places::Sites::default()
        };
        let game = MAKES.get_or_init(|| Game {
            base,
            size: info.size_of_image as usize,
            sites,
            pressed,
            defer,
            // SAFETY: as above.
            natives: unsafe { leonida_loader::natives::find(base, info) },
            kept_out: Mutex::default(),
        });
        say_what_is_there(game, started.elapsed().as_millis());
        goes_by(Update { pressed, defer });
    };
    place(&mut keep)?;
    say!("online         the title's update calls the session's step");
    if leonida_hle::online::without_menu() {
        // (The trainer turned on in F1 from now on has its Together page work at once.)
        use super::together::{apply, available, value};
        leonida_menu::knobs::provide_session(leonida_menu::knobs::GameHook { available, value, apply });
    }
    Ok(())
}

/// What [`update_hook`] goes by from now on.
fn goes_by(update: Update) {
    *UPDATE.write().unwrap_or_else(|e| e.into_inner()) = Some(update);
}

/// Whether the gifts or the page have something to do at this update, session or not.
fn waits(update: u64) -> bool {
    leonida_hle::online::without_menu() && (weapons::waits(update) || together::waits(update))
}

/// As [`super::frame_hook`], without the menu.
extern "win64" fn update_hook(button: u64, kind: u32, least: f32, options: u32) -> u8 {
    let Some(title) = *UPDATE.read().unwrap_or_else(|e| e.into_inner()) else { return 0 };
    // SAFETY: what the title called here, with what it gave.
    let pressed = unsafe { (title.pressed)(button, kind, least, options) };
    let update = UPDATES.fetch_add(1, Ordering::Relaxed) + 1;
    leonida_loader::last_steps::update(update);
    leonida_hle::online::each_update();
    if leonida_hle::online::wants_step() || waits(update) {
        let closure = Closure {
            data: TICKET.as_ptr().cast(),
            call: step,
            copy: copy_ticket,
            drop: drop_ticket,
        };
        // SAFETY: as in [`super::frame_hook`]: the title's deferred call, the cheats' queue and a
        // closure of four words it copies before it returns.
        unsafe { (title.defer)(places::CHEAT_QUEUE, &closure) };
    }
    pressed
}

unsafe extern "win64" fn step(_ticket: *mut u32) {
    leonida_hle::online::step();
    if let Some(game) = MAKES.get() {
        // SAFETY: this is the deferred call, on the title's thread.
        unsafe { works(game, UPDATES.load(Ordering::Relaxed), leonida_hle::online::without_menu()) };
    }
    leonida_loader::last_steps::at("the title's own work");
}

/// The session's turn where the menu's work failed and nothing more of it runs ([`super::take_turn`]).
///
/// # Safety
/// On the title's thread, in its deferred call.
pub(super) unsafe fn session_alone(game: &Game, update: u64) {
    // (As in the menu's own work: a vehicle being made for the player there is waited for.)
    if game.spawn_settles(update) {
        return;
    }
    leonida_hle::online::step();
    // SAFETY: forwarded from this function's contract. What a friend gives and the page are the menu's here, and may be
    // what failed.
    unsafe { works(game, update, false) };
}

/// What follows the session's step, as in the menu's own work ([`Game::work`]): the title makes the session's
/// next character, one in an update; then, if this `gives`, what this player took of a friend, and the Together page.
///
/// # Safety
/// On the title's thread, in its deferred call.
unsafe fn works(game: &Game, update: u64, gives: bool) {
    static AT_IT: AtomicBool = AtomicBool::new(false);
    // (The title may run its update on one worker while another is still in ours.)
    if AT_IT.swap(true, Ordering::AcqRel) {
        return;
    }
    let done = catch_unwind(AssertUnwindSafe(|| {
        if MAKES_NO_MORE.load(Ordering::Relaxed) {
            // Those asked for before that still come: left here, the engine would make them a second time.
            peds::coop_receives(update);
        } else {
            // SAFETY: forwarded from this function's contract.
            unsafe { peds::coop_step(game, update) }
        }
    }));
    if done.is_err() && !MAKES_NO_MORE.swap(true, Ordering::Relaxed) {
        tracing::warn!("online: the title's own creation of characters failed: the engine makes them from here on");
    }
    let give = || {
        // SAFETY: forwarded from this function's contract. Where the title has not what a gift goes by, it is not given.
        catch_unwind(AssertUnwindSafe(|| unsafe {
            weapons::step(game, update);
            together::step(game, update);
        }))
    };
    if gives && !GIVES_NO_MORE.load(Ordering::Relaxed) && give().is_err() {
        GIVES_NO_MORE.store(true, Ordering::Relaxed);
        tracing::warn!("online, without the F4 menu: a gift failed; nothing more is given in this run");
    }
    AT_IT.store(false, Ordering::Release);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const CAR: [u64; 2] = [7, 9];

    extern "win64" fn no_button(_: u64, _: u32, _: f32, _: u32) -> u8 {
        0
    }
    unsafe extern "win64" fn no_defer(_: u32, _: *const Closure) {}

    // ---- A title of these tests, without the trainer menu ----

    /// The references of its player and of the vehicle they sit in.
    const ME: [u64; 2] = [11, 1];
    const MY_CAR: [u64; 2] = [22, 1];
    /// What its indicators were told, and the cheat it ran last.
    static LIT: Mutex<Vec<[u64; 4]>> = Mutex::new(Vec::new());
    pub(in crate::game_actions) static RUN: AtomicU32 = AtomicU32::new(u32::MAX);

    /// The arguments of a native, and its answer.
    unsafe fn answers<const N: usize>(context: *mut CallContext, answer: impl FnOnce([u64; N]) -> [u64; 2]) {
        // SAFETY: `call_native`'s context and slots, alive through the call.
        unsafe {
            assert_eq!((*context).count, N as i32);
            let args = std::array::from_fn(|i| (*context).args.add(i).read());
            (*context).ret.cast::<[u64; 2]>().write(answer(args));
        }
    }

    unsafe extern "win64" fn the_player(c: *mut CallContext) {
        // SAFETY: as above; so are those below.
        unsafe { answers(c, |[]| ME) }
    }
    unsafe extern "win64" fn their_vehicle(c: *mut CallContext) {
        unsafe { answers(c, |[a, b, _]| if [a, b] == ME { MY_CAR } else { [0; 2] }) }
    }
    unsafe extern "win64" fn is_on_the_way_out(c: *mut CallContext) {
        unsafe { answers(c, |[a, b, of, it]| [u64::from([a, b] == ME && [of, it] == MY_CAR), 0]) }
    }
    unsafe extern "win64" fn sets_a_lamp(c: *mut CallContext) {
        unsafe {
            answers(c, |args: [u64; 4]| {
                LIT.lock().unwrap().push(args);
                [0; 2]
            })
        }
    }
    unsafe extern "win64" fn nothing(_: *mut CallContext) {}
    unsafe extern "win64" fn runs_a_cheat(number: *const u32) {
        // SAFETY: the number the caller has.
        RUN.store(unsafe { number.read() }, Ordering::SeqCst);
    }

    /// Its natives and places; without those of `left_out`.
    pub(in crate::game_actions) fn title_without(left_out: &[u64]) -> Game {
        type Handler = unsafe extern "win64" fn(*mut CallContext);
        static CHEATS: OnceLock<[usize; 16]> = OnceLock::new();
        let cheats = CHEATS.get_or_init(|| [runs_a_cheat as *const () as usize; 16]).as_ptr() as usize;
        let dispatch = runs_a_cheat as *const () as usize;
        let handlers: Vec<(u64, usize)> = [
            (super::super::PLAYER_PED_ID, the_player as Handler),
            (super::super::effects::GET_VEHICLE_PED_IS_USING, their_vehicle),
            (IS_PED_EXITING_TRANSPORT, is_on_the_way_out),
            (super::super::effects::SET_VEHICLE_INDICATOR_LIGHTS, sets_a_lamp),
            (GET_VEHICLE_PED_IS_ENTERING, nothing),
            (GET_SEAT_PED_IS_TRYING_TO_ENTER, nothing),
            (super::super::IS_VEHICLE_SIREN_ON, nothing),
            (super::super::weapons::HAS_PED_GOT_WEAPON, nothing),
        ]
        .into_iter()
        .filter(|(hash, _)| !left_out.contains(hash))
        .map(|(hash, handler)| (hash, handler as *const () as usize))
        .collect();
        let base = handlers.iter().map(|h| h.1).chain([cheats, dispatch]).min().unwrap() & !0xFFFF;
        let sites = [
            (Site::PlayerPed, super::super::effects::BUILD_PLAYER_PED),
            (Site::VehTransmission, 1),
            (Site::VehDrive, 1),
            (Site::CheatDispatch, dispatch - base),
            (Site::CheatTable, cheats - base),
        ];
        Game {
            base,
            size: 1 << 32,
            sites: places::Sites::of(&sites),
            pressed: no_button,
            defer: no_defer,
            natives: leonida_loader::natives::Natives::of(
                handlers.into_iter().map(|(hash, at)| (hash, u32::try_from(at - base).unwrap())).collect(),
            ),
            kept_out: Mutex::default(),
        }
    }

    /// It is this one that a session has without the menu, for all tests.
    fn title() -> &'static Game {
        MAKES.get_or_init(|| title_without(&[]))
    }

    /// The deferred call is one at a time.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Who has no trainer menu is told and shown like who has it: on their way out of a vehicle while its door is open, and
    /// a friend's indicators on the vehicle that stands for theirs.
    #[test]
    fn without_the_menu_the_doors_and_the_lamps_are_the_titles_too() {
        assert!(super::super::GAME.get().is_none() && leonida_hle::online::without_menu());
        title();
        assert!(gets_out(), "the title says so");
        set_lamps(MY_CAR, 1);
        assert_eq!(*LIT.lock().unwrap(), [[22, 1, 1, 1], [22, 1, 0, 0]], "the left one, and not the right one");
        assert_eq!(gets_into(), None, "to no vehicle now");
    }

    /// Where something is not found nothing of that part is done, and the rest is.
    #[test]
    fn a_part_the_title_has_not_all_of_is_left_out_alone() {
        let whole = title_without(&[]);
        let there = |game: &Game| Part::ALL.map(|part| one_of(None, Some(game), part).is_some());
        assert_eq!(there(&whole), [true; 3]);
        assert_eq!(there(&title_without(&[IS_PED_EXITING_TRANSPORT])), [false, true, true]);
        assert_eq!(there(&title_without(&[super::super::effects::SET_VEHICLE_INDICATOR_LIGHTS])), [true, false, true]);
        assert_eq!(there(&title_without(&[super::super::PLAYER_PED_ID])), [false, true, false]);
        let other_build = Game { sites: places::Sites::default(), ..title_without(&[]) };
        assert_eq!(there(&other_build), [false; 3]);
        assert!(Part::Lamps.missing(&other_build).len() >= 3, "each is said");
        // Switched off there is none; and the menu's own goes first.
        assert!(one_of(None, None, Part::Doors).is_none());
        assert!(one_of(Some(&whole), None, Part::Doors).is_some_and(|game| std::ptr::eq(game, &whole)));
    }

    /// The title's last look at a button is answered by its own function, with what it gave, and our turn is after that.
    #[test]
    fn without_the_menu_the_title_is_answered_by_its_own_function() {
        static ASKED: Mutex<Vec<(u64, u32, f32, u32, u64)>> = Mutex::new(Vec::new());
        extern "win64" fn answers(button: u64, kind: u32, least: f32, options: u32) -> u8 {
            ASKED.lock().unwrap().push((button, kind, least, options, UPDATES.load(Ordering::Relaxed)));
            u8::from(button == 7)
        }
        let _alone = alone();
        // A first try fails, and a mod takes the call after it: the second one goes by what the call names then. (No title is
        // mapped here: nothing of one is found, and what makes the characters is there already.)
        title();
        let info = leonida_pe::ImageInfo {
            machine: leonida_pe::MACHINE_AMD64,
            characteristics: 0,
            timestamp: 0,
            subsystem: 0,
            dll_characteristics: 0,
            image_base: 0,
            size_of_image: 0x1000,
            entry_rva: 0,
            stack_reserve: 0,
            stack_commit: 0,
            sections: Vec::new(),
            imports: Vec::new(),
            delay_imports: Vec::new(),
            exports: Vec::new(),
            tls: None,
            has_relocations: false,
            has_exception_table: false,
            has_load_config: false,
            codeview: None,
        };
        let defer = no_defer as unsafe extern "win64" fn(u32, *const Closure) as usize;
        let attempt = |names: places::Pressed, comes_of_it: Result<(), String>| {
            // SAFETY: an image without a section, of which nothing is read; the functions are of this test.
            unsafe {
                hook_by(0x10000, &info, |keep| {
                    keep(names, defer);
                    comes_of_it
                })
            }
        };
        assert_eq!(attempt(no_button, Err("the call could not be rewritten".into())), Err("the call could not be rewritten".into()));
        assert_eq!(attempt(answers, Ok(())), Ok(()));
        UPDATES.store(20, Ordering::Relaxed);
        assert_eq!((update_hook(7, 0, 0.5, 9), update_hook(8, 1, 0.25, 3)), (1, 0));
        assert_eq!(*ASKED.lock().unwrap(), [(7, 0, 0.5, 9, 20), (8, 1, 0.25, 3, 21)], "once each, before our turn");
        assert_eq!(UPDATES.load(Ordering::Relaxed), 22, "and our turn once each");
    }

    /// The gifts and the page have their turn in the session's own call, and a last one after the session.
    #[test]
    fn without_the_menu_the_gifts_have_their_turn_in_the_same_call() {
        let _alone = alone();
        title();
        together::tests::as_after_a_session();
        UPDATES.store(10, Ordering::Relaxed);
        assert!(waits(10) && !waits(11));
        // SAFETY: no session is on: nothing of the title is called.
        unsafe { step(TICKET.as_ptr().cast()) };
        assert!(!waits(10), "it was looked at");
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR`: all that a session goes by without the menu is found in it.
    #[test]
    #[ignore = "reads the player's copy of the title"]
    fn all_a_session_goes_by_without_the_menu_is_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        use leonida_loader::natives;
        let Some(file) = player_copy() else { return };
        let info = leonida_pe::ImageInfo::parse(&file).expect("a PE image");
        let bytes = |name: &str| {
            let s = info.sections.iter().find(|s| s.name == name).expect(name);
            (s.rva as usize, in_file(&file, s.rva as usize, s.file_size.min(s.virtual_size) as usize).expect(name))
        };
        let (code, table) = (bytes(".text"), bytes(".pdata"));
        let started = std::time::Instant::now();
        let sites = places::resolve_some(&[code], info.size_of_image as usize, Some(&places_needed()));
        println!("the places: {} ms", started.elapsed().as_millis());
        let natives = natives::scan(&[code], &natives::functions_of(table.1));
        println!("and the natives: {} ms", started.elapsed().as_millis());
        let (base, size) = (0, info.size_of_image as usize);
        let game = Game { base, size, sites, pressed: no_button, defer: no_defer, natives, kept_out: Mutex::default() };
        for part in Part::ALL {
            assert!(part.missing(&game).is_empty(), "{part:?}: {:?}", part.missing(&game));
        }
    }

    /// Without the trainer menu the session's step has the title make the characters, and hands over those it made: nobody
    /// else does then. What the NPC page asked for is left to it.
    #[test]
    fn without_the_menu_the_sessions_characters_are_made_too() {
        let _alone = alone();
        title();
        // SAFETY: no session is on: nothing of the title is called.
        assert!(peds::tests::hands_over_what_was_made(71, 72, || unsafe { step(TICKET.as_ptr().cast()) }));
        // The title is asked for nobody after a failure, and who it was asked for before that is handed over all the same.
        MAKES_NO_MORE.store(true, Ordering::Relaxed);
        // SAFETY: as above.
        let handed = peds::tests::hands_over_what_was_made(73, 74, || unsafe { step(TICKET.as_ptr().cast()) });
        MAKES_NO_MORE.store(false, Ordering::Relaxed);
        assert!(handed);
    }

    /// The menu's work failed, or a mod's: the session goes on alone, at each update, and what it is to give back it gives
    /// back.
    #[test]
    fn a_menu_that_failed_does_not_take_the_session_with_it() {
        let _alone = alone();
        assert!(is_to_run(true, || false, || true) && !is_to_run(true, || true, || false));
        assert!(is_to_run(false, || true, || false) && !is_to_run(false, || false, || true), "with the menu's work it is part of it");
        let game = title_without(&[]);
        // SAFETY: no session is on: nothing of the title is called.
        let handed = peds::tests::hands_over_what_was_made(75, 76, || unsafe { take_turn(&game, true) });
        assert!(handed, "the characters the title was asked for reach the session");
    }

    #[test]
    fn a_word_that_makes_sense_is_believed() {
        let mut word = Word::default();
        assert!(!word.seated(CAR, false, 1_000));
        for t in (2_000..3_200).step_by(36) {
            assert!(word.seated(CAR, true, t), "at {t}");
        }
        // Out: still yes while the door is shut, which nobody asks about.
        assert_eq!(word.to_ask_on_foot(3_300), None);
        assert_eq!(word.to_ask_on_foot(6_500), Some(CAR));
        word.on_foot(false);
        assert_eq!(word.to_ask_on_foot(9_000), None, "asked long enough");
        assert!(word.worked && !word.broken && word.seated(CAR, true, 20_000));
    }

    #[test]
    fn a_word_that_makes_none_is_not_asked_again() {
        // Yes of a player who drives on.
        let mut word = Word::default();
        let believed = (0..20_000).step_by(100).filter(|t| word.seated(CAR, true, 1_000 + t)).count();
        assert!(word.broken && believed <= 61, "{believed}");
        assert!(!word.seated(CAR, true, 90_000));
        // Yes of one on foot.
        let mut word = Word::default();
        word.seated(CAR, false, 1_000);
        assert_eq!(word.to_ask_on_foot(4_000), Some(CAR));
        word.on_foot(true);
        assert!(word.broken && !word.seated(CAR, true, 5_000) && word.to_ask_on_foot(8_000).is_none());
    }
}
