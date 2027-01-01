//! The trainer's Appearance and NPC pages (`skin.*`, `ped.*`): the player takes the looks of a model, people and
//! animals are spawned ahead of the player and told what to do, those around are frozen, those spawned are taken away.
//!
//! The looks go through SET_PLAYER_MODEL. A spawn does not go through the title's native for it
//! (VI_CREATE_PED_ASYNC): that one belongs to the script that runs, and there is none on this thread. It calls what
//! that native calls once its checks are done, the title's own asynchronous creation of a ped ([`Creation`]), with
//! callbacks of ours and no script as the owner. Where each function is, is read from the native's own code; nothing
//! is called when that code is not as it was. Removal is found the same way, from DELETE_PED's code ([`Removal`]).
//!
//! The natives' hashes are those of modpapi/scripthook-vi's native database (CC BY 4.0); none of those called here
//! asks which script runs, as far as their direct calls go.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leonida_loader::game_actions as places;
use leonida_menu::model::Value;
use leonida_menu::peds::{self, Ped};

use super::{
    ANY4, GET_ENTITY_COORDS, Game, HAS_MODEL_LOADED, IS_MODEL_IN_CDIMAGE, PLAYER_PED_ID, REQUEST_MODEL, SET_ENTITY_INVINCIBLE,
    SET_MODEL_AS_NO_LONGER_NEEDED, bytes, find_once, log, mem, read_u32, rel32_target,
};

const SET_PLAYER_MODEL: u64 = 0x895C_EAF9_12BF_C7FF;
const GET_PLAYER_INDEX: u64 = 0x26A8_372B_B81C_7A4F;
pub(super) const GET_ENTITY_MODEL: u64 = 0x6DEF_2C9A_2589_560C;
const GET_CLOSEST_PED: u64 = 0x5880_7E9B_3CC5_4789;
const VI_CREATE_PED_ASYNC: u64 = 0x84FA_C91E_D5FE_7B56;
const DELETE_PED: u64 = 0x066C_9A3A_33F1_0EBF;
const FREEZE_ENTITY_POSITION: u64 = 0x294E_68AB_8261_0485;
const SET_BLOCKING_OF_NON_TEMPORARY_EVENTS: u64 = 0x9268_240B_6075_56B2;
const SET_PED_KEEP_TASK: u64 = 0xF043_FD10_68E2_C789;
/// (ped, float heading, int flags): 40000 is the studio's own "any way".
const TASK_WANDER_STANDARD: u64 = 0xD8B0_95E4_4463_1F88;
/// (ped, int ms): -1 for ever.
const TASK_STAND_STILL: u64 = 0x126C_E6A6_6E64_1EC1;
/// (ped, entity, offset, float speed, int timeout, float stopping range, BOOL persist, four BOOLs).
const TASK_FOLLOW_TO_OFFSET_OF_ENTITY: u64 = 0xCA84_7381_CFB5_1BD1;
/// (ped, int ms, ped to face, int ms, int flags).
const TASK_HANDS_UP: u64 = 0x8658_06EF_0D15_4CE6;
/// (ped, int ms, ped to hide from, int).
const TASK_COWER: u64 = 0x716F_71EA_C14E_0161;
/// (ped, ped target, hash, int, int combat flags, int threat response flags).
const TASK_COMBAT_PED: u64 = 0xF845_3B7B_0E99_1B7B;
/// (Vector3, Vector3* ground, Vector3* normal) -> BOOL.
const GET_GROUND_Z: u64 = 0x9CE6_1954_D5D6_3565;
/// () -> how many more peds the title has room for.
const FREE_PED_SLOTS: u64 = 0x356E_A71D_CEC8_8712;
/// GET_CLOSEST_PED's kind of ped: any. 0 is the player's own kind, which found nobody.
const ANY_KIND: u64 = u32::MAX as u64;

/// SET_PLAYER_MODEL only queues a request that nothing reads in build 1.0.2.1 (found by ViceHook, `docs/credits.md`;
/// seen in play on 2026-12-16): the pages are not shown (`leonida_menu::tree`).
const SKIN_WORKS: bool = false;
const SKIN_NATIVES: &[u64] =
    &[PLAYER_PED_ID, GET_PLAYER_INDEX, GET_ENTITY_MODEL, REQUEST_MODEL, HAS_MODEL_LOADED, SET_PLAYER_MODEL];
const SPAWN_NATIVES: &[u64] = &[PLAYER_PED_ID, GET_ENTITY_COORDS, REQUEST_MODEL, HAS_MODEL_LOADED];
const CLOSEST_NATIVES: &[u64] = &[GET_CLOSEST_PED, GET_ENTITY_COORDS, GET_ENTITY_MODEL];
const FREEZE_NATIVES: &[u64] = &[PLAYER_PED_ID, GET_CLOSEST_PED, GET_ENTITY_COORDS, FREEZE_ENTITY_POSITION];

/// How far around the player a ped is looked for, in metres, and the most of ours at once.
const REACH: f32 = 15.0;
/// The title has a fixed memory for what it makes of people: it ended the game at 120 of ours (and at 140), and held
/// 100 through every behaviour (2026-12-16). Less than that, for the places with a crowd of their own.
const MOST: usize = 80;
/// How many are spawned at once, in the order of the menu's `COUNTS`.
const COUNTS: [u8; 9] = [1, 2, 3, 5, 10, 15, 20, 30, 50];
/// Room left in the title's pool for its own peds.
const SPARE_SLOTS: u32 = 8;
/// How far ahead of the player the first row is spawned, between two of a row, and between two rows.
const AHEAD: f32 = 3.0;
const BESIDE: f32 = 1.3;
const BEHIND: f32 = 1.5;
/// How much higher or lower than the player's own ground one may stand: past that (the sea under a pier), they are
/// brought next to the player.
const STEP: f32 = 2.5;
/// How many are asked of the title in one update, and for how long those that wait are kept.
const AT_ONCE: usize = 3;
const QUEUE_WAIT: Duration = Duration::from_secs(60);
/// How long a model may take to load, and the updates between two requests for it.
const MODEL_WAIT: Duration = Duration::from_secs(25);
const ASK_EVERY: u64 = 30;
/// Updates a ped may take to be made.
const MAKE_WAIT: u64 = 1800;
/// Updates between two looks at which of ours are still there.
const PRUNE_EVERY: u64 = 60;
/// Updates between two looks at who is around to freeze.
const FREEZE_EVERY: u64 = 30;

/// What the menu asks, done on the title's thread at its next update.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask {
    Skin(u64),
    SkinOfClosest,
    SkinBack,
    Spawn(u64),
    SpawnClosest,
    Remove,
    /// The behaviour chosen now, to all of ours.
    Behave,
}

/// One to spawn, waiting for room in the title's queue.
#[derive(Clone, Copy, Debug)]
struct Todo {
    key: u64,
    place: [f32; 3],
    heading: f32,
    since: Instant,
}

/// A model asked of the title, until it is loaded: then what is done with it.
#[derive(Clone, Copy, Debug)]
struct Wait {
    key: u64,
    /// `None`: the player takes its looks; else so many are spawned.
    spawn: Option<u32>,
    since: Instant,
}

/// The menu's thread and the title's share these; each is held for a push or a take only.
static ASKED: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static WAITS: Mutex<Vec<Wait>> = Mutex::new(Vec::new());
/// Peds the title was asked for and has not told of yet: the id it gave for the asking and the update.
static MAKING: Mutex<Vec<(i32, u64)>> = Mutex::new(Vec::new());
/// Peds made, as the title's callback gives them (on any of its threads): the id of their asking and the entity.
static MADE: Mutex<Vec<(i32, usize)>> = Mutex::new(Vec::new());
/// Peds the multiplayer asked for (ids of their askings), not told of yet, and the askings the title ended for them:
/// they are the session's, not the menu's, and go back to its queue (`leonida_hle::online::creation`).
/// (id, update asked), forgotten with the queue's own orphans, [`COOP_KEEP`] updates on.
static COOP_MAKING: Mutex<Vec<(i32, u64)>> = Mutex::new(Vec::new());
/// Every asking the title ended, whoever asked: the session's queue is told at the next update, after it was given
/// the id (`on_ended` may run on another thread before `create_ped` returned).
static COOP_ENDED: Mutex<Vec<i32>> = Mutex::new(Vec::new());
/// Something is in [`COOP_MAKING`] or [`COOP_ENDED`]: a game without a session takes no lock for them.
static COOP_ANY: AtomicBool = AtomicBool::new(false);
const COOP_KEEP: u64 = 7200;
/// Our peds' references.
static MINE: Mutex<Vec<[u64; 2]>> = Mutex::new(Vec::new());
static TODO: Mutex<VecDeque<Todo>> = Mutex::new(VecDeque::new());
/// A new behaviour on its way to ours, and ours to be taken away: a few at each update ([`few`]). The title ended the
/// game when 141 of them were given a task in one update.
static TOLD: Mutex<VecDeque<([u64; 2], usize)>> = Mutex::new(VecDeque::new());
static GOING: Mutex<VecDeque<[u64; 2]>> = Mutex::new(VecDeque::new());
static PRUNED_AT: AtomicU64 = AtomicU64::new(0);
static FROZEN: Mutex<Vec<[u64; 2]>> = Mutex::new(Vec::new());

static BEHAVIOUR: AtomicUsize = AtomicUsize::new(0);
/// The place in [`COUNTS`].
static COUNT: AtomicU8 = AtomicU8::new(0);
static INVINCIBLE: AtomicBool = AtomicBool::new(false);
static FREEZE: AtomicBool = AtomicBool::new(false);
static FREEZE_CHANGED: AtomicBool = AtomicBool::new(false);
static FREEZE_AT: AtomicU64 = AtomicU64::new(0);
/// The player's own model and the one last put on (0: none).
static OWN: AtomicU64 = AtomicU64::new(0);
static WORN: AtomicU64 = AtomicU64::new(0);

/// The behaviours, in the order of the menu's `BEHAVIOURS`.
const WANDER: usize = 0;
const STAY: usize = 1;
const FOLLOW: usize = 2;
const HANDS_UP: usize = 3;
const ATTACK: usize = 4;
const COWER: usize = 5;

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn float(v: f32) -> u64 {
    u64::from(v.to_bits())
}

/// A place as the natives take it: two slots.
fn vector([x, y, z]: [f32; 3]) -> [u64; 2] {
    [u64::from(x.to_bits()) | u64::from(y.to_bits()) << 32, u64::from(z.to_bits())]
}

// ---- The title's creation of a ped -------------------------------------------------------------------------------

/// Where the title makes a ped, read from VI_CREATE_PED_ASYNC's code.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Creation {
    /// The variable that points at the title's factory of entities (its queue's count and room at +0x18, +0x1C).
    factory: usize,
    /// (key, where the model's index goes, 0) -> the model's description, or 0.
    model: usize,
    /// (parameters, the model's index, the matrix): the parameters with their defaults.
    init: usize,
    /// (made, ended, still wanted, parameters, 1, extra) -> the asking's id, -1 for none.
    create: usize,
    /// Lets go of what the parameters hold at +0x130.
    free: usize,
}

/// `pattern` (`None`: any byte) once in `code`, which starts at `at`: the target of the rel32 at `field` in it.
fn called(code: &[u8], at: usize, pattern: &[Option<u8>], field: usize) -> Option<usize> {
    let found = find_once(code, pattern)?;
    rel32_target(code, at, found + field, found + field + 4)
}

fn pattern(parts: &[&[Option<u8>]]) -> Vec<Option<u8>> {
    parts.concat()
}

/// The chain from the native's handler: `read` gives the title's code at an address.
fn creation_from(handler: usize, read: impl Fn(usize, usize) -> Option<Vec<u8>>) -> Option<Creation> {
    let call = bytes(&[0xE8]);
    let code = read(handler, 0x120)?;
    let wrapper =
        called(&code, handler, &pattern(&[&call, &ANY4, &bytes(&[0x48, 0x8B, 0x4E, 0x08, 0x48, 0x89, 0x01])]), 1)?;
    let code = read(wrapper, 0x200)?;
    let gate = called(&code, wrapper, &pattern(&[&call, &ANY4, &bytes(&[0x90, 0x48, 0x81, 0xC4])]), 1)?;
    let code = read(gate, 0x7D0)?;
    // mov r12, [rip + factory]; mov [rsp + 3Eh], r9b
    let factory = called(
        &code,
        gate,
        &pattern(&[&bytes(&[0x4C, 0x8B, 0x25]), &ANY4, &bytes(&[0x44, 0x88, 0x4C, 0x24, 0x3E])]),
        3,
    )?;
    // call check; test al, al; je ..; mov ecx, [rsp + 4Ch]
    let check = called(
        &code,
        gate,
        &pattern(&[&call, &ANY4, &bytes(&[0x84, 0xC0, 0x0F, 0x84]), &ANY4, &bytes(&[0x8B, 0x4C, 0x24, 0x4C])]),
        1,
    )?;
    // vzeroupper; call init; ...; mov word [rsi], 1
    let init = called(
        &code,
        gate,
        &pattern(&[
            &bytes(&[0xC5, 0xF8, 0x77, 0xE8]),
            &ANY4,
            &bytes(&[0x8A, 0x4C, 0x24, 0x3E, 0xB0, 0x01, 0x66, 0xC7, 0x06, 0x01, 0x00]),
        ]),
        4,
    )?;
    // vzeroupper; call create; mov [rsp + 48h], eax; cmp eax, -1
    let create = called(
        &code,
        gate,
        &pattern(&[
            &bytes(&[0xC5, 0xF8, 0x77, 0xE8]),
            &ANY4,
            &bytes(&[0x89, 0x44, 0x24, 0x48, 0x83, 0xF8, 0xFF]),
        ]),
        4,
    )?;
    // lea rdx, [rsp + 220h]; mov rsi, rax; call free
    let free = called(
        &code,
        gate,
        &pattern(&[&bytes(&[0x48, 0x8D, 0x94, 0x24, 0x20, 0x02, 0, 0, 0x48, 0x89, 0xC6, 0xE8]), &ANY4]),
        12,
    )?;
    let code = read(check, 0x1E0)?;
    // lea rdx, [r14 + 10h]; call model; test rax, rax
    let model =
        called(&code, check, &pattern(&[&bytes(&[0x49, 0x8D, 0x56, 0x10, 0xE8]), &ANY4, &bytes(&[0x48, 0x85, 0xC0])]), 5)?;
    Some(Creation { factory, model, init, create, free })
}

/// Where the title takes a ped away, read from DELETE_PED's code.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Removal {
    /// (a reference's two slots) -> the entity, or 0.
    entity_of: usize,
    /// (the entity): what is done once the script that asks was found to own it.
    destroy: usize,
}

fn removal_from(handler: usize, read: impl Fn(usize, usize) -> Option<Vec<u8>>) -> Option<Removal> {
    let code = read(handler, 0x40)?;
    let delete =
        called(&code, handler, &pattern(&[&bytes(&[0x48, 0x8B, 0x06, 0x48, 0x8B, 0x08, 0xE8]), &ANY4]), 7)?;
    let code = read(delete, 0xA0)?;
    // lea rcx, [rsp + 20h]; call entity_of; test rax, rax
    let entity_of = called(
        &code,
        delete,
        &pattern(&[&bytes(&[0x48, 0x8D, 0x4C, 0x24, 0x20, 0xE8]), &ANY4, &bytes(&[0x48, 0x85, 0xC0])]),
        6,
    )?;
    // mov rcx, rdi; call destroy; test al, al; je
    let destroy = called(
        &code,
        delete,
        &pattern(&[&bytes(&[0x48, 0x89, 0xF9, 0xE8]), &ANY4, &bytes(&[0x84, 0xC0, 0x74])]),
        4,
    )?;
    Some(Removal { entity_of, destroy })
}

impl Game {
    fn handler_of(&self, hash: u64) -> Option<usize> {
        self.natives.find(hash).map(|rva| self.base + rva as usize)
    }

    fn all_inside(&self, places: &[usize]) -> bool {
        places.iter().all(|at| (self.base..self.base + self.size).contains(at))
    }

    /// Found once, and logged.
    fn creation(&self) -> Option<Creation> {
        static AT: OnceLock<Option<Creation>> = OnceLock::new();
        *AT.get_or_init(|| {
            let found = self
                .handler_of(VI_CREATE_PED_ASYNC)
                .and_then(|handler| creation_from(handler, mem::read_vec))
                .filter(|c| self.all_inside(&[c.factory, c.model, c.init, c.create, c.free]));
            log(&match found {
                Some(c) => format!("NPCs: the title's creation at +{:#x}", c.create - self.base),
                None => "NPCs: the title's creation was not found".to_owned(),
            });
            found
        })
    }

    fn removal(&self) -> Option<Removal> {
        static AT: OnceLock<Option<Removal>> = OnceLock::new();
        *AT.get_or_init(|| {
            let found = self
                .handler_of(DELETE_PED)
                .and_then(|handler| removal_from(handler, mem::read_vec))
                .filter(|r| self.all_inside(&[r.entity_of, r.destroy]));
            log(&match found {
                Some(r) => format!("NPCs: the title's removal at +{:#x}", r.destroy - self.base),
                None => "NPCs: the title's removal was not found".to_owned(),
            });
            found
        })
    }
}

/// A callback as the title keeps it: where its state is, what it does, how the state is copied and dropped.
#[repr(C, align(32))]
struct Callback {
    state: *const u64,
    call: usize,
    copy: unsafe extern "win64" fn(*mut u64, *const u64),
    drop: unsafe extern "win64" fn(*mut u64),
}

/// The state of our callbacks: there is none to keep.
static NO_STATE: u64 = 0;

impl Callback {
    fn new(call: usize) -> Callback {
        Callback { state: &NO_STATE, call, copy: copy_state, drop: drop_state }
    }
}

unsafe extern "win64" fn copy_state(to: *mut u64, from: *const u64) {
    if !to.is_null() && !from.is_null() {
        // SAFETY: the title's room for a state and the state it copies: eight bytes each.
        unsafe { to.write_unaligned(from.read_unaligned()) };
    }
}

unsafe extern "win64" fn drop_state(_state: *mut u64) {}

/// The title made the ped asked for as `id`. It is only noted: this may be any of the title's threads.
unsafe extern "win64" fn on_made(_state: *const u64, id: i32, entity: usize) {
    locked(&MADE).push((id, entity));
}

/// The title gave up the ped asked for as `id`.
unsafe extern "win64" fn on_ended(_state: *const u64, id: i32) {
    locked(&MAKING).retain(|(of, _)| *of != id);
    let mut ended = locked(&COOP_ENDED);
    // Whoever asked: a stray id is of no use to the queue; a full list is dropped, not grown.
    if ended.len() >= 256 {
        ended.clear();
    }
    ended.push(id);
    COOP_ANY.store(true, Ordering::Release);
}

unsafe extern "win64" fn still_wanted(_state: *const u64) -> bool {
    true
}

/// The creation's parameters, larger than the title's own (0x170 bytes are written by its defaults).
#[repr(C, align(32))]
struct Parameters([u8; 0x240]);

impl Parameters {
    fn put(&mut self, at: usize, value: &[u8]) {
        self.0[at..at + value.len()].copy_from_slice(value);
    }

    fn held(&self, at: usize) -> usize {
        usize::from_le_bytes(self.0[at..at + 8].try_into().expect("eight bytes"))
    }
}

#[repr(C, align(32))]
struct Matrix([f32; 16]);

/// Standing at `place`, turned by `heading` (radians, 0 north, anticlockwise): right, ahead, up, place.
fn standing(place: [f32; 3], heading: f32) -> Matrix {
    let (sin, cos) = heading.sin_cos();
    Matrix([
        cos, sin, 0.0, 0.0, //
        -sin, cos, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        place[0], place[1], place[2], 1.0,
    ])
}

impl Game {
    /// Asks the title for a ped of the model `key` (loaded) at `place`: the asking's id.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn create_ped(&self, key: u64, place: [f32; 3], heading: f32) -> Result<i32, &'static str> {
        let at = self.creation().ok_or("the title's creation of a ped was not found")?;
        let factory = mem::read_u64(at.factory).unwrap_or(0) as usize;
        let room = (factory >= 0x10000).then(|| (read_u32(factory + 0x18), read_u32(factory + 0x1C)));
        match room {
            Some((Some(used), Some(most))) if used != most => {}
            Some((Some(_), Some(_))) => return Err(QUEUE_FULL),
            _ => return Err("the title's factory is not there"),
        }
        // SAFETY: the functions the native calls, found in its code, with the arguments it gives them.
        let (model, init, create, free) = unsafe {
            (
                std::mem::transmute::<usize, unsafe extern "win64" fn(u64, *mut u32, u8) -> usize>(at.model),
                std::mem::transmute::<usize, unsafe extern "win64" fn(*mut Parameters, *const u32, *const Matrix)>(at.init),
                std::mem::transmute::<
                    usize,
                    unsafe extern "win64" fn(*const Callback, *const Callback, *const Callback, *mut Parameters, u16, *const [u64; 4]) -> i32,
                >(at.create),
                std::mem::transmute::<usize, unsafe extern "win64" fn(usize, *mut u8)>(at.free),
            )
        };
        let mut index = u32::MAX;
        // SAFETY: as above, on the title's thread.
        let info = unsafe { model(key, &mut index, 0) };
        let kind = if info >= 0x10000 { mem::read_vec(info + 0x99, 1) } else { None };
        // Type 6 is a ped's: the creation asks the same.
        if kind.is_none_or(|k| k[0] & 7 != 6) {
            return Err("the title has no ped of this model");
        }
        let mut p = Box::new(Parameters([0; 0x240]));
        let matrix = standing(place, heading);
        // SAFETY: as above; the parameters are larger than what it writes.
        unsafe { init(&mut *p, &index, &matrix) };
        // As the native fills them, with no script as the owner and no group.
        p.put(0x00, &1u16.to_le_bytes());
        p.put(0x04, &7u32.to_le_bytes());
        p.put(0x08, &[6]);
        p.put(0x54, &[0; 12]);
        p.put(0x60, &[0, 1, 0, 1, 1]);
        p.put(0x6D, &[1]);
        p.put(0x73, &[1]);
        p.put(0x98, &[0; 12]);
        p.put(0x154, &[0; 5]);
        let (made, ended, wanted) = (
            Callback::new(on_made as *const () as usize),
            Callback::new(on_ended as *const () as usize),
            Callback::new(still_wanted as *const () as usize),
        );
        #[repr(C, align(32))]
        struct Extra([u64; 4]);
        let extra = Extra([0; 4]);
        // SAFETY: as above; the title copies the callbacks and the parameters before it returns.
        let id = unsafe { create(&made, &ended, &wanted, &mut *p, 1, &extra.0) };
        // What the native lets go of after the call.
        let held = p.held(0x130);
        if held != 0 {
            // SAFETY: as the native does with this field.
            unsafe { free(held, p.0.as_mut_ptr().add(0x130)) };
        }
        let object = p.held(0x110);
        if let Some(release) = (object != 0)
            .then(|| mem::read_u64(object))
            .flatten()
            .and_then(|table| mem::read_u64(table as usize + 0x10))
            .filter(|at| self.all_inside(&[*at as usize]))
        {
            // SAFETY: the object's own release, third of its table, as the native calls it.
            let release: unsafe extern "win64" fn(usize) = unsafe { std::mem::transmute(release as usize) };
            // SAFETY: as above.
            unsafe { release(object) };
        }
        if id == -1 { Err("the title made no ped") } else { Ok(id) }
    }

    /// The reference of an entity the title just made, checked to be one.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn reference_of(&self, entity: usize) -> Option<[u64; 2]> {
        // A live entity has an id of the title's pool.
        let id = (entity >= 0x10000).then(|| read_u32(entity + places::ENTITY_ID_AT)).flatten()?;
        if id & 0x1FFFF == 0x1FFFF {
            return None;
        }
        let at = self.spawned_places_once()?.reference_of;
        #[repr(C, align(16))]
        struct Two([u64; 2]);
        let mut slots = Two([0; 2]);
        // SAFETY: the function the title's vehicle search gives its references with, taken from its code; it takes
        // any entity.
        let reference_of: unsafe extern "win64" fn(usize, *mut [u64; 2], u32) = unsafe { std::mem::transmute(at) };
        // SAFETY: as above.
        unsafe { reference_of(entity, &mut slots.0, 2) };
        (slots.0[0] != 0).then_some(slots.0)
    }

    /// Where the entity is.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn place_of(&self, of: [u64; 2]) -> Option<[f32; 3]> {
        // SAFETY: GET_ENTITY_COORDS with the reference's two slots and its flag.
        let out = unsafe { self.native(GET_ENTITY_COORDS, &[of[0], of[1], 1]) }.ok()?;
        let place = [out[0] as u32, (out[0] >> 32) as u32, out[1] as u32].map(f32::from_bits);
        place.iter().all(|c| c.is_finite()).then_some(place)
    }

    /// The peds around the player, the closest first. The title gives the closest to a point only: asked around the
    /// player, ring by ring.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn peds_around(&self) -> Result<Vec<[u64; 2]>, String> {
        // SAFETY: forwarded from this function's contract.
        let (me, here) = unsafe { (self.player_ref()?, self.world_position().ok_or("the player's place does not read")?) };
        #[repr(C, align(16))]
        struct Two([u64; 2]);
        let mut found: Vec<(f32, [u64; 2])> = Vec::new();
        for point in points_around(here) {
            let mut out = Two([0; 2]);
            let [a, b] = vector(point);
            let args = [a, b, float(POINT_REACH), 1, 1, (&raw mut out.0) as u64, 0, 0, 0, ANY_KIND];
            // SAFETY: GET_CLOSEST_PED: a place, how far, two flags, where the reference goes, three flags, the kind.
            unsafe { self.native(GET_CLOSEST_PED, &args) }?;
            if out.0[0] == 0 || out.0 == me || found.iter().any(|(_, of)| *of == out.0) {
                continue;
            }
            // SAFETY: forwarded from this function's contract.
            if let Some(p) = unsafe { self.place_of(out.0) } {
                let far = (0..3).map(|i| (p[i] - here[i]).powi(2)).sum::<f32>().sqrt();
                if far <= REACH {
                    found.push((far, out.0));
                }
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(found.into_iter().map(|(_, of)| of).collect())
    }

    /// The model of the closest ped, one the menu offers.
    ///
    /// # Safety
    /// On the title's thread, from the deferred call.
    unsafe fn closest_model(&self) -> Result<&'static Ped, String> {
        // SAFETY: forwarded from this function's contract.
        let around = unsafe { self.peds_around() }?;
        for of in around {
            // SAFETY: GET_ENTITY_MODEL with the reference's two slots.
            let key = unsafe { self.native(GET_ENTITY_MODEL, &of) }?[0];
            if let Some(ped) = peds::with_key(key) {
                return Ok(ped);
            }
            log(&format!("NPCs: one close by has the model {key:#018x}, which the menu does not offer"));
        }
        Err(format!("nobody the menu knows within {REACH} m"))
    }
}

/// How far around one point a ped is looked for.
const POINT_REACH: f32 = 3.5;

/// The points a search asks at: the player's own place last (the closest there is the player), rings around it first.
fn points_around(here: [f32; 3]) -> Vec<[f32; 3]> {
    let mut points = Vec::new();
    for (radius, count) in [(2.5f32, 6u32), (6.5, 10), (11.5, 16)] {
        for i in 0..count {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / count as f32).sin_cos();
            points.push([here[0] + radius * cos, here[1] + radius * sin, here[2]]);
        }
    }
    points.push(here);
    points
}

// ---- The menu's side ---------------------------------------------------------------------------------------------

const MISSING: &str = "Not in this executable: the title's natives for it were not found.";

fn have(game: &Game, natives: &[u64]) -> Result<(), String> {
    game.ready(&[], true)?;
    natives.iter().all(|hash| game.natives.find(*hash).is_some()).then_some(()).ok_or_else(|| MISSING.to_owned())
}

/// Whether the menu item `id` is done here, and if so whether it can be now.
pub(super) fn available(game: &Game, id: &str) -> Option<Result<(), String>> {
    let spawns = || {
        have(game, SPAWN_NATIVES)?;
        game.creation().map(|_| ()).ok_or_else(|| MISSING.to_owned())
    };
    Some(match id {
        "ped.behaviour" | "ped.count" | "ped.god" => Ok(()),
        "ped.freeze" => have(game, FREEZE_NATIVES),
        "ped.behave" => have(game, &[PLAYER_PED_ID]),
        "ped.remove" => have(game, &[]).and_then(|()| game.removal().map(|_| ()).ok_or_else(|| MISSING.to_owned())),
        "ped.closest" => have(game, CLOSEST_NATIVES).and_then(|()| spawns()),
        // One kept among the favourites: said there, instead of a change announced that never comes.
        id if id.starts_with("skin.") && !SKIN_WORKS => Err(MISSING.to_owned()),
        "skin.closest" => have(game, CLOSEST_NATIVES).and_then(|()| have(game, SKIN_NATIVES)),
        id if id.starts_with("skin.") => have(game, SKIN_NATIVES),
        id if id.starts_with("ped.") => spawns(),
        _ => return None,
    })
}

pub(super) fn value(id: &str) -> Option<Value> {
    Some(match id {
        "ped.behaviour" => Value::Index(BEHAVIOUR.load(Ordering::Relaxed)),
        "ped.count" => Value::Index(usize::from(COUNT.load(Ordering::Relaxed))),
        "ped.god" => Value::Bool(INVINCIBLE.load(Ordering::Relaxed)),
        "ped.freeze" => Value::Bool(FREEZE.load(Ordering::Relaxed)),
        _ => return None,
    })
}

pub(super) fn apply(id: &str, value: Value) -> Option<Result<Option<String>, String>> {
    let ask = |what: Ask, line: String| {
        locked(&ASKED).push(what);
        Ok(Some(line))
    };
    let shown = |on: bool| Ok(Some(if on { "On." } else { "Off." }.to_owned()));
    Some(match (id, value) {
        ("ped.behaviour", Value::Index(i)) => {
            BEHAVIOUR.store(i, Ordering::Relaxed);
            Ok(None)
        }
        ("ped.count", Value::Index(i)) if i < COUNTS.len() => {
            COUNT.store(i as u8, Ordering::Relaxed);
            Ok(None)
        }
        ("ped.god", Value::Bool(on)) => {
            INVINCIBLE.store(on, Ordering::Relaxed);
            shown(on)
        }
        ("ped.freeze", Value::Bool(on)) => {
            FREEZE.store(on, Ordering::Relaxed);
            FREEZE_CHANGED.store(true, Ordering::Release);
            shown(on)
        }
        ("ped.behave" | "ped.remove", _) if locked(&MINE).is_empty() && locked(&TODO).is_empty() => Err("None of yours is there.".into()),
        ("ped.remove", _) => ask(Ask::Remove, "Sent to the game.".into()),
        ("ped.behave", _) => ask(Ask::Behave, "Sent to the game.".into()),
        ("ped.closest", _) if full() => Err(TOO_MANY.into()),
        ("ped.closest", _) => ask(Ask::SpawnClosest, "Asked for the closest NPC.".into()),
        ("skin.closest", _) => ask(Ask::SkinOfClosest, "Asked for the looks of the closest NPC.".into()),
        ("skin.back", _) if WORN.load(Ordering::Relaxed) == 0 => Err("You have your own looks already.".into()),
        ("skin.back", _) => ask(Ask::SkinBack, "Asked for your own looks.".into()),
        (id, _) if id.starts_with("ped.m.") && full() => Err(TOO_MANY.into()),
        (id, _) => {
            let ped = peds::find(id)?;
            if id.starts_with("ped.") {
                ask(Ask::Spawn(ped.key), format!("Asked for {}.", ped.label))
            } else {
                ask(Ask::Skin(ped.key), format!("Asked for the looks of {}.", ped.label))
            }
        }
    })
}

const TOO_MANY: &str = "You have 80 NPCs already: remove them first.";

/// How many are ours: there, being made, or waiting.
fn ours() -> usize {
    let (mine, making, todo) = (locked(&MINE).len(), locked(&MAKING).len(), locked(&TODO).len());
    mine + making + todo + locked(&GOING).len()
}

fn full() -> bool {
    ours() >= MOST
}

// ---- The title's side --------------------------------------------------------------------------------------------

/// Whether the title's thread has something to do here at this update.
pub(super) fn waits(frame: u64) -> bool {
    ASKED.try_lock().is_ok_and(|a| !a.is_empty())
        || WAITS.try_lock().is_ok_and(|w| !w.is_empty())
        || MADE.try_lock().is_ok_and(|m| !m.is_empty())
        || TODO.try_lock().is_ok_and(|t| !t.is_empty())
        || TOLD.try_lock().is_ok_and(|t| !t.is_empty())
        || GOING.try_lock().is_ok_and(|g| !g.is_empty())
        || (frame >= PRUNED_AT.load(Ordering::Relaxed) + PRUNE_EVERY && MINE.try_lock().is_ok_and(|m| !m.is_empty()))
        || FREEZE_CHANGED.load(Ordering::Relaxed)
        || (FREEZE.load(Ordering::Relaxed) && frame >= FREEZE_AT.load(Ordering::Relaxed) + FREEZE_EVERY)
}

/// Does what the menu asked and what waits.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn step(game: &Game, frame: u64) {
    if game.ped().is_none() {
        return;
    }
    let asked = std::mem::take(&mut *locked(&ASKED));
    for what in asked {
        // SAFETY: forwarded from this function's contract.
        if let Err(why) = unsafe { take(game, what, frame) } {
            log(&format!("update {frame}: NPCs: {what:x?} not done: {why}"));
            tell(&what, &why);
        }
    }
    // SAFETY: as above, for each of these.
    unsafe {
        models(game, frame);
        feed(game, frame);
        greet(game, frame);
        few(game, frame);
        if frame >= PRUNED_AT.load(Ordering::Relaxed) + PRUNE_EVERY {
            PRUNED_AT.store(frame, Ordering::Relaxed);
            prune(game);
        }
        if FREEZE_CHANGED.swap(false, Ordering::Acquire)
            || (FREEZE.load(Ordering::Relaxed) && frame >= FREEZE_AT.load(Ordering::Relaxed) + FREEZE_EVERY)
        {
            FREEZE_AT.store(frame, Ordering::Relaxed);
            if let Err(why) = freeze(game, FREEZE.load(Ordering::Relaxed)) {
                log(&format!("update {frame}: NPCs: freezing: {why}"));
            }
        }
    }
}

/// One thing the menu asked.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn take(game: &Game, what: Ask, frame: u64) -> Result<(), String> {
    let count = u32::from(COUNTS[usize::from(COUNT.load(Ordering::Relaxed)) % COUNTS.len()]);
    // SAFETY: forwarded from this function's contract.
    let (key, spawn) = unsafe {
        match what {
            Ask::Skin(key) => (key, None),
            Ask::SkinOfClosest => (game.closest_model()?.key, None),
            Ask::SkinBack => (OWN.load(Ordering::Relaxed), None),
            Ask::Spawn(key) => (key, Some(count)),
            Ask::SpawnClosest => (game.closest_model()?.key, Some(count)),
            Ask::Remove => return remove(game, frame),
            Ask::Behave => {
                let behaviour = BEHAVIOUR.load(Ordering::Relaxed);
                prune(game);
                let mine = locked(&MINE).clone();
                let mut told = locked(&TOLD);
                told.clear();
                told.extend(mine.iter().map(|ped| (*ped, behaviour)));
                log(&format!("update {frame}: NPCs: behaviour {behaviour} given to {}", mine.len()));
                return Ok(());
            }
        }
    };
    if game.natives.find(IS_MODEL_IN_CDIMAGE).is_some()
        // SAFETY: the native takes a model's key.
        && unsafe { game.native(IS_MODEL_IN_CDIMAGE, &[key]) }?[0] as u32 == 0
    {
        return Err(format!("the title does not have the model {key:#018x}"));
    }
    // SAFETY: REQUEST_MODEL takes a model and a flag.
    unsafe { game.native(REQUEST_MODEL, &[key, 0]) }?;
    let mut waits = locked(&WAITS);
    if spawn.is_none() {
        // The looks asked last are the ones put on.
        waits.retain(|w| w.spawn.is_some());
    }
    waits.push(Wait { key, spawn, since: Instant::now() });
    Ok(())
}

/// The models asked for: what waits for each is done once it is loaded.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn models(game: &Game, frame: u64) {
    let waiting = std::mem::take(&mut *locked(&WAITS));
    let mut still = Vec::new();
    for w in waiting {
        // SAFETY: HAS_MODEL_LOADED takes a model.
        let loaded = unsafe { game.native(HAS_MODEL_LOADED, &[w.key]) }.is_ok_and(|out| out[0] as u32 != 0);
        if !loaded {
            if w.since.elapsed() < MODEL_WAIT {
                // Asked again now and then: a request the title let go of is never answered.
                if frame.is_multiple_of(ASK_EVERY) {
                    // SAFETY: REQUEST_MODEL takes a model and a flag.
                    let _ = unsafe { game.native(REQUEST_MODEL, &[w.key, 0]) };
                }
                still.push(w);
            } else {
                log(&format!("update {frame}: NPCs: the model {:#018x} did not load", w.key));
                leonida_menu::knobs::tell("The game could not load this model now: try again in a moment.", true);
                // SAFETY: forwarded from this function's contract.
                unsafe { let_go(game, w.key) };
            }
            continue;
        }
        // SAFETY: forwarded from this function's contract.
        let done = unsafe {
            match w.spawn {
                None => wear(game, w.key),
                Some(count) => spawn(game, w.key, count),
            }
        };
        match done {
            Ok(line) => log(&format!("update {frame}: NPCs: {line}")),
            Err(why) => {
                log(&format!("update {frame}: NPCs: {:#018x} not done: {why}", w.key));
                tell(&if w.spawn.is_some() { Ask::Spawn(w.key) } else { Ask::Skin(w.key) }, &why);
            }
        }
        if w.spawn.is_none() {
            // Worn, the model stays with the player; a spawn's goes once the last is made ([`feed`]).
            // SAFETY: forwarded from this function's contract.
            unsafe { let_go(game, w.key) };
        }
    }
    locked(&WAITS).extend(still);
}

/// Lets go of a model asked for, unless something of ours still waits for it: kept, every model ever asked for stays
/// in the title's memory, until it loads no more.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn let_go(game: &Game, key: u64) {
    let used = locked(&TODO).iter().any(|t| t.key == key) || locked(&WAITS).iter().any(|w| w.key == key);
    if !used {
        // SAFETY: SET_MODEL_AS_NO_LONGER_NEEDED takes a model.
        let _ = unsafe { game.native(SET_MODEL_AS_NO_LONGER_NEEDED, &[key]) };
    }
}

/// Says in the menu why something asked was not done: what the log says is seen by nobody.
fn tell(what: &Ask, why: &str) {
    let line = match what {
        _ if why.contains("in a vehicle") => "Get out of the vehicle first.",
        Ask::SkinOfClosest | Ask::SpawnClosest => "Nobody close enough to copy: get closer to someone.",
        Ask::Spawn(_) | Ask::Skin(_) => "The game does not have this model.",
        _ => return,
    };
    leonida_menu::knobs::tell(line, true);
}

/// Asks the title for those that wait, as many as it has room for.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn feed(game: &Game, frame: u64) {
    if locked(&TODO).is_empty() {
        return;
    }
    // SAFETY: the native takes nothing.
    let free = unsafe { game.native(FREE_PED_SLOTS, &[]) }.map_or(u32::MAX, |out| out[0] as u32);
    let room = (free.saturating_sub(SPARE_SLOTS) as usize).saturating_sub(locked(&MAKING).len());
    for _ in 0..AT_ONCE.min(room) {
        // One ask of the title per update, the session's and ours together: the session's first, ours wait.
        if !leonida_hle::online::creation::slot_free(frame) || leonida_hle::online::creation::queued() {
            break;
        }
        let Some(t) = locked(&TODO).pop_front() else { break };
        // SAFETY: forwarded from this function's contract.
        match unsafe { game.create_ped(t.key, t.place, t.heading) } {
            Ok(id) => {
                leonida_hle::online::creation::claim_slot(frame);
                locked(&MAKING).push((id, frame))
            }
            Err(QUEUE_FULL) => {
                locked(&TODO).push_front(t);
                break;
            }
            Err(why) => {
                log(&format!("update {frame}: NPCs: {:#018x} not made: {why}", t.key));
                tell(&Ask::Spawn(t.key), why);
                locked(&TODO).retain(|o| o.key != t.key);
            }
        }
        // SAFETY: forwarded from this function's contract.
        unsafe { let_go(game, t.key) };
    }
    let late = {
        let mut todo = locked(&TODO);
        let before = todo.len();
        todo.retain(|t| t.since.elapsed() < QUEUE_WAIT);
        before - todo.len()
    };
    if late > 0 {
        log(&format!("update {frame}: NPCs: {late} not made: no room in the title's pool ({free} free)"));
        leonida_menu::knobs::tell("The game has no room for more people here.", true);
    }
}

const QUEUE_FULL: &str = "the title's queue of peds is full";

/// Forgets those of ours that are gone (killed and cleared away, or left far behind): they counted for ever.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn prune(game: &Game) {
    // SAFETY: forwarded from this function's contract.
    locked(&MINE).retain(|ped| unsafe { there(game, *ped) });
}

/// Gives the player the model `key`.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn wear(game: &Game, key: u64) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract; each native with the arguments it takes.
    unsafe {
        if game.vehicle_ref().is_ok() {
            return Err("the player is in a vehicle".into());
        }
        let now = game.native(GET_ENTITY_MODEL, &game.player_ref()?)?[0];
        // Not what we put on: the player's own (the first time, or another character since).
        if now != WORN.load(Ordering::Relaxed) {
            OWN.store(now, Ordering::Relaxed);
        }
        let index = game.native(GET_PLAYER_INDEX, &[])?[0];
        game.native(SET_PLAYER_MODEL, &[index, key, 0])?;
    }
    let own = key == OWN.load(Ordering::Relaxed);
    WORN.store(if own { 0 } else { key }, Ordering::Relaxed);
    Ok(format!("the player has the model {key:#018x}{}", if own { ", their own" } else { "" }))
}

/// The height of the ground under `from`, where the title has it loaded.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn ground(game: &Game, from: [f32; 3]) -> Option<f32> {
    #[repr(C, align(16))]
    struct Slots([u64; 4]);
    let (mut at, mut normal) = (Slots([0; 4]), Slots([0; 4]));
    let [a, b] = vector(from);
    // SAFETY: the place's two slots, then two places of four slots each for what it writes.
    let hit = unsafe { game.native(GET_GROUND_Z, &[a, b, (&raw mut at.0) as u64, (&raw mut normal.0) as u64]) }.ok()?;
    (hit[0] as u32 != 0).then(|| super::effects::height(at.0[1]).or_else(|| super::effects::height(at.0[0])))?
}

/// Puts `count` peds of the model `key` ahead of the player, facing them, among those asked of the title.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn spawn(game: &Game, key: u64, count: u32) -> Result<String, String> {
    // SAFETY: forwarded from this function's contract.
    let here = unsafe { game.world_position() }.ok_or("the player's place does not read")?;
    let ahead = game.forward().ok_or("the player's heading does not read")?;
    let length = (ahead[0] * ahead[0] + ahead[1] * ahead[1]).sqrt();
    if length < 1.0e-3 {
        return Err("the player faces no way".into());
    }
    let way = [ahead[0] / length, ahead[1] / length];
    let count = (count as usize).min(MOST.saturating_sub(ours())) as u32;
    // SAFETY: forwarded from this function's contract.
    let mine = unsafe { ground(game, [here[0], here[1], here[2] + 0.5]) };
    let mut brought = 0;
    for i in 0..count {
        let (mut place, heading) = spot(here, way, i, count);
        if let Some(mine) = mine {
            // SAFETY: as above.
            match unsafe { ground(game, [place[0], place[1], here[2] + STEP]) } {
                Some(z) if (z - mine).abs() <= STEP => place[2] = here[2] + (z - mine) + 0.05,
                // Nothing to stand on there: round the player.
                _ => {
                    place = beside(here, brought);
                    brought += 1;
                }
            }
        }
        locked(&TODO).push_back(Todo { key, place, heading, since: Instant::now() });
    }
    Ok(format!("{count} of the model {key:#018x} asked for, {brought} of them round the player"))
}

/// How many stand side by side when `count` are spawned: a block twice as wide as deep.
fn abreast(count: u32) -> u32 {
    (1..=count.max(1)).find(|w| w * w >= count * 2).unwrap_or(count.max(1)).max(count.min(5))
}

/// The `i`th place close round `here`.
fn beside(here: [f32; 3], i: u32) -> [f32; 3] {
    let (ring, at) = (i / 8, i % 8);
    let (sin, cos) = ((at as f32 + 0.5 * (ring % 2) as f32) * std::f32::consts::TAU / 8.0).sin_cos();
    let far = 1.6 + 1.2 * ring.min(2) as f32;
    [here[0] + far * cos, here[1] + far * sin, here[2]]
}

/// The place and the heading of the `i`th of `count` in rows ahead of `here`, turned to it.
fn spot(here: [f32; 3], way: [f32; 2], i: u32, count: u32) -> ([f32; 3], f32) {
    let wide = abreast(count);
    let (row, at) = (i / wide, i % wide);
    let in_row = wide.min(count - row * wide);
    let aside = (at as f32 - (in_row as f32 - 1.0) / 2.0) * BESIDE;
    let ahead = AHEAD + row as f32 * BEHIND;
    let place =
        [here[0] + way[0] * ahead + way[1] * aside, here[1] + way[1] * ahead - way[0] * aside, here[2]];
    // Heading h looks along (-sin h, cos h): along -way here.
    (place, way[0].atan2(-way[1]))
}

/// The peds the title made since: told what to do.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn greet(game: &Game, frame: u64) {
    // The multiplayer's are its own: nothing is told them here.
    hand_over();
    let made = made_for_the_page();
    if made.is_empty() {
        return;
    }
    locked(&MAKING).retain(|(id, since)| made.iter().all(|(of, _)| of != id) && frame < since + MAKE_WAIT);
    for (id, entity) in made {
        // SAFETY: forwarded from this function's contract.
        let Some(ped) = (unsafe { game.reference_of(entity) }) else {
            log(&format!("update {frame}: NPCs: {id} was made but has no reference"));
            continue;
        };
        locked(&MINE).push(ped);
        let behaviour = BEHAVIOUR.load(Ordering::Relaxed);
        // SAFETY: as above.
        match unsafe { behave(game, ped, behaviour) } {
            Ok(()) => log(&format!("update {frame}: NPCs: {id} is there, behaviour {behaviour}")),
            Err(why) => log(&format!("update {frame}: NPCs: {id} is there; its behaviour: {why}")),
        }
    }
}

/// What the title made for the NPC page. Any of its threads may make one for the multiplayer meanwhile, after
/// [`hand_over`]: that one is left for the next update. (Taken here, another player's character wandered off as an NPC of
/// the page, and that player had none here for a minute.)
fn made_for_the_page() -> Vec<(i32, usize)> {
    let (mut made, coop) = (locked(&MADE), locked(&COOP_MAKING));
    made.extract_if(.., |(id, _)| coop.iter().all(|of| of.0 != *id)).collect()
}

/// What the title made for the multiplayer goes back to its queue; the rest stays for the NPC page ([`greet`]).
fn hand_over() {
    let theirs: Vec<_> = {
        let (mut made, mut coop) = (locked(&MADE), locked(&COOP_MAKING));
        if coop.is_empty() {
            return;
        }
        let is_theirs = |(id, _): &mut (i32, usize)| match coop.iter().position(|of| of.0 == *id) {
            Some(at) => {
                coop.remove(at);
                true
            }
            None => false,
        };
        made.extract_if(.., is_theirs).collect()
    };
    for (id, entity) in theirs {
        leonida_hle::online::creation::made(id, entity);
    }
}

/// What the title was asked for already: who it made goes back to the session, and it hears of those the title gave up.
/// Nothing is asked here.
pub(super) fn coop_receives(frame: u64) {
    if !COOP_ANY.load(Ordering::Acquire) {
        return;
    }
    hand_over();
    for id in std::mem::take(&mut *locked(&COOP_ENDED)) {
        leonida_hle::online::creation::ended(id);
    }
    let mut making = locked(&COOP_MAKING);
    making.retain(|(_, at)| frame < at + COOP_KEEP);
    if making.is_empty() {
        COOP_ANY.store(false, Ordering::Release);
    }
}

/// The multiplayer's characters (the other players', the passers-by): the title makes one per update at most, by its
/// own asynchronous creation as for the NPC page, from the queue the session fills (`leonida_hle::online::creation`).
/// The engine dresses what is made in a later update. Where the title's creation was not found, nothing is asked
/// here and the engine makes them itself, still one per update. With the trainer menu or without it (`online.rs`): it asks
/// nothing of the NPC page's own step.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn coop_step(game: &Game, frame: u64) {
    // Solo, or a session with nothing to make: no lock.
    if !COOP_ANY.load(Ordering::Acquire) && !leonida_hle::online::creation::waiting() {
        return;
    }
    coop_receives(frame);
    if !leonida_hle::online::creation::waiting()
        || game.creation().is_none()
        || !leonida_hle::online::creation::slot_free(frame)
    {
        return;
    }
    let Some(order) = leonida_hle::online::creation::next() else { return };
    // SAFETY: the native takes nothing.
    let free = unsafe { game.native(FREE_PED_SLOTS, &[]) }.map_or(u32::MAX, |out| out[0] as u32);
    if free <= SPARE_SLOTS {
        leonida_hle::online::creation::requeue(order.key);
        return;
    }
    // SAFETY: forwarded from this function's contract.
    match unsafe { game.create_ped(order.model, order.place, order.heading.to_radians()) } {
        Ok(id) => {
            leonida_hle::online::creation::claim_slot(frame);
            locked(&COOP_MAKING).push((id, frame));
            COOP_ANY.store(true, Ordering::Release);
            leonida_hle::online::creation::asked(order.key, id);
        }
        Err(QUEUE_FULL) => leonida_hle::online::creation::requeue(order.key),
        Err(why) => {
            log(&format!("update {frame}: online: {:#018x} not made: {why}", order.model));
            leonida_hle::online::creation::refuse(order.key);
        }
    }
}

/// The task of a behaviour: its native and what it takes after the ped.
fn task(behaviour: usize, me: [u64; 2]) -> (u64, Vec<u64>) {
    let for_ever = u64::from(u32::MAX);
    match behaviour {
        STAY => (TASK_STAND_STILL, vec![for_ever]),
        FOLLOW => {
            let [a, b] = vector([1.0, -1.5, 0.0]);
            (TASK_FOLLOW_TO_OFFSET_OF_ENTITY, vec![me[0], me[1], a, b, float(3.0), for_ever, float(2.0), 1, 0, 0, 0, 0])
        }
        HANDS_UP => (TASK_HANDS_UP, vec![for_ever, me[0], me[1], for_ever, 0]),
        COWER => (TASK_COWER, vec![for_ever, me[0], me[1], 0]),
        ATTACK => (TASK_COMBAT_PED, vec![me[0], me[1], 0, 0, 0, 16]),
        _ => (TASK_WANDER_STANDARD, vec![float(40_000.0), 0]),
    }
}

/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn behave(game: &Game, ped: [u64; 2], behaviour: usize) -> Result<(), String> {
    // SAFETY: forwarded from this function's contract; each native with the ped's two slots and its arguments.
    unsafe {
        if INVINCIBLE.load(Ordering::Relaxed) {
            game.native(SET_ENTITY_INVINCIBLE, &[ped[0], ped[1], 1])?;
        }
        // Those told to stay or follow do not run off at the first shot.
        if behaviour != WANDER {
            game.native(SET_BLOCKING_OF_NON_TEMPORARY_EVENTS, &[ped[0], ped[1], 1])?;
        }
        let (native, rest) = task(behaviour, game.player_ref()?);
        let args: Vec<u64> = ped.into_iter().chain(rest).collect();
        game.native(native, &args)?;
        game.native(SET_PED_KEEP_TASK, &[ped[0], ped[1], 1])?;
    }
    Ok(())
}

/// The next few of those with a new behaviour, and of those going.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn few(game: &Game, frame: u64) {
    for _ in 0..AT_ONCE {
        let Some((ped, behaviour)) = locked(&TOLD).pop_front() else { break };
        // One gone since is not told anything.
        // SAFETY: forwarded from this function's contract.
        if unsafe { !there(game, ped) } {
            continue;
        }
        // SAFETY: as above.
        if let Err(why) = unsafe { behave(game, ped, behaviour) } {
            log(&format!("update {frame}: NPCs: behaviour {behaviour} not given: {why}"));
            locked(&TOLD).clear();
        }
    }
    if locked(&GOING).is_empty() {
        return;
    }
    let mut lot: Vec<[u64; 2]> = Vec::new();
    {
        let mut going = locked(&GOING);
        while lot.len() < AT_ONCE * 2 {
            let Some(ped) = going.pop_front() else { break };
            lot.push(ped);
        }
    }
    // SAFETY: forwarded from this function's contract.
    if let Err(why) = unsafe { destroy(game, lot, frame) } {
        log(&format!("update {frame}: NPCs: not taken away: {why}"));
        locked(&GOING).clear();
    }
}

/// Whether the ped is still there.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn there(game: &Game, ped: [u64; 2]) -> bool {
    // SAFETY: forwarded from this function's contract.
    game.removal().is_none() || unsafe { entity_of(game, ped) } != 0
}

/// The entities of our peds that are still there, for the others of a session.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn mine(game: &Game) -> Vec<usize> {
    let mine = locked(&MINE).clone();
    // SAFETY: forwarded from this function's contract.
    mine.into_iter().map(|ped| unsafe { entity_of(game, ped) }).filter(|e| *e != 0).collect()
}

/// The entity a reference stands for, 0 when it is gone or cannot be looked up here.
///
/// # Safety
/// On the title's thread, from the deferred call.
pub(super) unsafe fn entity_of(game: &Game, ped: [u64; 2]) -> usize {
    let Some(at) = game.removal() else { return 0 };
    // SAFETY: the function DELETE_PED looks its entity up with, found in its code.
    let entity_of =
        unsafe { std::mem::transmute::<usize, unsafe extern "win64" fn(*const [u64; 2]) -> usize>(at.entity_of) };
    #[repr(C, align(16))]
    struct Two([u64; 2]);
    // SAFETY: as above, on the title's thread; a reference whose entity is gone gives 0.
    unsafe { entity_of(&Two(ped).0) }
}

/// Has our peds taken away.
fn remove(game: &Game, frame: u64) -> Result<(), String> {
    game.removal().ok_or("the title's removal of a ped was not found")?;
    locked(&TODO).clear();
    locked(&TOLD).clear();
    let mine = std::mem::take(&mut *locked(&MINE));
    log(&format!("update {frame}: NPCs: {} taken away", mine.len()));
    locked(&GOING).extend(mine);
    Ok(())
}

/// Those that are to go and are still being made: the reference, and the update they were first asked away in.
static MADE_LATER: Mutex<Vec<([u64; 2], u64)>> = Mutex::new(Vec::new());
/// The title takes an update or two. After so many it is not asked for that one any more: without its parts it must not go.
const MADE_WITHIN: u64 = 600;

fn waits_still(all: &mut Vec<([u64; 2], u64)>, ped: [u64; 2], frame: u64) -> bool {
    all.retain(|(_, since)| frame.saturating_sub(*since) <= MADE_WITHIN);
    if let Some(at) = all.iter().position(|(of, _)| *of == ped) {
        let waits = frame.saturating_sub(all[at].1) < MADE_WITHIN;
        if !waits {
            all.swap_remove(at);
        }
        return waits;
    }
    all.push((ped, frame));
    true
}

/// In an entity: the state it has and the one it is to have, two 16-bit numbers side by side, as the engine reads them
/// (`States` in `leonida_updates.rs`, which says how that was seen).
const STATES: usize = 0xC0;

/// Whether the title is done making an entity whose states these are: it has one, and is on its way to no other. Asked away
/// before that, a character is put in the world without its parts, and the game ends (`leonida_whole.rs` of the engine).
/// One that cannot be read is the title's to look up, as before.
fn is_made(states: Option<u32>) -> bool {
    states.is_none_or(|both| both & 0xFFFF != 0 && both & 0xFFFF == both >> 16)
}

/// Takes `mine` away; those the title is still making are asked for again at the next update.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn destroy(game: &Game, mine: Vec<[u64; 2]>, frame: u64) -> Result<(), String> {
    let at = game.removal().ok_or("the title's removal of a ped was not found")?;
    // SAFETY: the functions DELETE_PED calls, found in its code, with the arguments it gives them.
    let (entity_of, destroy) = unsafe {
        (
            std::mem::transmute::<usize, unsafe extern "win64" fn(*const [u64; 2]) -> usize>(at.entity_of),
            std::mem::transmute::<usize, unsafe extern "win64" fn(usize) -> bool>(at.destroy),
        )
    };
    let mut left = Vec::new();
    let mut later = Vec::new();
    #[repr(C, align(16))]
    struct Two([u64; 2]);
    for ped in mine {
        let slots = Two(ped);
        // SAFETY: as above, on the title's thread; an entity that is gone already gives 0.
        let entity = unsafe { entity_of(&slots.0) };
        if entity == 0 {
            continue;
        }
        // (By its states, and by the engine's own look where it knows this title: it may not be in the world yet.)
        if !is_made(mem::read_u32(entity + STATES)) || leonida_hle::online::is_being_made(entity) {
            if waits_still(&mut locked(&MADE_LATER), ped, frame) {
                later.push(ped);
            } else {
                log(&format!("update {frame}: NPCs: one is left where it is: the title was never done making it"));
            }
            continue;
        }
        // SAFETY: as above.
        if !unsafe { destroy(entity) } {
            left.push(ped);
        }
    }
    locked(&GOING).extend(later);
    if !left.is_empty() {
        log(&format!("update {frame}: NPCs: {} would not go", left.len()));
    }
    locked(&MINE).extend(left);
    Ok(())
}

/// Holds the peds around where they are, or lets go of all that were held.
///
/// # Safety
/// On the title's thread, from the deferred call.
unsafe fn freeze(game: &Game, on: bool) -> Result<(), String> {
    if !on {
        for ped in std::mem::take(&mut *locked(&FROZEN)) {
            // SAFETY: FREEZE_ENTITY_POSITION with a reference (one that is gone is nobody's) and a BOOL.
            unsafe { game.native(FREEZE_ENTITY_POSITION, &[ped[0], ped[1], 0]) }?;
        }
        return Ok(());
    }
    // SAFETY: forwarded from this function's contract.
    for ped in unsafe { game.peds_around() }? {
        if locked(&FROZEN).contains(&ped) {
            continue;
        }
        // SAFETY: as above.
        unsafe { game.native(FREEZE_ENTITY_POSITION, &[ped[0], ped[1], 1]) }?;
        locked(&FROZEN).push(ped);
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn who_is_still_being_made_is_not_taken_away() {
        // (The state to be, the state it has.)
        let made = |asked: u32, has: u32| is_made(Some(asked << 16 | has));
        assert_eq!([made(12, 0), made(0, 0), made(3, 12), made(12, 12)], [false, false, false, true]);
        assert!(is_made(None));
    }

    #[test]
    fn who_is_never_made_is_not_asked_for_without_end() {
        let mut all = Vec::new();
        let asked = (0..5_000u64).take_while(|frame| waits_still(&mut all, [7, 9], 100 + frame)).count();
        assert_eq!((asked as u64, all.len()), (MADE_WITHIN, 0));
        // Each by itself.
        assert!(waits_still(&mut all, [7, 9], 9_000) && waits_still(&mut all, [8, 9], 9_599) && waits_still(&mut all, [7, 9], 9_599));
        assert!(!waits_still(&mut all, [7, 9], 9_600) && waits_still(&mut all, [8, 9], 9_600));
    }

    /// Held by the tests that have the title make something: there is one list of it.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// The multiplayer's is made while the NPC page takes its own: it stays, and goes back to its queue at the next update.
    #[test]
    fn what_is_made_for_the_multiplayer_meanwhile_is_not_the_pages() {
        let _one = locked(&ONE_AT_A_TIME);
        locked(&COOP_MAKING).push((81, 1));
        hand_over();
        locked(&MADE).extend([(81, 0x5_0000), (82, 0x6_0000)]);
        assert_eq!(made_for_the_page(), [(82, 0x6_0000)]);
        assert_eq!(*locked(&MADE), [(81, 0x5_0000)]);
        hand_over();
        assert!(locked(&MADE).is_empty() && locked(&COOP_MAKING).iter().all(|of| of.0 != 81));
    }

    /// The title made what was asked of it as `id` for the multiplayer, and as `other` for the NPC page: whether each is
    /// where it belongs once `step` was taken.
    pub(in crate::game_actions) fn hands_over_what_was_made(id: i32, other: i32, step: impl FnOnce()) -> bool {
        let _one = locked(&ONE_AT_A_TIME);
        locked(&COOP_MAKING).push((id, 1));
        COOP_ANY.store(true, Ordering::Release);
        locked(&MADE).extend([(id, 0x5_0000), (other, 0x6_0000)]);
        step();
        let left = |of: i32| locked(&MADE).iter().any(|made| made.0 == of);
        let is = !left(id) && left(other) && locked(&COOP_MAKING).iter().all(|asked| asked.0 != id);
        locked(&MADE).retain(|made| made.0 != other && made.0 != id);
        is
    }

    #[test]
    fn every_model_of_the_menu_has_the_key_of_its_name() {
        for p in peds::all() {
            assert_eq!(crate::game_actions::model_key(p.model), p.key, "{}", p.model);
        }
    }

    #[test]
    fn a_ped_is_spawned_ahead_of_the_player_and_turned_to_them() {
        // The player looks north (+y): the NPC is 3 m north and looks south.
        let (place, heading) = spot([10.0, 20.0, 5.0], [0.0, 1.0], 0, 1);
        assert_eq!(place, [10.0, 23.0, 5.0]);
        let m = standing(place, heading);
        assert!((m.0[4]).abs() < 1.0e-6 && (m.0[5] + 1.0).abs() < 1.0e-6, "{:?}", m.0);
        assert_eq!(&m.0[12..15], &place);
        // Any way: it looks against the player's way.
        let way = [0.6f32, 0.8];
        let m = standing([0.0; 3], spot([0.0; 3], way, 0, 1).1);
        assert!((m.0[4] + way[0]).abs() < 1.0e-5 && (m.0[5] + way[1]).abs() < 1.0e-5);
        // Two stand side by side, neither on the other.
        let (a, b) = (spot([0.0; 3], way, 0, 2).0, spot([0.0; 3], way, 1, 2).0);
        let apart = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        assert!((apart - BESIDE).abs() < 1.0e-4);
    }

    #[test]
    fn a_crowd_stands_in_rows_with_nobody_on_another() {
        assert_eq!([1, 2, 5, 10, 50].map(abreast), [1, 2, 5, 5, 10]);
        let all: Vec<[f32; 3]> = (0..50).map(|i| spot([0.0; 3], [0.0, 1.0], i, 50).0).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(a[1] >= AHEAD, "ahead of the player");
            for b in &all[i + 1..] {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) > 1.2);
            }
        }
        let round: Vec<[f32; 3]> = (0..16).map(|i| beside([0.0; 3], i)).collect();
        assert!(round.iter().all(|p| (1.5..4.1).contains(&p[0].hypot(p[1]))));
        assert_eq!(COUNTS.len(), leonida_menu::tree::COUNTS.len());
        for (n, shown) in COUNTS.iter().zip(leonida_menu::tree::COUNTS) {
            assert_eq!(n.to_string(), shown);
        }
        assert!(TOO_MANY.contains(&MOST.to_string()));
    }

    #[test]
    fn each_behaviour_has_its_native_with_the_slots_it_takes() {
        let slots = |b| {
            let (native, rest) = task(b, [1, 2]);
            (native, rest.len() + 2)
        };
        assert_eq!(slots(WANDER), (TASK_WANDER_STANDARD, 4));
        assert_eq!(slots(STAY), (TASK_STAND_STILL, 3));
        assert_eq!(slots(FOLLOW), (TASK_FOLLOW_TO_OFFSET_OF_ENTITY, 14));
        assert_eq!(slots(HANDS_UP), (TASK_HANDS_UP, 7));
        assert_eq!(slots(ATTACK), (TASK_COMBAT_PED, 8));
        assert_eq!(slots(COWER), (TASK_COWER, 6));
    }

    #[test]
    fn the_search_covers_what_is_around_the_player() {
        let points = points_around([0.0; 3]);
        // Every place within 14 m is within a point's reach.
        for i in 0..28 {
            for j in 0..28 {
                let (x, y) = (i as f32 - 14.0, j as f32 - 14.0);
                if (x * x + y * y).sqrt() <= 14.0 {
                    let near = points.iter().any(|p| ((p[0] - x).powi(2) + (p[1] - y).powi(2)).sqrt() <= POINT_REACH);
                    assert!(near, "({x}, {y})");
                }
            }
        }
    }

    /// The chains read from a made-up handler whose calls are at known places.
    #[test]
    fn the_titles_functions_are_found_through_the_natives_code() {
        let mut image = vec![0xCCu8; 0x6000];
        let mut put = |at: usize, code: &[u8], field: Option<(usize, usize)>| {
            image[at..at + code.len()].copy_from_slice(code);
            if let Some((field, to)) = field {
                let rel = (to as i64 - (at + field + 4) as i64) as i32;
                image[at + field..at + field + 4].copy_from_slice(&rel.to_le_bytes());
            }
        };
        let z = [0u8; 4];
        put(0x10, &[&[0xE8][..], &z, &[0x48, 0x8B, 0x4E, 0x08, 0x48, 0x89, 0x01]].concat(), Some((1, 0x200)));
        put(0x220, &[&[0xE8][..], &z, &[0x90, 0x48, 0x81, 0xC4]].concat(), Some((1, 0x800)));
        put(0x810, &[&[0x4C, 0x8B, 0x25][..], &z, &[0x44, 0x88, 0x4C, 0x24, 0x3E]].concat(), Some((3, 0x5000)));
        put(0x850, &[&[0xE8][..], &z, &[0x84, 0xC0, 0x0F, 0x84], &z, &[0x8B, 0x4C, 0x24, 0x4C]].concat(), Some((1, 0x1800)));
        put(
            0x900,
            &[&[0xC5, 0xF8, 0x77, 0xE8][..], &z, &[0x8A, 0x4C, 0x24, 0x3E, 0xB0, 0x01, 0x66, 0xC7, 0x06, 0x01, 0x00]].concat(),
            Some((4, 0x5100)),
        );
        put(0x980, &[&[0xC5, 0xF8, 0x77, 0xE8][..], &z, &[0x89, 0x44, 0x24, 0x48, 0x83, 0xF8, 0xFF]].concat(), Some((4, 0x5200)));
        put(
            0xA00,
            &[&[0x48, 0x8D, 0x94, 0x24, 0x20, 0x02, 0, 0, 0x48, 0x89, 0xC6, 0xE8][..], &z].concat(),
            Some((12, 0x5300)),
        );
        put(0x1840, &[&[0x49, 0x8D, 0x56, 0x10, 0xE8][..], &z, &[0x48, 0x85, 0xC0]].concat(), Some((5, 0x5400)));
        put(0x2010, &[&[0x48, 0x8B, 0x06, 0x48, 0x8B, 0x08, 0xE8][..], &z].concat(), Some((7, 0x2100)));
        put(0x2110, &[&[0x48, 0x8D, 0x4C, 0x24, 0x20, 0xE8][..], &z, &[0x48, 0x85, 0xC0]].concat(), Some((6, 0x5500)));
        put(0x2140, &[&[0x48, 0x89, 0xF9, 0xE8][..], &z, &[0x84, 0xC0, 0x74]].concat(), Some((4, 0x5600)));
        let read = |at: usize, len: usize| image.get(at..at + len).map(<[u8]>::to_vec);
        assert_eq!(
            creation_from(0, read),
            Some(Creation { factory: 0x5000, model: 0x5400, init: 0x5100, create: 0x5200, free: 0x5300 })
        );
        assert_eq!(removal_from(0x2000, read), Some(Removal { entity_of: 0x5500, destroy: 0x5600 }));
        // Another code: nothing is found, nothing is called.
        assert_eq!(creation_from(0x3000, read), None);
        assert_eq!(removal_from(0x3000, read), None);
    }
}
