//! The online session's place in the title's update (`leonida_hle::online`): the one of the game
//! actions, inside the title's own deferred call, after its cheat input function.
//!
//! With the game actions on (the trainer menu, on at the start) their hook runs the session's step
//! too ([`super::frame_hook`]). Without them the title's call is untouched until the player hosts
//! or joins in F1; it is then made a call of [`update_hook`] while the title runs, in one exchange
//! of the 16 bytes that hold it (`leonida_loader::game_actions::install_live`). The other players'
//! characters are made there as with the menu, by the title's own asynchronous creation: it is
//! looked for then ([`MAKES`]).

use std::sync::{Arc, Mutex, OnceLock, Weak};

use leonida_loader::LoadedImage;

use super::*;

/// The title's cheat input function and its deferred call, once this hook is in.
struct Update {
    cheats_update: unsafe extern "win64" fn(),
    defer: unsafe extern "win64" fn(u32, *const Closure),
}

static UPDATE: OnceLock<Update> = OnceLock::new();
/// How often the title's update came by here, from 1 on.
static UPDATES: AtomicU64 = AtomicU64::new(0);
/// What makes the session's characters without the trainer menu: the title's natives, looked for once, at the first session,
/// on its thread. Not [`super::GAME`]: that one is there with the menu alone, and says that it is.
static MAKES: OnceLock<Game> = OnceLock::new();
/// It failed once: from then on the engine makes them itself.
static MAKES_NO_MORE: AtomicBool = AtomicBool::new(false);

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
    let game = super::GAME.get().filter(|game| super::effects::known_build(game))?;
    // SAFETY: on the title's thread, in its deferred call ([`step`]), with a reference the title made.
    let word = (unsafe { game.vehicle_dash(&reference) }.ok()?[3] >> 32) as u32;
    // (All ones: it was not read.)
    (word != u32::MAX).then_some(u8::from(word & 0x8000 != 0) | u8::from(word & 0x4000 != 0) << 1)
}

fn set_lamps(reference: [u64; 2], lamps: u8) {
    let Some(game) = super::GAME.get().filter(|game| super::effects::known_build(game)) else {
        return;
    };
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
    let Some(game) = super::GAME.get().filter(|game| super::effects::known_build(game)) else {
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
    let game = super::GAME.get().filter(|game| super::effects::known_build(game))?;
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
    // Before the call changes, so that no update finds the hook without the title's functions.
    let keep = |update: usize, defer: usize| {
        // SAFETY: the addresses of the title's functions, found by their patterns.
        let (cheats_update, defer) = unsafe {
            (
                std::mem::transmute::<usize, unsafe extern "win64" fn()>(update),
                std::mem::transmute::<usize, unsafe extern "win64" fn(u32, *const Closure)>(defer),
            )
        };
        let _ = MAKES.set(Game {
            base: image.base(),
            size: image.info().size_of_image as usize,
            sites: places::Sites::default(),
            cheats_update,
            defer,
            // SAFETY: the mapped image; the title does not write its code, and the one change of ours comes after this.
            natives: unsafe { leonida_loader::natives::find(image.base(), image.info()) },
        });
        let _ = UPDATE.set(Update { cheats_update, defer });
    };
    let to = update_hook as extern "win64" fn() as usize;
    // SAFETY: the mapped title image; the runtime's own hooks went into its code before it ran,
    // and `update_hook` is a function of this program, callable from any thread.
    unsafe { places::install_live(image.base(), image.info(), to, keep)? };
    say!("online         the title's update calls the session's step");
    Ok(())
}

/// The title's update step calls this in place of its cheat input function.
extern "win64" fn update_hook() {
    let Some(title) = UPDATE.get() else { return };
    // SAFETY: the title's own function, called where the title called it, with what it takes: nothing.
    unsafe { (title.cheats_update)() };
    leonida_loader::last_steps::update(UPDATES.fetch_add(1, Ordering::Relaxed) + 1);
    leonida_hle::online::each_update();
    if leonida_hle::online::wants_step() {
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
}

unsafe extern "win64" fn step(_ticket: *mut u32) {
    leonida_hle::online::step();
    if let Some(game) = MAKES.get() {
        // SAFETY: this is the deferred call, on the title's thread.
        unsafe { makes(game, UPDATES.load(Ordering::Relaxed)) };
    }
    leonida_loader::last_steps::at("the title's own work");
}

/// Has the title make the session's next character, one in an update.
///
/// # Safety
/// On the title's thread, in its deferred call.
unsafe fn makes(game: &Game, update: u64) {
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
    AT_IT.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAR: [u64; 2] = [7, 9];

    unsafe extern "win64" fn no_update() {}
    unsafe extern "win64" fn no_defer(_: u32, _: *const Closure) {}

    /// Without the trainer menu the session's step has the title make the characters, and hands over those it made: nobody
    /// else does then. What the NPC page asked for is left to it.
    #[test]
    fn without_the_menu_the_sessions_characters_are_made_too() {
        let (sites, natives) = (places::Sites::default(), leonida_loader::natives::Natives::default());
        let _ = MAKES.set(Game { base: 0, size: 0, sites, cheats_update: no_update, defer: no_defer, natives });
        // SAFETY: no session is on and no native of this title is known: nothing of a title is called.
        assert!(peds::tests::hands_over_what_was_made(71, 72, || unsafe { step(TICKET.as_ptr().cast()) }));
        // The title is asked for nobody after a failure, and who it was asked for before that is handed over all the same.
        MAKES_NO_MORE.store(true, Ordering::Relaxed);
        // SAFETY: as above.
        let handed = peds::tests::hands_over_what_was_made(73, 74, || unsafe { step(TICKET.as_ptr().cast()) });
        MAKES_NO_MORE.store(false, Ordering::Relaxed);
        assert!(handed);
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
