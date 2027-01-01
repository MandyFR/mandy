//! The trainer menu's game actions, done by the title's own code on the title's own thread
//! (the trainer menu on at the start, or `LEONIDA_GAME_ACTIONS=1`; `docs/mod-menu.md`, "Game actions").
//!
//! The title has a cheat system of its own, and the functions its cheats call take plain arguments: a ped and
//! a wanted level, an hour, a weather type. `leonida_loader::game_actions` finds them by the patterns of their
//! code and turns the last call in its cheat input function, passed once a frame, into a call of [`frame_hook`]. The
//! menu (another thread) only queues a [`Request`]; the hook hands the title's deferred-call queue (the one its
//! own cheats go through) a function of ours, and that function does what was asked where the title would run
//! a cheat. Nothing of the title is called from a thread of ours.
//!
//! - On when the trainer menu is on at the start (its `trainer` option in F1, the launcher or `settings.ini`, or
//!   `LEONIDA_MENU=1`); `LEONIDA_GAME_ACTIONS=1` turns it on without the menu (the Lua mods, a test) and
//!   `LEONIDA_GAME_ACTIONS=0` keeps it off whatever the menu.
//! - `LEONIDA_GAME_ACTIONS_RUN="<s>:<command>;..."` asks for commands that many seconds after the start, for a
//!   test without the keyboard: `info`, `cheat <n>`, `wanted <n>`, `time <h> [m [s]]`, `hours <+-n>`,
//!   `pause <0|1>`, `weather <n|name|free>`, `nudge <dx> <dy> <dz> [frames]`, `spawn <model name|0x key>` (a
//!   vehicle of any model the title has, made by the spawn its vehicle cheats call), `god <0|1>` (the player
//!   invincible, through the title's natives found by their handlers: `leonida_loader::natives`),
//!   `lookpush <x> <y> <secs>` (the right stick pushed, -1..1 each, for that long: a turning speed, 0 s
//!   keeps it until the next push), `teleport <x> <y> <z>` (the title's own teleport, SET_ENTITY_COORDS, in the world's coordinates; the menu's
//!   Teleport page goes there too), `lift <metres>` (that far above the player's place in the world),
//!   `action <menu id>` (a menu action, such as `action weapons.all`) and
//!   `native <0x hash> [slots]` (any native, its results into the log: the arguments are the asker's).
//!   `menu <menu id> [value]` gives any item of the menu a value as its keys would, `check` logs the items that
//!   cannot be done. `online <host|host:<port>|join:<invitation>|invite|leave|status>` hosts, joins or leaves a
//!   session as F1's Online tab would (with its name), and logs the session in one line, `***` for its invitation; `online share` logs what the
//!   players made appear, `online share:see:<0|1>` hides or shows the others', `online share:all:<0|1>` is « share
//!   everything », `online share:door` pushes the nearest free door, and `online together:<...>` does what the F4 menu's page of that name does. `fgsep <metres|0>`,
//!   `fgdilated <0|1>`, `fgformats <0|1>` and `fgcar <0|1>` change what DLSS frame generation is told while the game
//!   runs, in place of `LEONIDA_FG_SEPARATION` (0: DLSS-G's own), `LEONIDA_FG_DILATED`, `LEONIDA_FG_FORMATS` and
//!   `LEONIDA_FG_CAR_FIX_DLSS`, to compare its pictures within one run; these and `menu world.empty <0|1>` a mod can ask for too, with
//!   `LEONIDA_GAME_ACTIONS=1` ([`test_command`]). `setting <key> <value>` gives a row of F1 a value by the words of
//!   `settings.ini` and of the menu's file, as if it was picked there, and logs what it had, what it has and whether that
//!   is taken now or waits for the next start: with `LEONIDA_GAME_ACTIONS=1` alone, and never for a mod ([`setting`]).
//! - `LEONIDA_GAME_ACTIONS_FILE=<path>` does the lines added to that file as they come, the same commands.
//! - `LEONIDA_GAME_ACTIONS_WARP=1` lets a teleport write the ped's position on the title's thread: an
//!   experiment, the title's own function for moving a ped was not found.
//!
//! What is done is logged to `%TEMP%\leonida-actions\log.txt` (addresses of the user's run: never committed).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use leonida_core::title_code::Code;
use leonida_loader::game_actions::{self as places, Site, Sites};
use leonida_loader::natives::{self, Natives};
use leonida_menu::model::Value;

use crate::out::{say, say_err};
use crate::player::mem;

mod effects;
mod flight;
pub mod online;
mod peds;
mod placed;
mod together;
mod weapons;
mod world;

/// The title's deferred call takes four words: what the function is given, the function, how its argument is
/// copied into the queue and how the copy is dropped (the pattern of `Site::Defer` fills them in that order).
#[repr(C)]
struct Closure {
    data: *mut u32,
    call: unsafe extern "win64" fn(*mut u32),
    copy: unsafe extern "win64" fn(*mut u32, *const u32),
    drop: unsafe extern "win64" fn(*mut u32),
}

/// What the menu (or the test script) asks the title's thread to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// One of the title's own cheats, by its number in the title's table.
    Cheat(u32),
    /// The player's wanted level; 0 clears it.
    Wanted(i32),
    /// The time of day.
    Time {
        hour: i32,
        minute: i32,
        second: i32,
    },
    /// The hour, the minute kept.
    Hour(i32),
    /// So many hours on (or back).
    Hours(i32),
    /// The clock stopped or running.
    ClockPaused(bool),
    /// The weather type with this index, kept until [`Request::WeatherFree`].
    Weather(u32),
    /// The weather forced to what it is now.
    WeatherFreeze,
    WeatherFree,
    /// The ped's position written for so many frames (`LEONIDA_GAME_ACTIONS_WARP=1`). Relative: added to where
    /// the ped is when the request is taken.
    Warp {
        to: [f32; 3],
        relative: bool,
        frames: u32,
    },
    /// A vehicle of this model key ([`model_key`]) made by the title's vehicle spawn, as its vehicle cheats make
    /// theirs (ahead of the player; the vehicle the spawn made before goes, as with the cheats).
    Spawn(u64),
    /// The player's ped invincible or not: SET_ENTITY_INVINCIBLE on PLAYER_PED_ID's reference ([`natives`]).
    God(bool),
    /// The player's ped set at a place by the title's own teleport: SET_ENTITY_COORDS on PLAYER_PED_ID's reference.
    Teleport {
        to: [f32; 3],
    },
    /// The player's ped set so many metres above (or below) its place in the world (GET_ENTITY_COORDS, then
    /// [`Request::Teleport`]).
    Lift(f32),
    /// A native by its hash with these argument slots, its first four result slots into the log (for tests: the
    /// arguments are the caller's to get right).
    Native {
        hash: u64,
        args: Vec<u64>,
    },
    /// Natives a mod's script asks for (`leonida.natives`): each with its argument slots, their results kept for it.
    Natives {
        owner: u64,
        ticket: u64,
        calls: Vec<(u64, Vec<u64>)>,
    },
    /// What the runtime sees of the title, into the log.
    Info,
    /// A push on the right stick, each axis in -1..=1 (relative: a speed of turning, not an angle), held for so
    /// many seconds, then ended.
    LookPush {
        x: f32,
        y: f32,
        seconds: f32,
    },
    /// A trainer action done by natives ([`effects`]), by its index there.
    Effect(usize),
    /// One weapon, by its item's hash (`leonida_menu::weapons`).
    Weapon(u32),
    /// A trainer toggle ([`effects`]) set on or off, by its menu id (for tests: the menu sets it itself).
    Toggle(String, bool),
}

/// The title's functions, each at the address its pattern gave.
struct Game {
    base: usize,
    size: usize,
    sites: Sites,
    /// What the call named that is ours now ([`Site::HookCall`]): the title's own function, or that of a mod in its place.
    pressed: places::Pressed,
    defer: unsafe extern "win64" fn(u32, *const Closure),
    /// The title's natives by hash ([`natives::scan`]).
    natives: Natives,
    kept_out: Mutex<KeptOut>,
}

static GAME: OnceLock<Game> = OnceLock::new();
static QUEUE: Mutex<VecDeque<Request>> = Mutex::new(VecDeque::new());
/// Times the hook ran (the title's update steps), and times our deferred work ran: inside the hook's own call,
/// and later, at the queue's point of rest.
static FRAMES: AtomicU64 = AtomicU64::new(0);
static RAN_AT_ONCE: AtomicU64 = AtomicU64::new(0);
static RAN_LATER: AtomicU64 = AtomicU64::new(0);
static IN_HOOK: AtomicBool = AtomicBool::new(false);
/// The threads the hook and the work last ran on.
static HOOK_THREAD: AtomicU64 = AtomicU64::new(0);
static WORK_THREAD: AtomicU64 = AtomicU64::new(0);
/// A panic in our work: nothing more is done in the title.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// The wanted level last seen (-1: not yet), and whether the menu wants it read again.
static WANTED: AtomicI32 = AtomicI32::new(-1);
static SAMPLE: AtomicBool = AtomicBool::new(false);
/// The wanted level the menu asked for last, and when: the title takes it some updates later.
static WANTED_ASKED: Mutex<Option<(i32, Instant)>> = Mutex::new(None);
/// How long the level asked for is shown while the title still says another.
const WANTED_WAIT: Duration = Duration::from_secs(3);

/// Shows the wanted level the title says, but for one asked for that it has not taken yet: shown, the old one came
/// back for a moment, and the next press counted from it.
fn wanted_seen(level: i32) {
    let mut asked = WANTED_ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((on_its_way, since)) = *asked {
        if level != on_its_way && since.elapsed() < WANTED_WAIT {
            return;
        }
        *asked = None;
    }
    WANTED.store(level, Ordering::Relaxed);
}

/// Shows `level` at once, as the menu asks for it.
fn wanted_asked(level: i32) {
    *WANTED_ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some((level, Instant::now()));
    WANTED.store(level, Ordering::Relaxed);
}
/// God mode as last asked, and the update it was last given to the title at: kept up (a ped made anew, after a
/// death or a switch of character, is not invincible).
static GOD: AtomicBool = AtomicBool::new(false);
static GOD_AT: AtomicU64 = AtomicU64::new(0);
/// Whether the natives that give the player's place in the world were found; that place, and the update it was read
/// at (on the title's thread, every [`WORLD_EVERY`] updates: the menu's thread may not call a native).
static WORLD_ON: AtomicBool = AtomicBool::new(false);
static WORLD: Mutex<Option<[f32; 3]>> = Mutex::new(None);
static WORLD_AT: AtomicU64 = AtomicU64::new(0);
const WORLD_EVERY: u64 = 15;
static CLOCK_SYNC: AtomicBool = AtomicBool::new(false);
/// The time of day the clock is held at. The title's own switch does not hold it (the clock went on with its byte
/// set, 2026-12-16), so the time is given again while this is on.
static CLOCK_HELD: Mutex<Option<(i32, i32, i32)>> = Mutex::new(None);

fn clock_held() -> Option<(i32, i32, i32)> {
    *CLOCK_HELD.lock().unwrap_or_else(|e| e.into_inner())
}
/// The position a warp holds, and for how many more frames.
static WARP: Mutex<Option<([f32; 3], u32)>> = Mutex::new(None);
/// The deferred call copies four bytes of this; what they are does not matter.
static TICKET: AtomicU64 = AtomicU64::new(0);

/// Jenkins one-at-a-time of the lower-cased name: the title's hash of names (its weather types').
pub fn joaat(name: &str) -> u32 {
    let mut h = 0u32;
    for c in name.to_ascii_lowercase().bytes() {
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A model's key in the title: the low 64 bits of MurmurHash3_x64_128 (seed 0) of its ASCII-lower-cased name. The
/// title's vehicle cheats hand their models' keys so (one of them is a model name's key of this hash, checked against
/// the 1.0.2.1 executable); the form is kylepelham/El1xr's finding (`modmenu/names.rs`, GPL-3.0). The hash is
/// Austin Appleby's public-domain algorithm, written here from its definition ([`murmur3_x64_128_low`]).
pub fn model_key(name: &str) -> u64 {
    murmur3_x64_128_low(&name.to_ascii_lowercase().into_bytes())
}

/// The first 64 bits (h1) of MurmurHash3_x64_128 of `data` with seed 0.
fn murmur3_x64_128_low(data: &[u8]) -> u64 {
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;
    fn fmix(mut k: u64) -> u64 {
        k ^= k >> 33;
        k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
        k ^= k >> 33;
        k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        k ^ (k >> 33)
    }
    let mix1 = |k: u64| k.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    let mix2 = |k: u64| k.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    let (mut h1, mut h2) = (0u64, 0u64);
    let blocks = data.chunks_exact(16);
    let tail = blocks.remainder();
    for block in blocks {
        let k1 = u64::from_le_bytes(block[..8].try_into().unwrap());
        let k2 = u64::from_le_bytes(block[8..].try_into().unwrap());
        h1 ^= mix1(k1);
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52dc_e729);
        h2 ^= mix2(k2);
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5ab5);
    }
    let word = |bytes: &[u8]| bytes.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b));
    if tail.len() > 8 {
        h2 ^= mix2(word(&tail[8..]));
    }
    if !tail.is_empty() {
        h1 ^= mix1(word(&tail[..tail.len().min(8)]));
    }
    h1 ^= data.len() as u64;
    h2 ^= data.len() as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix(h1);
    h2 = fmix(h2);
    h1.wrapping_add(h2)
}

/// Natives by their hash in modpapi/scripthook-vi's native database (CC BY 4.0, build 1.0.2.1). PLAYER_PED_ID takes
/// nothing and gives the player's ped as a script reference of two slots; SET_ENTITY_INVINCIBLE takes an entity's
/// reference (two slots) and on or off.
const PLAYER_PED_ID: u64 = 0x6471_F11F_F69D_8A77;
/// Not called here (asked for any model it reads through a null for some vehicles): its handler is read for the
/// function that gives an entity's reference ([`reference_of_entity`]).
const GET_CLOSEST_VEHICLE: u64 = 0xC9BA_E7E4_AD0B_A2FC;
/// IS_VEHICLE_SIREN_ON: its code gives a script reference's object and where the object keeps its id.
const IS_VEHICLE_SIREN_ON: u64 = 0x2BD8_340A_7E06_12F6;

/// The code of IS_VEHICLE_SIREN_ON that its calls are found by, each the first of its kind where it is looked for.
struct SirenCode {
    /// In the handler: the entity is copied for the handler's own call, and that call's opcode.
    copy: Code,
    /// In what it calls: the address of a local in the first argument, and the opcode of the call that gives the
    /// entity's object.
    entity: Code,
    /// After that: the id is read from the object, at the 32-bit offset that follows; then the call that gives the
    /// siren's component from it.
    id: Code,
}

const SIREN: SirenCode = SirenCode {
    copy: Code::new(5, 0x0286_628a_e9b8_1c9a),
    entity: Code::new(6, 0xa673_57bc_0745_8f86),
    id: Code::new(2, 0x0a03_9607_b676_19c6),
};

impl SirenCode {
    /// [`Game::entity_lookup`] from the handler at `handler`: `read` gives so many bytes of the title at an address,
    /// `inside` says whether an address is in its image.
    fn read(
        &self,
        handler: usize,
        read: impl Fn(usize, usize) -> Option<Vec<u8>>,
        inside: impl Fn(usize) -> bool,
    ) -> Result<(usize, usize, usize), String> {
        const CALL: u8 = 0xe8;
        // Where the call whose opcode is at `op` of `code`, which is at `from`, goes.
        let rel = |code: &[u8], from: usize, op: usize| -> Option<usize> {
            let d = i32::from_le_bytes(code.get(op + 1..op + 5)?.try_into().ok()?);
            Some((from + op + 5).wrapping_add_signed(d as isize)).filter(|a| inside(*a))
        };
        let code = read(handler, 0x60).ok_or("IS_VEHICLE_SIREN_ON: not readable")?;
        if matches!(code[0], 0xe9 | 0xff) {
            return Err("IS_VEHICLE_SIREN_ON is hooked".into());
        }
        let at = self.copy.find(&code).ok_or("the siren native has changed")? + self.copy.length();
        let inner = rel(&code, handler, at - 1).ok_or("the siren native has changed")?;
        let code = read(inner, 0x40).ok_or("the siren code is not readable")?;
        let at = self.entity.find(&code[..0x36]).ok_or("the siren code has changed")? + self.entity.length();
        let lookup = rel(&code, inner, at - 1).ok_or("the siren code has changed")?;
        let from = at + 4;
        let after = &code[from..(from + 0x20).min(code.len())];
        let read_id = self.id.find(after).ok_or("the siren code has changed")? + self.id.length();
        let id = after
            .get(read_id..read_id + 4)
            .filter(|_| after.get(read_id + 4) == Some(&CALL))
            .map(|b| u32::from_le_bytes(b.try_into().unwrap_or_default()) as usize)
            .filter(|id| *id < 0x1000)
            .ok_or("the siren code has changed")?;
        // The call after it: the vehicle's lights component (siren, indicators, headlights), from its id.
        let lights = rel(&code, inner, from + read_id + 4).ok_or("the siren code has changed")?;
        Ok((lookup, id, lights))
    }
}

/// Not a native of the title: Mandy's own call a script makes as a native (`leonida.natives`), with a vehicle's
/// two slots: its gearbox and engine ([`Game::vehicle_dash`]). "LEONDASH" in ASCII.
pub const VEHICLE_DASH: u64 = 0x4C45_4F4E_4441_5348;
/// Mandy's own: 256 bytes of a vehicle's lights component, read only ([`Game::lights_dump`]). "LEONLITE" in ASCII.
pub const LIGHTS_DUMP: u64 = 0x4C45_4F4E_4C49_5445;
const SET_ENTITY_INVINCIBLE: u64 = 0x3BD9_0347_5A3C_78C9;
/// SET_ENTITY_COORDS: an entity's reference (two slots), a place as four packed floats (two slots), three axis
/// flags, a flag to clear the area, and a float; the database has it go to the title's teleport. CLEAR_PLAYER_WANTED_LEVEL:
/// a ped's reference (two slots); it resets the ped's wanted state.
const SET_ENTITY_COORDS: u64 = 0xF9F5_FD94_F97B_C258;
const CLEAR_PLAYER_WANTED_LEVEL: u64 = 0x6D73_8559_B1B4_6693;
/// VI_RAISE_PLAYER_WANTED_LEVEL (Ped player, int level): never lowers.
const RAISE_PLAYER_WANTED_LEVEL: u64 = 0x88C9_7E5E_37D8_2C5F;
/// GET_ENTITY_COORDS: an entity's reference (two slots) and a flag; its place in the world as four floats (two
/// slots). The title keeps an entity's place at +0x70 relative to an origin of its own, which this native turns into
/// the world's coordinates SET_ENTITY_COORDS takes: a place read at +0x70 and set through the native was elsewhere
/// (run d195, the player in the bay far from the deck the numbers were read on).
const GET_ENTITY_COORDS: u64 = 0x6C66_0BB2_5792_A0F9;
/// The model natives a vehicle spawn waits through ([`SpawnWait`]), same database: REQUEST_MODEL (a model and a
/// flag), HAS_MODEL_LOADED, SET_MODEL_AS_NO_LONGER_NEEDED, IS_MODEL_IN_CDIMAGE and IS_MODEL_A_VEHICLE (a model each).
/// Not checked: that they take the same 64-bit key as the title's vehicle spawn.
const REQUEST_MODEL: u64 = 0x9DB9_03CF_05D7_01C5;
const HAS_MODEL_LOADED: u64 = 0x622A_2E49_ED7C_4747;
const SET_MODEL_AS_NO_LONGER_NEEDED: u64 = 0xD742_B065_B526_9106;
const IS_MODEL_IN_CDIMAGE: u64 = 0x8E93_0071_290C_4928;
const IS_MODEL_A_VEHICLE: u64 = 0xD218_24F5_CAB0_9D98;

/// How many of the title's updates a spawn waits for its model before it is given up ([`SpawnStep::GiveUp`]), and
/// the least real time it waits too: 300 updates are 25 s at the 12 a second of a 4070 Laptop at 4K, 5 s at 60,
/// short of a slow load; 30 s is what the placing waits for the vehicle (`game_actions/placed.rs`).
const SPAWN_MODEL_WAIT_UPDATES: u64 = 300;
const SPAWN_MODEL_WAIT_MIN: Duration = Duration::from_secs(30);

/// What a waiting spawn does at an update ([`SpawnWait::step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpawnStep {
    /// Not yet: asked again next update.
    Wait,
    /// Spawn now; `loaded`: whether the title reported the model loaded.
    Spawn { loaded: bool },
    /// The model was asked for and not reported loaded in [`SPAWN_MODEL_WAIT_UPDATES`] updates and
    /// [`SPAWN_MODEL_WAIT_MIN`]: the title's spawn is not called. Called with a model not loaded, it waits for the model itself, on this thread, inside the title's
    /// update; a model that had not come in 300 updates did not come then either, and the title's update stood until
    /// its watchdog ended the game (two autopilot benches on a 4070 Laptop, 13/12/2026: no frame for 20 s, the
    /// thread inside the title's spawn, then the watchdog's write to 0).
    GiveUp,
    /// The title's spawn was called [`SPAWN_CALLS`] times and no vehicle came of it: given up too.
    NotMade,
}

/// A spawn the title's thread has taken and that waits for its model, from the update it was asked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SpawnWait {
    key: u64,
    asked_at: u64,
    /// When it was asked (or asked again), for the least real time a model is waited for ([`SPAWN_MODEL_WAIT_MIN`]).
    asked_when: Instant,
    /// Whether REQUEST_MODEL was called for it; if not, it spawns at once, as before it waited (no such wait is
    /// made now: a model that cannot be asked for or waited on is not spawned, [`model_asked`]).
    requested: bool,
    /// `Some` once the title's spawn was called for it, until its vehicle is there: looked at every update, and the
    /// spawns behind it wait. Called again before that, the title's spawn made a second vehicle and forgot the
    /// first, which stayed in the air with nobody in it (cpt13, 23/12/2026: seven spawns within 60 updates).
    retry: Option<Retry>,
}

/// What a spawn whose vehicle is being made keeps from the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Retry {
    /// The id the title kept when it was called (`None` when it could not be read).
    kept: Option<u32>,
    /// How many times the title's spawn was called for it.
    calls: u8,
}

impl SpawnWait {
    /// `loaded`: what HAS_MODEL_LOADED answered at update `frame` (at `now`), `None` when it could not be asked.
    fn step(&self, loaded: Option<bool>, frame: u64, now: Instant) -> SpawnStep {
        if let Some(retry) = self.retry {
            if self.waited(frame) < SPAWN_RETRY_AFTER {
                return SpawnStep::Wait;
            }
            if retry.calls >= SPAWN_CALLS {
                return SpawnStep::NotMade;
            }
        }
        match loaded {
            Some(true) => SpawnStep::Spawn { loaded: true },
            // A model not asked for spawns at once, as before the wait (no such wait is made now: [`model_asked`]).
            None if !self.requested => SpawnStep::Spawn { loaded: false },
            // Asked for and not loaded, or HAS_MODEL_LOADED gave no answer: waited for, then given up.
            _ if self.timed_out(frame, now) => SpawnStep::GiveUp,
            _ => SpawnStep::Wait,
        }
    }

    /// Whether a model not come yet has been waited for long enough to give the spawn up: both
    /// [`SPAWN_MODEL_WAIT_UPDATES`] of the title's updates and [`SPAWN_MODEL_WAIT_MIN`] of real time.
    fn timed_out(&self, frame: u64, now: Instant) -> bool {
        self.waited(frame) >= SPAWN_MODEL_WAIT_UPDATES
            && now.saturating_duration_since(self.asked_when) >= SPAWN_MODEL_WAIT_MIN
    }

    fn waited(&self, frame: u64) -> u64 {
        frame.saturating_sub(self.asked_at)
    }
}

/// The spawns waiting for their models, oldest first: only the first is looked at, so they spawn in the order asked
/// (the last one made is the vehicle a script reads).
static SPAWN_WAITS: Mutex<VecDeque<SpawnWait>> = Mutex::new(VecDeque::new());

/// How many updates the title has to make a vehicle before its spawn is called again. On 1.0.2.1 it makes it 5 to 7
/// updates after the call (40 spawns of cpt13, 23/12/2026), the vehicle spawned before gone at once: long past that,
/// so that no second one is asked while the first is being made.
const SPAWN_RETRY_AFTER: u64 = 90;

/// How many times the title's spawn is called for one spawn, at most.
const SPAWN_CALLS: u8 = 2;

/// The id the title keeps when it has no spawned vehicle (the low 17 bits all set).
const NO_SPAWNED: u32 = 0x1FFFF;

/// The update after the last call of the title's spawn (0: none was made).
static SPAWN_CALLED: AtomicU64 = AtomicU64::new(0);
/// How many updates online play leaves the world alone after a spawn, at least, and at most while the title keeps
/// "none" for its vehicle. The spawn takes away the vehicle before (which the player may sit in) and makes the new one
/// over some updates; the session's step, which looks at every vehicle around, read the velocity of one that was
/// neither there nor gone, and the title stopped.
const SPAWN_SETTLES: std::ops::Range<u64> = 5..90;

/// Whether online play waits at update `frame` for a spawn called just before the update `called` (0: none) to settle,
/// `kept` the id the title keeps for its vehicle.
fn spawn_settling(called: u64, frame: u64, kept: Option<u32>) -> bool {
    let since = frame.saturating_sub(called);
    called != 0
        && (since < SPAWN_SETTLES.start
            || since < SPAWN_SETTLES.end && kept.is_some_and(|id| id & NO_SPAWNED == NO_SPAWNED))
}

/// Whether the vehicle there is the one a call was for: the id kept then (`retry`) changed since, to a vehicle's
/// (not to "none", as when the vehicle before only went away).
fn made_late(retry: Option<Retry>, now: Option<u32>) -> bool {
    match (retry.and_then(|r| r.kept), now) {
        (Some(kept), Some(now)) => now != kept && now & NO_SPAWNED != NO_SPAWNED,
        _ => false,
    }
}

/// What one take of a spawn came to.
#[derive(Debug, PartialEq)]
enum Taken {
    /// It is there, made since the call: the title's spawn was not called again.
    Late,
    /// The title's spawn was called and it was there at once (or its id does not read: taken as there).
    Made,
    /// The title's spawn was called, its vehicle is not there yet; the id kept before.
    Nothing { kept: Option<u32> },
}

/// A take of a spawn: `before` the id the title keeps now, `call` calls the title's spawn and gives the id after.
fn take_spawn(retry: Option<Retry>, before: Option<u32>, call: impl FnOnce() -> Option<u32>) -> Taken {
    if made_late(retry, before) {
        Taken::Late
    } else if spawn_made_one(before, call()) {
        Taken::Made
    } else {
        Taken::Nothing { kept: before }
    }
}

/// Whether the model a spawn asked for is let go once it was taken: not while it is still to be looked at again.
fn lets_model_go(wait: &SpawnWait, asked_again: bool) -> bool {
    wait.requested && !asked_again
}

/// A spawn the title was called for at `frame` and whose vehicle is not there yet, `retry` what that call keeps: put
/// first in the list again (its waits counted from `frame` and `now`) and counted pending again (it was counted down
/// when taken), so the spawns asked after it wait and so does the placing. False, and nothing changed, when it was
/// called for [`SPAWN_CALLS`] times before that one already.
fn ask_again(
    waits: &mut VecDeque<SpawnWait>,
    pending: &mut u32,
    wait: SpawnWait,
    frame: u64,
    now: Instant,
    retry: Retry,
) -> bool {
    if wait.retry.is_some_and(|r| r.calls >= SPAWN_CALLS) {
        return false;
    }
    *pending += 1;
    waits.push_front(SpawnWait {
        asked_at: frame,
        asked_when: now,
        retry: Some(retry),
        ..wait
    });
    true
}

/// A spawn is asked: the ones before it the title was not called for yet are taken out of the list and counted down,
/// as each one's vehicle would be taken away by the next one's. Gives them; the one being made stays first.
fn newest_only(waits: &mut VecDeque<SpawnWait>, pending: &mut u32) -> Vec<SpawnWait> {
    let (kept, dropped): (Vec<_>, Vec<_>) = waits.drain(..).partition(|w| w.retry.is_some());
    waits.extend(kept);
    *pending = pending.saturating_sub(dropped.len() as u32);
    dropped
}

/// A vehicle cheat ran: its vehicle replaces the spawned one as the title's spawns do, and is the last asked, so the
/// spawns waiting to be looked at again are given up (counted down, taken out of the list): one made late is not
/// told from the cheat's, one asked again would replace it. Gives the ones given up.
fn drop_retries(waits: &mut VecDeque<SpawnWait>, pending: &mut u32) -> Vec<SpawnWait> {
    let (dropped, kept): (Vec<_>, Vec<_>) = waits.drain(..).partition(|w| w.retry.is_some());
    waits.extend(kept);
    *pending = pending.saturating_sub(dropped.len() as u32);
    dropped
}

/// What asking the title for a spawn's model comes to ([`Game::ask_for_model`]), from its answers: `said_no`, the
/// first of IS_MODEL_IN_CDIMAGE and IS_MODEL_A_VEHICLE that said no to the key; `can_wait`, whether HAS_MODEL_LOADED
/// is there to wait with; `request`, REQUEST_MODEL's call, made only for a model that is then waited for. `Ok`, a
/// line for the log: the spawn waits for its model. Otherwise it is not spawned: the title's spawn, called with a
/// model it does not load, waits for it on the title's thread ([`SpawnStep::GiveUp`]).
fn model_asked(
    said_no: Option<&str>,
    can_wait: bool,
    request: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    if let Some(name) = said_no {
        return Err(format!(
            "{name} says no: not spawned (the title's spawn would wait for a model it does not load)"
        ));
    }
    if !can_wait {
        return Err(
            "HAS_MODEL_LOADED not found: not spawned (its model could not be waited for)".into(),
        );
    }
    request().map_err(|why| format!("{why}: not spawned (its model was not asked for)"))?;
    Ok(format!(
        "model asked of the title; the spawn waits for it (given up after {SPAWN_MODEL_WAIT_UPDATES} updates and {} s)",
        SPAWN_MODEL_WAIT_MIN.as_secs()
    ))
}

/// A spawn the title's thread took, once its model was asked for (`asked`, [`Game::ask_for_model`]): asked, it waits
/// for it (put in the list by the caller); refused, it is counted down at once (`count_down`) and the placing waiting
/// for it ends (`end_placing`, [`placed::made_nothing`]), so the next vehicle read is the one there was. Neither is
/// called with a lock of ours held: both take theirs.
fn after_model_ask(
    key: u64,
    asked: Result<String, String>,
    count_down: impl FnOnce(),
    end_placing: impl FnOnce(u64),
) -> Result<String, String> {
    asked.map_err(|why| {
        count_down();
        end_placing(key);
        format!("vehicle {key:#018x}: {why}")
    })
}

/// One spawn taken of those a script or the menu is owed ([`Spawned`]'s `pending`), done or not.
fn count_down_one() {
    let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
    spawned.pending = spawned.pending.saturating_sub(1);
}

/// A spawn given up at update `frame` ([`Took::GaveUp`]): the placing waiting for it ends (`end_placing`,
/// [`placed::made_nothing`]) and its model is let go when it was asked for (`let_go`, SET_MODEL_AS_NO_LONGER_NEEDED);
/// the line for the log.
fn give_up(
    wait: SpawnWait,
    let_model_go: bool,
    frame: u64,
    end_placing: impl FnOnce(u64),
    let_go: impl FnOnce(u64),
) -> String {
    end_placing(wait.key);
    if let_model_go {
        let_go(wait.key);
    }
    // Seen after over a hundred different models in one run (2026-12-16); each loads in a run of its own.
    leonida_menu::knobs::tell("The game could not load this model now: try again in a moment.", true);
    format!(
        "update {frame}: vehicle {:#018x} not spawned: model not reported loaded after {} updates \
         (the title's spawn would wait for it inside the title's update)",
        wait.key,
        wait.waited(frame)
    )
}

/// What the first waiting spawn comes to at an update ([`take_first`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Took {
    /// It still waits: the list and the count are left as they are, and the spawns after it wait behind it.
    Waits,
    /// Taken out of the list and counted down: the title's spawn is asked ([`Game::spawn_now`]); `loaded` as in
    /// [`SpawnStep::Spawn`].
    Spawn { wait: SpawnWait, loaded: bool },
    /// Taken out of the list and counted down, the title's spawn not called ([`SpawnStep::GiveUp`]): its placing
    /// ends, and its model is let go when it was asked for.
    GaveUp { wait: SpawnWait, let_model_go: bool },
    /// Taken out of the list and counted down: the title's spawn was called and made nothing ([`SpawnStep::NotMade`]).
    NotMade { wait: SpawnWait },
}

/// The first of `waits` at a `step` of its wait, with what is counted done: taken out of the list and counted down
/// in `pending` (spawned or given up, as a spawn is counted down done or not), or left first while it waits.
fn take_first(
    waits: &mut VecDeque<SpawnWait>,
    pending: &mut u32,
    step: SpawnStep,
) -> Took {
    let Some(&wait) = waits.front() else {
        return Took::Waits;
    };
    let took = match step {
        SpawnStep::Wait => return Took::Waits,
        SpawnStep::Spawn { loaded } => Took::Spawn { wait, loaded },
        SpawnStep::GiveUp => Took::GaveUp {
            wait,
            let_model_go: wait.requested,
        },
        SpawnStep::NotMade => Took::NotMade { wait },
    };
    waits.pop_front();
    *pending = pending.saturating_sub(1);
    took
}

/// How many updates apart a spawn waiting for its model has what HAS_MODEL_LOADED answers logged.
const SPAWN_WAIT_LOG_EVERY: u64 = 60;

/// Whether a spawn waiting for its model has its line in the log at update `frame` ([`SPAWN_WAIT_LOG_EVERY`]).
fn wait_line_due(wait: &SpawnWait, frame: u64) -> bool {
    let waited = wait.waited(frame);
    wait.requested && waited > 0 && waited.is_multiple_of(SPAWN_WAIT_LOG_EVERY)
}

/// What the title's spawn did: a vehicle that is there (the log line), or none yet, what the call keeps then.
enum Spawn {
    Made(String),
    Nothing(Retry),
}

/// The most argument slots a native call passes.
const NATIVE_SLOTS: usize = 32;

/// A native's call context as its handler reads it ([`natives`]): the argument slots, where the results go, and the
/// argument count (a negative one sends the handler down its error block); room after it for fields some handlers
/// may use. After kylepelham/El1xr's `modmenu/natives.rs` (GPL-3.0).
#[repr(C)]
struct CallContext {
    args: *mut u64,
    ret: *mut u64,
    count: i32,
    rest: [u32; 23],
}

/// Argument or result slots, 16-byte aligned: a vector is four packed floats in two slots, which a handler may move
/// with aligned loads and stores.
#[repr(C, align(16))]
struct Slots([u64; NATIVE_SLOTS]);

/// Calls the native handler at `entry` with `args` (at most [`NATIVE_SLOTS`]); its first four result slots.
///
/// # Safety
/// `entry` is a native handler of the title ([`natives::scan`]), called on a title thread with the arguments that
/// native takes.
pub unsafe fn call_native(entry: usize, args: &[u64]) -> [u64; 4] {
    let mut slots = Slots([0; NATIVE_SLOTS]);
    let n = args.len().min(NATIVE_SLOTS);
    slots.0[..n].copy_from_slice(&args[..n]);
    let mut ret = Slots([0; NATIVE_SLOTS]);
    let mut context = CallContext {
        args: slots.0.as_mut_ptr(),
        ret: ret.0.as_mut_ptr(),
        count: n as i32,
        rest: [0; 23],
    };
    // SAFETY: the caller's contract: a handler, which takes one call context.
    let handler: unsafe extern "win64" fn(*mut CallContext) = unsafe { std::mem::transmute(entry) };
    // SAFETY: as above; the context and its slots live through the call.
    unsafe { handler(&mut context) };
    [ret.0[0], ret.0[1], ret.0[2], ret.0[3]]
}

/// Where `pattern` is in `code` (`None`: any byte), when it is there once only.
fn find_once(code: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    let fits = |window: &[u8]| {
        window
            .iter()
            .zip(pattern)
            .all(|(byte, want)| want.is_none_or(|w| w == *byte))
    };
    let mut places = code
        .windows(pattern.len())
        .enumerate()
        .filter(|(_, window)| fits(window))
        .map(|(at, _)| at);
    let first = places.next()?;
    places.next().is_none().then_some(first)
}

/// What a `rel32` at `code[field..]` of an instruction that ends at `code[end]` reaches, `code` being at `at`.
fn rel32_target(code: &[u8], at: usize, field: usize, end: usize) -> Option<usize> {
    let rel = i32::from_le_bytes(code.get(field..field + 4)?.try_into().ok()?);
    (at + end).checked_add_signed(rel as isize)
}

const ANY4: [Option<u8>; 4] = [None; 4];

fn bytes(pattern: &[u8]) -> Vec<Option<u8>> {
    pattern.iter().map(|b| Some(*b)).collect()
}

/// In the title's vehicle spawn (`code` at `at`): where it keeps the id of the vehicle it made last, and the
/// function that gives an entity for an id. The spawn begins by taking that vehicle away: `mov ecx, [rip+id];
/// call entity_of; test rax, rax`, then `or dword [rip+id], 1FFFFh` (no entity). Both must name the same place.
fn spawned_id_and_entity_of(code: &[u8], at: usize) -> Option<(usize, usize)> {
    let take = [
        &bytes(&[0x8B, 0x0D])[..],
        &ANY4,
        &bytes(&[0xE8]),
        &ANY4,
        &bytes(&[0x48, 0x85, 0xC0]),
    ]
    .concat();
    let t = find_once(code, &take)?;
    let id = rel32_target(code, at, t + 2, t + 6)?;
    let entity_of = rel32_target(code, at, t + 7, t + 11)?;
    let forget = [
        &bytes(&[0x81, 0x0D])[..],
        &ANY4,
        &bytes(&[0xFF, 0xFF, 0x01, 0x00]),
    ]
    .concat();
    let f = find_once(code, &forget)?;
    (rel32_target(code, at, f + 2, f + 10)? == id).then_some((id, entity_of))
}

/// In GET_CLOSEST_VEHICLE's handler (`code` at `at`): the search it calls, `mov rcx, rbx; call search;
/// vmovups xmm0, [rbx]` (the reference found, two slots, goes to the result).
fn closest_vehicle_search(code: &[u8], at: usize) -> Option<usize> {
    let call = [
        &bytes(&[0x48, 0x89, 0xD9, 0xE8])[..],
        &ANY4,
        &bytes(&[0xC5, 0xF8, 0x10, 0x03]),
    ]
    .concat();
    let c = find_once(code, &call)?;
    rel32_target(code, at, c + 4, c + 8)
}

/// In that search (`code` at `at`): the function that gives a script its reference for an entity, `mov rcx, r14;
/// mov rdx, rbx; mov r8d, 2; call reference_of` (entity, where the two slots go, 2: made when there is none).
fn reference_of_entity(code: &[u8], at: usize) -> Option<usize> {
    let call = [
        &bytes(&[
            0x4C, 0x89, 0xF1, 0x48, 0x89, 0xDA, 0x41, 0xB8, 0x02, 0x00, 0x00, 0x00, 0xE8,
        ])[..],
        &ANY4,
    ]
    .concat();
    let c = find_once(code, &call)?;
    rel32_target(code, at, c + 13, c + 17)
}

/// What the spawned vehicle's reference is read through ([`Game::spawned_places`]).
#[derive(Clone, Copy)]
struct SpawnedPlaces {
    id: usize,
    entity_of: usize,
    reference_of: usize,
}

/// The id the title's spawn keeps and the vehicle that has it, 0 when there is none.
///
/// # Safety
/// On the title's thread, from the deferred call, in the world.
unsafe fn spawned_entity(at: SpawnedPlaces) -> (u32, usize) {
    let id = read_u32(at.id).unwrap_or(NO_SPAWNED);
    // 0 can be a vehicle's id (the first of the pool): it is checked below.
    if id & NO_SPAWNED == NO_SPAWNED {
        return (id, 0);
    }
    let entity_of: unsafe extern "win64" fn(u32) -> usize =
        // SAFETY: the function the title's spawn calls with this id, taken from its code.
        unsafe { std::mem::transmute(at.entity_of) };
    // SAFETY: as the spawn calls it on this thread; it answers 0 for an id with no entity.
    let entity = unsafe { entity_of(id) };
    // The entity must be the one with this id, or it is not what a reference is made of.
    match entity.checked_add(places::ENTITY_ID_AT) {
        Some(id_at) if entity >= 0x10000 && read_u32(id_at) == Some(id) => (id, entity),
        _ => (id, 0),
    }
}

/// The spawned vehicle as a script sees it: the id it was read for and its reference, while the title has it.
/// `pending`: spawns a script asked that the title's thread has not taken yet; while there are any, the vehicle
/// before them is not given any more. Each one taken counts down, done or not; one asked again (nothing made the
/// first time) counts up again until it is taken again.
struct Spawned {
    wanted: bool,
    pending: u32,
    id: u32,
    reference: Option<[u64; 2]>,
}

static SPAWNED: Mutex<Spawned> = Mutex::new(Spawned {
    wanted: false,
    pending: 0,
    id: 0,
    reference: None,
});
static SPAWNED_PLACES: OnceLock<Result<SpawnedPlaces, String>> = OnceLock::new();

/// Whether the vehicle of the title's spawn is there right after the call, from the id it keeps before and after: a
/// changed id that is a vehicle's, or no id to compare (then it is taken as there). An id gone to "none" is not one:
/// the title has removed the vehicle before and makes the new one over the next updates (the log's `…ffff none`
/// then `… read`).
fn spawn_made_one(before: Option<u32>, after: Option<u32>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => before != after && after & NO_SPAWNED != NO_SPAWNED,
        _ => true,
    }
}

/// Where a vehicle cheat's handler at `at` calls, if it is one: `sub rsp, 28h; mov rcx, imm64` (the model's key),
/// then `call rel32` (`code` from `at` on, 19 bytes or more).
fn spawn_call_target(code: &[u8], at: usize) -> Option<usize> {
    let code = code.get(..19)?;
    if code[..6] != [0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9] || code[14] != 0xE8 {
        return None;
    }
    let rel = i32::from_le_bytes(code[15..19].try_into().ok()?);
    (at + 19).checked_add_signed(rel as isize)
}

/// The weather type asked for here and not let go since, -1 for none.
static WEATHER_HELD: AtomicI32 = AtomicI32::new(-1);

/// The weather type held because it was asked for here: it stays until it is let go here
/// (`weather/schedule.rs`).
pub fn weather_held() -> Option<i32> {
    Some(WEATHER_HELD.load(Ordering::Acquire)).filter(|&index| index >= 0)
}

/// The names the menu's weather choices are looked up by in the title's table of weather types (which holds
/// the hashes of its types' names, loaded from the title's data), in the order of the menu's list. The names
/// are the 33 of the title's 167 types whose names are known: their hashes, looked up in the title's table, match
/// the names in modpapi/scripthook-vi's lists (CC BY 4.0). A name the table lacks is said so in the log and
/// nothing changes.
pub const WEATHER_NAMES: [&str; 33] = [
    "sunny",
    "highpressure",
    "am_highpressure_su",
    "am_clear",
    "am_mixed",
    "am_sunny_w",
    "fog",
    "am_fog",
    "am_heavyrain",
    "am_thunder_storm",
    "am_thunder_storm_au",
    "am_thunder_thick_au",
    "am_thunder_lightning_au",
    "am_thunder_lightning_su",
    "am_tropical_storm",
    "am_tropical_storm_au",
    "hurricane",
    "misty",
    "clouds",
    "overcast",
    "overcastdark",
    "drizzle",
    "rain",
    "shower",
    "thunder",
    "thunderstorm",
    "hail",
    "sandstorm",
    "am_sunny",
    "am_overcast",
    "am_veryfoggy",
    "am_clear_au",
    "am_hurricane",
];

/// The menu's vehicle items, in the order of the title's nine vehicle cheats (7 to 15). Which vehicle each
/// cheat holds is not known: the labels are the menu's, the order is the table's.
const SPAWNS: [&str; 9] = [
    "spawn.sports",
    "spawn.super",
    "spawn.muscle",
    "spawn.suv",
    "spawn.offroad",
    "spawn.bike",
    "spawn.boat",
    "spawn.heli",
    "spawn.plane",
];
/// The title's cheat for health and armour, and the first of its vehicle cheats.
const CHEAT_HEALTH: u32 = 2;
const CHEAT_VEHICLES: u32 = 7;

/// Where an index is in a list of hashes.
fn index_of(hashes: &[u32], hash: u32) -> Option<usize> {
    hashes.iter().position(|h| *h == hash)
}

/// One command of `LEONIDA_GAME_ACTIONS_RUN`. A weather name is given back as text: only the running title has
/// the table it is looked up in.
#[derive(Debug, PartialEq)]
enum Command {
    Do(Request),
    WeatherNamed(String),
    /// An item of the menu by its id, and the value its keys would give it.
    Menu(String, Option<f64>),
    /// Every item of the menu that cannot be done now, into the log.
    Check,
    /// The online session, as F1's Online tab asks for it.
    Online(String),
    /// Another setting of DLSS frame generation, from the next frame on.
    Compare(leonida_hle::dlssfg::Compared),
    /// A row of F1 by its key in the settings files, and the value it is given, as written there.
    Setting(String, String),
}

fn parse_command(text: &str) -> Result<Command, String> {
    let mut words = text.split_whitespace();
    let name = words.next().ok_or("an empty command")?;
    let rest: Vec<&str> = words.collect();
    let int = |i: usize| -> Result<i32, String> {
        let word = rest
            .get(i)
            .ok_or_else(|| format!("{name}: a number is missing"))?;
        word.parse::<i32>()
            .map_err(|_| format!("{name}: {word} is not a number"))
    };
    let float = |i: usize| -> Result<f32, String> {
        let word = rest
            .get(i)
            .ok_or_else(|| format!("{name}: a number is missing"))?;
        word.parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{name}: {word} is not a number"))
    };
    Ok(Command::Do(match name {
        "info" => Request::Info,
        "lookpush" => {
            let (x, y, seconds) = (float(0)?, float(1)?, float(2)?);
            if !(-1.0..=1.0).contains(&x) || !(-1.0..=1.0).contains(&y) {
                return Err("lookpush: x and y are from -1 to 1".into());
            }
            if !(0.0..=60.0).contains(&seconds) {
                return Err("lookpush: the seconds are from 0 to 60".into());
            }
            Request::LookPush { x, y, seconds }
        }
        "cheat" => Request::Cheat(u32::try_from(int(0)?).map_err(|_| "cheat: a number from 0 on")?),
        "wanted" => Request::Wanted(int(0)?),
        "time" => Request::Time {
            hour: int(0)?,
            minute: if rest.len() > 1 { int(1)? } else { 0 },
            second: if rest.len() > 2 { int(2)? } else { 0 },
        },
        "hours" => Request::Hours(int(0)?),
        "pause" => Request::ClockPaused(int(0)? != 0),
        "weather" => match rest.first().copied() {
            Some("free") => Request::WeatherFree,
            Some("freeze") => Request::WeatherFreeze,
            Some(word) => match word.parse::<u32>() {
                Ok(index) => Request::Weather(index),
                Err(_) => return Ok(Command::WeatherNamed(word.to_owned())),
            },
            None => return Err("weather: a type's number or name, or free".into()),
        },
        "nudge" => Request::Warp {
            to: [float(0)?, float(1)?, float(2)?],
            relative: true,
            frames: if rest.len() > 3 {
                int(3)?.clamp(1, 600) as u32
            } else {
                30
            },
        },
        "spawn" => {
            let word = rest.first().ok_or("spawn: a model's name or 0x key")?;
            Request::Spawn(match word.strip_prefix("0x") {
                Some(hex) => u64::from_str_radix(hex, 16)
                    .map_err(|_| format!("spawn: {word} is not a key"))?,
                None => model_key(word),
            })
        }
        "god" => Request::God(int(0)? != 0),
        "teleport" => Request::Teleport {
            to: [float(0)?, float(1)?, float(2)?],
        },
        "lift" => Request::Lift(float(0)?),
        "action" => {
            let id = rest.first().ok_or("action: a menu id")?;
            Request::Effect(
                effects::action_index(id)
                    .ok_or_else(|| format!("action: {id} is not a menu action"))?,
            )
        }
        "toggle" => {
            let id = rest.first().ok_or("toggle: a menu id and 0 or 1")?;
            Request::Toggle((*id).to_owned(), int(1)? != 0)
        }
        "native" => {
            let slot = |word: &str| -> Result<u64, String> {
                match word.strip_prefix("0x") {
                    Some(hex) => u64::from_str_radix(hex, 16).ok(),
                    None => word.parse::<i64>().ok().map(|v| v as u64),
                }
                .ok_or_else(|| format!("native: {word} is not a number"))
            };
            let hash = rest
                .first()
                .ok_or("native: a hash (0x...) and its arguments")?;
            if !hash.starts_with("0x") {
                return Err(format!("native: {hash} is not a 0x hash"));
            }
            let args = rest[1..]
                .iter()
                .map(|w| slot(w))
                .collect::<Result<Vec<u64>, String>>()?;
            if args.len() > NATIVE_SLOTS {
                return Err(format!("native: at most {NATIVE_SLOTS} arguments"));
            }
            Request::Native {
                hash: slot(hash)?,
                args,
            }
        }
        "menu" => {
            let id = rest.first().ok_or("menu: an item's id, and its value")?;
            let value = if rest.len() > 1 { Some(f64::from(float(1)?)) } else { None };
            return Ok(Command::Menu((*id).to_owned(), value));
        }
        "check" => return Ok(Command::Check),
        "setting" => {
            return match rest[..] {
                [key, value] => Ok(Command::Setting(key.to_owned(), value.to_owned())),
                _ => Err("setting: a key and a value, as in settings.ini".into()),
            };
        }
        "fgsep" => {
            let setting = leonida_hle::dlssfg::Compared::separation(float(0)?);
            return setting.map(Command::Compare).ok_or_else(|| "fgsep: 0, or 0.05 to 100 metres".to_owned());
        }
        "fgdilated" => return Ok(Command::Compare(leonida_hle::dlssfg::Compared::Dilated(int(0)? != 0))),
        "fgformats" => return Ok(Command::Compare(leonida_hle::dlssfg::Compared::Formats(int(0)? != 0))),
        "fgcar" => return Ok(Command::Compare(leonida_hle::dlssfg::Compared::Car(int(0)? != 0))),
        "online" => {
            // (An invitation may have a space in it.)
            let what = Some(rest.join(" ")).filter(|w| !w.is_empty());
            return what.map(Command::Online).ok_or_else(|| {
                "online: host, host:<port>, join:<invitation>, invite, leave or status".to_owned()
            });
        }
        _ => return Err(format!("{name}: not a command")),
    }))
}

/// What the menu gives item `id` for `value`: by the item's kind, as the menu itself would.
fn menu_value(id: &str, value: Option<f64>) -> Result<Value, String> {
    use leonida_menu::model::Kind;
    let kind = leonida_menu::tree::pages_with_mods().into_iter().flat_map(|p| p.items).find(|i| i.id == id).map(|i| i.kind);
    let given = || value.ok_or_else(|| format!("menu: {id} takes a value"));
    Ok(match kind.ok_or_else(|| format!("menu: {id} is not an item"))? {
        Kind::Toggle => Value::Bool(given()? != 0.0),
        Kind::Number { .. } => Value::Number(given()?),
        Kind::Choice(_) => Value::Index(given()? as usize),
        _ => Value::None,
    })
}

/// Does a command of a test: queued for the title's thread, or given to the menu's own hook as a key press would.
fn run_command(command: Command) {
    let request = match command {
        Command::Do(request) => request,
        Command::WeatherNamed(name) => {
            let found = GAME.get().and_then(Game::weather).and_then(|w| index_of(&w.hashes, joaat(&name)));
            match found {
                Some(index) => Request::Weather(index as u32),
                None => return log(&format!("the title has no weather type named {name}")),
            }
        }
        Command::Menu(id, value) => {
            let can = available(&id);
            let done = match can {
                Some(Err(why)) => format!("cannot be done: {why}"),
                // An item of a Lua mod's page.
                None if id.starts_with("mod.") => match menu_value(&id, value) {
                    Ok(value) => format!("{:?}", leonida_menu::mods::apply(&id, value)),
                    Err(why) => why,
                },
                // As the menu does: the player's own teleports.
                None => {
                    use leonida_menu::actions::GameActions;
                    let mut player = leonida_menu::actions::Player;
                    // The player's own positions are on no page until it opens.
                    let made = ["teleport.slot.", "teleport.forget.", "teleport.save_as"].iter().any(|start| id.starts_with(start));
                    let item = if made {
                        Some((leonida_menu::shelf::lasting(&id), Ok(Value::None)))
                    } else {
                        let known = leonida_menu::tree::pages().into_iter().flat_map(|p| p.items).find(|i| i.id == id);
                        known.map(|item| (item.id, menu_value(&id, value)))
                    };
                    match item {
                        Some((id, Ok(value))) => format!("{:?}", player.available(id).and_then(|()| player.apply(id, value))),
                        _ => "not an item".to_owned(),
                    }
                }
                Some(Ok(())) => match menu_value(&id, value) {
                    Ok(value) => format!("{:?}", apply(&id, value)),
                    Err(why) => why,
                },
            };
            return log(&format!("menu {id} {value:?}: {done}"));
        }
        Command::Check => {
            for item in leonida_menu::tree::pages().into_iter().flat_map(|p| p.items) {
                if !item.id.is_empty() && !item.id.starts_with("go.") {
                    match available(item.id) {
                        Some(Ok(())) => {}
                        Some(Err(why)) => log(&format!("check {}: {why}", item.id)),
                        None => log(&format!("check {}: nothing of the title's stands behind it", item.id)),
                    }
                }
            }
            return log("check done");
        }
        // Without the code or address asked for: the session's own line says what F1 shows of it.
        Command::Online(what) => {
            let kind = what.split(':').next().unwrap_or_default();
            let said = match kind {
                "share" => leonida_hle::online::share::asked(&what),
                "together" => leonida_hle::online::together::asked(&what),
                _ => leonida_hle::settings::online_asked(&what),
            };
            return log(&format!("online {kind}: {said:?}"));
        }
        Command::Compare(what) => {
            leonida_hle::dlssfg::compare(what);
            return log(&format!("frame generation: {what:?}"));
        }
        Command::Setting(key, value) => {
            return log(&match setting(&key, &value, tests()) {
                Ok(done) => format!("setting {key}: {done}"),
                Err(why) => format!("setting {key} {value}: refused: {why}"),
            });
        }
    };
    log(&format!("asking {request:?} (updates so far: {})", FRAMES.load(Ordering::Relaxed)));
    ask(request);
}

/// Whether the run is a test's: `LEONIDA_GAME_ACTIONS=1`, not the trainer alone.
fn tests() -> bool {
    places::wanted_with(std::env::var_os(places::ENV).as_deref(), false)
}

/// F1's row `key` given the `value`, for a test (`tests`): the way a player's pick goes, the settings file written too.
fn setting(key: &str, value: &str, tests: bool) -> Result<String, String> {
    if !tests {
        return Err(FOR_A_TEST.into());
    }
    leonida_hle::settings::set_by_words(key, value)
}

const FOR_A_TEST: &str = "for a test: LEONIDA_GAME_ACTIONS=1 allows it";

/// `LEONIDA_GAME_ACTIONS_FILE`: the lines added to that file are commands, done as they come (a test that looks at
/// what each did before it asks the next).
fn follow_file(path: PathBuf) {
    let mut done = std::fs::metadata(&path).map_or(0, |m| m.len() as usize);
    let spawned = std::thread::Builder::new().name("leonida-game-actions-file".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        let Ok(text) = std::fs::read(&path) else { continue };
        done = done.min(text.len());
        let Some(end) = text[done..].iter().rposition(|b| *b == b'\n') else { continue };
        let new = String::from_utf8_lossy(&text[done..done + end]).into_owned();
        done += end + 1;
        for line in new.lines().map(str::trim).filter(|l| !l.is_empty()) {
            match parse_command(line) {
                Ok(command) => run_command(command),
                Err(why) => log(&format!("{}: {why}", sayable(line))),
            }
        }
    });
    if spawned.is_err() {
        log("the commands' file could not be followed");
    }
}

/// A command as it may be written in a log: without the invitation of a session to join.
fn sayable(line: &str) -> &str {
    line.find("join:").map_or(line, |at| &line[..at])
}

/// `LEONIDA_GAME_ACTIONS_RUN`: `<seconds>:<command>` parts between `;`, in the order given.
fn parse_script(text: &str) -> Result<Vec<(f32, Command)>, String> {
    text.split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (at, command) = part
                .split_once(':')
                .ok_or_else(|| format!("{}: expected <seconds>:<command>", sayable(part)))?;
            let at = at
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|s| s.is_finite() && *s >= 0.0);
            Ok((
                at.ok_or_else(|| format!("{}: the seconds do not read", sayable(part)))?,
                parse_command(command)?,
            ))
        })
        .collect()
}

fn valid_time(hour: i32, minute: i32, second: i32) -> bool {
    (0..24).contains(&hour) && (0..60).contains(&minute) && (0..60).contains(&second)
}

fn out_dir() -> PathBuf {
    std::env::temp_dir().join("leonida-actions")
}

/// A line for the console and the log file. Writes the file sink first, so a
/// stderr nothing reads (a closed pipe at shutdown, from the title frame hook
/// or the `leonida-game-actions` thread) still leaves the line in the file;
/// the failed write is dropped, as everywhere else in this program (`out`).
fn log(line: &str) {
    log_to(&out_dir(), line);
}

fn log_to(dir: &Path, line: &str) {
    use std::io::Write as _;
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("log.txt"))
    {
        let _ = writeln!(file, "{line}");
    }
    say_err!("Leonida: game actions: {line}");
}

fn thread_id() -> u64 {
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }
    // SAFETY: a call without arguments or conditions.
    u64::from(unsafe { GetCurrentThreadId() })
}

/// The PC's local hour, minute and second.
fn local_time() -> (i32, i32, i32) {
    unsafe extern "system" {
        fn GetLocalTime(time: *mut [u16; 8]);
    }
    let mut time = [0u16; 8];
    // SAFETY: fills the eight words of a SYSTEMTIME.
    unsafe { GetLocalTime(&mut time) };
    (i32::from(time[4]), i32::from(time[5]), i32::from(time[6]))
}

fn read_u32(address: usize) -> Option<u32> {
    let mut b = [0u8; 4];
    mem::read(address, &mut b).then(|| u32::from_le_bytes(b))
}

/// Three floats at `address`, when they are numbers of a place in a world.
fn read_vector(address: usize) -> Option<[f32; 3]> {
    let b = mem::read_vec(address, 12)?;
    let v: [f32; 3] =
        std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
    v.iter()
        .all(|c| c.is_finite() && c.abs() < 1.0e6)
        .then_some(v)
}

/// What the weather state holds.
struct Weather {
    hashes: Vec<u32>,
    prev: u32,
    next: u32,
    forced: u32,
}

const CHEAT_SITES: &[Site] = &[Site::CheatDispatch, Site::CheatTable, Site::PlayerPed];
const WANTED_SITES: &[Site] = &[
    Site::WantedSet,
    Site::WantedGet,
    Site::WantedLevelAt,
    Site::PlayerPed,
];
const CLOCK_SITES: &[Site] = &[Site::ClockSet, Site::ClockTime];
const WEATHER_SITES: &[Site] = &[
    Site::WeatherForce,
    Site::WeatherClear,
    Site::Weather,
    Site::WeatherPrev,
    Site::WeatherNext,
    Site::WeatherForced,
    Site::WeatherTypes,
];

/// The title goes on, and our turn does not come: a mod has put a function of its own in the place of the whole cheat input
/// function, or taken the call of it away. It is told by the title's clock. That goes on in a step of the same update, right
/// behind the one we are in, and stands still in every pause, the player's, a menu's and the system's: in a pause neither it
/// nor our count goes on. Where the clock itself is stopped, by a mission, by our menu or by a mod, nothing is said. (Read in the
/// title's code. Not seen in a game yet.)
#[derive(Default)]
struct KeptOut {
    /// Our updates and the title's clock at the last look.
    frames: u64,
    clock: Option<[i32; 4]>,
    /// How many looks in a row found the clock gone on and no update of ours.
    ran: u32,
    /// It is so, until an update comes by again; and it was said in the log.
    so: bool,
    said: bool,
}

/// How often a thread of ours looks, and after how many looks in a row it is believed. A load sets the clock, maybe more than once
/// while it lasts; that the clock runs, another time at every one of ten looks, it does with its world alone. Whoever counted
/// the changes only, however many, would add up the loads of a long wait.
const KEPT_OUT_EVERY: Duration = Duration::from_secs(1);
const KEPT_OUT_LOOKS: u32 = 10;

impl KeptOut {
    /// One look. Whether it is so.
    fn look(&mut self, frames: u64, clock: Option<[i32; 4]>) -> bool {
        let comes_by = frames != self.frames;
        let runs = !comes_by && clock.is_some() && self.clock.is_some() && clock != self.clock;
        self.ran = if runs { self.ran.saturating_add(1) } else { 0 };
        self.so = !comes_by && (self.so || self.ran >= KEPT_OUT_LOOKS);
        (self.frames, self.clock) = (frames, clock);
        self.so
    }
}

impl Game {
    /// The site's address in this run.
    fn at(&self, site: Site) -> Option<usize> {
        self.sites.get(site).map(|rva| self.base + rva)
    }

    /// The player's ped, when there is one.
    fn ped(&self) -> Option<usize> {
        let ped = mem::read_u64(self.at(Site::PlayerPed)?)? as usize;
        (ped > 0x10000).then_some(ped)
    }

    fn position(&self) -> Option<[f32; 3]> {
        read_vector(self.ped()? + places::ENTITY_POSITION_AT)
    }

    fn forward(&self) -> Option<[f32; 3]> {
        read_vector(self.ped()? + places::ENTITY_FORWARD_AT)
    }

    /// Hour, minute, second.
    fn clock(&self) -> Option<(i32, i32, i32)> {
        let b = mem::read_vec(self.at(Site::ClockTime)?, 12)?;
        let n = |i: usize| i32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        valid_time(n(0), n(1), n(2)).then(|| (n(0), n(1), n(2)))
    }

    fn weather(&self) -> Option<Weather> {
        let count = read_u32(self.at(Site::Weather)?)? as usize;
        let types = mem::read_u64(self.at(Site::WeatherTypes)?)? as usize;
        // A table that is not loaded yet, or is not one.
        if count == 0 || count > 256 || types < 0x10000 {
            return None;
        }
        let hashes = (0..count)
            .map(|i| read_u32(types + i * places::WEATHER_TYPE_STRIDE))
            .collect::<Option<Vec<u32>>>()?;
        Some(Weather {
            hashes,
            prev: read_u32(self.at(Site::WeatherPrev)?)?,
            next: read_u32(self.at(Site::WeatherNext)?)?,
            forced: read_u32(self.at(Site::WeatherForced)?)?,
        })
    }

    /// One look at whether the title goes on without us ([`KeptOut`]), at `frames` updates of ours; the log says so the first
    /// time. Whether it was said now.
    fn looks_out(&self, frames: u64) -> bool {
        let clock = self.at(Site::ClockTime).and_then(|at| mem::read_vec(at, 16)).map(|b| {
            [0, 4, 8, 12].map(|i| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]))
        });
        let mut look = self.kept_out.lock().unwrap_or_else(|e| e.into_inner());
        let first = look.look(frames, clock) && !std::mem::replace(&mut look.said, true);
        // (The menu asks for it too, and shall not wait for the log.)
        drop(look);
        if first {
            say_err!(
                "game actions   the title goes on and does not come by here (updates so far: {frames}): a mod has taken its \
                 whole cheat update over. What the menu and the mods ask for waits."
            );
        }
        first
    }

    /// Whether what `sites` name was found and the title's update runs.
    fn ready(&self, sites: &[Site], needs_player: bool) -> Result<(), String> {
        if BROKEN.load(Ordering::Relaxed) {
            return Err(
                "Stopped: the runtime's own work in the title failed once (see the log).".into(),
            );
        }
        if !self.sites.has(sites) {
            return Err(
                "Not in this executable: the title's code for it was not found (another build)."
                    .into(),
            );
        }
        if self.kept_out.lock().unwrap_or_else(|e| e.into_inner()).so {
            return Err("Another mod has taken the title's cheat update over, where this is done.".into());
        }
        if FRAMES.load(Ordering::Relaxed) == 0 {
            return Err("Not yet: the title's update has not run (still loading).".into());
        }
        if needs_player && self.ped().is_none() {
            return Err("Not yet: there is no player in the world.".into());
        }
        Ok(())
    }

    /// The wanted level of the ped at `ped`.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn wanted_level(&self, ped: usize) -> Option<i32> {
        let get: unsafe extern "win64" fn(u32) -> usize =
            // SAFETY: the address of the title's function, found by its pattern.
            unsafe { std::mem::transmute(self.at(Site::WantedGet)?) };
        let id = read_u32(ped + places::ENTITY_ID_AT)?;
        // SAFETY: the title's own lookup, called as the title's wanted-level function calls it.
        let state = unsafe { get(id) };
        if state < 0x10000 {
            return None;
        }
        read_u32(state + self.sites.get(Site::WantedLevelAt)?).map(|level| level as i32)
    }

    /// Does one request.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn perform(&self, request: &Request, frame: u64) -> Result<String, String> {
        let missing = "the title's code for it was not found";
        match *request {
            Request::Cheat(number) => {
                if number >= places::CHEATS {
                    return Err(format!(
                        "cheat {number}: the title's table has {} cheats",
                        places::CHEATS
                    ));
                }
                let (Some(dispatch), Some(table)) =
                    (self.at(Site::CheatDispatch), self.at(Site::CheatTable))
                else {
                    return Err(missing.into());
                };
                // The table's entry is a function of the title, or the table is not what it was taken for.
                let handler = mem::read_u64(table + number as usize * 8).unwrap_or(0) as usize;
                if !(self.base..self.base + self.size).contains(&handler) {
                    return Err(format!(
                        "cheat {number}: the table's entry is not code of the title"
                    ));
                }
                let dispatch: unsafe extern "win64" fn(*const u32) =
                    // SAFETY: the address of the title's dispatcher, found by its pattern.
                    unsafe { std::mem::transmute(dispatch) };
                // Only once the cheat runs: one its checks turn down leaves the retries waiting.
                if (CHEAT_VEHICLES..CHEAT_VEHICLES + SPAWNS.len() as u32).contains(&number) {
                    let dropped = {
                        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                        let mut waits = SPAWN_WAITS.lock().unwrap_or_else(|e| e.into_inner());
                        drop_retries(&mut waits, &mut spawned.pending)
                    };
                    for wait in dropped {
                        placed::made_nothing(wait.key);
                        log(&format!(
                            "update {frame}: vehicle {:#018x}: not looked at again, vehicle cheat {number} runs",
                            wait.key
                        ));
                        if wait.requested {
                            // SAFETY: on the title's thread; SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
                            let _ = unsafe { self.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[wait.key]) };
                        }
                    }
                }
                // SAFETY: what the title does with a typed cheat: the dispatcher with the cheat's number.
                unsafe { dispatch(&number) };
                Ok(format!("cheat {number} run by the title"))
            }
            Request::Wanted(level) => {
                let level = level.clamp(0, 6);
                let ped = self.ped().ok_or("no player")?;
                let Some(set) = self.at(Site::WantedSet) else {
                    return Err(missing.into());
                };
                // SAFETY: forwarded from this function's contract.
                let now =
                    unsafe { self.wanted_level(ped) }.ok_or("the player has no wanted state")?;
                if now == level {
                    return Ok(format!("wanted level already {level}"));
                }
                let set: unsafe extern "win64" fn(usize, i32, u32, u32, u32) =
                    // SAFETY: the address of the title's function, found by its pattern.
                    unsafe { std::mem::transmute(set) };
                // The flags the title's own two cheats pass: (0, 1, 1) to raise, (1, 1, 1) to lower.
                // SAFETY: the title's function with the player's ped, as its cheats call it.
                unsafe { set(ped, level, u32::from(level < now), 1, 1) };
                // Cleared, the HUD kept its stars (run d179): the native that resets the ped's wanted state too.
                if level == 0 && self.natives.find(CLEAR_PLAYER_WANTED_LEVEL).is_some() {
                    // SAFETY: forwarded from this function's contract; PLAYER_PED_ID takes no arguments, and
                    // CLEAR_PLAYER_WANTED_LEVEL the reference's two slots.
                    if let Ok(me) = unsafe { self.native(PLAYER_PED_ID, &[]) }
                        && me[0] != 0
                    {
                        let _ = unsafe { self.native(CLEAR_PLAYER_WANTED_LEVEL, &[me[0], me[1]]) };
                    }
                }
                // SAFETY: forwarded from this function's contract.
                let mut after = unsafe { self.wanted_level(ped) }.unwrap_or(-1);
                // The first star is not always taken by the cheats' function: the native the scripts raise it with.
                if after < level && self.natives.find(RAISE_PLAYER_WANTED_LEVEL).is_some() {
                    // SAFETY: the player's two slots, then an int.
                    unsafe { self.on_player(RAISE_PLAYER_WANTED_LEVEL, &[level as u64]) }?;
                    // SAFETY: forwarded from this function's contract.
                    after = unsafe { self.wanted_level(ped) }.unwrap_or(-1);
                }
                wanted_seen(after);
                Ok(format!("wanted level {now} -> {level} asked, now {after}"))
            }
            Request::Time {
                hour,
                minute,
                second,
            } => {
                if !valid_time(hour, minute, second) {
                    return Err(format!("{hour}:{minute}:{second} is not a time of day"));
                }
                let Some(set) = self.at(Site::ClockSet) else {
                    return Err(missing.into());
                };
                let before = self.clock();
                // A time given while the clock is held is the one it is held at.
                if let Some(held) = CLOCK_HELD.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    *held = (hour, minute, second);
                }
                let set: unsafe extern "win64" fn(i32, i32, i32) =
                    // SAFETY: the address of the title's function, found by its pattern.
                    unsafe { std::mem::transmute(set) };
                // SAFETY: the title's own setter of the time of day, three numbers in range.
                unsafe { set(hour, minute, second) };
                Ok(format!("time {before:?} -> {:?}", self.clock()))
            }
            Request::Hour(hour) => {
                let (_, minute, _) = self.clock().ok_or("the clock does not read")?;
                // SAFETY: forwarded from this function's contract.
                unsafe {
                    self.perform(
                        &Request::Time {
                            hour,
                            minute,
                            second: 0,
                        },
                        frame,
                    )
                }
            }
            Request::Hours(by) => {
                let (hour, minute, second) = self.clock().ok_or("the clock does not read")?;
                let hour = (hour + by).rem_euclid(24);
                // SAFETY: forwarded from this function's contract.
                unsafe {
                    self.perform(
                        &Request::Time {
                            hour,
                            minute,
                            second,
                        },
                        frame,
                    )
                }
            }
            Request::ClockPaused(paused) => {
                let held = if paused { Some(self.clock().ok_or("the clock does not read")?) } else { None };
                *CLOCK_HELD.lock().unwrap_or_else(|e| e.into_inner()) = held;
                // The title's own switch as well: its setter is this one store.
                if let Some(at) = self.at(Site::ClockPaused) {
                    mem::write(at, &[u8::from(paused)]);
                }
                Ok(format!(
                    "clock {}",
                    if paused { "stopped" } else { "running" }
                ))
            }
            Request::Weather(index) => {
                let weather = self.weather().ok_or("the weather table does not read")?;
                if index as usize >= weather.hashes.len() {
                    return Err(format!(
                        "weather {index}: the title has {} types",
                        weather.hashes.len()
                    ));
                }
                let Some(force) = self.at(Site::WeatherForce) else {
                    return Err(missing.into());
                };
                let force: unsafe extern "win64" fn(u32, u32) =
                    // SAFETY: the address of the title's function, found by its pattern.
                    unsafe { std::mem::transmute(force) };
                WEATHER_HELD.store(index as i32, Ordering::Release);
                // SAFETY: the title's own function, with a type index below its count and no flag.
                unsafe { force(index, 0) };
                let after = self.weather().map(|w| (w.prev, w.next, w.forced as i32));
                Ok(format!(
                    "weather type {index} forced (was {} -> {}), now {after:?}",
                    weather.prev, weather.next
                ))
            }
            Request::WeatherFreeze => {
                let weather = self.weather().ok_or("the weather table does not read")?;
                // SAFETY: forwarded from this function's contract.
                unsafe { self.perform(&Request::Weather(weather.next), frame) }
            }
            Request::WeatherFree => {
                let Some(clear) = self.at(Site::WeatherClear) else {
                    return Err(missing.into());
                };
                let clear: unsafe extern "win64" fn() =
                    // SAFETY: the address of the title's function, found by its pattern.
                    unsafe { std::mem::transmute(clear) };
                WEATHER_HELD.store(-1, Ordering::Release);
                // SAFETY: the title's own function, which takes nothing.
                unsafe { clear() };
                Ok("weather runs again".into())
            }
            Request::Warp {
                to,
                relative,
                frames,
            } => {
                if !warp_allowed() {
                    return Err(
                        "moving the ped is an experiment: LEONIDA_GAME_ACTIONS_WARP=1 allows it"
                            .into(),
                    );
                }
                let here = self.position().ok_or("no player")?;
                let to = if relative {
                    [here[0] + to[0], here[1] + to[1], here[2] + to[2]]
                } else {
                    to
                };
                *WARP.lock().unwrap_or_else(|e| e.into_inner()) = Some((to, frames.max(1)));
                Ok(format!(
                    "ped at {here:?}: its position is written as {to:?} for {frames} frames"
                ))
            }
            Request::Spawn(key) => {
                // The title's spawn waits on this thread until the model is loaded, which with a low streaming
                // budget never came (a freeze): the model is asked for first and the spawn done once it is loaded,
                // at a later update ([`Game::step_spawn_waits`]). Still pending for a script until then.
                let checked = self
                    .ped()
                    .ok_or("no player")
                    .map_err(String::from)
                    .and_then(|_| self.spawn_function());
                if let Err(why) = checked {
                    // Taken, not done: the next vehicle read is the one there was.
                    let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                    spawned.pending = spawned.pending.saturating_sub(1);
                    return Err(why);
                }
                // SAFETY: forwarded from this function's contract.
                let asked = after_model_ask(
                    key,
                    unsafe { self.ask_for_model(key) },
                    count_down_one,
                    placed::made_nothing,
                )?;
                let dropped = {
                    let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                    let mut waits = SPAWN_WAITS.lock().unwrap_or_else(|e| e.into_inner());
                    let dropped = newest_only(&mut waits, &mut spawned.pending);
                    waits.push_back(SpawnWait {
                        key,
                        asked_at: frame,
                        asked_when: Instant::now(),
                        requested: true,
                        retry: None,
                    });
                    dropped
                };
                // The same model asked again: its placing and its model are the new spawn's.
                for wait in dropped.iter().filter(|w| w.key != key) {
                    placed::made_nothing(wait.key);
                    if wait.requested {
                        // SAFETY: on the title's thread; SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
                        let _ = unsafe { self.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[wait.key]) };
                    }
                }
                if !dropped.is_empty() {
                    log(&format!("update {frame}: {} spawns not begun left out for the one asked now", dropped.len()));
                }
                // SAFETY: forwarded from this function's contract; it may spawn at once, the model there already.
                unsafe { self.step_spawn_waits(frame) };
                Ok(format!("vehicle {key:#018x}: {asked}"))
            }
            Request::God(on) => {
                GOD.store(on, Ordering::Relaxed);
                GOD_AT.store(frame, Ordering::Relaxed);
                // SAFETY: forwarded from this function's contract; PLAYER_PED_ID takes no arguments.
                let me = unsafe { self.native(PLAYER_PED_ID, &[]) }?;
                if me[0] == 0 {
                    return Err("no player reference".into());
                }
                // SAFETY: as above; SET_ENTITY_INVINCIBLE with the reference's two slots and on or off.
                unsafe { self.native(SET_ENTITY_INVINCIBLE, &[me[0], me[1], u64::from(on)]) }?;
                Ok(format!(
                    "god mode {} (the player's reference {:#x} {:#x})",
                    if on { "on" } else { "off" },
                    me[0],
                    me[1]
                ))
            }
            Request::Teleport { to } => {
                // SAFETY: forwarded from this function's contract; PLAYER_PED_ID takes no arguments.
                let me = unsafe { self.native(PLAYER_PED_ID, &[]) }?;
                if me[0] == 0 {
                    return Err("no player reference".into());
                }
                let [x, y, z] = to.map(f32::to_bits);
                let place = [u64::from(x) | u64::from(y) << 32, u64::from(z)];
                // The three axis flags off and the area cleared, as the studio's earlier games' trainers call it
                // (what the flags do here is not checked); the last float 0.
                // SAFETY: as above; SET_ENTITY_COORDS with its nine slots.
                unsafe {
                    self.native(
                        SET_ENTITY_COORDS,
                        &[me[0], me[1], place[0], place[1], 0, 0, 0, 1, 0],
                    )
                }?;
                // SAFETY: forwarded from this function's contract.
                let world = unsafe { self.world_position() };
                Ok(format!(
                    "the player set at ({:.1}, {:.1}, {:.1}); now at {world:?} in the world ({:?} as the ped keeps it)",
                    to[0],
                    to[1],
                    to[2],
                    self.position()
                ))
            }
            Request::Lift(by) => {
                // SAFETY: forwarded from this function's contract.
                let [x, y, z] = unsafe { self.world_position() }
                    .ok_or("the player's place in the world does not read")?;
                // SAFETY: as above.
                unsafe { self.perform(&Request::Teleport { to: [x, y, z + by] }, frame) }
            }
            Request::Natives { .. } => {
                Err("a script's natives are done by the update itself".into())
            }
            Request::Native { hash, ref args } => {
                // SAFETY: forwarded from this function's contract; the arguments are the asker's.
                let out = unsafe { self.native(hash, args) }?;
                Ok(format!("native {hash:#018x} {args:x?}: {out:x?}"))
            }
            // SAFETY: forwarded from this function's contract.
            Request::Info => Ok(unsafe { self.info(frame) }),
            Request::LookPush { x, y, seconds } => Ok(look_push(x, y, seconds)),
            // SAFETY: forwarded from this function's contract.
            Request::Effect(index) => unsafe { effects::run(self, index) },
            // SAFETY: forwarded from this function's contract.
            Request::Weapon(hash) => unsafe { weapons::give_one(self, hash, weapons::AMMO) }.map(|done| done.1),
            Request::Toggle(ref id, on) => effects::set(id, on).ok_or_else(|| format!("{id} is not a menu toggle")),
        }
    }

    /// Asks the title to stream the model of `key` (REQUEST_MODEL): a line for the log, or why it is not spawned
    /// ([`model_asked`]). IS_MODEL_IN_CDIMAGE and IS_MODEL_A_VEHICLE, when found, are looked at first. They take the
    /// same model argument as REQUEST_MODEL and HAS_MODEL_LOADED, which answered for the spawn's key in every run;
    /// neither ever said no to a key the menu or a script asked for (the three models spawned through the wait by
    /// 13/12/2026).
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn ask_for_model(&self, key: u64) -> Result<String, String> {
        let said_no = [
            (IS_MODEL_IN_CDIMAGE, "IS_MODEL_IN_CDIMAGE"),
            (IS_MODEL_A_VEHICLE, "IS_MODEL_A_VEHICLE"),
        ]
        .into_iter()
        .filter(|(hash, _)| self.natives.find(*hash).is_some())
        // SAFETY: forwarded from this function's contract; the native takes a model.
        .find(|(hash, _)| unsafe { self.native(*hash, &[key]) }.is_ok_and(|out| out[0] as u32 == 0))
        .map(|(_, name)| name);
        let can_wait = self.natives.find(HAS_MODEL_LOADED).is_some();
        model_asked(said_no, can_wait, || {
            // SAFETY: as above; REQUEST_MODEL takes a model and a flag.
            unsafe { self.native(REQUEST_MODEL, &[key, 0]) }.map(|_| ())
        })
    }

    /// Spawns the waiting vehicles whose model is loaded, or that waited long enough, in the order asked, and gives
    /// up those whose model did not come in time; the first one still waiting stops the rest until a later update.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn step_spawn_waits(&self, frame: u64) {
        loop {
            // Only this thread changes the list: the first one copied out, the lock not held across the title's code.
            let Some(wait) = SPAWN_WAITS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .front()
                .copied()
            else {
                return;
            };
            let loaded = if wait.requested {
                // SAFETY: forwarded from this function's contract; HAS_MODEL_LOADED takes a model.
                unsafe { self.native(HAS_MODEL_LOADED, &[wait.key]) }
                    .ok()
                    .map(|out| out[0] as u32 != 0)
            } else {
                None
            };
            // Being made: there or not, looked at every update, so that it is placed as soon as it is.
            let step = if made_late(wait.retry, self.spawned_places_once().and_then(|at| read_u32(at.id))) {
                SpawnStep::Spawn { loaded: true }
            } else {
                wait.step(loaded, frame, Instant::now())
            };
            if step == SpawnStep::Wait && wait_line_due(&wait, frame) {
                log(&format!(
                    "update {frame}: vehicle {:#018x}: HAS_MODEL_LOADED {} after {} updates",
                    wait.key,
                    match loaded {
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "no answer",
                    },
                    wait.waited(frame)
                ));
            }
            let took = {
                let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                let mut waits = SPAWN_WAITS.lock().unwrap_or_else(|e| e.into_inner());
                take_first(&mut waits, &mut spawned.pending, step)
            };
            match took {
                Took::Waits => return,
                Took::GaveUp { wait, let_model_go } => log(&give_up(
                    wait,
                    let_model_go,
                    frame,
                    placed::made_nothing,
                    |key| {
                        // SAFETY: forwarded from this function's contract; SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
                        let _ = unsafe { self.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[key]) };
                    },
                )),
                Took::NotMade { wait } => {
                    // The vehicle there was, if it stays, is neither moved nor entered.
                    placed::made_nothing(wait.key);
                    if wait.requested {
                        // SAFETY: forwarded from this function's contract; SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
                        let _ = unsafe { self.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[wait.key]) };
                    }
                    log(&format!(
                        "update {frame}: vehicle {:#018x} not spawned: the title's spawn, called {SPAWN_CALLS} times, \
                         made nothing",
                        wait.key
                    ));
                }
                // SAFETY: forwarded from this function's contract.
                Took::Spawn { wait, loaded } => unsafe { self.spawn_taken(wait, loaded, frame) },
            }
        }
    }

    /// The title's spawn for a wait taken out of the list ([`take_first`]), and what follows: logged, put
    /// first in the list again while its vehicle is being made, its model let go once it is there.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn spawn_taken(&self, wait: SpawnWait, loaded: bool, frame: u64) {
        let waited = wait.waited(frame);
        let how = match (wait.requested, loaded) {
            _ if wait.retry.is_some() => format!("{waited} updates after the call"),
            (true, true) => format!("model reported loaded after {waited} updates"),
            (true, false) => format!("model not reported loaded after {waited} updates"),
            (false, _) => "model not waited for".to_owned(),
        };
        let mut asked_again = false;
        SPAWN_CALLED.store(frame.max(1), Ordering::Relaxed);
        // SAFETY: forwarded from this function's contract.
        match unsafe { self.spawn_now(wait.key, frame, wait.retry) } {
            Ok(Spawn::Made(line)) => log(&format!("update {frame}: {line}; {how}")),
            Ok(Spawn::Nothing(retry)) => match {
                let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                let mut waits = SPAWN_WAITS.lock().unwrap_or_else(|e| e.into_inner());
                ask_again(
                    &mut waits,
                    &mut spawned.pending,
                    wait,
                    frame,
                    Instant::now(),
                    retry,
                )
            } {
                true => {
                    // The model is kept until its vehicle is there.
                    asked_again = true;
                    log(&format!(
                        "update {frame}: vehicle {:#018x}: the title's spawn called, call {}; {how}",
                        wait.key, retry.calls
                    ));
                }
                false => {
                    // The vehicle there was stays the spawned one: it is neither moved nor entered.
                    placed::made_nothing(wait.key);
                    log(&format!(
                        "update {frame}: vehicle {:#018x} not spawned: the title's spawn made nothing, asked \
                         again too; {how}",
                        wait.key
                    ));
                }
            },
            Err(why) => {
                // Nothing made: the placing waiting for it ends now, not when it gives up.
                placed::made_nothing(wait.key);
                log(&format!(
                    "update {frame}: vehicle {:#018x} not spawned: {why}; {how}",
                    wait.key
                ));
            }
        }
        if lets_model_go(&wait, asked_again) {
            // SAFETY: as above; SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
            let _ = unsafe { self.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[wait.key]) };
        }
    }

    /// The title's vehicle spawn with `key`, as its vehicle cheats call it, and whether its vehicle is there;
    /// `retry`: what a call before keeps (its vehicle there since, the title's spawn is not called again).
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn spawn_now(&self, key: u64, frame: u64, retry: Option<Retry>) -> Result<Spawn, String> {
        // Counted down when taken ([`take_first`]), done or not: the next vehicle read is this spawn's, or the one
        // there was.
        self.ped().ok_or("no player")?;
        let spawn = self.spawn_function()?;
        let call: unsafe extern "win64" fn(u64) =
            // SAFETY: the function the title's vehicle cheats call, taken from their code.
            unsafe { std::mem::transmute(spawn) };
        // The id of the title's spawned vehicle before and after its spawn: the same one when it made nothing.
        let id_now = || self.spawned_places_once().and_then(|at| read_u32(at.id));
        let before = id_now();
        let taken = take_spawn(retry, before, || {
            // SAFETY: on the title's thread, from the deferred call.
            unsafe { placed::before_spawn(self) };
            // SAFETY: what the title's vehicle cheats do on this thread: the spawn with a model's key.
            unsafe { call(key) };
            id_now()
        });
        let late = match taken {
            Taken::Nothing { kept } => {
                let calls = retry.map_or(0, |r| r.calls) + 1;
                return Ok(Spawn::Nothing(Retry { kept, calls }));
            }
            Taken::Late => true,
            Taken::Made => false,
        };
        // The vehicle before is gone or going: the next one read is this spawn's.
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        (spawned.id, spawned.reference) = (0, None);
        drop(spawned);
        placed::made();
        // SAFETY: on the title's thread, from the deferred call.
        unsafe { effects::spawned(self, frame) };
        Ok(Spawn::Made(format!(
            "vehicle {key:#018x} {} (+{:#x})",
            match (retry.is_some(), late) {
                (_, true) => "made by the title's spawn",
                (true, false) => "made at once by the title's spawn, called again",
                (false, false) => "made at once by the title's spawn",
            },
            spawn - self.base
        )))
    }

    /// The player's place in the world ([`GET_ENTITY_COORDS`] on PLAYER_PED_ID's reference).
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn world_position(&self) -> Option<[f32; 3]> {
        // SAFETY: forwarded from this function's contract; PLAYER_PED_ID takes no arguments.
        let me = unsafe { self.native(PLAYER_PED_ID, &[]) }.ok()?;
        if me[0] == 0 {
            return None;
        }
        // SAFETY: as above; GET_ENTITY_COORDS with the reference's two slots and its flag.
        let out = unsafe { self.native(GET_ENTITY_COORDS, &[me[0], me[1], 1]) }.ok()?;
        let place = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32].map(f32::from_bits);
        place
            .iter()
            .all(|c| c.is_finite() && c.abs() < 1.0e6)
            .then_some(place)
    }

    /// Calls the native with `hash` ([`call_native`]); its first four result slots.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call, with the arguments that native takes.
    unsafe fn native(&self, hash: u64, args: &[u64]) -> Result<[u64; 4], String> {
        if hash == VEHICLE_DASH {
            // SAFETY: forwarded from this function's contract.
            return unsafe { self.vehicle_dash(args) };
        }
        if hash == LIGHTS_DUMP {
            // SAFETY: forwarded from this function's contract.
            return unsafe { self.lights_dump(args) };
        }
        let rva = self
            .natives
            .find(hash)
            .ok_or_else(|| format!("native {hash:#018x}: not found in this executable"))?;
        if args.len() > NATIVE_SLOTS {
            return Err(format!(
                "native {hash:#018x}: at most {NATIVE_SLOTS} arguments"
            ));
        }
        // SAFETY: a handler the scan found in the image; the rest is the caller's contract.
        Ok(unsafe { call_native(self.base + rva as usize, args) })
    }

    /// The object of the entity a native gave a reference of (its first two result slots).
    ///
    /// # Safety
    /// On the title's thread, with a reference the title has just given.
    unsafe fn object_of(&self, reference: &[u64; 4]) -> Option<u64> {
        #[repr(C, align(16))]
        struct Reference([u64; 2]);
        let (lookup, ..) = self.entity_lookup().ok()?;
        let reference = Reference([reference[0], reference[1]]);
        // SAFETY: the function the title's own natives call for this, with a pointer to the two slots.
        let lookup: unsafe extern "win64" fn(*const u64) -> usize = unsafe { std::mem::transmute(lookup) };
        // SAFETY: forwarded from this function's contract.
        Some(unsafe { lookup(reference.0.as_ptr()) } as u64).filter(|object| *object > 0x10000)
    }

    /// The function from a script's entity reference to the entity's object, and where the object keeps its id:
    /// read out of IS_VEHICLE_SIREN_ON's handler as ViceHook does (0x000NULL/vicehook src/gamefields.cpp,
    /// `innerOf` and `decodeSiren`, MIT). Read once.
    fn entity_lookup(&self) -> Result<(usize, usize, usize), String> {
        static FOUND: OnceLock<Result<(usize, usize, usize), String>> = OnceLock::new();
        FOUND
            .get_or_init(|| {
                let handler = self.base
                    + self
                        .natives
                        .find(IS_VEHICLE_SIREN_ON)
                        .ok_or("IS_VEHICLE_SIREN_ON: not found in this executable")? as usize;
                SIREN.read(handler, mem::read_vec, |at| (self.base..self.base + self.size).contains(&at))
            })
            .clone()
    }

    /// [`LIGHTS_DUMP`]: 256 bytes of the vehicle's lights component from `args[2]` (a multiple of 8, below 1000h)
    /// into the batch's scratch; slot 0 is the component's address. The speedometer mod reads the headlight switch
    /// there (the low byte at +60h: 0 automatic, 1 off, 2 on); the other fields are not named yet.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call, inside a script's batch.
    unsafe fn lights_dump(&self, args: &[u64]) -> Result<[u64; 4], String> {
        let [lo, hi, from] = args[..] else {
            return Err("the dump takes a vehicle's two slots and an offset".into());
        };
        let from = from as usize & 0xff8;
        if !effects::known_build(self) {
            return Err("the lights' places are known on 1.0.2.1 only".into());
        }
        let (lookup, id_at, lights) = self.entity_lookup()?;
        #[repr(C, align(16))]
        struct Reference([u64; 2]);
        let reference = Reference([lo, hi]);
        // SAFETY: as in vehicle_dash.
        let lookup: unsafe extern "win64" fn(*const u64) -> usize = unsafe { std::mem::transmute(lookup) };
        let object = unsafe { lookup(reference.0.as_ptr()) };
        if object < 0x10000 {
            return Err("not an entity".into());
        }
        let id = mem::read_vec(object + id_at, 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or("the entity is not readable")?;
        // SAFETY: the title's own component lookup (IS_VEHICLE_SIREN_ON calls it), null when there is none.
        let lights: unsafe extern "win64" fn(u32) -> usize = unsafe { std::mem::transmute(lights) };
        let comp = unsafe { lights(id) };
        if comp < 0x10000 {
            return Err("no lights component".into());
        }
        let bytes = mem::read_vec(comp + from, 256).ok_or("the component is not readable")?;
        let scratch = script_scratch();
        for (i, chunk) in bytes.chunks_exact(8).enumerate().take(SCRATCH_SLOTS) {
            // SAFETY: the batch's own 32 slots (script_scratch), on this thread.
            unsafe { *scratch.add(i) = u64::from_le_bytes(chunk.try_into().unwrap_or_default()) };
        }
        Ok([comp as u64, from as u64, 0, 0])
    }

    /// [`VEHICLE_DASH`]: the gearbox and the engine of the vehicle `args` (its two slots), read from the title's
    /// transmission and drive components as ViceHook's game fields do. Slot 0: current gear (low 32 bits) and first
    /// forward gear (high), slot 1: reverse gear (low, -1 for none) and gear count (high), slot 2: the engine's
    /// speed (low, f32) and redline (high, f32), slot 3: idle (low, f32) and the lights' state word (high: 40h
    /// headlights lit, 80h high beam, 8000h and 4000h the indicators); radians a second (x 9.549 is rpm). A part the
    /// title does not give is all ones.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn vehicle_dash(&self, args: &[u64]) -> Result<[u64; 4], String> {
        let [lo, hi] = args[..] else {
            return Err("the dash takes a vehicle's two slots".into());
        };
        let (lookup, id_at, lights) = self.entity_lookup()?;
        let trans = self.at(Site::VehTransmission).ok_or("no transmission getter in this executable")?;
        let drive = self.at(Site::VehDrive).ok_or("no drive getter in this executable")?;
        #[repr(C, align(16))]
        struct Reference([u64; 2]);
        let reference = Reference([lo, hi]);
        // SAFETY: the title's function from a reference to its object (read from its own native), called on its
        // thread with a reference the script gave; it answers null for one that is not an entity.
        let lookup: unsafe extern "win64" fn(*const u64) -> usize = unsafe { std::mem::transmute(lookup) };
        let object = unsafe { lookup(reference.0.as_ptr()) };
        if object < 0x10000 {
            return Err("not an entity".into());
        }
        let id = mem::read_vec(object + id_at, 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or("the entity is not readable")?;
        let int_at = |at: usize| mem::read_vec(at, 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let f32_at = |at: usize| mem::read_vec(at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let mut out = [u64::MAX; 4];
        // SAFETY: the title's own pool lookups (found by their code), which take an entity id and answer null when
        // the entity has no such component.
        let trans: unsafe extern "win64" fn(u32) -> usize = unsafe { std::mem::transmute(trans) };
        let comp = unsafe { trans(id) };
        if comp >= 0x10000 {
            let box_at = comp + 0x10;
            if let (Some(count), Some(now), Some(reverse), Some(first)) =
                (int_at(box_at + 0xd4), int_at(box_at + 0xc4), int_at(box_at + 0xe4), int_at(box_at + 0xe8))
                && (1..=16).contains(&count)
                && (0..count).contains(&first)
                && reverse >= -1
                && reverse < first
            {
                out[0] = u64::from(now as u32) | u64::from(first as u32) << 32;
                out[1] = u64::from(reverse as u32) | u64::from(count as u32) << 32;
            }
        }
        // SAFETY: as above.
        let drive: unsafe extern "win64" fn(u32) -> usize = unsafe { std::mem::transmute(drive) };
        let comp = unsafe { drive(id) };
        if comp >= 0x10000
            && let Some(engine) = mem::read_u64(comp + 0xf0)
            && (0x10000..0x8000_0000_0000).contains(&engine)
            && let (Some(speed), Some(redline), Some(idle)) =
                (f32_at(engine as usize + 0x34), f32_at(engine as usize + 0x70), f32_at(engine as usize + 0x74))
        {
            out[2] = u64::from(speed) | u64::from(redline) << 32;
            out[3] = (out[3] & !0xffff_ffff) | u64::from(idle);
        }
        // The lights component's state word (+20h): 40h the headlights, 8000h and 4000h the indicators (1 and 0 of
        // SET_VEHICLE_INDICATOR_LIGHTS); found with LIGHTS_DUMP, switching each by its native. Known on 1.0.2.1 only:
        // on another build they are not given, and the speedometer has no lamps.
        // SAFETY: the title's own component lookup (IS_VEHICLE_SIREN_ON calls it), null when there is none.
        let lights: unsafe extern "win64" fn(u32) -> usize = unsafe { std::mem::transmute(lights) };
        let comp = if effects::known_build(self) { unsafe { lights(id) } } else { 0 };
        if comp >= 0x10000
            && let Some(word) = f32_at(comp + 0x20)
        {
            out[3] = (out[3] & 0xffff_ffff) | u64::from(word) << 32;
        }
        Ok(out)
    }

    /// Where the spawned vehicle is read: the id the title's spawn keeps and its function from an id to an entity
    /// (from the spawn's own code), and the function from an entity to a script's reference (from the code of
    /// GET_CLOSEST_VEHICLE). All inside the image, or nothing is read.
    fn spawned_places(&self) -> Result<SpawnedPlaces, String> {
        let inside = |at: usize| (self.base..self.base + self.size).contains(&at);
        let spawn = self.spawn_function()?;
        let (id, entity_of) = mem::read_vec(spawn, 0x80)
            .and_then(|code| spawned_id_and_entity_of(&code, spawn))
            .filter(|(id, entity_of)| inside(*id) && inside(*entity_of))
            .ok_or("the title's spawn does not keep its vehicle as it did")?;
        let handler = self.base
            + self
                .natives
                .find(GET_CLOSEST_VEHICLE)
                .ok_or("GET_CLOSEST_VEHICLE: not found in this executable")? as usize;
        let search = mem::read_vec(handler, 0x60)
            .and_then(|code| closest_vehicle_search(&code, handler))
            .filter(|at| inside(*at))
            .ok_or("GET_CLOSEST_VEHICLE's handler is not as it was")?;
        let reference_of = mem::read_vec(search, 0x180)
            .and_then(|code| reference_of_entity(&code, search))
            .filter(|at| inside(*at))
            .ok_or("the title's vehicle search does not give its reference as it did")?;
        Ok(SpawnedPlaces {
            id,
            entity_of,
            reference_of,
        })
    }

    /// Whether online play waits at update `frame` for a spawn to settle ([`spawn_settling`]).
    fn spawn_settles(&self, frame: u64) -> bool {
        let called = SPAWN_CALLED.load(Ordering::Relaxed);
        called != 0 && spawn_settling(called, frame, self.spawned_places_once().and_then(|at| read_u32(at.id)))
    }

    /// Where the title keeps its spawned vehicle, found once (and logged) the first time it is asked.
    fn spawned_places_once(&self) -> Option<SpawnedPlaces> {
        SPAWNED_PLACES
            .get_or_init(|| {
                let places = self.spawned_places();
                match &places {
                    Ok(p) => log(&format!(
                        "the spawned vehicle: its id at +{:#x}, entity of an id +{:#x}, reference of an entity +{:#x}",
                        p.id - self.base,
                        p.entity_of - self.base,
                        p.reference_of - self.base
                    )),
                    Err(why) => log(&format!("the spawned vehicle is not read: {why}")),
                }
                places
            })
            .as_ref()
            .ok()
            .copied()
    }

    /// Keeps [`SPAWNED`] as the title has it, once a script asked for it: the reference is made when the id the
    /// spawn keeps changes, and dropped when the title has no entity for it any more.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn keep_spawned(&self) {
        {
            let spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
            if !spawned.wanted || spawned.pending > 0 {
                return;
            }
        }
        // Out of the world (title screen, loading) the spawn's id is not looked at.
        if self.ped().is_none() {
            return;
        }
        let Some(at) = self.spawned_places_once() else { return };
        // SAFETY: forwarded from this function's contract.
        let (id, entity) = unsafe { spawned_entity(at) };
        let known = {
            let spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
            spawned.id == id && spawned.reference.is_some()
        };
        let reference = if entity == 0 {
            None
        } else if known {
            return;
        } else {
            let reference_of: unsafe extern "win64" fn(usize, *mut [u64; 2], u32) =
                // SAFETY: the function the title's vehicle search calls with an entity, taken from its code.
                unsafe { std::mem::transmute(at.reference_of) };
            // Aligned as the natives' slots are, should the title store the two at once.
            #[repr(C, align(16))]
            struct Two([u64; 2]);
            let mut slots = Two([0; 2]);
            // SAFETY: as that search calls it on this thread: the entity, where its two slots go, and 2.
            unsafe { reference_of(entity, &mut slots.0, 2) };
            (slots.0 != [0, 0]).then_some(slots.0)
        };
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        if spawned.pending == 0 {
            if (spawned.id, spawned.reference.is_some()) != (id, reference.is_some()) {
                log(&format!(
                    "the spawned vehicle: id {id:#x}, {}",
                    if reference.is_some() { "read" } else { "none" }
                ));
            }
            (spawned.id, spawned.reference) = (id, reference);
        }
    }

    /// The title's vehicle spawn: the function its vehicle cheats call with their model's key, read from their
    /// code through the cheat table ([`spawn_call_target`]). Every handler of that form must call the same function,
    /// inside the image, and there must be two or more of them, or the table is not what it was taken for.
    fn spawn_function(&self) -> Result<usize, String> {
        let table = self
            .at(Site::CheatTable)
            .ok_or("the title's cheat table was not found")?;
        let mut target = None;
        let mut seen = 0;
        for slot in 0..places::CHEATS as usize {
            let Some(handler) = mem::read_u64(table + slot * 8).map(|v| v as usize) else {
                continue;
            };
            if !(self.base..self.base + self.size).contains(&handler) {
                continue;
            }
            let Some(code) = mem::read_vec(handler, 19) else {
                continue;
            };
            let Some(to) = spawn_call_target(&code, handler) else {
                continue;
            };
            if target.is_some_and(|t| t != to) {
                return Err("the vehicle cheats call different functions".into());
            }
            target = Some(to);
            seen += 1;
        }
        match target {
            Some(to) if seen >= 2 && (self.base..self.base + self.size).contains(&to) => Ok(to),
            _ => Err(format!(
                "the title's vehicle spawn was not found ({seen} cheats of its form)"
            )),
        }
    }

    /// What the runtime sees of the title now.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn info(&self, frame: u64) -> String {
        use std::fmt::Write as _;
        let mut s = format!(
            "info at update {frame}: hook thread {}, work thread {}, work ran at once {} times and later {} times\n",
            HOOK_THREAD.load(Ordering::Relaxed),
            WORK_THREAD.load(Ordering::Relaxed),
            RAN_AT_ONCE.load(Ordering::Relaxed),
            RAN_LATER.load(Ordering::Relaxed),
        );
        let ped = self.ped();
        // SAFETY: forwarded from this function's contract.
        let world = unsafe { self.world_position() };
        let _ = writeln!(
            s,
            "  player ped {ped:x?}, in the world {world:?}, position as the ped keeps it {:?}, forward {:?}",
            self.position(),
            self.forward()
        );
        // The global `player_context` reads: the vehicle the player is in, null on foot.
        let vehicle = self.at(Site::PlayerVehicle).and_then(mem::read_u64);
        let _ = writeln!(s, "  player's vehicle {vehicle:x?}");
        let _ = writeln!(s, "  {}", camera_line());
        // SAFETY: forwarded from this function's contract.
        let wanted = ped.and_then(|ped| unsafe { self.wanted_level(ped) });
        let _ = writeln!(s, "  wanted level {wanted:?}, clock {:?}", self.clock());
        match self.weather() {
            Some(w) => {
                let names: Vec<String> = w
                    .hashes
                    .iter()
                    .map(|h| match WEATHER_NAMES.iter().find(|n| joaat(n) == *h) {
                        Some(name) => (*name).to_owned(),
                        None => format!("{h:08x}"),
                    })
                    .collect();
                let _ = writeln!(
                    s,
                    "  weather: {} types {names:?}, previous {}, next {}, forced {}",
                    w.hashes.len(),
                    w.prev,
                    w.next,
                    w.forced as i32
                );
            }
            None => s.push_str("  weather: the table does not read\n"),
        }
        if let Some(table) = self.at(Site::CheatTable) {
            let entries: Vec<String> = (0..places::CHEATS as usize)
                .map(|i| match mem::read_u64(table + i * 8) {
                    Some(v) if (self.base..self.base + self.size).contains(&(v as usize)) => {
                        format!("{:x}", v as usize - self.base)
                    }
                    Some(v) => format!("?{v:x}"),
                    None => "unreadable".into(),
                })
                .collect();
            let _ = writeln!(s, "  cheat handlers (offsets in the image): {entries:?}");
        }
        s.push_str(&format!("  not found: {:?}", self.sites.missing));
        s
    }

    /// Our work on the title's thread: what was asked, then what is kept up.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn work(&self) {
        let frame = FRAMES.load(Ordering::Relaxed);
        let asked: Vec<Request> = QUEUE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for request in asked {
            // A script's natives: done here, with no line a batch in the log (a script asks every update).
            if let Request::Natives {
                owner,
                ticket,
                calls,
            } = &request
            {
                // SAFETY: forwarded from this function's contract; the arguments are the script's.
                // The scratch is this batch's: zeroed before it, copied out after it (only this thread writes it).
                let scratch = script_scratch();
                // SAFETY: 32 slots of ours, leaked once and never freed; the title writes there only inside the
                // natives below, on this thread.
                unsafe { std::ptr::write_bytes(scratch, 0, SCRATCH_SLOTS) };
                let out: Vec<Option<[u64; 4]>> = calls
                    .iter()
                    .map(|(hash, args)| unsafe { self.native(*hash, args) }.ok())
                    .collect();
                // SAFETY: as above.
                let left = unsafe { std::slice::from_raw_parts(scratch, SCRATCH_SLOTS) }.to_vec();
                keep_result(*owner, *ticket, out, left);
                continue;
            }
            // SAFETY: forwarded from this function's contract.
            match unsafe { self.perform(&request, frame) } {
                Ok(line) => log(&format!("update {frame}: {line}")),
                Err(why) => log(&format!("update {frame}: {request:?} not done: {why}")),
            }
        }
        // Spawns waiting for their model: looked at every update while there are any.
        if SPAWN_WAITS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .front()
            .is_some_and(|w| w.asked_at < frame)
        {
            // SAFETY: forwarded from this function's contract.
            unsafe { self.step_spawn_waits(frame) };
        }
        // SAFETY: forwarded from this function's contract.
        unsafe { self.keep_spawned() };
        if SAMPLE.swap(false, Ordering::Relaxed)
            && self.sites.has(WANTED_SITES)
            && let Some(ped) = self.ped()
        {
            // SAFETY: forwarded from this function's contract.
            let level = unsafe { self.wanted_level(ped) }.unwrap_or(-1);
            wanted_seen(level);
        }
        if WORLD_ON.load(Ordering::Relaxed)
            && frame >= WORLD_AT.load(Ordering::Relaxed) + WORLD_EVERY
        {
            WORLD_AT.store(frame, Ordering::Relaxed);
            // SAFETY: forwarded from this function's contract.
            if let Some(place) = unsafe { self.world_position() } {
                *WORLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(place);
            }
        }
        if GOD.load(Ordering::Relaxed) && frame >= GOD_AT.load(Ordering::Relaxed) + GOD_EVERY {
            // SAFETY: forwarded from this function's contract.
            if let Err(why) = unsafe { self.perform(&Request::God(true), frame) } {
                log(&format!("update {frame}: god mode kept up: {why}"));
            }
        }
        // SAFETY: forwarded from this function's contract.
        unsafe { effects::keep_up(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { effects::tracker_after_spawn(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { placed::step(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { effects::enter_spawned(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { peds::step(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { weapons::step(self, frame) };
        // SAFETY: forwarded from this function's contract.
        unsafe { world::step(self) };
        if !self.spawn_settles(frame) {
            if leonida_hle::online::share::on() {
                // SAFETY: forwarded from this function's contract.
                let made = self.spawned_places_once().map_or(0, |at| unsafe { spawned_entity(at) }.1);
                leonida_hle::online::share::own_vehicle(made);
            }
            leonida_hle::online::step();
            // SAFETY: forwarded from this function's contract.
            unsafe { peds::coop_step(self, frame) };
        }
        // SAFETY: as above.
        unsafe { together::step(self, frame) };
        let sync = CLOCK_SYNC.load(Ordering::Relaxed);
        let wanted = if sync { Some(local_time()) } else { clock_held() };
        if let Some((hour, minute, second)) = wanted.filter(|_| self.sites.has(CLOCK_SITES)) {
            // The PC's clock moves with the title's: a minute apart is close enough. A held one does not move at all.
            if self
                .clock()
                .is_some_and(|(h, m, s)| (h, m) != (hour, minute) || (!sync && s != second))
            {
                // SAFETY: forwarded from this function's contract.
                let _ = unsafe {
                    self.perform(
                        &Request::Time {
                            hour,
                            minute,
                            second,
                        },
                        frame,
                    )
                };
            }
        }
        let mut warp = WARP.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((to, left)) = *warp {
            let mut bytes = [0u8; 12];
            for (i, v) in to.iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let written = self
                .ped()
                .is_some_and(|ped| mem::write(ped + places::ENTITY_POSITION_AT, &bytes));
            if left <= 1 || !written {
                log(&format!(
                    "update {frame}: position write ended (written {written}); the ped is at {:?}",
                    self.position()
                ));
                *warp = None;
            } else {
                *warp = Some((to, left - 1));
            }
        }
    }
}

fn warp_allowed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LEONIDA_GAME_ACTIONS_WARP").is_some_and(|v| v == "1"))
}

/// Whether the title's thread has something of ours to do this frame.
fn work_waits(frame: u64) -> bool {
    // Never waits for the menu's thread: a queue it holds now is looked at next frame.
    let asked = QUEUE.try_lock().is_ok_and(|q| !q.is_empty());
    asked
        || SAMPLE.load(Ordering::Relaxed)
        || WARP.try_lock().is_ok_and(|w| w.is_some())
        // A spawn waiting for its model: asked about every update (the list is only taken on the title's thread).
        || SPAWN_WAITS.try_lock().is_ok_and(|w| !w.is_empty())
        // A script reads the spawned vehicle: kept up as the rest.
        || (frame.is_multiple_of(30) && SPAWNED.try_lock().is_ok_and(|s| s.wanted))
        // What is kept up is looked at twice a second or so.
        || (frame.is_multiple_of(30) && (CLOCK_SYNC.load(Ordering::Relaxed) || clock_held().is_some()))
        || (GOD.load(Ordering::Relaxed) && frame >= GOD_AT.load(Ordering::Relaxed) + GOD_EVERY)
        || (WORLD_ON.load(Ordering::Relaxed) && frame >= WORLD_AT.load(Ordering::Relaxed) + WORLD_EVERY)
        || effects::waits(frame)
        || placed::waits()
        || peds::waits(frame)
        || weapons::waits(frame)
        || world::waits()
        || leonida_hle::online::wants_step()
        || together::waits(frame)
}

/// Whether the title is asked for our turn at this update. Once the work failed (`broken`) the `session` alone has one: it
/// stood still at the others' and was never given back, whoever's the failure was, the menu's or a mod's.
fn is_to_run(broken: bool, work: impl FnOnce() -> bool, session: impl FnOnce() -> bool) -> bool {
    if broken { session() } else { work() }
}

/// How many of the title's updates apart god mode is given to the player again while it is on.
const GOD_EVERY: u64 = 60;

/// The title's cheat input function calls this for its last look at a button, once in each update, and gets the answer
/// it would have had.
extern "win64" fn frame_hook(button: u64, kind: u32, least: f32, options: u32) -> u8 {
    let Some(game) = GAME.get() else { return 0 };
    // SAFETY: what the title called here, with what it gave.
    let pressed = unsafe { (game.pressed)(button, kind, least, options) };
    our_turn(game);
    pressed
}

/// What we do at one of the title's updates.
fn our_turn(game: &Game) {
    let frame = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    leonida_loader::last_steps::update(frame);
    leonida_hle::online::each_update();
    if !is_to_run(BROKEN.load(Ordering::Relaxed), || work_waits(frame), leonida_hle::online::wants_step) {
        return;
    }
    HOOK_THREAD.store(thread_id(), Ordering::Relaxed);
    let closure = Closure {
        data: TICKET.as_ptr().cast(),
        call: deferred,
        copy: copy_ticket,
        drop: drop_ticket,
    };
    IN_HOOK.store(true, Ordering::Relaxed);
    // SAFETY: the title's deferred call, as its cheat input function calls it for a typed cheat: the cheats'
    // queue and a closure of four words, which it copies before it returns.
    unsafe { (game.defer)(places::CHEAT_QUEUE, &closure) };
    IN_HOOK.store(false, Ordering::Relaxed);
}

/// What the title's queue calls: at once when the thread is not inside a parallel update, else at the queue's
/// next point of rest.
unsafe extern "win64" fn deferred(_ticket: *mut u32) {
    let Some(game) = GAME.get() else { return };
    if IN_HOOK.load(Ordering::Relaxed) {
        RAN_AT_ONCE.fetch_add(1, Ordering::Relaxed);
    } else {
        RAN_LATER.fetch_add(1, Ordering::Relaxed);
    }
    WORK_THREAD.store(thread_id(), Ordering::Relaxed);
    // SAFETY: this is the deferred call, on the title's thread.
    unsafe { take_turn(game, BROKEN.load(Ordering::Relaxed)) };
    leonida_loader::last_steps::at("the title's own work");
}

/// Our turn at an update of the title's: the menu's work with the session's in it, or the session's alone where the other
/// is `broken`.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn take_turn(game: &Game, broken: bool) {
    if broken {
        // SAFETY: forwarded from this function's contract.
        unsafe { online::session_alone(game, FRAMES.load(Ordering::Relaxed)) };
        return;
    }
    leonida_loader::last_steps::at("the runtime's work (F4, mods)");
    // SAFETY: as above.
    if catch_unwind(AssertUnwindSafe(|| unsafe { game.work() })).is_err() {
        BROKEN.store(true, Ordering::Relaxed);
        log("the runtime's work in the title failed; nothing more is done there but a session's");
    }
}

/// Copies the closure's argument into the title's queue.
unsafe extern "win64" fn copy_ticket(to: *mut u32, from: *const u32) {
    if !to.is_null() && !from.is_null() {
        // SAFETY: the queue's storage for one entry and our ticket: four bytes each.
        unsafe { to.write_unaligned(from.read_unaligned()) };
    }
}

unsafe extern "win64" fn drop_ticket(_ticket: *mut u32) {}

/// What the natives a script asked for gave, a list a batch with its owner, its ticket and what it left in the
/// scratch, until that owner takes them.
type ScriptResult = (u64, u64, Vec<Option<[u64; 4]>>, Vec<u64>);
static SCRIPT_RESULTS: Mutex<VecDeque<ScriptResult>> = Mutex::new(VecDeque::new());
/// The most results kept for all scripts: one that never reads its own, or a mod reloaded with batches still
/// to come, does not fill the memory (the oldest go).
const RESULTS_KEPT: usize = 64;
/// The most requests of scripts waiting for the title's thread (while it loads or stands still).
const QUEUE_MAX: usize = 256;
static TICKETS: AtomicU64 = AtomicU64::new(1);
static EXITING: AtomicBool = AtomicBool::new(false);

/// How many 8-byte slots the scratch of a script's natives has.
const SCRATCH_SLOTS: usize = 32;

/// The scratch: memory of ours the natives of a batch may write through the pointers a script gives them
/// (`leonida.native_scratch`), made once and kept for the run; on 16 bytes, as the natives' own slots
/// ([`Slots`]), for the handlers that store a vector there whole.
fn script_scratch() -> *mut u64 {
    #[repr(C, align(16))]
    struct Scratch([u64; SCRATCH_SLOTS]);
    static AT: OnceLock<usize> = OnceLock::new();
    *AT.get_or_init(|| {
        Box::leak(Box::new(Scratch([0; SCRATCH_SLOTS])))
            .0
            .as_mut_ptr() as usize
    }) as *mut u64
}

fn script_scratch_address() -> Option<u64> {
    Some(script_scratch() as u64)
}

fn keep_result(owner: u64, ticket: u64, out: Vec<Option<[u64; 4]>>, scratch: Vec<u64>) {
    let mut kept = SCRIPT_RESULTS.lock().unwrap_or_else(|e| e.into_inner());
    while kept.len() >= RESULTS_KEPT {
        kept.pop_front();
    }
    kept.push_back((owner, ticket, out, scratch));
}

/// A script's request, queued unless the work in the title failed or too many wait already.
fn ask_for_script(request: Request) -> Result<(), String> {
    if BROKEN.load(Ordering::Relaxed) {
        return Err(
            "the runtime's work in the title failed earlier: nothing more is done there".into(),
        );
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() >= QUEUE_MAX {
        return Err(format!(
            "{QUEUE_MAX} requests wait for the title already: asked again later"
        ));
    }
    queue.push_back(request);
    Ok(())
}

/// The commands of a test a script can give too, where the run is one (`tests`: `LEONIDA_GAME_ACTIONS=1`, not the
/// trainer alone): the streets emptied, and what DLSS frame generation is told. Done at once; `None` for any other.
fn test_command(command: &Command, tests: bool) -> Option<Result<(), String>> {
    let mine = match command {
        Command::Compare(_) => true,
        Command::Menu(id, _) => id == "world.empty",
        _ => false,
    };
    if !mine {
        return None;
    }
    if !tests {
        return Some(Err(FOR_A_TEST.into()));
    }
    Some(match command {
        Command::Compare(what) => {
            leonida_hle::dlssfg::compare(*what);
            Ok(())
        }
        Command::Menu(id, value) => menu_value(id, *value).and_then(|value| {
            available(id).unwrap_or_else(|| Err(format!("{id}: not an action")))?;
            apply(id, value).unwrap_or_else(|| Err(format!("{id}: not taken"))).map(|_| ())
        }),
        _ => return None,
    })
}

/// `leonida.game(text)`: one of the commands of `LEONIDA_GAME_ACTIONS_RUN`, queued.
fn script_command(text: &str) -> Result<(), String> {
    let command = parse_command(text)?;
    if let Some(done) = test_command(&command, tests()) {
        log(&format!("a script asks {command:?}: {done:?}"));
        return done;
    }
    let request = match command {
        Command::Do(request) => request,
        Command::WeatherNamed(name) => {
            let found = GAME
                .get()
                .and_then(Game::weather)
                .and_then(|w| index_of(&w.hashes, joaat(&name)));
            Request::Weather(
                found.ok_or_else(|| format!("the title has no weather type named {name}"))? as u32,
            )
        }
        Command::Menu(..) | Command::Check | Command::Online(..) | Command::Compare(..) | Command::Setting(..) => {
            return Err("menu, check, online and setting are for tests, not for a script".into());
        }
    };
    let spawn = matches!(request, Request::Spawn(_));
    if spawn {
        // Counted before it is queued, so the title's thread cannot take it first: from now the vehicle before is
        // not the script's answer.
        let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
        (spawned.pending, spawned.reference) = (spawned.pending + 1, None);
    }
    if let Err(why) = ask_for_script(request.clone()) {
        if spawn {
            let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
            spawned.pending = spawned.pending.saturating_sub(1);
        }
        return Err(why);
    }
    log(&format!("a script asks {request:?}"));
    Ok(())
}

/// `leonida.natives(list)`: at most 64 natives of 32 slots each a batch.
fn script_natives(owner: u64, calls: Vec<(u64, Vec<u64>)>) -> Result<u64, String> {
    use leonida_menu::knobs::{MAX_NATIVE_SLOTS, MAX_NATIVES};
    if calls.len() > MAX_NATIVES || calls.iter().any(|(_, args)| args.len() > MAX_NATIVE_SLOTS) {
        return Err(format!(
            "at most {MAX_NATIVES} natives a batch, of {MAX_NATIVE_SLOTS} argument slots each"
        ));
    }
    let ticket = TICKETS.fetch_add(1, Ordering::Relaxed);
    ask_for_script(Request::Natives {
        owner,
        ticket,
        calls,
    })?;
    Ok(ticket)
}

/// `owner`'s results, oldest first; the other scripts' stay.
fn script_results(owner: u64) -> Vec<(u64, Vec<Option<[u64; 4]>>, Vec<u64>)> {
    let mut kept = SCRIPT_RESULTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut mine = Vec::new();
    kept.retain_mut(|(of, ticket, out, scratch)| {
        if *of != owner {
            return true;
        }
        mine.push((*ticket, std::mem::take(out), std::mem::take(scratch)));
        false
    });
    mine
}

/// `leonida.spawned_vehicle()`: what the title's thread last read ([`Game::keep_spawned`]); the first call asks
/// for it to be read.
fn script_spawned() -> Option<[u64; 2]> {
    let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
    spawned.wanted = true;
    if spawned.pending > 0 {
        None
    } else {
        spawned.reference
    }
}

fn script_look(x: f32, y: f32) {
    // A newer push of a script ends an older `lookpush`'s timer's effect.
    LOOK_PUSH.fetch_add(1, Ordering::Relaxed);
    set_look(x, y);
}

fn set_look(x: f32, y: f32) {
    let axis = |v: f32| {
        if v.is_finite() {
            v.clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    leonida_hle::modules::gameinput::set_scripted_look(axis(x), axis(y));
}

/// The push [`look_push`] made last, so that an older one's end does not end a newer one.
static LOOK_PUSH: AtomicU64 = AtomicU64::new(0);

/// `lookpush`: the right stick pushed by `x`, `y` for `seconds`, then back to none, by the same push a script's
/// `leonida.look` makes. Zero seconds leaves it until the next `lookpush` (or `leonida.look`) ends it.
fn look_push(x: f32, y: f32, seconds: f32) -> String {
    let id = LOOK_PUSH.fetch_add(1, Ordering::Relaxed) + 1;
    set_look(x, y);
    if seconds > 0.0 {
        let wait = Duration::from_secs_f32(seconds);
        let spawned = std::thread::Builder::new()
            .name("leonida-look-push".into())
            .spawn(move || {
                std::thread::sleep(wait);
                if LOOK_PUSH.load(Ordering::Relaxed) == id {
                    set_look(0.0, 0.0);
                    log(&format!("lookpush {id}: ended"));
                }
            });
        if spawned.is_err() {
            set_look(0.0, 0.0);
            return "lookpush: the timer thread could not be started, no push made".into();
        }
    }
    format!("lookpush {id}: right stick ({x}, {y}) for {seconds} s")
}

/// The back row of the camera matrix as the render side last read it (the bits of three floats), and the count
/// of reads (0: never read). The angles are worked out by `info`, not on the render thread.
static CAMERA_BACK: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
static CAMERA_READS: AtomicU64 = AtomicU64::new(0);

/// Heading and tilt, in degrees, of a camera matrix (rows right, up, back and position, a camera-space point times
/// the matrix is the world point). The view direction is minus the back row. Convention, to confirm in the game:
/// world Z is up, heading is clockwise from world +Y seen from above ([0, 360): +X is 90), tilt is positive
/// looking up (-90 to 90). `None` for a matrix with no usable direction.
fn view_angles(matrix: &[[f32; 4]; 4]) -> Option<(f32, f32)> {
    let back = matrix[2];
    let (fx, fy, fz) = (-back[0], -back[1], -back[2]);
    let len = (fx * fx + fy * fy + fz * fz).sqrt();
    if !len.is_finite() || len < 1.0e-3 {
        return None;
    }
    // Straight up or down has no heading: 0, not whatever the signs of two zeros make of atan2.
    let heading = if fx.hypot(fy) < 1.0e-6 { 0.0 } else { fx.atan2(fy).to_degrees().rem_euclid(360.0) };
    let tilt = (fz / len).clamp(-1.0, 1.0).asin().to_degrees();
    Some((heading, tilt))
}

/// Kept for `info`, from the render thread: three stores, and nothing while the game actions are off.
pub fn note_camera(matrix: &[[f32; 4]; 4]) {
    if GAME.get().is_none() {
        return;
    }
    for (slot, v) in CAMERA_BACK.iter().zip(matrix[2]) {
        slot.store(v.to_bits(), Ordering::Relaxed);
    }
    CAMERA_READS.fetch_add(1, Ordering::Relaxed);
}

/// `info`'s line for the camera.
fn camera_line() -> String {
    if CAMERA_READS.load(Ordering::Relaxed) == 0 {
        return "camera: not read".into();
    }
    let back = CAMERA_BACK.each_ref().map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
    let matrix = [[0.0; 4], [0.0; 4], [back[0], back[1], back[2], 0.0], [0.0; 4]];
    match view_angles(&matrix) {
        Some((heading, tilt)) => format!(
            "camera: heading {heading:.1} deg (clockwise from +Y, Z up), tilt {tilt:.1} deg (up positive), as the last frame drawn"
        ),
        None => "camera: read, but its direction is not usable".into(),
    }
}

/// `leonida.exit(seconds)`: from a thread of ours, so that what the script wrote is on disk by then.
fn script_exit(seconds: f32) {
    let seconds = if seconds.is_finite() {
        seconds.clamp(0.0, 60.0)
    } else {
        2.0
    };
    // Once: the run ends at the first time asked; a script that asks again starts nothing more.
    if EXITING.swap(true, Ordering::Relaxed) {
        return;
    }
    log(&format!("a script ends the run in {seconds} s"));
    let wait = Duration::from_secs_f32(seconds);
    let _ = std::thread::Builder::new()
        .name("leonida-script-exit".into())
        .spawn(move || {
            std::thread::sleep(wait);
            // As the window's close: the title suspends, the compiled pipelines are kept.
            leonida_hle::modules::lifecycle::end_run("a script ended the run");
        });
}

fn ask(request: Request) {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(request);
}

/// Where the player's ped is, when the game actions are on and there is one: its place in the world when the natives
/// for it were found (read on the title's thread, the last one read; `None` until then), as the teleport takes it;
/// else the place as the ped keeps it (the title's own global, which its own position function reads). Never one of
/// them for the other.
pub fn position() -> Option<[f32; 3]> {
    let game = GAME.get()?;
    if WORLD_ON.load(Ordering::Relaxed) {
        return *WORLD.lock().unwrap_or_else(|e| e.into_inner());
    }
    game.position()
}

/// The horizontal direction the ped faces, as a unit vector.
pub fn heading() -> Option<[f32; 2]> {
    let v = GAME.get()?.forward()?;
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    (len > 1.0e-3).then(|| [v[0] / len, v[1] / len])
}

/// A teleport through the game actions: the title's own (SET_ENTITY_COORDS) when its natives were found, else the
/// experiment of writing the ped's position (`LEONIDA_GAME_ACTIONS_WARP=1`); `None` when neither can be done.
pub fn warp(to: [f32; 3], hold_ms: u32) -> Option<Result<String, String>> {
    let game = GAME.get()?;
    if [PLAYER_PED_ID, SET_ENTITY_COORDS]
        .iter()
        .all(|&hash| game.natives.find(hash).is_some())
    {
        return Some(game.ready(&[], true).map(|()| {
            // Held there until the ground is loaded, the vehicle driven with the player.
            if flight::can_arrive(game) {
                flight::arrive(to, false);
            } else {
                ask(Request::Teleport { to });
            }
            format!(
                "asked the title to set the player at ({:.1}, {:.1}, {:.1})",
                to[0], to[1], to[2]
            )
        }));
    }
    if !warp_allowed() {
        return None;
    }
    Some(game.ready(&[Site::PlayerPed], true).map(|()| {
        // About 30 updates a second.
        ask(Request::Warp { to, relative: false, frames: (hold_ms / 33).clamp(1, 600) });
        format!("asked the title's thread to write the ped's position ({:.1}, {:.1}, {:.1}); an experiment", to[0], to[1], to[2])
    }))
}

/// Whether the game actions run in this process (the title's code was found and its update step hooked).
pub fn on() -> bool {
    GAME.get().is_some()
}

fn available(id: &str) -> Option<Result<(), String>> {
    let game = GAME.get()?;
    if leonida_menu::weapons::find(id).is_some() {
        return effects::available(game, "weapons.all");
    }
    Some(match id {
        "player.heal" => game.ready(CHEAT_SITES, true),
        "player.god" => game.ready(&[], true).and_then(|()| {
            [PLAYER_PED_ID, SET_ENTITY_INVINCIBLE]
                .iter()
                .all(|&hash| game.natives.find(hash).is_some())
                .then_some(())
                .ok_or_else(|| {
                    "Not in this executable: the title's natives for it were not found.".to_owned()
                })
        }),
        id if SPAWNS.contains(&id) || id.starts_with("spawn.v.") => game.ready(CHEAT_SITES, true),
        "player.wanted" | "player.clear_wanted" => game.ready(WANTED_SITES, true),
        "time.preset" | "time.hour" | "time.forward" | "time.back" | "time.system" => {
            game.ready(CLOCK_SITES, false)
        }
        "time.paused" => game.ready(CLOCK_SITES, false),
        "weather.type" | "weather.index" | "weather.freeze" => game.ready(WEATHER_SITES, false).and_then(|()| {
            game.weather().map(|_| ()).ok_or_else(|| "Not yet: the title's weather types are not loaded.".to_owned())
        }),
        _ => {
            return peds::available(game, id)
                .or_else(|| together::available(id))
                .or_else(|| world::available(game, id))
                .or_else(|| effects::available(game, id));
        }
    })
}

/// The times of day offered by name, in the order of the menu's `DAYTIMES`, from the earliest.
const PRESETS: [(i32, i32); 6] = [(6, 0), (9, 0), (12, 0), (16, 0), (19, 30), (23, 30)];

fn value(id: &str) -> Option<Value> {
    let game = GAME.get()?;
    Some(match id {
        "player.wanted" => {
            // Read on the title's thread at its next update; shown from then on.
            SAMPLE.store(true, Ordering::Relaxed);
            Value::Number(f64::from(WANTED.load(Ordering::Relaxed).max(0)))
        }
        "player.god" => Value::Bool(GOD.load(Ordering::Relaxed)),
        "time.hour" => Value::Number(f64::from(game.clock().map_or(0, |(hour, _, _)| hour))),
        "time.preset" => {
            let now = game.clock().map_or(0, |(hour, minute, _)| hour * 60 + minute);
            // Before dawn is still the night.
            Value::Index(PRESETS.iter().rposition(|(h, m)| h * 60 + m <= now).unwrap_or(PRESETS.len() - 1))
        }
        "time.paused" => {
            Value::Bool(clock_held().is_some())
        }
        "time.system" => Value::Bool(CLOCK_SYNC.load(Ordering::Relaxed)),
        "weather.type" => {
            let shown = game.weather().and_then(|w| {
                let hash = *w.hashes.get(w.next as usize)?;
                WEATHER_NAMES.iter().position(|name| joaat(name) == hash)
            });
            Value::Index(shown.unwrap_or(0))
        }
        "weather.index" => Value::Number(game.weather().map_or(0.0, |w| f64::from(w.next))),
        "weather.freeze" => Value::Bool(game.weather().is_some_and(|w| w.forced != u32::MAX)),
        _ => {
            return peds::value(id)
                .or_else(|| together::value(id))
                .or_else(|| world::value(id))
                .or_else(|| effects::value(id).map(Value::Bool));
        }
    })
}

fn apply(id: &str, value: Value) -> Option<Result<Option<String>, String>> {
    let game = GAME.get()?;
    if let Some(done) = together::apply(id, value).or_else(|| peds::apply(id, value)).or_else(|| world::apply(id, value)) {
        return Some(done);
    }
    let asked = |request: Request, line: String| -> Result<Option<String>, String> {
        ask(request);
        Ok(Some(line))
    };
    if let Some(weapon) = leonida_menu::weapons::find(id) {
        return Some(asked(Request::Weapon(weapon.hash), "Sent to the game.".into()));
    }
    Some(match (id, value) {
        ("player.heal", _) => asked(
            Request::Cheat(CHEAT_HEALTH),
            "Asked the title for its own health cheat.".into(),
        ),
        (id, _) if SPAWNS.contains(&id) => {
            let number = CHEAT_VEHICLES + SPAWNS.iter().position(|s| *s == id).unwrap_or(0) as u32;
            asked(
                Request::Cheat(number),
                format!(
                    "Asked the title for its vehicle cheat {number}. Which vehicle each of the nine holds is not known yet."
                ),
            )
        }
        (id, _) if id.starts_with("spawn.v.") => match leonida_menu::vehicles::find(id) {
            Some(vehicle) => {
                // The vehicle is read once made, to stand it where the player is: counted as pending until the
                // title's thread takes the spawn, so the vehicle before is not taken for it.
                placed::place_next(leonida_menu::vehicles::room(id), model_key(vehicle.model));
                {
                    let mut spawned = SPAWNED.lock().unwrap_or_else(|e| e.into_inner());
                    (spawned.pending, spawned.reference) = (spawned.pending + 1, None);
                }
                asked(Request::Spawn(model_key(vehicle.model)), format!("Asked for {}.", vehicle.label))
            }
            None => Err("No such vehicle.".into()),
        },
        ("weather.index", Value::Number(index)) => {
            let index = index.round().max(0.0) as usize;
            match game.weather().map(|w| (w.hashes.get(index).copied(), w.hashes.len())) {
                Some((Some(hash), _)) => {
                    let name = WEATHER_NAMES.iter().find(|n| joaat(n) == hash).map_or_else(|| format!("{hash:08x}"), |n| (*n).to_owned());
                    asked(Request::Weather(index as u32), format!("Asked for weather {index} ({name})."))
                }
                Some((None, count)) => Err(format!("The title has {count} weather types: 0 to {}.", count.saturating_sub(1))),
                None => Err("The title's weather types are not loaded.".into()),
            }
        }
        ("player.wanted", Value::Number(level)) => {
            let level = level.round().clamp(0.0, 6.0) as i32;
            wanted_asked(level);
            asked(
                Request::Wanted(level),
                format!("Asked for wanted level {level}."),
            )
        }
        ("player.clear_wanted", _) => {
            wanted_asked(0);
            asked(Request::Wanted(0), "Asked for the wanted level to be cleared.".into())
        }
        ("player.god", Value::Bool(on)) => {
            // Shown at once; kept up on the title's thread while on.
            GOD.store(on, Ordering::Relaxed);
            asked(
                Request::God(on),
                if on {
                    "God mode: the title is asked to make the player invincible."
                } else {
                    "God mode off."
                }
                .into(),
            )
        }
        ("time.hour", Value::Number(hour)) => {
            let hour = (hour.round() as i32).rem_euclid(24);
            asked(Request::Hour(hour), format!("Asked for {hour}:00."))
        }
        ("time.preset", Value::Index(i)) if i < PRESETS.len() => {
            let (hour, minute) = PRESETS[i];
            asked(Request::Time { hour, minute, second: 0 }, "Sent to the game.".into())
        }
        ("time.forward", _) => asked(Request::Hours(1), "Asked for an hour on.".into()),
        ("time.back", _) => asked(Request::Hours(-1), "Asked for an hour back.".into()),
        ("time.paused", Value::Bool(on)) => asked(
            Request::ClockPaused(on),
            if on {
                "Asked for the clock to stop."
            } else {
                "Asked for the clock to run."
            }
            .into(),
        ),
        ("time.system", Value::Bool(on)) => {
            CLOCK_SYNC.store(on, Ordering::Relaxed);
            Ok(Some(
                if on {
                    "The time of day follows the PC's clock."
                } else {
                    "The time of day is the title's again."
                }
                .into(),
            ))
        }
        ("weather.type", Value::Index(choice)) => {
            let Some(name) = WEATHER_NAMES.get(choice) else {
                return Some(Err("No such weather.".into()));
            };
            match game
                .weather()
                .map(|w| (index_of(&w.hashes, joaat(name)), w.hashes.len()))
            {
                Some((Some(index), _)) => {
                    asked(Request::Weather(index as u32), format!("Asked for {name}."))
                }
                Some((None, count)) => Err(format!(
                    "The title has no weather type named {name} (it has {count} types)."
                )),
                None => Err("The title's weather types are not loaded.".into()),
            }
        }
        ("weather.freeze", Value::Bool(on)) => asked(
            if on {
                Request::WeatherFreeze
            } else {
                Request::WeatherFree
            },
            if on {
                "Asked for the weather to stay as it is."
            } else {
                "Asked for the weather to run again."
            }
            .into(),
        ),
        (id, Value::Bool(on)) if effects::value(id).is_some() => Ok(effects::set(id, on)),
        (id, _) if effects::action_index(id).is_some() => {
            let index = effects::action_index(id).unwrap_or_default();
            asked(Request::Effect(index), "Sent to the game.".into())
        }
        _ => return None,
    })
}

/// Runs `LEONIDA_GAME_ACTIONS_RUN` on a thread of its own, which only queues.
fn run_script(script: Vec<(f32, Command)>) {
    let spawned = std::thread::Builder::new()
        .name("leonida-game-actions".into())
        .spawn(move || {
            let start = std::time::Instant::now();
            for (at, command) in script {
                let wait = Duration::from_secs_f32(at).saturating_sub(start.elapsed());
                std::thread::sleep(wait);
                run_command(command);
            }
        });
    if spawned.is_err() {
        log("the script's thread could not be started");
    }
}

/// With the trainer menu on at the start (its `trainer` option, `LEONIDA_MENU=1`) or `LEONIDA_GAME_ACTIONS=1`, and
/// not `LEONIDA_GAME_ACTIONS=0` (`leonida_loader::game_actions::wanted_with`): finds the title's code in the image
/// just mapped, hooks its cheat update and lends the menu the actions. Nothing is changed in the title otherwise.
/// Gives what it found of the title, `None` when it did not look.
///
/// The hook is placed here only, before the title runs: the trainer turned on in F1 later has its menu at once
/// and its game actions from the next start (the option's text says so). It is not placed for every player, so a
/// run without the trainer keeps the title's cheat update untouched.
///
/// # Safety
/// `base` is the title's executable `info` describes, mapped, and none of its code runs yet. Call it after
/// `leonida_hle::settings::load`, which gives the menu the `trainer` option.
pub unsafe fn install(base: usize, info: &leonida_pe::ImageInfo) -> Option<Sites> {
    let trainer = leonida_menu::enabled();
    if !places::wanted(trainer) {
        if trainer {
            say!(
                "game actions   off ({}=0): the trainer's items that need the title's code say why not",
                places::ENV
            );
        }
        return None;
    }
    let forced = std::env::var_os(places::ENV).is_some_and(|v| places::wanted_with(Some(&v), false));
    let why = if forced {
        format!("{}=1", places::ENV)
    } else {
        "the trainer menu is on".to_owned()
    };
    // SAFETY: forwarded from this function's contract; the hook is a function of this program.
    let (sites, hooked) = unsafe { places::install(base, info, frame_hook) };
    let found = sites.clone();
    start(base, info, sites, hooked, &why);
    Some(found)
}

/// The rest of [`install`]: the actions, when the hook is in.
fn start(
    base: usize,
    info: &leonida_pe::ImageInfo,
    sites: Sites,
    hooked: Result<places::Pressed, String>,
    why: &str,
) {
    for line in &sites.missing {
        say!("game actions   not found: {line}");
    }
    let pressed = match hooked {
        Ok(pressed) => pressed,
        Err(why) => {
            say!("game actions   off: {why}");
            return;
        }
    };
    let Some(defer) = sites.get(Site::Defer) else {
        return;
    };
    let game = Game {
        base,
        size: info.size_of_image as usize,
        pressed,
        // SAFETY: the address of the title's function, found by its pattern.
        defer: unsafe {
            std::mem::transmute::<usize, unsafe extern "win64" fn(u32, *const Closure)>(
                base + defer,
            )
        },
        sites,
        // SAFETY: `install`'s contract (the only caller): the mapped image, none of its code running yet.
        natives: unsafe { natives::find(base, info) },
        kept_out: Mutex::default(),
    };
    say!(
        "game actions   natives: {} found by their handlers ({} hashes at two handlers, {} shapes outside a function)",
        game.natives.len(),
        game.natives.repeated,
        game.natives.unplaced
    );
    WORLD_ON.store(
        [PLAYER_PED_ID, GET_ENTITY_COORDS]
            .iter()
            .all(|&hash| game.natives.find(hash).is_some()),
        Ordering::Relaxed,
    );
    say!(
        "game actions   on ({why}): the title's cheat update is hooked; {} of {} things found; log in {}",
        game.sites.count(),
        places::SITES,
        out_dir().display()
    );
    if GAME.set(game).is_err() {
        return;
    }
    let watch = std::thread::Builder::new().name("leonida-kept-out".into()).spawn(|| {
        while let Some(game) = GAME.get() {
            std::thread::sleep(KEPT_OUT_EVERY);
            game.looks_out(FRAMES.load(Ordering::Relaxed));
        }
    });
    if watch.is_err() {
        log("the thread that looks whether a mod keeps us out could not be started");
    }
    leonida_menu::knobs::provide_game(leonida_menu::knobs::GameHook {
        available,
        value,
        apply,
    });
    leonida_menu::knobs::provide_script(leonida_menu::knobs::ScriptHook {
        command: script_command,
        natives: script_natives,
        results: script_results,
        scratch: script_scratch_address,
        spawned: script_spawned,
        look: script_look,
        exit: script_exit,
    });
    if let Some(path) = std::env::var_os("LEONIDA_GAME_ACTIONS_FILE") {
        follow_file(path.into());
    }
    if let Ok(text) = std::env::var("LEONIDA_GAME_ACTIONS_RUN") {
        match parse_script(&text) {
            Ok(script) => run_script(script),
            Err(why) => say!("game actions   LEONIDA_GAME_ACTIONS_RUN not used: {why}"),
        }
    }
}

#[cfg(test)]
mod spawn_tests {
    use super::{
        CallContext, Code, IS_VEHICLE_SIREN_ON, SIREN, SirenCode, call_native, closest_vehicle_search, model_key,
        murmur3_x64_128_low, places, reference_of_entity, spawn_call_target, spawned_id_and_entity_of,
    };

    /// Writes the sum of its arguments, their count and whether both slot arrays are 16-byte aligned (0) into
    /// its first three result slots, as a native handler writes its results.
    unsafe extern "win64" fn adder(context: *mut CallContext) {
        // SAFETY: `call_native`'s context and slots, alive through the call.
        unsafe {
            let c = &*context;
            let args = std::slice::from_raw_parts(c.args, c.count as usize);
            *c.ret = args.iter().sum();
            *c.ret.add(1) = c.count as u64;
            *c.ret.add(2) = (c.args as usize % 16 + c.ret as usize % 16) as u64;
        }
    }

    #[test]
    fn a_native_call_hands_its_handler_the_slots_and_the_count() {
        // SAFETY: a handler of this test's, which takes one call context.
        let out = unsafe {
            call_native(
                adder as unsafe extern "win64" fn(*mut CallContext) as usize,
                &[1, 2, 3],
            )
        };
        assert_eq!(out, [6, 3, 0, 0]);
        // SAFETY: as above.
        let none = unsafe {
            call_native(
                adder as unsafe extern "win64" fn(*mut CallContext) as usize,
                &[],
            )
        };
        assert_eq!(none, [0, 0, 0, 0]);
    }

    #[test]
    fn every_vehicle_of_the_menu_has_the_key_of_its_name() {
        let mut count = 0;
        for vehicle in leonida_menu::vehicles::all() {
            assert_eq!(model_key(vehicle.model), vehicle.key, "{}", vehicle.model);
            assert_eq!(leonida_menu::vehicles::find(vehicle.id).map(|v| v.model), Some(vehicle.model));
            count += 1;
        }
        assert!(count > 300, "{count} vehicles");
    }

    #[test]
    fn model_keys_are_murmur3_x64_128_of_the_lower_cased_name() {
        // The algorithm's published vectors (seed 0, h1): no tail, a tail of five, two blocks and a tail of 11.
        assert_eq!(murmur3_x64_128_low(b""), 0);
        assert_eq!(murmur3_x64_128_low(b"hello"), 0xcbd8_a7b3_41bd_9b02);
        assert_eq!(
            murmur3_x64_128_low(b"The quick brown fox jumps over the lazy dog"),
            0xe34b_bc7b_bc07_1b6c
        );
        // A block and a tail of three.
        assert_eq!(
            murmur3_x64_128_low(b"0123456789abcdefXYZ"),
            0x99d3_7502_6c4a_901d
        );
        assert_eq!(
            model_key("The quick brown fox jumps over the lazy dog"),
            0xbce4_e9fe_e2ad_86b3
        );
        assert_eq!(model_key("SANCHEZ"), model_key("sanchez"));
    }

    /// Aims the `rel32` at `code[field..]`, of an instruction that ends at `code[end]`, at `to`; `code` is at `at`.
    fn aim(code: &mut [u8], at: usize, field: usize, end: usize, to: usize) {
        let rel = to as i64 - (at + end) as i64;
        code[field..field + 4].copy_from_slice(&i32::try_from(rel).unwrap().to_le_bytes());
    }

    #[test]
    fn the_siren_s_calls_are_read_from_its_code_or_refused() {
        // Code of ours in the shape looked for: a handler at 0, what it calls at 100h.
        const OURS: SirenCode = SirenCode {
            copy: Code::of(&[b'c', b'o', b'p', b'y', 0xE8]),
            entity: Code::of(&[b'o', b'b', b'j', b'e', b'c', 0xE8]),
            id: Code::of(b"id"),
        };
        const AT: usize = 0x1_0010_0000;
        let title = || {
            let mut code = vec![0x90; 0x200];
            code[0x20..0x25].copy_from_slice(b"copy\xE8");
            aim(&mut code, AT, 0x25, 0x29, AT + 0x100);
            code[0x110..0x116].copy_from_slice(b"objec\xE8");
            aim(&mut code, AT, 0x116, 0x11A, AT + 0x1000);
            code[0x11D..0x11F].copy_from_slice(b"id");
            code[0x11F..0x123].copy_from_slice(&0x9Cu32.to_le_bytes());
            code[0x123] = 0xE8;
            aim(&mut code, AT, 0x124, 0x128, AT + 0x2000);
            code
        };
        let read = |code: &[u8]| {
            OURS.read(
                AT,
                |at, len| code.get(at - AT..at - AT + len).map(<[u8]>::to_vec),
                |at| (AT..AT + 0x10_0000).contains(&at),
            )
        };
        assert_eq!(read(&title()), Ok((AT + 0x1000, 0x9C, AT + 0x2000)));
        // Any other byte of the code looked for, no call after the id, an id too far, a handler that is hooked.
        for (at, byte) in [
            (0x20, b'C'), (0x24, 0xE9), (0x110, b'O'), (0x115, 0xE9), (0x11D, b'I'), (0x123, 0xE9), (0x120, 0x10),
            (0, 0xE9), (0, 0xFF),
        ] {
            let mut other = title();
            other[at] = byte;
            assert!(read(&other).is_err(), "byte {at:#x}");
        }
        // A call that leaves the image, each in turn.
        for (field, end) in [(0x25, 0x29), (0x116, 0x11A), (0x124, 0x128)] {
            let mut other = title();
            aim(&mut other, AT, field, end, AT + 0x20_0000);
            assert!(read(&other).is_err(), "the call at {field:#x}");
        }
        // The first read of an id is the one, and what is not followed by a call is refused, not passed over.
        let mut other = title();
        other[0x11B..0x11D].copy_from_slice(b"id");
        assert!(read(&other).is_err());
        // The title's own code is not code of ours.
        let code = title();
        let there = |at: usize, len: usize| code.get(at - AT..at - AT + len).map(<[u8]>::to_vec);
        assert!(SIREN.read(AT, there, |_| true).is_err());
    }

    /// With the player's own copy at `LEONIDA_GAME_DIR` (its folder or its executable): the calls are read from it.
    #[test]
    #[ignore = "reads the player's copy of the title"]
    fn the_siren_s_calls_are_in_the_players_copy() {
        use leonida_core::title_code::{in_file, player_copy};
        use leonida_loader::natives;
        let Some(file) = player_copy() else { return };
        let info = leonida_pe::ImageInfo::parse(&file).expect("a PE image");
        let bytes = |name: &str| {
            let s = info.sections.iter().find(|s| s.name == name).expect(name);
            (s.rva as usize, in_file(&file, s.rva as usize, s.file_size.min(s.virtual_size) as usize).expect(name))
        };
        let (code, table) = (bytes(".text"), bytes(".pdata"));
        let inside = |at: usize| (code.0..code.0 + code.1.len()).contains(&at);
        let handler = natives::scan(&[code], &natives::functions_of(table.1)).find(IS_VEHICLE_SIREN_ON);
        let handler = handler.expect("the native") as usize;
        let read = |at: usize, len: usize| in_file(&file, at, len).map(<[u8]>::to_vec);
        let (lookup, id, lights) = SIREN.read(handler, read, inside).expect("its code");
        assert!(lookup != lights && id == places::ENTITY_ID_AT, "{lookup:#x} {id:#x} {lights:#x}");
    }

    #[test]
    fn the_spawned_vehicle_is_read_through_the_code_that_makes_it() {
        // Code of ours in the three shapes looked for, between no-ops.
        const AT: usize = 0x1_0010_0000;
        let (id, entity_of) = (AT + 0x20_0000, AT - 0x3000);
        let mut spawn = vec![0x90; 3];
        spawn.extend([0x8B, 0x0D, 0, 0, 0, 0]); // mov ecx, [rip+id]
        spawn.extend([0xE8, 0, 0, 0, 0]); // call entity_of
        spawn.extend([0x48, 0x85, 0xC0]); // test rax, rax
        spawn.extend([0x90; 6]);
        spawn.extend([0x81, 0x0D, 0, 0, 0, 0, 0xFF, 0xFF, 0x01, 0x00]); // or dword [rip+id], 1FFFFh
        aim(&mut spawn, AT, 5, 9, id);
        aim(&mut spawn, AT, 10, 14, entity_of);
        aim(&mut spawn, AT, 25, 33, id);
        assert_eq!(spawned_id_and_entity_of(&spawn, AT), Some((id, entity_of)));
        // The two must name the same place.
        let mut other = spawn;
        other[25] ^= 1;
        assert_eq!(spawned_id_and_entity_of(&other, AT), None);

        let mut handler = vec![0x90; 4];
        handler.extend([0x48, 0x89, 0xD9, 0xE8, 0, 0, 0, 0]); // mov rcx, rbx; call search
        handler.extend([0xC5, 0xF8, 0x10, 0x03, 0x90]); // vmovups xmm0, [rbx]
        aim(&mut handler, AT, 8, 12, AT + 0x4000);
        assert_eq!(closest_vehicle_search(&handler, AT), Some(AT + 0x4000));

        let mut search = vec![0x90; 2];
        search.extend([0x4C, 0x89, 0xF1, 0x48, 0x89, 0xDA]); // mov rcx, r14; mov rdx, rbx
        search.extend([0x41, 0xB8, 2, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x90]); // mov r8d, 2; call reference_of
        aim(&mut search, AT, 15, 19, AT - 0x5000);
        assert_eq!(reference_of_entity(&search, AT), Some(AT - 0x5000));
        // Twice in the code is not the one place it was taken for.
        assert_eq!(reference_of_entity(&[&search[..], &search[..]].concat(), AT), None);
    }

    #[test]
    fn a_vehicle_cheat_gives_the_spawn_it_calls() {
        // sub rsp, 28h; mov rcx, imm64; call rel32 (+0x40), from a handler at 0x1000.
        let mut code = vec![
            0x48, 0x83, 0xEC, 0x28, 0x48, 0xB9, 1, 2, 3, 4, 5, 6, 7, 8, 0xE8,
        ];
        code.extend_from_slice(&0x40i32.to_le_bytes());
        assert_eq!(spawn_call_target(&code, 0x1000), Some(0x1000 + 19 + 0x40));
        // A call backwards.
        code[15..19].copy_from_slice(&(-0x200i32).to_le_bytes());
        assert_eq!(spawn_call_target(&code, 0x1000), Some(0x1000 + 19 - 0x200));
        // Not the form: another register, a jump in place of the call, or too few bytes.
        let mut other = code.clone();
        other[5] = 0xBA;
        assert_eq!(spawn_call_target(&other, 0x1000), None);
        let mut jump = code.clone();
        jump[14] = 0xE9;
        assert_eq!(spawn_call_target(&jump, 0x1000), None);
        assert_eq!(spawn_call_target(&code[..18], 0x1000), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// The time the tests' spawns were asked at, and a time long past the least wait for a model.
    fn t0() -> Instant {
        static T0: OnceLock<Instant> = OnceLock::new();
        *T0.get_or_init(Instant::now)
    }

    fn long_after() -> Instant {
        t0() + SPAWN_MODEL_WAIT_MIN * 10
    }

    /// Online play leaves the world alone from the spawn's call until its vehicle is there, and not for ever.
    #[test]
    fn online_play_waits_for_a_spawn_to_settle() {
        let (none, there) = (Some(0x285_FFFF), Some(0x284_0175));
        assert!(!spawn_settling(0, 3, none), "no spawn was called");
        for frame in 100..105 {
            assert!(spawn_settling(100, frame, there), "{frame}");
        }
        assert!(!spawn_settling(100, 105, there));
        assert!(spawn_settling(100, 105, none) && spawn_settling(100, 189, none));
        assert!(!spawn_settling(100, 190, none), "given up");
        assert!(!spawn_settling(100, 105, None), "the id is not read in this game");
    }

    #[test]
    fn a_spawn_that_made_nothing_is_asked_again_once_after_a_wait() {
        let r = |kept| Retry { kept, calls: 1 };
        let first = SpawnWait { key: 1, asked_at: 90, requested: true, asked_when: t0(), retry: None };
        let later = SpawnWait { key: 2, ..first };
        let (mut waits, mut pending) = (VecDeque::from([later]), 1);
        let kept = Retry { kept: Some(0x41), calls: 1 };
        assert!(ask_again(&mut waits, &mut pending, first, 100, t0(), kept));
        assert_eq!(pending, 2, "counted pending again");
        assert_eq!(waits.front(), Some(&SpawnWait { asked_at: 100, retry: Some(kept), ..first }));
        assert_eq!(waits.get(1), Some(&later), "the spawn asked after it stays behind it");
        let again_wait = waits.pop_front().unwrap();
        let twice = SpawnWait { retry: Some(Retry { calls: SPAWN_CALLS, ..kept }), ..again_wait };
        assert_eq!(twice.step(Some(true), 100 + SPAWN_RETRY_AFTER - 1, long_after()), SpawnStep::Wait);
        assert_eq!(twice.step(Some(true), 100 + SPAWN_RETRY_AFTER, long_after()), SpawnStep::NotMade);
        assert!(!ask_again(&mut waits, &mut pending, twice, 130, t0(), kept), "called twice, never more");
        assert_eq!((pending, waits.len()), (2, 1));
        // A spawn asked now leaves out the ones not begun, never the one being made.
        let (mut waits, mut pending) = (VecDeque::from([again_wait, later, later]), 3);
        assert_eq!(newest_only(&mut waits, &mut pending), vec![later, later]);
        assert_eq!((pending, waits), (1, VecDeque::from([again_wait])));
        // Made late: the kept id changed to a vehicle's; not when it went to "none", nor without a kept id.
        assert!(made_late(Some(r(Some(0x00c4_00f7))), Some(0x0104_01cb)));
        assert!(!made_late(Some(r(Some(0x00c4_00f7))), Some(0x00c4_00f7)));
        assert!(!made_late(Some(r(Some(0x00c4_00f7))), Some(0x00c5_ffff)), "the vehicle before only went away");
        assert!(!made_late(Some(r(None)), Some(0x0104_01cb)), "no id kept");
        assert!(!made_late(None, Some(0x0104_01cb)), "a first ask");
        // The model is let go once taken, not while it is still to be looked at again.
        assert!(lets_model_go(&first, false) && !lets_model_go(&first, true));
        assert!(!lets_model_go(&SpawnWait { requested: false, ..first }, false));
        let again = SpawnWait { key: 1, asked_at: 100, requested: true, asked_when: t0(), retry: Some(kept) };
        assert_eq!(again.step(Some(true), 100 + SPAWN_RETRY_AFTER - 1, long_after()), SpawnStep::Wait, "not before the wait");
        assert_eq!(again.step(None, 100 + SPAWN_RETRY_AFTER - 1, long_after()), SpawnStep::Wait);
        assert_eq!(again.step(Some(true), 100 + SPAWN_RETRY_AFTER, long_after()), SpawnStep::Spawn { loaded: true });
        let first = SpawnWait { retry: None, ..again };
        assert_eq!(first.step(Some(true), 100, long_after()), SpawnStep::Spawn { loaded: true }, "a first ask does not wait");
    }

    #[test]
    fn a_take_calls_the_title_unless_the_first_call_made_it_late() {
        let r = |kept| Some(Retry { kept, calls: 1 });
        let calls = std::cell::Cell::new(0);
        let call = |after: Option<u32>| {
            calls.set(calls.get() + 1);
            after
        };
        assert_eq!(take_spawn(None, Some(0x41), || call(Some(0x42))), Taken::Made);
        assert_eq!(take_spawn(None, Some(0x41), || call(Some(0x41))), Taken::Nothing { kept: Some(0x41) });
        assert_eq!(calls.get(), 2);
        // Looked at again: the id changed to a vehicle's since the first call, so it is not called again.
        assert_eq!(take_spawn(r(Some(0x41)), Some(0x0104_01cb), || call(Some(0x99))), Taken::Late);
        assert_eq!(calls.get(), 2, "a vehicle made late is not asked for again");
        assert_eq!(take_spawn(r(Some(0x41)), Some(0x41), || call(Some(0x42))), Taken::Made);
        assert_eq!(take_spawn(r(Some(0x41)), Some(0x41), || call(Some(0x41))), Taken::Nothing { kept: Some(0x41) });
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn a_vehicle_cheat_gives_up_the_spawns_waiting_to_be_looked_at_again() {
        let plain = SpawnWait { key: 1, asked_at: 90, requested: true, asked_when: t0(), retry: None };
        let other = SpawnWait { key: 3, ..plain };
        let waiting = SpawnWait { key: 2, retry: Some(Retry { kept: Some(0x41), calls: 1 }), ..plain };
        let (mut waits, mut pending) = (VecDeque::from([waiting, plain, other]), 3);
        assert_eq!(drop_retries(&mut waits, &mut pending), vec![waiting]);
        let left: Vec<_> = waits.into_iter().collect();
        assert_eq!((pending, left), (2, vec![plain, other]), "the others stay, in order");
        let (mut none, mut pending) = (VecDeque::from([other, plain]), 2);
        assert!(drop_retries(&mut none, &mut pending).is_empty());
        assert_eq!((pending, none.into_iter().collect::<Vec<_>>()), (2, vec![other, plain]));
    }

    #[test]
    fn a_spawn_made_one_when_the_kept_id_changed() {
        assert!(spawn_made_one(Some(0x1FFFF), Some(0x42)));
        assert!(spawn_made_one(Some(0x41), Some(0x42)));
        assert!(!spawn_made_one(Some(0x41), Some(0x41)), "the old vehicle is still the one kept: nothing made");
        assert!(!spawn_made_one(Some(0x1FFFF), Some(0x1FFFF)));
        assert!(!spawn_made_one(Some(0x1c4_0077), Some(0x1c5_FFFF)), "the vehicle before gone, the new one not there yet");
        assert!(spawn_made_one(None, Some(0x42)) && spawn_made_one(Some(0x41), None));
    }

    /// Steps a wait asked at update 10 through `answers` (one per update from 11 on): the update its wait ended at
    /// and how (spawned, with whether the model was loaded then, or given up).
    fn run_wait(requested: bool, answers: impl Fn(u64) -> Option<bool>) -> (u64, SpawnStep) {
        let wait = SpawnWait {
            key: 0x10d3,
            asked_at: 10,
            requested,
            asked_when: t0(),
            retry: None,
        };
        for frame in 11..10 + SPAWN_MODEL_WAIT_UPDATES * 2 {
            let step = wait.step(answers(frame), frame, long_after());
            if step != SpawnStep::Wait {
                return (frame, step);
            }
        }
        panic!("the wait never ended");
    }

    #[test]
    fn a_spawn_waits_for_its_model_then_spawns() {
        // Loaded at the fifth update after it was asked: spawned then, not before.
        assert_eq!(
            run_wait(true, |frame| Some(frame >= 15)),
            (15, SpawnStep::Spawn { loaded: true })
        );
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        assert_eq!(wait.step(Some(false), 14, long_after()), SpawnStep::Wait);
    }

    #[test]
    fn a_model_loaded_already_spawns_at_once() {
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        assert_eq!(
            wait.step(Some(true), 10, long_after()),
            SpawnStep::Spawn { loaded: true }
        );
        assert_eq!(
            run_wait(true, |_| Some(true)),
            (11, SpawnStep::Spawn { loaded: true })
        );
    }

    #[test]
    fn a_model_never_loaded_is_given_up_at_the_timeout() {
        // The title's spawn is not called with a model not loaded: it would wait for it inside the title's update.
        assert_eq!(
            run_wait(true, |_| Some(false)),
            (10 + SPAWN_MODEL_WAIT_UPDATES, SpawnStep::GiveUp)
        );
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        assert_eq!(
            wait.step(Some(false), 10 + SPAWN_MODEL_WAIT_UPDATES - 1, long_after()),
            SpawnStep::Wait
        );
        // Looked at again, the same: given up at the timeout, not spawned.
        let again = SpawnWait {
            retry: Some(Retry {
                kept: Some(0x41), calls: 1,
            }),
            ..wait
        };
        assert_eq!(
            again.step(Some(false), 10 + SPAWN_RETRY_AFTER, long_after()),
            SpawnStep::Wait
        );
        assert_eq!(
            again.step(Some(false), 10 + SPAWN_MODEL_WAIT_UPDATES, long_after()),
            SpawnStep::GiveUp
        );
    }

    #[test]
    fn a_model_that_cannot_be_asked_for_or_waited_on_is_not_spawned() {
        let calls = std::cell::Cell::new(0);
        let request = |answer: Result<(), String>| {
            let calls = &calls;
            move || {
                calls.set(calls.get() + 1);
                answer
            }
        };
        let refused = |out: Result<String, String>, why: &str| {
            out.is_err_and(|line| line.contains(why) && line.contains("not spawned"))
        };
        assert!(model_asked(None, true, request(Ok(()))).is_ok());
        assert_eq!(calls.get(), 1, "asked for, then waited for");
        let not_found = "native 0x9db903cf05d701c5: not found in this executable";
        assert!(refused(
            model_asked(None, true, request(Err(not_found.into()))),
            not_found
        ));
        assert_eq!(calls.get(), 2);
        assert!(refused(
            model_asked(None, false, request(Ok(()))),
            "HAS_MODEL_LOADED not found"
        ));
        assert!(refused(
            model_asked(Some("IS_MODEL_A_VEHICLE"), true, request(Ok(()))),
            "IS_MODEL_A_VEHICLE says no"
        ));
        assert_eq!(
            calls.get(),
            2,
            "a model refused, or not waited for, is not asked for"
        );
    }

    #[test]
    fn a_spawn_given_up_ends_its_placing_and_lets_its_model_go_once() {
        let wait = SpawnWait {
            key: 0xA,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        let (ended, let_go) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let end = |key| ended.borrow_mut().push(key);
        let go = |key| let_go.borrow_mut().push(key);
        let line = give_up(wait, true, 10 + SPAWN_MODEL_WAIT_UPDATES, end, go);
        assert!(line.contains("vehicle 0x000000000000000a not spawned"));
        assert_eq!(
            (ended.take(), let_go.take()),
            (vec![0xA], vec![0xA]),
            "its placing ended, its model let go once"
        );
        let _ = give_up(wait, false, 10 + SPAWN_MODEL_WAIT_UPDATES, end, go);
        assert_eq!(
            (ended.take(), let_go.take()),
            (vec![0xA], vec![]),
            "a model not asked for is not let go"
        );
    }

    #[test]
    fn a_spawn_whose_model_is_refused_is_counted_down_and_its_placing_ended() {
        let (counted, ended) = (Cell::new(0), RefCell::new(Vec::new()));
        let count = || counted.set(counted.get() + 1);
        let end = |key| ended.borrow_mut().push(key);
        let refused = "IS_MODEL_IN_CDIMAGE says no: not spawned";
        assert_eq!(
            after_model_ask(0x51, Err(refused.into()), count, end),
            Err(format!("vehicle 0x0000000000000051: {refused}"))
        );
        assert_eq!((counted.get(), ended.take()), (1, vec![0x51]));
        // REQUEST_MODEL not found: refused by ask_for_model's answers, the same.
        let asked = model_asked(None, true, || {
            Err("native 0x9db903cf05d701c5: not found".into())
        });
        assert!(after_model_ask(0x53, asked, count, end).is_err());
        assert_eq!((counted.get(), ended.take()), (2, vec![0x53]));
        // Asked for: it waits, nothing counted down yet.
        assert_eq!(
            after_model_ask(0x52, Ok("model asked".into()), count, end),
            Ok("model asked".to_owned())
        );
        assert_eq!((counted.get(), ended.take()), (2, vec![]));
    }

    #[test]
    fn a_spawn_given_up_is_taken_out_counted_down_its_model_let_go_once_and_never_spawned() {
        let given_up = SpawnWait {
            key: 0xA,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        let next = SpawnWait {
            key: 0xB,
            asked_at: 12,
            ..given_up
        };
        let (mut waits, mut pending) = (VecDeque::from([given_up, next]), 2);
        let mut took = Vec::new();
        // The update of the timeout: the first is given up, the one behind it (its model there) spawned.
        let step = given_up.step(Some(false), 10 + SPAWN_MODEL_WAIT_UPDATES, long_after());
        took.push(take_first(&mut waits, &mut pending, step));
        assert_eq!(
            (waits.len(), pending),
            (1, 1),
            "taken out and counted down, once"
        );
        assert_eq!(waits.front(), Some(&next), "the one behind it is first now");
        took.push(take_first(
            &mut waits,
            &mut pending,
            SpawnStep::Spawn { loaded: true },
        ));
        assert_eq!(
            (waits.len(), pending),
            (0, 0),
            "the list empty, the count back to none"
        );
        took.push(take_first(
            &mut waits,
            &mut pending,
            SpawnStep::GiveUp,
        ));
        assert_eq!(pending, 0, "nothing left to count down");
        assert_eq!(
            took,
            vec![
                Took::GaveUp {
                    wait: given_up,
                    let_model_go: true
                },
                Took::Spawn {
                    wait: next,
                    loaded: true
                },
                Took::Waits,
            ]
        );
        let spawned = took
            .iter()
            .filter(|t| matches!(t, Took::Spawn { wait, .. } if wait.key == 0xA));
        assert_eq!(
            spawned.count(),
            0,
            "the title's spawn is never asked for the one given up"
        );
        let let_go = took
            .iter()
            .filter(|t| matches!(t, Took::GaveUp { wait, let_model_go: true } if wait.key == 0xA));
        assert_eq!(let_go.count(), 1, "its model let go once");
    }

    #[test]
    fn a_waiting_spawn_stays_first_and_one_never_made_is_taken_out() {
        let wait = SpawnWait {
            key: 0xA,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        let (mut waits, mut pending) = (VecDeque::from([wait]), 1);
        assert_eq!(
            take_first(&mut waits, &mut pending, SpawnStep::Wait),
            Took::Waits
        );
        assert_eq!((waits.len(), pending), (1, 1), "left as it was");
        // The title called, it is first again (counted up) until its vehicle is there, or never is; or its model goes
        // and it is given up: either way the count is back to none.
        assert_eq!(
            take_first(
                &mut waits,
                &mut pending,
                SpawnStep::Spawn { loaded: true }
            ),
            Took::Spawn { wait, loaded: true }
        );
        let retry = Retry {
            kept: Some(0x41), calls: 1,
        };
        assert!(ask_again(&mut waits, &mut pending, wait, 20, t0(), retry));
        assert_eq!(pending, 1);
        let again = waits[0];
        assert_eq!(
            take_first(&mut waits, &mut pending, SpawnStep::NotMade),
            Took::NotMade { wait: again }
        );
        assert_eq!((waits.len(), pending), (0, 0));
        let (mut waits, mut pending) = (VecDeque::from([again]), 1);
        assert_eq!(
            take_first(&mut waits, &mut pending, SpawnStep::GiveUp),
            Took::GaveUp {
                wait: again,
                let_model_go: true
            }
        );
        assert_eq!((waits.len(), pending), (0, 0));
    }

    #[test]
    fn a_spawn_waiting_for_its_model_is_logged_every_sixty_updates() {
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        let due: Vec<u64> = (10..10 + SPAWN_MODEL_WAIT_UPDATES)
            .filter(|frame| wait_line_due(&wait, *frame))
            .map(|frame| frame - 10)
            .collect();
        assert_eq!(due, vec![60, 120, 180, 240]);
        let not_asked = SpawnWait {
            requested: false,
            ..wait
        };
        assert!(
            !wait_line_due(&not_asked, 70),
            "a model not asked for is not waited for"
        );
    }

    #[test]
    fn a_model_not_come_is_given_up_only_after_its_updates_and_thirty_seconds_both() {
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            asked_when: t0(),
            requested: true,
            retry: None,
        };
        let at = |secs| t0() + Duration::from_secs(secs);
        let timeout = 10 + SPAWN_MODEL_WAIT_UPDATES;
        // 300 updates in 5 s (60 a second): still waited for, until 30 s have gone by.
        assert_eq!(wait.step(Some(false), timeout, at(5)), SpawnStep::Wait);
        assert_eq!(
            wait.step(Some(false), timeout + 1500, at(29)),
            SpawnStep::Wait
        );
        assert_eq!(
            wait.step(Some(false), timeout + 1500, at(30)),
            SpawnStep::GiveUp
        );
        // 30 s with fewer than 300 updates (a slow title): still waited for.
        assert_eq!(wait.step(Some(false), timeout - 1, at(60)), SpawnStep::Wait);
        assert_eq!(wait.step(Some(false), timeout, at(60)), SpawnStep::GiveUp);
        // Loaded at any time: spawned.
        assert_eq!(
            wait.step(Some(true), timeout, at(5)),
            SpawnStep::Spawn { loaded: true }
        );
        // Asked again: both waits count from then.
        let retry = Retry {
            kept: Some(0x41), calls: 1,
        };
        let (mut waits, mut pending) = (VecDeque::new(), 0);
        assert!(ask_again(
            &mut waits,
            &mut pending,
            wait,
            400,
            at(40),
            retry
        ));
        let again = waits[0];
        let timeout = 400 + SPAWN_MODEL_WAIT_UPDATES;
        assert_eq!(again.step(Some(false), timeout, at(69)), SpawnStep::Wait);
        assert_eq!(again.step(Some(false), timeout, at(70)), SpawnStep::GiveUp);
    }

    #[test]
    fn a_model_with_no_answer_is_given_up_and_one_not_asked_for_spawns_at_once() {
        // HAS_MODEL_LOADED gives no answer for a model asked for: waited for as one not loaded, never spawned.
        let wait = SpawnWait {
            key: 1,
            asked_at: 10,
            requested: true,
            asked_when: t0(),
            retry: None,
        };
        assert_eq!(wait.step(None, 10, long_after()), SpawnStep::Wait);
        let timeout = 10 + SPAWN_MODEL_WAIT_UPDATES;
        assert_eq!(
            wait.step(None, timeout, t0() + Duration::from_secs(29)),
            SpawnStep::Wait
        );
        assert_eq!(wait.step(None, timeout, long_after()), SpawnStep::GiveUp);
        assert_eq!(run_wait(true, |_| None), (timeout, SpawnStep::GiveUp));
        // Not asked for: spawned at once, as before the wait.
        assert_eq!(
            run_wait(false, |_| None),
            (11, SpawnStep::Spawn { loaded: false })
        );
    }

    #[test]
    fn a_scripts_results_go_to_it_alone_and_the_oldest_go_past_the_cap() {
        // Owners of this test only (the counter of the knobs never gives these).
        let (a, b) = (u64::MAX - 1, u64::MAX - 2);
        keep_result(a, 1, vec![Some([1, 0, 0, 0])], Vec::new());
        keep_result(b, 2, vec![None], vec![7]);
        keep_result(a, 3, vec![Some([3, 0, 0, 0])], Vec::new());
        assert_eq!(
            script_results(a),
            vec![
                (1, vec![Some([1, 0, 0, 0])], vec![]),
                (3, vec![Some([3, 0, 0, 0])], vec![])
            ]
        );
        assert_eq!(script_results(a), vec![]);
        for ticket in 10..10 + RESULTS_KEPT as u64 {
            keep_result(a, ticket, Vec::new(), Vec::new());
        }
        // b's went with the oldest; a keeps the newest RESULTS_KEPT at most.
        assert_eq!(script_results(b), vec![]);
        let mine = script_results(a);
        assert!(
            mine.len() <= RESULTS_KEPT && mine.last().map(|m| m.0) == Some(9 + RESULTS_KEPT as u64)
        );
    }

    #[test]
    fn names_hash_as_the_title_hashes_them() {
        assert_eq!(joaat("a"), 0xca2e9442);
        // The two weather names the title's own code asks for by hash.
        assert_eq!(joaat("RAIN"), 0x54a69840);
        assert_eq!(joaat("rain"), joaat("RAIN"));
        assert_eq!(joaat("SNOW"), 0xefb6eff6);
        // The menu's nine choices have nine different names.
        let mut hashes: Vec<u32> = WEATHER_NAMES.iter().map(|n| joaat(n)).collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), WEATHER_NAMES.len());
    }

    #[test]
    fn a_weather_choice_is_found_by_its_name_in_the_titles_table() {
        let table = [joaat("CLEAR"), 0x1234_5678, joaat("RAIN"), joaat("THUNDER")];
        assert_eq!(index_of(&table, joaat("RAIN")), Some(2));
        assert_eq!(index_of(&table, joaat("Thunder")), Some(3));
        assert_eq!(index_of(&table, joaat("SMOG")), None);
        assert_eq!(index_of(&[], joaat("RAIN")), None);
    }

    #[test]
    fn the_spawn_items_are_the_nine_vehicle_cheats() {
        assert_eq!(SPAWNS.len() as u32, places::CHEATS - CHEAT_VEHICLES);
        const { assert!(CHEAT_HEALTH < CHEAT_VEHICLES) };
        // The menu's own ids, each once.
        let pages = leonida_menu::tree::pages();
        let ids: Vec<&str> = pages
            .iter()
            .flat_map(|p| p.items.iter().map(|i| i.id))
            .collect();
        for id in SPAWNS {
            assert_eq!(ids.iter().filter(|i| **i == id).count(), 1, "{id}");
        }
        for id in [
            "player.heal",
            "player.wanted",
            "player.clear_wanted",
            "player.never_wanted",
            "time.hour",
            "time.forward",
            "time.back",
            "time.paused",
            "time.system",
            "weather.type",
            "weather.freeze",
        ] {
            assert!(ids.contains(&id), "{id}");
        }
    }

    #[test]
    fn view_angles_follow_the_stated_convention() {
        // The back row gives the view direction (its minus), so a back of -Y looks along +Y.
        let row = |a: [f32; 3]| [a[0], a[1], a[2], 0.0];
        let m = |back: [f32; 3]| [row([1.0, 0.0, 0.0]), row([0.0, 0.0, 1.0]), row(back), [0.0, 0.0, 0.0, 1.0]];
        let near = |got: Option<(f32, f32)>, want: (f32, f32)| {
            let (h, t) = got.expect("angles");
            assert!((h - want.0).abs() < 1e-3 && (t - want.1).abs() < 1e-3, "{h} {t} != {want:?}");
        };
        near(view_angles(&m([0.0, -1.0, 0.0])), (0.0, 0.0)); // looking along +Y
        near(view_angles(&m([-1.0, 0.0, 0.0])), (90.0, 0.0)); // along +X
        near(view_angles(&m([0.0, 1.0, 0.0])), (180.0, 0.0)); // along -Y
        near(view_angles(&m([1.0, 0.0, 0.0])), (270.0, 0.0)); // along -X
        near(view_angles(&m([0.0, 0.0, -1.0])), (0.0, 90.0)); // straight up
        let half = 0.5f32.sqrt();
        near(view_angles(&m([-half, -half, 0.0])), (45.0, 0.0));
        near(view_angles(&m([0.0, -half, half])), (0.0, -45.0)); // looking down
        assert_eq!(view_angles(&m([0.0, 0.0, 0.0])), None);
        assert_eq!(view_angles(&m([f32::NAN, 0.0, 0.0])), None);
    }

    #[test]
    fn the_wanted_level_asked_for_is_shown_until_the_title_has_it() {
        let shown = || WANTED.load(Ordering::Relaxed);
        wanted_seen(0);
        wanted_asked(1);
        assert_eq!(shown(), 1);
        wanted_seen(0);
        assert_eq!(shown(), 1, "the title has not taken it yet");
        wanted_seen(1);
        wanted_seen(0);
        assert_eq!(shown(), 0, "taken, then lost: what the title says again");
        wanted_asked(5);
        *WANTED_ASKED.lock().unwrap() = Instant::now().checked_sub(WANTED_WAIT).map(|since| (5, since));
        wanted_seen(2);
        assert_eq!(shown(), 2, "never taken: not shown for ever");
    }

    #[test]
    fn script_commands_read() {
        let d = |r| Ok(Command::Do(r));
        assert_eq!(parse_command("info"), d(Request::Info));
        assert_eq!(
            parse_command("lookpush 0.5 -0.25 2"),
            d(Request::LookPush { x: 0.5, y: -0.25, seconds: 2.0 })
        );
        assert!(parse_command("lookpush 2 0 1").is_err());
        assert!(parse_command("lookpush 0 0 61").is_err());
        assert!(parse_command("lookpush 0 0").is_err());
        assert_eq!(parse_command("online host:7788"), Ok(Command::Online("host:7788".to_owned())));
        assert!(parse_command("online").is_err());
        let whole = "192.168.1.40:27019 K7M-9P2-4HTQ-XB7P";
        assert_eq!(parse_command(&format!("online join:{whole}")), Ok(Command::Online(format!("join:{whole}"))));
        // A command that does not read is written in the log, not its invitation.
        assert_eq!(sayable(&format!("onlin join:{whole}")), "onlin ");
        assert_eq!(sayable("weather rain"), "weather rain");
        for script in [format!("x:online join:{whole}"), format!("online join:{whole}")] {
            let why = parse_script(&script).expect_err("not a script");
            assert!(!why.contains("K7M") && !why.contains("4HTQ"), "{why}");
        }
        // What frame generation is told, and what of a test's a script can ask for.
        use leonida_hle::dlssfg::Compared;
        let c = |what| Ok(Command::Compare(what));
        assert_eq!(parse_command("fgsep 1.5"), c(Compared::Separation(Some(1.5))));
        assert_eq!(parse_command("fgsep 0"), c(Compared::Separation(None)));
        assert_eq!(parse_command("fgdilated 1"), c(Compared::Dilated(true)));
        assert_eq!(parse_command("fgformats 0"), c(Compared::Formats(false)));
        assert_eq!(parse_command("fgcar 1"), c(Compared::Car(true)));
        for wrong in ["fgsep", "fgsep -1", "fgsep 200", "fgsep near", "fgdilated", "fgformats on"] {
            assert!(parse_command(wrong).is_err(), "{wrong:?}");
        }
        let empty = Command::Menu("world.empty".into(), Some(1.0));
        for command in [&empty, &Command::Compare(Compared::Dilated(false))] {
            assert!(test_command(command, false).is_some_and(|done| done.is_err()), "{command:?}");
        }
        assert_eq!(test_command(&Command::Compare(Compared::Separation(None)), true), Some(Ok(())));
        // (The title's code is not there in a test: a reason, not a refusal as another item's.)
        assert!(test_command(&empty, true).is_some());
        for other in [Command::Check, Command::Online("host".into()), Command::Menu("weapons.all".into(), None), Command::Do(Request::Info)] {
            assert_eq!(test_command(&other, true), None, "{other:?}");
        }
        // A mod starts no session of its own.
        assert!(script_command("online host").is_err());
        // A setting of F1: two words, for a test alone, and not for a mod even there.
        let asked = Command::Setting("rr_preset".into(), "F".into());
        assert_eq!(parse_command("setting  rr_preset F "), Ok(Command::Setting("rr_preset".into(), "F".into())));
        for wrong in ["setting", "setting stretch", "setting stretch 1 2"] {
            assert!(parse_command(wrong).is_err(), "{wrong:?}");
        }
        assert_eq!(setting("rr_preset", "F", false), Err(FOR_A_TEST.to_owned()));
        // (No settings are loaded in a test: it is asked of them, and says so.)
        assert_eq!(setting("rr_preset", "F", true), Err("the settings are not there".to_owned()));
        assert_eq!(test_command(&asked, true), None);
        assert!(script_command("setting rr_preset F").is_err());
        assert_eq!(parse_command(" cheat 2 "), d(Request::Cheat(2)));
        assert_eq!(parse_command("wanted 3"), d(Request::Wanted(3)));
        assert_eq!(
            parse_command("time 12"),
            d(Request::Time {
                hour: 12,
                minute: 0,
                second: 0
            })
        );
        assert_eq!(
            parse_command("time 7 30 15"),
            d(Request::Time {
                hour: 7,
                minute: 30,
                second: 15
            })
        );
        assert_eq!(parse_command("hours -2"), d(Request::Hours(-2)));
        assert_eq!(parse_command("pause 1"), d(Request::ClockPaused(true)));
        assert_eq!(parse_command("pause 0"), d(Request::ClockPaused(false)));
        assert_eq!(parse_command("weather 4"), d(Request::Weather(4)));
        assert_eq!(parse_command("weather free"), d(Request::WeatherFree));
        assert_eq!(parse_command("weather freeze"), d(Request::WeatherFreeze));
        assert_eq!(
            parse_command("weather RAIN"),
            Ok(Command::WeatherNamed("RAIN".into()))
        );
        assert_eq!(
            parse_command("nudge 0 0 1.5"),
            d(Request::Warp {
                to: [0.0, 0.0, 1.5],
                relative: true,
                frames: 30
            })
        );
        assert_eq!(
            parse_command("nudge 1 2 3 5000"),
            d(Request::Warp {
                to: [1.0, 2.0, 3.0],
                relative: true,
                frames: 600
            })
        );
        assert_eq!(
            parse_command("spawn Sanchez"),
            d(Request::Spawn(model_key("sanchez")))
        );
        assert_eq!(parse_command("spawn 0x10d3"), d(Request::Spawn(0x10d3)));
        assert_eq!(parse_command("god 1"), d(Request::God(true)));
        assert_eq!(parse_command("god 0"), d(Request::God(false)));
        assert_eq!(
            parse_command("teleport 1 2.5 -3"),
            d(Request::Teleport {
                to: [1.0, 2.5, -3.0]
            })
        );
        assert_eq!(parse_command("lift 4"), d(Request::Lift(4.0)));
        assert_eq!(
            parse_command("action weapons.all"),
            d(Request::Effect(
                effects::action_index("weapons.all").unwrap()
            ))
        );
        assert_eq!(
            parse_command("native 0x6471F11FF69D8A77"),
            d(Request::Native {
                hash: 0x6471_F11F_F69D_8A77,
                args: vec![]
            })
        );
        assert_eq!(
            parse_command("native 0x10 1 -1 0xff"),
            d(Request::Native {
                hash: 0x10,
                args: vec![1, u64::MAX, 0xff]
            })
        );
        for wrong in [
            "",
            "fly",
            "action",
            "action weapons.none",
            "cheat",
            "cheat x",
            "cheat -1",
            "wanted",
            "time",
            "weather",
            "nudge 1 2",
            "nudge 1 2 nan",
            "spawn",
            "spawn 0xzz",
            "god",
            "native",
            "native 10",
            "native 0x10 x",
            "teleport 1 2",
            "teleport 1 2 inf",
        ] {
            assert!(parse_command(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn a_script_is_times_and_commands() {
        let script = parse_script("90:info; 95.5: time 12 0 0 ;100:weather RAIN;").unwrap();
        assert_eq!(script.len(), 3);
        assert_eq!(script[0], (90.0, Command::Do(Request::Info)));
        assert_eq!(script[1].0, 95.5);
        assert_eq!(script[2].1, Command::WeatherNamed("RAIN".into()));
        assert!(parse_script("").unwrap().is_empty());
        for wrong in ["info", "x:info", "-1:info", "5:fly", "5"] {
            assert!(parse_script(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn times_of_day_are_checked() {
        assert!(valid_time(0, 0, 0) && valid_time(23, 59, 59));
        assert!(
            !valid_time(24, 0, 0)
                && !valid_time(-1, 0, 0)
                && !valid_time(0, 60, 0)
                && !valid_time(0, 0, 60)
        );
        let (hour, minute, second) = local_time();
        assert!(valid_time(hour, minute, second));
    }

    /// The deferred call's three functions as the title's queue uses them: the argument copied into storage
    /// of the queue's, and the work a no-op while no title is there.
    #[test]
    fn the_closure_copies_its_ticket_and_does_nothing_without_a_title() {
        let closure = Closure {
            data: TICKET.as_ptr().cast(),
            call: deferred,
            copy: copy_ticket,
            drop: drop_ticket,
        };
        assert_eq!(std::mem::size_of::<Closure>(), 32);
        TICKET.store(0x1122_3344, Ordering::Relaxed);
        let mut storage = [0u32; 4];
        // SAFETY: our own functions on our own memory, as the queue calls them.
        unsafe {
            (closure.copy)(storage.as_mut_ptr(), closure.data);
            (closure.copy)(std::ptr::null_mut(), closure.data);
            if GAME.get().is_none() {
                (closure.call)(storage.as_mut_ptr());
            }
            (closure.drop)(storage.as_mut_ptr());
        }
        assert_eq!(storage[0], 0x1122_3344);
        assert!(available("player.wanted").is_none() || on());
    }

    /// With the menu's hook in, the title's last look at a button is answered by its own function, with what it gave, and
    /// our turn is taken after that. (In a process of its own: that the menu is there is so for all of one.)
    #[test]
    fn the_title_is_answered_by_its_own_function_and_we_have_our_turn() {
        const CHILD: &str = "GAME_ACTIONS_FRAME_HOOK";
        static ASKED: Mutex<Vec<(u64, u32, f32, u32, u64)>> = Mutex::new(Vec::new());
        extern "win64" fn answers(button: u64, kind: u32, least: f32, options: u32) -> u8 {
            ASKED.lock().unwrap().push((button, kind, least, options, FRAMES.load(Ordering::Relaxed)));
            u8::from(button == 7)
        }
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().expect("current test executable"))
                .env(CHILD, "1")
                .args(["--exact", "game_actions::tests::the_title_is_answered_by_its_own_function_and_we_have_our_turn"])
                .output()
                .expect("this test in a process of its own");
            let said = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success() && said.contains("1 passed"), "{:?}: {said}", output.status);
            return;
        }
        assert_eq!(frame_hook(7, 0, 0.5, 9), 0, "no menu, no title");
        assert!(ASKED.lock().unwrap().is_empty() && FRAMES.load(Ordering::Relaxed) == 0);
        assert!(GAME.set(Game { pressed: answers, ..online::tests::title_without(&[]) }).is_ok());
        assert_eq!((frame_hook(7, 0, 0.5, 9), frame_hook(8, 1, 0.25, 3)), (1, 0));
        assert_eq!(*ASKED.lock().unwrap(), [(7, 0, 0.5, 9, 0), (8, 1, 0.25, 3, 1)], "once each, before our turn");
        assert_eq!(FRAMES.load(Ordering::Relaxed), 2, "and our turn once each");
    }

    #[test]
    fn who_is_kept_out_is_told_from_a_pause_and_a_loading() {
        let clock = |second: i32| Some([12, 0, second, 0]);
        let looks = |look: &mut KeptOut, frames: u64, seconds: &mut dyn Iterator<Item = i32>| -> Vec<bool> {
            seconds.map(|s| look.look(frames, clock(s))).collect()
        };
        // Our turn comes: never, whatever the clock does.
        let mut look = KeptOut::default();
        assert!((0..60).all(|s| !look.look(s, clock(s as i32))));
        // A pause, however long; what is no clock; and a load that sets the clock three times, one after the other or far apart.
        assert_eq!(looks(&mut look, 59, &mut std::iter::repeat_n(59, 600)), [false; 600]);
        assert!((0..60).all(|_| !look.look(59, None)));
        assert_eq!(looks(&mut look, 59, &mut [1, 2, 3].into_iter().chain(std::iter::repeat_n(3, 60))), [false; 63]);
        assert_eq!(looks(&mut look, 59, &mut (0..90).map(|s| s / 30)), [false; 90]);
        // Many loads in one wait do not add up.
        assert_eq!(looks(&mut look, 59, &mut (0..200).map(|s| s / 2)), [false; 200]);
        // The clock runs without us: from the tenth look in a row that finds it gone on, and still so in a pause after that.
        let mut look = KeptOut::default();
        // (The first look finds our own count gone on, from none.)
        assert_eq!(looks(&mut look, 7, &mut (0..=10)), [vec![false; 10], vec![true]].concat());
        assert_eq!(looks(&mut look, 7, &mut [11, 12, 12, 12].into_iter()), [true; 4]);
        // Our turn is back, and it is asked anew.
        assert_eq!(looks(&mut look, 8, &mut (13..=22)), [false; 10]);
        assert!(!look.look(9, clock(23)));
    }

    /// A made-up title whose clock is here and runs: from the thread's look to the menu's words, in the player's language, and to
    /// the log, where it comes once.
    #[test]
    fn who_is_kept_out_hears_it_from_the_menu_and_once_from_the_log() {
        static CLOCK: [AtomicI32; 4] = [const { AtomicI32::new(12) }; 4];
        let at = CLOCK.as_ptr() as usize;
        let sites = Sites::of(&[(Site::ClockTime, at), (Site::PlayerPed, at)]);
        let game = Game { base: 0, size: usize::MAX, sites, ..online::tests::title_without(&[]) };
        let menu = || game.ready(&[Site::PlayerPed], false).unwrap_err();
        let said = |looks: i32, frames: u64, runs: i32| {
            (0..looks).filter(|_| {
                CLOCK[2].fetch_add(runs, Ordering::Relaxed);
                game.looks_out(frames)
            }).count()
        };
        // (There is no update of the title in this process: without more, the menu takes it for a loading.)
        assert_eq!(said(30, 0, 0), 0);
        assert_eq!(said(9, 0, 30), 0);
        assert!(menu().starts_with("Not yet"), "{}", menu());
        assert_eq!(said(1, 0, 30), 1, "the tenth look in a row");
        assert!(menu().starts_with("Another mod"), "{}", menu());
        assert!(leonida_menu::i18n_trainer::has(&menu()), "every text of the menu is there in its languages");
        assert_eq!(said(60, 0, 30), 0, "once");
        // An update comes by, and none again: the menu follows, the log has said it.
        assert_eq!(said(1, 1, 30), 0);
        assert!(menu().starts_with("Not yet"), "{}", menu());
        assert_eq!(said(20, 1, 30), 0, "once in a run");
        assert!(menu().starts_with("Another mod"), "{}", menu());
    }

    #[test]
    fn log_writes_file_and_does_not_panic_when_stderr_pipe_is_closed() {
        use std::io::Write as _;
        const CHILD_DIR_ENV: &str = "GAME_ACTIONS_CLOSED_STDERR_DIR";
        if let Some(dir) = std::env::var_os(CHILD_DIR_ENV) {
            let mut buf = [0u8; 1];
            let _ = std::io::Read::read(&mut std::io::stdin(), &mut buf);
            assert!(
                writeln!(std::io::stderr(), "probe").is_err(),
                "expected writing to a closed stderr pipe to fail"
            );
            let dir = PathBuf::from(dir);
            log_to(&dir, "closed-pipe line 1");
            log_to(&dir, "closed-pipe line 2");
            return;
        }
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = TempDir(std::env::temp_dir().join(format!(
            "leonida-game-actions-closed-stderr-{}-{nanos}",
            std::process::id(),
        )));
        let exe = std::env::current_exe().expect("current test executable");
        let mut child = std::process::Command::new(exe)
            .env(CHILD_DIR_ENV, &dir.0)
            .args([
                "--exact",
                "game_actions::tests::log_writes_file_and_does_not_panic_when_stderr_pipe_is_closed",
                "--nocapture",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn closed-stderr child");
        drop(child.stderr.take());
        drop(child.stdin.take());
        let output = child.wait_with_output().expect("wait for child");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "game_actions::log failed on closed stderr (status={:?}, stdout={stdout})",
            output.status,
        );
        let written = std::fs::read_to_string(dir.0.join("log.txt")).expect("log.txt");
        assert!(
            written.contains("closed-pipe line 1") && written.contains("closed-pipe line 2"),
            "{written:?}"
        );
    }
}
