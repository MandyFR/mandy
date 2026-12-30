//! Two opt-in vehicle controls for mouse and keyboard, build 1.0.2.1 only
//! (RVAs from the preferred base `0x140000000`; the image's BLAKE3 hash is
//! checked, and the bytes of the one call hooked). Both are off by default:
//! the title then behaves as before.
//!
//! - Keyboard driving (`controls.ini` `keyboard_driving = 1`, or
//!   `LEONIDA_KEYBOARD_DRIVING=1`): in the driver's seat of a car, boat or bike
//!   (not an aircraft), the move up / down keys (W / S) are the right / left
//!   triggers (gas / brake), Shift / Ctrl lean (left stick up / down), and
//!   the mouse's left / right buttons are the right / left shoulders.
//!   `gameinput::mouse` applies it; [`seat`] tells it where the player sits.
//! - Pilot-seat flight keys (`flight_*` / `flight_gear` in `controls.ini`,
//!   bound by the Classic PC controls profile, unbound by default): in the
//!   pilot's seat of a plane or helicopter the keys send the game's aircraft
//!   pad inputs (WASD / numpad pitch and roll, Q / E / numpad yaw, ...);
//!   [`seat`]'s `AircraftPilot` turns them on.
//! - No vehicle camera auto-center (`controls.ini` `vehicle_auto_center = 0`,
//!   or `LEONIDA_VEHICLE_AUTO_CENTER=0`): the call to the follow camera's
//!   auto-center update is hooked; while the player is in a vehicle the
//!   camera is held where the player left it, its springs at rest.
//!
//! Ported (reduced) from Darner (`crates/darner-hle/src/mousehook.rs`,
//! GPL-3.0, TrustNo1; the same upstream as `crate::mousehook`): the seat read from the
//! title's entity / component state, and the auto-center bypass.

use std::cell::RefCell;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use leonida_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse::{self, AutoCenterMode};

/// The first 16 hex digits of build 1.0.2.1's BLAKE3 hash.
pub(crate) const BUILD_1_0_2_1: &str = "b99f876b74d4a77f";

const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;

/// The follow camera's call to its auto-center update
/// (`0x1407c5ee1: call 0x140b69900`).
const AUTO_CENTER_CALL_SITE: usize = 0x007c_5ee1;
const AUTO_CENTER_UPDATE: usize = 0x00b6_9900;
/// `camInterface` camera director globals (`0x145715680`, `0x144e747b0`, `0x1450ea1c0`):
/// - `CAM_GAMEPLAY_DIRECTOR` (`0x099f_ece8`): `camGameplayDirector` (`0x3e9ed27f`)
/// - `CAM_CINEMATIC_DIRECTOR` (`0x098c_1470`): `camCinematicDirector` (`0xd9b9a56e`)
/// - `CAM_CINEMATIC_ALT_DIRECTOR` (`0x098c_1478`): secondary cinematic director (`0xfe7349f3`)
/// - `CAM_DOMINANT_DIRECTOR` (`0x098c_14e8`): `camInterface::ms_DominantRenderedDirector`
const CAM_GAMEPLAY_DIRECTOR: usize = 0x099f_ece8;
const CAM_CINEMATIC_DIRECTOR: usize = 0x098c_1470;
const CAM_CINEMATIC_ALT_DIRECTOR: usize = 0x098c_1478;
const CAM_DOMINANT_DIRECTOR: usize = 0x098c_14e8;
/// `camBaseDirector::m_RenderState` (`0=rendering, 1=in, 2=out, 3=not rendering`; `0x1401a1f1c`, `0x1420096c3`).
const CAM_DIR_RENDER_STATE_OFF: u64 = 0x258;
const CAM_DIR_PAUSED_OFF: u64 = 0x25e;
/// In `auto` mode, hold the vehicle camera free for 1.5 s after mouse motion,
/// then let the title smoothly auto-center behind the vehicle.
const AUTO_CENTER_IDLE_DELAY_US: u64 = 1_500_000;

const ENTITY_TYPE_VEHICLE: u8 = 2;
const ENTITY_TYPE_PED: u8 = 3;
const INVALID_HANDLE_IDX: u32 = 0x0001_ffff;
/// The vehicle's model info (`[veh + 0x20]`): `(u8 [+0x99] & 7) == 5` is a
/// vehicle's; `u32 [+0x1dc]` its type (1 plane, 5 helicopter, 6 blimp).
const MODEL_TYPE_MASK: u8 = 0x07;
const MODEL_TYPE_VEHICLE: u8 = 5;
const VEH_MODEL_TYPE_OFF: u64 = 0x1dc;
const VEH_TYPE_AIRCRAFT_MASK: u32 = 0x62;
/// Boats and other craft on the water (types 9 to 11).
const VEH_TYPE_BOAT_MASK: u32 = 0x0e00;
/// The peds' component table: stride (u32), map (*u16), pools.
const PED_COMP_STRIDE: usize = 0x0abb_eecc;
const PED_COMP_MAP: usize = 0x0abb_eed8;
const PED_COMP_POOLS: usize = 0x0abb_eee8;
const PED_COMP_VEH_ALT: usize = 0x46;
const PED_COMP_VEHICLE: usize = 0x47;
const PED_COMP_WEAPON: usize = 0x4b;
const PED_WEAPON_HASH_OFF: u64 = 0x1714;
const WEAPON_UNARMED_HASH: u32 = 0xa271_9263;
const PED_IN_VEHICLE_BIT: u32 = 0x20;
/// The ped pool, and the entity pools' ped entry.
const PED_POOL: usize = 0x0abb_6918;
const ENTITY_POOL_PED: usize = 0x0abb_e7d8;
/// The per-entity-type component registry; `+0x77` the seat component's slot.
const GLOBAL_COMP_REGISTRY: usize = 0x0abb_f3b0;
const GLOBAL_COMP_REG_STRIDE: usize = 0x238;
const VEH_SEAT_COMP_SLOT_OFF: usize = 0x77;

/// The image, once it is known to be build 1.0.2.1 and a feature is on (0: off).
static BASE: AtomicUsize = AtomicUsize::new(0);
static AC_AFTER: AtomicUsize = AtomicUsize::new(0);
static AC_HOOKED: AtomicBool = AtomicBool::new(false);
static KEYBOARD_DRIVING: AtomicBool = AtomicBool::new(false);
static AUTO_CENTER_MODE: AtomicU8 = AtomicU8::new(AutoCenterMode::Auto as u8);
static LAST_MOUSE_MOVE_US: AtomicU64 = AtomicU64::new(0);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn now_us() -> u64 {
    START.elapsed().as_micros() as u64 + 1
}

/// Records live mouse motion for `vehicle_auto_center = auto` (1.5 s hold).
pub fn note_mouse_motion() {
    if AC_HOOKED.load(Ordering::Relaxed)
        && AUTO_CENTER_MODE.load(Ordering::Relaxed) == AutoCenterMode::Auto as u8
    {
        LAST_MOUSE_MOVE_US.store(now_us(), Ordering::Relaxed);
    }
}

/// Whether the vehicle camera auto-center call hook is installed (`F8` cycling available).
pub fn auto_center_hook_active() -> bool {
    AC_HOOKED.load(Ordering::Relaxed)
}

fn should_bypass_auto_center_at(mode: AutoCenterMode, last_move_us: u64, now: u64) -> bool {
    match mode {
        AutoCenterMode::Off => true,
        AutoCenterMode::On => false,
        AutoCenterMode::Auto => {
            last_move_us != 0 && now.saturating_sub(last_move_us) < AUTO_CENTER_IDLE_DELAY_US
        }
    }
}

fn should_bypass_auto_center() -> bool {
    let mode = AutoCenterMode::from_u8(AUTO_CENTER_MODE.load(Ordering::Relaxed));
    should_bypass_auto_center_at(mode, LAST_MOUSE_MOVE_US.load(Ordering::Relaxed), now_us())
}

/// Updates the live vehicle camera auto-center mode (used by `F10 -> Controls`).
pub fn set_auto_center_mode(mode: AutoCenterMode) {
    AUTO_CENTER_MODE.store(mode as u8, Ordering::Release);
}

/// Cycles vehicle camera auto-center mode live (`F8`: `auto -> off -> on -> auto`).
pub fn cycle_auto_center() -> AutoCenterMode {
    let mut cur = AUTO_CENTER_MODE.load(Ordering::Acquire);
    let next = loop {
        let next_mode = match AutoCenterMode::from_u8(cur) {
            AutoCenterMode::Auto => AutoCenterMode::Off,
            AutoCenterMode::Off => AutoCenterMode::On,
            AutoCenterMode::On => AutoCenterMode::Auto,
        };
        match AUTO_CENTER_MODE.compare_exchange_weak(
            cur,
            next_mode as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break next_mode,
            Err(observed) => cur = observed,
        }
    };
    tracing::info!(
        mode = next.as_str(),
        "vehicle controls: camera auto-center cycled (F8)"
    );
    next
}

thread_local! {
    /// Auto-center updates under way on this thread, bypassed:
    /// `(real_ret, auto_center, heading, pitch)`.
    static AC_CALLS: RefCell<Vec<(u64, u64, f32, f32)>> = const { RefCell::new(Vec::new()) };
}

/// Where the local player sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Seat {
    #[default]
    None,
    Driver,
    AircraftPilot,
    Passenger,
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

fn ptr_ok_u16(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 1) == 0
}

/// Keyboard driving is on (and the build known): as F1 has it now, where it can be changed in play.
pub fn keyboard_driving() -> bool {
    #[cfg(test)]
    if crate::pretend::now().is_some() {
        return mouse::keyboard_driving_wanted();
    }
    if keyboard_driving_follows() { mouse::keyboard_driving_wanted() } else { KEYBOARD_DRIVING.load(Ordering::Relaxed) }
}

/// Whether a change of it is taken in play: only this module's own reads of the title go by it, and the build is known.
pub fn keyboard_driving_follows() -> bool {
    leonida_core::live::on() && BASE.load(Ordering::Relaxed) != 0
}

/// Turns on what `controls.ini` / the environment ask for, if the image is
/// build 1.0.2.1 (`blake3_hex`).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(blake3_hex: &str, base: usize) {
    let driving = mouse::keyboard_driving_wanted();
    let ac_mode = mouse::vehicle_auto_center_mode();
    let hook_auto_center = ac_mode != AutoCenterMode::On || crate::mousehook::active();
    let weapon_read = mouse::weapon_read_wanted();
    let flight_keys = mouse::flight_keys_wanted();
    // (Keyboard driving off may be turned on in F1: the image is known for it then, and nothing else is done.)
    let follows = leonida_core::live::on() && mouse::mnk_may_play();
    if !driving && !hook_auto_center && !weapon_read && !flight_keys && !follows {
        return;
    }
    if !blake3_hex.to_ascii_lowercase().starts_with(BUILD_1_0_2_1) {
        tracing::warn!(
            "vehicle controls: not for this build, keyboard driving and the auto-center switch stay off"
        );
        return;
    }
    BASE.store(base, Ordering::Release);
    AUTO_CENTER_MODE.store(ac_mode as u8, Ordering::Release);
    if driving {
        KEYBOARD_DRIVING.store(true, Ordering::Relaxed);
        tracing::info!(
            "vehicle controls: keyboard driving on (W / S are gas / brake at the wheel)"
        );
    }
    if hook_auto_center {
        // SAFETY: the caller's promise.
        unsafe { install_auto_center(base, ac_mode) };
    }
}

/// # Safety
/// As [`install`].
unsafe fn install_auto_center(base: usize, mode: AutoCenterMode) {
    let stub = match callhook::after_stub(ac_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "vehicle controls: auto-center not hooked (after_stub failed)");
            return;
        }
    };
    AC_AFTER.store(stub, Ordering::Relaxed);
    // SAFETY: the caller's promise; `redirect_call` checks the 5 bytes are
    // that call before it writes anything.
    match unsafe {
        callhook::redirect_call(
            base + AUTO_CENTER_CALL_SITE,
            base + AUTO_CENTER_UPDATE,
            ac_entered,
        )
    } {
        Ok(()) => {
            AC_HOOKED.store(true, Ordering::Release);
            tracing::info!(
                mode = mode.as_str(),
                "vehicle controls: camera auto-center hook installed (F8 cycles auto/off/on)"
            );
        }
        Err(e) => {
            tracing::warn!(error = %e, "vehicle controls: auto-center call not hooked, the title's auto-center stays")
        }
    }
}

/// Before the auto-center update `(rcx = auto_center, dl = flag)`: when it is
/// to be bypassed, the heading / pitch it follows now are kept and its
/// return taken, so [`ac_returned`] can put them back.
unsafe extern "C" fn ac_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let Ok(Some((h, p))) = std::panic::catch_unwind(|| auto_center_state(regs.rcx, regs.rdx))
    else {
        return;
    };
    AC_CALLS.with(|c| c.borrow_mut().push((regs.ret, regs.rcx, h, p)));
    regs.ret = AC_AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn ac_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, ac, h, p)) = AC_CALLS.with(|c| c.borrow_mut().pop()) else {
        crate::hook_return_lost("the vehicle camera auto-center hook (vehicle)");
    };
    // SAFETY: the after stub's return-address slot on the stack.
    unsafe { *slot = ret };
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: `ac` was checked in `auto_center_state` for this call.
        unsafe { hold(ac, h, p) };
    });
}

/// The heading / pitch the auto-center at `ac` follows, when its update is
/// to be bypassed (flag 0, the player in a vehicle).
fn auto_center_state(ac: u64, flag: u64) -> Option<(f32, f32)> {
    if !should_bypass_auto_center() || (flag & 0xff) != 0 || !ptr_ok(ac) || seat() == Seat::None {
        return None;
    }
    // SAFETY: `ac + 0xd8` / `ac + 0xe0` hold pointers to the current heading
    // and pitch (the auto-center's layout in 1.0.2.1), each checked.
    let (h, p) = unsafe {
        let h_ptr = ((ac + 0xd8) as *const u64).read_unaligned();
        let p_ptr = ((ac + 0xe0) as *const u64).read_unaligned();
        if !ptr_ok(h_ptr) || !ptr_ok(p_ptr) {
            return None;
        }
        (
            (h_ptr as *const f32).read_unaligned(),
            (p_ptr as *const f32).read_unaligned(),
        )
    };
    (h.is_finite() && p.is_finite()).then_some((h, p))
}

/// A damped spring (0x1c bytes) at rest at `val`.
///
/// # Safety
/// `spring` is one.
unsafe fn reset_spring(spring: *mut u8, val: f32) {
    // SAFETY: the caller's.
    unsafe {
        spring.cast::<f32>().write_unaligned(val);
        spring.add(0x04).cast::<f32>().write_unaligned(0.0);
        spring.add(0x10).cast::<f32>().write_unaligned(val);
        spring.add(0x18).cast::<f32>().write_unaligned(1.0);
    }
}

/// The auto-center's outputs held at `(h, p)`, its springs at rest.
///
/// # Safety
/// `ac` is the live auto-center whose update just returned.
unsafe fn hold(ac: u64, h: f32, p: f32) {
    let out = [h, p, 0.0f32, 0.0f32];
    // SAFETY: the caller's; the output pointer is checked before use.
    unsafe {
        let out_ptr = ((ac + 0xe8) as *const u64).read_unaligned();
        if ptr_ok(out_ptr) {
            (out_ptr as *mut [f32; 4]).write_unaligned(out);
        }
        let a = ac as *mut u8;
        a.add(0xf0).cast::<[f32; 4]>().write_unaligned(out);
        reset_spring(a.add(0x48), 0.0);
        reset_spring(a.add(0x64), 0.0);
        reset_spring(a.add(0x80), h);
        reset_spring(a.add(0x9c), p);
        a.add(0x178).cast::<f32>().write_unaligned(0.0);
    }
}

/// The title is in play: no front end, pause, pause menu or map (one that stops nothing too), and a local player.
fn in_play(base: usize) -> bool {
    if crate::mousehook::is_title_menu_open() {
        return false;
    }
    // SAFETY: `.data` globals of the 1.0.2.1 image.
    unsafe {
        *((base + UI_FRONTEND_ACTIVE) as *const u8) == 0
            && *((base + USER_PAUSE) as *const u8) == 0
            && *((base + MENU_PAUSE) as *const u8) == 0
            && *((base + SYS_PAUSE) as *const u8) == 0
            && ((base + LOCAL_PLAYER) as *const u64).read_unaligned() != 0
    }
}

/// Who the player is, where the title says so: its model's name (`+0x174`)
/// and its person's (`+0x110`) must agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Character {
    Jason,
    Lucia,
}

/// Model info of the player's ped (`[ped + 0x20]`): joaat of the model's name,
/// and of the person it is.
const PED_MODEL_NAME_OFF: u64 = 0x174;
const PED_PERSON_OFF: u64 = 0x110;
const CHARACTERS: [(Character, u32, u32); 2] = [
    (Character::Jason, 0x072b_3ff4, 0x257e_5bac), // "player_jason", "jason"
    (Character::Lucia, 0xd058_819f, 0x2fe5_af54), // "player_lucia", "lucia"
];

/// The player's character; `None` with no player, another model, or anything
/// that makes no sense.
///
/// # Safety
/// `base` is 0 or the title's image of build 1.0.2.1.
pub(crate) unsafe fn character(base: usize) -> Option<Character> {
    if base == 0 {
        return None;
    }
    // SAFETY: `.data` global of build 1.0.2.1; the ped and its model info are
    // pointer-checked and the ped's type is checked first.
    unsafe {
        let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        if !ptr_ok(player) || ((player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        let model = ((player + 0x20) as *const u64).read_unaligned();
        if !ptr_ok(model) {
            return None;
        }
        let name = ((model + PED_MODEL_NAME_OFF) as *const u32).read_unaligned();
        let person = ((model + PED_PERSON_OFF) as *const u32).read_unaligned();
        CHARACTERS.iter().find(|c| (c.1, c.2) == (name, person)).map(|c| c.0)
    }
}

/// The player's ped component that holds the wanted level, at `+0x5f2c`. The
/// title keeps a copy of it at `0x147446558`, taken by `0x14088b687`. Both
/// followed the stars from 0 to 5 in play tests; 6 was never seen.
const WANTED_COMP: usize = 0x4a;
const WANTED_LEVEL_OFF: u64 = 0x5f2c;
const WANTED_COPY: usize = 0x0744_6558;
/// The most stars the title shows.
pub(crate) const WANTED_MAX: u32 = 6;

/// The wanted level and the title's copy of it; `None` where they cannot be read.
///
/// # Safety
/// `base` is 0 or the title's image of build 1.0.2.1.
unsafe fn wanted_fields(base: usize) -> Option<(u32, u32)> {
    if base == 0 {
        return None;
    }
    // SAFETY: `.data` globals of build 1.0.2.1, pointer- and size-checked.
    unsafe {
        let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        if !ptr_ok(player) || ((player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        let handle = ((player + 0x9c) as *const u32).read_unaligned();
        if (handle & 0x003e_0000) != 0x0006_0000 {
            return None;
        }
        let stride = ((base + PED_COMP_STRIDE) as *const u32).read_unaligned() as usize;
        let map = ((base + PED_COMP_MAP) as *const u64).read_unaligned();
        let pools = ((base + PED_COMP_POOLS) as *const u64).read_unaligned();
        let (comp, size) = ecs_slot_ptr_with_size((handle & INVALID_HANDLE_IDX) as usize, stride, map, pools, WANTED_COMP)?;
        if size < WANTED_LEVEL_OFF + 4 {
            return None;
        }
        let level = ((comp + WANTED_LEVEL_OFF) as *const u32).read_unaligned();
        Some((level, ((base + WANTED_COPY) as *const u32).read_unaligned()))
    }
}

/// The stars, only when the level and the title's copy agree and lie in 0 to
/// 6; `None` for anything else.
pub(crate) fn wanted_stars_of(fields: Option<(u32, u32)>) -> Option<u8> {
    let (level, copy) = fields?;
    (level == copy && level <= WANTED_MAX).then_some(level as u8)
}

/// The player's wanted stars, as [`wanted_stars_of`] takes them.
///
/// # Safety
/// `base` is 0 or the title's image of build 1.0.2.1.
pub(crate) unsafe fn wanted_stars(base: usize) -> Option<u8> {
    // SAFETY: the caller's promise.
    wanted_stars_of(unsafe { wanted_fields(base) })
}

/// Where the local player sits: none on foot, out of play, or when neither
/// feature is on.
pub fn seat() -> Seat {
    #[cfg(test)]
    if let Some(place) = crate::pretend::now() {
        return place.seat;
    }
    static LAST: AtomicU8 = AtomicU8::new(0);
    // SAFETY: `BASE` is set only for the image of build 1.0.2.1.
    let seat = unsafe { seat_in(BASE.load(Ordering::Acquire)) }.unwrap_or(Seat::None);
    let code = seat as u8;
    if LAST.swap(code, Ordering::Relaxed) != code {
        tracing::debug!(?seat, "vehicle controls: seat changed");
    }
    seat
}

/// Which pair of trigger settings counts now ([`trigger_place`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TriggerPlace {
    /// On foot or a passenger: Aim and Shoot Trigger.
    OnFoot,
    /// The driver's seat of any vehicle: Brake and Gas Trigger.
    Driving,
    /// Out of play, or the seat cannot be read surely: Trigger Strength.
    Unsure,
}

/// Where the player is for the triggers: the driver's seat of a car, bike,
/// boat or aircraft is driving; a passenger's seat is on foot, as the title's
/// own L2 and R2 are there.
///
/// # Safety
/// `base` is 0 or the title's image of build 1.0.2.1.
pub(crate) unsafe fn trigger_place(base: usize) -> TriggerPlace {
    if base == 0 || !in_play(base) {
        return TriggerPlace::Unsure;
    }
    // SAFETY: the caller's.
    match unsafe { seat_in(base) } {
        Some(Seat::Driver | Seat::AircraftPilot) => TriggerPlace::Driving,
        Some(Seat::Passenger) => TriggerPlace::OnFoot,
        // No vehicle found: on foot only if the vehicle data says so too.
        // SAFETY: the caller's.
        Some(Seat::None) => match unsafe { in_vehicle(base) } {
            Ok(false) => TriggerPlace::OnFoot,
            Ok(true) => TriggerPlace::Unsure,
            Err(Unknown { check, values }) => {
                /// The checks that were logged, by [`Check`].
                static LOGGED: AtomicU8 = AtomicU8::new(0);
                let bit = 1 << check as u8;
                if LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
                    tracing::warn!(
                        "adaptive triggers: not sure whether the player is on foot, so Trigger strength counts meanwhile: {} ({})",
                        check.text(),
                        values.map(|(name, value)| format!("{name}={value:#x}")).join(" "),
                    );
                }
                TriggerPlace::Unsure
            }
        },
        None => TriggerPlace::Unsure,
    }
}

/// What [`in_vehicle`] could not make sense of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Check {
    Player,
    Handle,
    Tables,
    Component,
    AltComponent,
    Vehicle,
    AltVehicle,
}

impl Check {
    fn text(self) -> &'static str {
        match self {
            Self::Player => "the player is not a ped",
            Self::Handle => "the player's handle is not a ped's",
            Self::Tables => "the component tables cannot be read",
            Self::Component => "the vehicle component cannot be read",
            Self::AltComponent => "the second vehicle component cannot be read",
            Self::Vehicle => "the vehicle component's vehicle is not one",
            Self::AltVehicle => "the second vehicle component's vehicle is not one",
        }
    }
}

/// The check that failed and the values it read, for the log.
#[derive(Debug)]
struct Unknown {
    check: Check,
    values: [(&'static str, u64); 3],
}

/// Whether the local player is in a vehicle, from the same data as
/// [`vehicle_ped_is_in`]; an error where that cannot be read or makes no sense.
/// A component that says "in a vehicle" with an empty pointer is in none, as
/// there.
///
/// # Safety
/// `base` is the title's image of build 1.0.2.1.
unsafe fn in_vehicle(base: usize) -> Result<bool, Unknown> {
    let unknown = |check, values| Err(Unknown { check, values });
    // SAFETY: `.data` globals of build 1.0.2.1, pointer-checked at every step.
    unsafe {
        let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        let kind = |entity: u64| if ptr_ok(entity) { ((entity + 0x30) as *const u8).read() } else { 0 };
        if kind(player) != ENTITY_TYPE_PED {
            return unknown(Check::Player, [("player", player), ("type", kind(player).into()), ("expected", ENTITY_TYPE_PED.into())]);
        }
        let handle = ((player + 0x9c) as *const u32).read_unaligned();
        let ent_idx = (handle & INVALID_HANDLE_IDX) as usize;
        if (handle & 0x003e_0000) != 0x0006_0000 || ent_idx >= 0x1_0000 {
            return unknown(Check::Handle, [("handle", handle.into()), ("type", u64::from(handle >> 17 & 0x1f)), ("index", ent_idx as u64)]);
        }
        let stride = ((base + PED_COMP_STRIDE) as *const u32).read_unaligned() as usize;
        let map = ((base + PED_COMP_MAP) as *const u64).read_unaligned();
        let pools = ((base + PED_COMP_POOLS) as *const u64).read_unaligned();
        if !(PED_COMP_VEHICLE + 1..=0x400).contains(&stride) || !ptr_ok_u16(map) || !ptr_ok(pools) {
            return unknown(Check::Tables, [("stride", stride as u64), ("map", map), ("pools", pools)]);
        }
        // Each: the component, where it says so, the vehicle, and its checks. A
        // vehicle in either counts, whatever the other says.
        let mut answer = Ok(false);
        for (comp_id, flag, bit, vehicle, readable, sensible) in [
            (PED_COMP_VEHICLE, 0x10, PED_IN_VEHICLE_BIT as u8, 0x898, Check::Component, Check::Vehicle),
            (PED_COMP_VEH_ALT, 0xdb2, 1, 0xda0, Check::AltComponent, Check::AltVehicle),
        ] {
            let slot = (map as *const u16).add(ent_idx * stride + comp_id).read_unaligned();
            if slot == 0xffff {
                continue; // a ped without the component
            }
            let Some(comp) = ped_comp(base, handle, comp_id) else {
                let pool = (pools + (comp_id * 16) as u64) as *const u64;
                let (start, size) = (pool.read_unaligned(), pool.add(1).read_unaligned());
                answer = answer.and(unknown(readable, [("slot", slot.into()), ("pool", start), ("size", size)]));
                continue;
            };
            let flags = ((comp + flag) as *const u8).read();
            let veh = ((comp + vehicle) as *const u64).read_unaligned();
            if flags & bit == 0 || veh == 0 {
                continue;
            }
            if kind(veh) == ENTITY_TYPE_VEHICLE {
                return Ok(true);
            }
            answer = answer.and(unknown(sensible, [("flags", flags.into()), ("vehicle", veh), ("type", kind(veh).into())]));
        }
        answer
    }
}

/// The seat; `None` out of play.
///
/// # Safety
/// `base` is 0 or the title's image of build 1.0.2.1.
unsafe fn seat_in(base: usize) -> Option<Seat> {
    if base == 0 || !in_play(base) {
        return None;
    }
    // SAFETY: the 1.0.2.1 image's local player, then its entity state, each
    // pointer checked before it is read through.
    unsafe {
        let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        if !ptr_ok(player) {
            return None;
        }
        let handle = ((player + 0x9c) as *const u32).read_unaligned();
        Some(match vehicle_ped_is_in(base, player, handle) {
            None => Seat::None,
            Some(veh) if is_driver_of(base, veh, player) => {
                if is_aircraft(veh) { Seat::AircraftPilot } else { Seat::Driver }
            }
            Some(_) => Seat::Passenger,
        })
    }
}

/// [`trigger_place`] of the player's, read at most every 50 ms (a change of
/// seat shows within that); a line in the log when it changes.
pub(crate) fn player_trigger_place() -> TriggerPlace {
    static LAST: std::sync::Mutex<Option<(Instant, TriggerPlace)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    match *last {
        Some((at, place)) if now.duration_since(at) < std::time::Duration::from_millis(50) => place,
        before => {
            // SAFETY: the image is known only when it is build 1.0.2.1's.
            let place = unsafe { trigger_place(crate::mousehook::known_image()) };
            if before.is_none_or(|(_, was)| was != place) {
                tracing::info!(?place, "triggers: own strengths of this place");
            }
            *last = Some((now, place));
            place
        }
    }
}

/// The player's [`character`].
pub(crate) fn player_character() -> Option<Character> {
    // SAFETY: as in [`player_trigger_place`].
    unsafe { character(crate::mousehook::known_image()) }
}

/// The player's [`wanted_stars`].
pub(crate) fn player_wanted_stars() -> Option<u8> {
    // SAFETY: as in [`player_trigger_place`].
    unsafe { wanted_stars(crate::mousehook::known_image()) }
}

/// Which of the pad's sets of buttons counts where the player is.
pub(crate) fn pad_set() -> crate::modules::gameinput::remap::Set {
    use crate::modules::gameinput::remap::Set;
    let base = crate::mousehook::known_image();
    // SAFETY: as in [`player_trigger_place`]; the player and the vehicle are
    // pointer-checked by the seat's own reading.
    match unsafe { seat_in(base) } {
        Some(Seat::AircraftPilot) => Set::Fly,
        Some(Seat::Driver) => {
            // SAFETY: as above.
            let boat = unsafe {
                let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
                let handle = ((player + 0x9c) as *const u32).read_unaligned();
                vehicle_ped_is_in(base, player, handle).is_some_and(|veh| vehicle_type_in(veh, VEH_TYPE_BOAT_MASK))
            };
            if boat { Set::Boat } else { Set::Drive }
        }
        Some(Seat::None | Seat::Passenger) | None => Set::Foot,
    }
}

/// Whether the player plays: nothing of the title's over the world, and a
/// player in it. False on a build it is not known for.
pub(crate) fn player_plays() -> bool {
    let base = crate::mousehook::known_image();
    base != 0 && in_play(base) && !crate::mousehook::is_menu_shown()
}

unsafe fn director_rendering(dir: u64, dominant: u64) -> bool {
    if !ptr_ok(dir) {
        return false;
    }
    if dir == dominant {
        return true;
    }
    // SAFETY: `dir` is a pointer-checked `camBaseDirector*` from `.data`; `+0x258` is
    // `m_RenderState` (`< 3` = rendering / blending) and `+0x25e` is `m_Paused` (`0x1420096c3`).
    unsafe {
        let render_state = ((dir + CAM_DIR_RENDER_STATE_OFF) as *const u32).read_unaligned();
        let paused = ((dir + CAM_DIR_PAUSED_OFF) as *const u8).read();
        paused == 0 && render_state < 3
    }
}

unsafe fn cinematic_camera_active_in(base: usize) -> (bool, &'static str) {
    // SAFETY: caller guarantees `base` points to the validated v1.0.2.1 image
    // (or a test arena covering all director pointer slots).
    unsafe {
        let dominant = ((base + CAM_DOMINANT_DIRECTOR) as *const u64).read_unaligned();
        let gameplay = ((base + CAM_GAMEPLAY_DIRECTOR) as *const u64).read_unaligned();
        let cin_a = ((base + CAM_CINEMATIC_DIRECTOR) as *const u64).read_unaligned();
        let cin_b = ((base + CAM_CINEMATIC_ALT_DIRECTOR) as *const u64).read_unaligned();
        if director_rendering(cin_a, dominant) {
            (true, "cinematic_1470")
        } else if director_rendering(cin_b, dominant) {
            (true, "cinematic_1478")
        } else if ptr_ok(dominant) && ptr_ok(gameplay) && dominant != gameplay {
            (true, "non_gameplay")
        } else {
            (false, "gameplay")
        }
    }
}

/// Returns `true` when the title's Cinematic Camera (or another non-gameplay camera
/// director) is rendering (`0x144e747b0`, `0x1420096c3`, `0x14123ede3`).
pub fn is_cinematic_camera_active() -> bool {
    #[cfg(test)]
    if let Some(place) = crate::pretend::now() {
        return place.cinematic;
    }
    static LAST: AtomicBool = AtomicBool::new(false);
    let base = BASE.load(Ordering::Acquire);
    let (active, director) = if base == 0 || !in_play(base) {
        (false, "inactive")
    } else {
        // SAFETY: `BASE` is set only for build 1.0.2.1; all director globals lie in `.data`.
        unsafe { cinematic_camera_active_in(base) }
    };
    if LAST.swap(active, Ordering::Relaxed) != active {
        tracing::debug!(cinematic = active, director, "vehicle controls: cinematic camera changed");
    }
    active
}

/// # Safety
/// `map` and `pools` may be any values.
unsafe fn ecs_slot_ptr_with_size(
    ent_idx: usize,
    stride: usize,
    map: u64,
    pools: u64,
    comp_id: usize,
) -> Option<(u64, u64)> {
    if ent_idx == INVALID_HANDLE_IDX as usize
        || !(1..=512).contains(&stride)
        || comp_id >= stride
        || !ptr_ok_u16(map)
        || !ptr_ok(pools)
    {
        return None;
    }
    // SAFETY: pointer-shaped tables, the component below the stride.
    unsafe {
        let slot = (map as *const u16)
            .add(ent_idx * stride + comp_id)
            .read_unaligned();
        if slot == 0xffff {
            return None;
        }
        let pool_base = ((pools + (comp_id * 16) as u64) as *const u64).read_unaligned();
        let elem_size = ((pools + (comp_id * 16 + 8) as u64) as *const u64).read_unaligned();
        if !ptr_ok(pool_base) || !(1..=0x4_0000).contains(&elem_size) {
            return None;
        }
        let comp = pool_base.checked_add(u64::from(slot).checked_mul(elem_size)?)?;
        ptr_ok(comp).then_some((comp, elem_size))
    }
}

/// # Safety
/// `map` and `pools` may be any values.
unsafe fn ecs_slot_ptr(
    ent_idx: usize,
    stride: usize,
    map: u64,
    pools: u64,
    comp_id: usize,
) -> Option<u64> {
    // SAFETY: forwarded to `ecs_slot_ptr_with_size`.
    unsafe { ecs_slot_ptr_with_size(ent_idx, stride, map, pools, comp_id).map(|(ptr, _)| ptr) }
}

/// # Safety
/// `base` is the 1.0.2.1 image.
unsafe fn ped_comp_with_size(base: usize, ped_handle: u32, comp_id: usize) -> Option<(u64, u64)> {
    if (ped_handle & 0x003e_0000) != 0x0006_0000 {
        return None;
    }
    // SAFETY: `.data` globals of the image.
    unsafe {
        let stride = ((base + PED_COMP_STRIDE) as *const u32).read_unaligned() as usize;
        let map = ((base + PED_COMP_MAP) as *const u64).read_unaligned();
        let pools = ((base + PED_COMP_POOLS) as *const u64).read_unaligned();
        ecs_slot_ptr_with_size(
            (ped_handle & INVALID_HANDLE_IDX) as usize,
            stride,
            map,
            pools,
            comp_id,
        )
    }
}

/// # Safety
/// `base` is the 1.0.2.1 image.
unsafe fn ped_comp(base: usize, ped_handle: u32, comp_id: usize) -> Option<u64> {
    // SAFETY: forwarded to `ped_comp_with_size`.
    unsafe { ped_comp_with_size(base, ped_handle, comp_id).map(|(ptr, _)| ptr) }
}

/// # Safety
/// `base` is the 1.0.2.1 image.
unsafe fn ped_from_pool_ref(base: usize, ped_ref: u32) -> Option<u64> {
    let idx = ped_ref & INVALID_HANDLE_IDX;
    if idx == INVALID_HANDLE_IDX {
        return None;
    }
    // SAFETY: the ped pool (a `.data` global), its fields pointer-checked.
    unsafe {
        let mut pool = ((base + PED_POOL) as *const u64).read_unaligned();
        if !ptr_ok(pool) {
            pool = ((base + ENTITY_POOL_PED) as *const u64).read_unaligned();
        }
        if !ptr_ok(pool) {
            return None;
        }
        let storage = (pool as *const u64).read_unaligned();
        let elem_size = u64::from(((pool + 0x08) as *const u32).read_unaligned());
        let flags_ptr = ((pool + 0x28) as *const u64).read_unaligned();
        let occ_mask = ((pool + 0x30) as *const u32).read_unaligned();
        if !ptr_ok(storage)
            || !ptr_ok(flags_ptr)
            || occ_mask == 0
            || !(1..=0x4_0000).contains(&elem_size)
        {
            return None;
        }
        let flag = ((flags_ptr + u64::from(idx) * 4) as *const u32).read_unaligned();
        if (flag & occ_mask) != occ_mask || (flag & 0x07fe_0000) != (ped_ref & 0xfffe_0000) {
            return None;
        }
        let ped = storage.checked_add(u64::from(idx).checked_mul(elem_size)?)?;
        (ptr_ok(ped) && ((ped + 0x30) as *const u8).read() == ENTITY_TYPE_PED).then_some(ped)
    }
}

/// # Safety
/// `base` is the 1.0.2.1 image; `player` a checked pointer.
unsafe fn vehicle_ped_is_in(base: usize, player: u64, ped_handle: u32) -> Option<u64> {
    // SAFETY: the player checked a ped, then its vehicle components.
    unsafe {
        if ((player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        if let Some(comp) = ped_comp(base, ped_handle, PED_COMP_VEHICLE) {
            let flags = ((comp + 0x10) as *const u32).read_unaligned();
            let veh = ((comp + 0x898) as *const u64).read_unaligned();
            if flags & PED_IN_VEHICLE_BIT != 0
                && ptr_ok(veh)
                && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE
            {
                return Some(veh);
            }
        }
        if let Some(comp) = ped_comp(base, ped_handle, PED_COMP_VEH_ALT)
            && ((comp + 0xdb2) as *const u8).read() & 1 != 0
        {
            let veh = ((comp + 0xda0) as *const u64).read_unaligned();
            if ptr_ok(veh) && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE {
                return Some(veh);
            }
        }
        None
    }
}

/// # Safety
/// `base` is the 1.0.2.1 image.
unsafe fn veh_seat_comp(base: usize, veh_handle: u32) -> Option<u64> {
    if (veh_handle & 0x003e_0000) != 0x0004_0000 {
        return None;
    }
    let ent_idx = (veh_handle & INVALID_HANDLE_IDX) as usize;
    let type_idx = ((veh_handle >> 17) & 0x1f) as usize;
    // SAFETY: the registry, in the image's `.data` (32 entries).
    unsafe {
        let reg = base + GLOBAL_COMP_REGISTRY + type_idx * GLOBAL_COMP_REG_STRIDE;
        let stride = ((reg + 0x14) as *const u32).read_unaligned() as usize;
        let comp_slot = ((reg + VEH_SEAT_COMP_SLOT_OFF) as *const u8).read() as usize;
        if comp_slot == 0xff {
            return None;
        }
        let map = ((reg + 0x20) as *const u64).read_unaligned();
        let pools = ((reg + 0x30) as *const u64).read_unaligned();
        ecs_slot_ptr(ent_idx, stride, map, pools, comp_slot)
    }
}

/// # Safety
/// `base` is the 1.0.2.1 image; `veh` a checked vehicle.
unsafe fn is_driver_of(base: usize, veh: u64, player: u64) -> bool {
    // SAFETY: the vehicle's seat manager (`seat_comp + 0x40`) and its driver's ped.
    unsafe {
        let veh_handle = ((veh + 0x9c) as *const u32).read_unaligned();
        let Some(seat_comp) = veh_seat_comp(base, veh_handle) else {
            return false;
        };
        let seat_mgr = seat_comp + 0x40;
        let driver_seat = (seat_mgr as *const u8).read() as usize;
        if driver_seat > 0x0f {
            return false;
        }
        let ped_ref = ((seat_mgr + 0x44 + (driver_seat * 4) as u64) as *const u32).read_unaligned();
        ped_from_pool_ref(base, ped_ref) == Some(player)
    }
}

/// # Safety
/// `veh` may be any value.
unsafe fn is_aircraft(veh: u64) -> bool {
    // SAFETY: the caller's.
    unsafe { vehicle_type_in(veh, VEH_TYPE_AIRCRAFT_MASK) }
}

/// Whether the vehicle's model is of one of the types whose bits `mask` has.
///
/// # Safety
/// As [`is_aircraft`].
unsafe fn vehicle_type_in(veh: u64, mask: u32) -> bool {
    let veh = veh & !0x0f;
    if !ptr_ok(veh) {
        return false;
    }
    // SAFETY: the vehicle's model info, pointer-checked.
    unsafe {
        let model_info = ((veh + 0x20) as *const u64).read_unaligned();
        if !ptr_ok(model_info)
            || ((model_info + 0x99) as *const u8).read() & MODEL_TYPE_MASK != MODEL_TYPE_VEHICLE
        {
            return false;
        }
        let veh_type = ((model_info + VEH_MODEL_TYPE_OFF) as *const u32).read_unaligned();
        veh_type <= 31 && (mask >> veh_type) & 1 != 0
    }
}

/// # Safety
/// `base` must point to a validated build 1.0.2.1 image (or synthetic test arena
/// covering `.data` slots `LOCAL_PLAYER` and `PED_COMP_*`).
unsafe fn equipped_weapon_hash_in(base: usize) -> Option<u32> {
    // SAFETY: caller guarantees `base` has valid `.data` slots; all dereferenced
    // pointers pass `ptr_ok`, entity type, and `elem_size` bounds checks.
    unsafe {
        let player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        if !ptr_ok(player) || ((player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        let ped_handle = ((player + 0x9c) as *const u32).read_unaligned();
        let (comp, elem_size) = ped_comp_with_size(base, ped_handle, PED_COMP_WEAPON)?;
        if elem_size < PED_WEAPON_HASH_OFF + 4 {
            return None;
        }
        Some(((comp + PED_WEAPON_HASH_OFF) as *const u32).read_unaligned())
    }
}

/// Returns the local player's currently equipped weapon hash from ECS component
/// `0x4b` (`+0x1714`), or `None` when out of play or on unsupported builds.
pub fn equipped_weapon_hash() -> Option<u32> {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || !in_play(base) {
        return None;
    }
    // SAFETY: `BASE` is set only for build 1.0.2.1 and `in_play` verified active gameplay.
    unsafe { equipped_weapon_hash_in(base) }
}

/// Returns `Some(true)` when the local player is unarmed (`WEAPON_UNARMED`),
/// `Some(false)` when holding a weapon, or `None` when unknown / out of play.
pub fn is_unarmed() -> Option<bool> {
    static LAST: AtomicU8 = AtomicU8::new(u8::MAX);
    let unarmed = equipped_weapon_hash().map(|h| h == WEAPON_UNARMED_HASH);
    let code = match unarmed {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    if LAST.swap(code, Ordering::Relaxed) != code {
        tracing::debug!(?unarmed, "vehicle controls: local player unarmed state changed");
    }
    unarmed
}

#[cfg(test)]
mod tests {
    #[test]
    fn nobody_is_at_the_wheel_behind_the_pause_menu() {
        use crate::mousehook::a_menu_without_a_stop::with;
        // SAFETY of the reads: the title made there has the globals asked for.
        assert!(with(false, super::in_play));
        assert!(!with(true, super::in_play), "the keys drive behind the menu");
    }

    use super::*;

    fn write_u64(buf: &mut [u8], off: usize, val: u64) {
        buf[off..off + 8].copy_from_slice(&val.to_ne_bytes());
    }

    fn write_u32(buf: &mut [u8], off: usize, val: u32) {
        buf[off..off + 4].copy_from_slice(&val.to_ne_bytes());
    }

    #[test]
    fn helicopter_model_uses_aircraft_controls() {
        // is_aircraft clears the vehicle pointer's low four flag bits.
        #[repr(align(16))]
        struct Vehicle([u8; 0x30]);

        let mut vehicle = Vehicle([0; 0x30]);
        let mut model = [0u32; 0x80];
        model[0x99 / 4] = u32::from_ne_bytes([0, MODEL_TYPE_VEHICLE, 0, 0]);
        write_u64(&mut vehicle.0, 0x20, model.as_ptr() as u64);
        for (vehicle_type, aircraft) in [(0, false), (1, true), (5, true), (6, true), (9, false)] {
            model[VEH_MODEL_TYPE_OFF as usize / 4] = vehicle_type;
            // SAFETY: vehicle and model cover the offsets read by is_aircraft.
            assert_eq!(unsafe { is_aircraft(vehicle.0.as_ptr() as u64) }, aircraft);
        }
    }

    #[test]
    fn auto_center_mode_delays_for_1_5s_and_cycles() {
        assert!(!should_bypass_auto_center_at(AutoCenterMode::On, 100, 200));
        assert!(should_bypass_auto_center_at(AutoCenterMode::Off, 0, 10_000_000));
        // Auto mode: no mouse motion yet -> allow centering.
        assert!(!should_bypass_auto_center_at(AutoCenterMode::Auto, 0, 500_000));
        // Within 1.5 s of mouse motion -> hold camera free.
        assert!(should_bypass_auto_center_at(
            AutoCenterMode::Auto,
            1_000_000,
            2_499_999
        ));
        // At/after 1.5 s idle -> smoothly auto-center.
        assert!(!should_bypass_auto_center_at(
            AutoCenterMode::Auto,
            1_000_000,
            2_500_000
        ));
        AUTO_CENTER_MODE.store(AutoCenterMode::On as u8, Ordering::SeqCst);
        assert_eq!(cycle_auto_center(), AutoCenterMode::Auto);
        assert_eq!(cycle_auto_center(), AutoCenterMode::Off);
        assert_eq!(cycle_auto_center(), AutoCenterMode::On);
    }

    #[test]
    fn cinematic_camera_active_matches_dominant_director_pointer() {
        let mut arena = vec![0u8; CAM_GAMEPLAY_DIRECTOR + 16];
        let base = arena.as_ptr() as usize;
        let mut cin_a = vec![0u64; 0x60];
        let mut cin_b = vec![0u64; 0x60];
        let gameplay = vec![0u64; 0x60];
        let other = vec![0u64; 0x60];
        let set_rs = |dir: &mut Vec<u64>, val: u32| {
            // SAFETY: `dir` holds 0x60 u64s (0x300 bytes), covering `+0x258`.
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(dir.as_mut_ptr().cast::<u8>(), dir.len() * 8)
            };
            write_u32(bytes, CAM_DIR_RENDER_STATE_OFF as usize, val);
        };
        set_rs(&mut cin_a, 3);
        set_rs(&mut cin_b, 3);
        let cin_a_ptr = cin_a.as_ptr() as u64;
        let cin_b_ptr = cin_b.as_ptr() as u64;
        let game_ptr = gameplay.as_ptr() as u64;
        let other_ptr = other.as_ptr() as u64;
        unsafe {
            assert!(!cinematic_camera_active_in(base).0);
            write_u64(&mut arena, CAM_GAMEPLAY_DIRECTOR, game_ptr);
            write_u64(&mut arena, CAM_CINEMATIC_DIRECTOR, cin_a_ptr);
            write_u64(&mut arena, CAM_CINEMATIC_ALT_DIRECTOR, cin_b_ptr);
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, game_ptr);
            assert!(!cinematic_camera_active_in(base).0);
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, cin_a_ptr);
            assert_eq!(cinematic_camera_active_in(base), (true, "cinematic_1470"));
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, cin_b_ptr);
            assert_eq!(cinematic_camera_active_in(base), (true, "cinematic_1478"));
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, game_ptr);
            set_rs(&mut cin_b, 1);
            assert_eq!(cinematic_camera_active_in(base), (true, "cinematic_1478"));
            set_rs(&mut cin_b, 3);
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, other_ptr);
            assert_eq!(cinematic_camera_active_in(base), (true, "non_gameplay"));
            write_u64(&mut arena, CAM_GAMEPLAY_DIRECTOR, 0);
            write_u64(&mut arena, CAM_CINEMATIC_DIRECTOR, 0x100);
            write_u64(&mut arena, CAM_CINEMATIC_ALT_DIRECTOR, 0x100);
            write_u64(&mut arena, CAM_DOMINANT_DIRECTOR, 0x100);
            assert!(!cinematic_camera_active_in(base).0);
        }
    }

    #[test]
    fn equipped_weapon_hash_detects_unarmed_and_pistol() {
        let mut arena = vec![0u8; PED_COMP_POOLS + 16];
        let mut player = vec![0u8; 0x100];
        player[0x30] = ENTITY_TYPE_PED;
        let ped_idx = 1usize;
        let ped_handle = 0x0046_0000 | ped_idx as u32;
        write_u32(&mut player, 0x9c, ped_handle);

        let stride = PED_COMP_WEAPON + 2;
        let mut comp_map = vec![0xffffu16; (ped_idx + 1) * stride];
        comp_map[ped_idx * stride + PED_COMP_WEAPON] = 0;

        let elem_size = 0x1930usize;
        let mut comp_pool = vec![0u8; elem_size];
        write_u32(&mut comp_pool, PED_WEAPON_HASH_OFF as usize, WEAPON_UNARMED_HASH);

        let mut pools = vec![0u64; stride * 2];
        pools[PED_COMP_WEAPON * 2] = comp_pool.as_ptr() as u64;
        pools[PED_COMP_WEAPON * 2 + 1] = elem_size as u64;

        write_u64(&mut arena, LOCAL_PLAYER, player.as_ptr() as u64);
        write_u32(&mut arena, PED_COMP_STRIDE, stride as u32);
        write_u64(&mut arena, PED_COMP_MAP, comp_map.as_ptr() as u64);
        write_u64(&mut arena, PED_COMP_POOLS, pools.as_ptr() as u64);

        let base = arena.as_ptr() as usize;
        // SAFETY: `arena` covers all `.data` globals read by `equipped_weapon_hash_in`.
        unsafe {
            assert_eq!(equipped_weapon_hash_in(base), Some(WEAPON_UNARMED_HASH));
            write_u32(&mut comp_pool, PED_WEAPON_HASH_OFF as usize, 0xd5dc_4865);
            assert_eq!(equipped_weapon_hash_in(base), Some(0xd5dc_4865));
        }
    }

    #[test]
    fn wanted_stars_count_only_when_level_and_copy_agree_within_six() {
        for stars in 0..=6 {
            assert_eq!(wanted_stars_of(Some((stars, stars))), Some(stars as u8));
        }
        for fields in [None, Some((7, 7)), Some((u32::MAX, u32::MAX)), Some((2, 3)), Some((0, 5)), Some((5, 0))] {
            assert_eq!(wanted_stars_of(fields), None, "{fields:?}");
        }
        // SAFETY: no image: nothing is read.
        assert_eq!(unsafe { wanted_stars(0) }, None);
    }

    #[test]
    fn the_character_is_told_only_by_both_names() {
        let mut arena = vec![0u8; LOCAL_PLAYER + 8];
        let mut model = vec![0u32; 0x200 / 4];
        let mut player = vec![0u64; 32];
        player[6] = u64::from(ENTITY_TYPE_PED);
        player[4] = model.as_ptr() as u64; // +0x20
        let base = arena.as_ptr() as usize;
        // SAFETY: every table is local to this test.
        let read = |model: &mut Vec<u32>, names: (u32, u32)| unsafe {
            (model[0x174 / 4], model[0x110 / 4]) = names;
            character(base)
        };
        // SAFETY: as above.
        assert_eq!(unsafe { character(0) }, None);
        assert_eq!(read(&mut model, (0x072b_3ff4, 0x257e_5bac)), None, "no player");
        write_u64(&mut arena, LOCAL_PLAYER, player.as_ptr() as u64);
        assert_eq!(read(&mut model, (0x072b_3ff4, 0x257e_5bac)), Some(Character::Jason));
        assert_eq!(read(&mut model, (0xd058_819f, 0x2fe5_af54)), Some(Character::Lucia));
        // Half of one and half of the other, or anyone else: nobody.
        assert_eq!(read(&mut model, (0x072b_3ff4, 0x2fe5_af54)), None);
        assert_eq!(read(&mut model, (0, 0)), None);
        player[6] = u64::from(ENTITY_TYPE_VEHICLE);
        assert_eq!(read(&mut model, (0x072b_3ff4, 0x257e_5bac)), None, "not a ped");
        player[6] = u64::from(ENTITY_TYPE_PED);
        player[4] = 0x20;
        assert_eq!(read(&mut model, (0x072b_3ff4, 0x257e_5bac)), None, "no model");
    }

    #[test]
    fn unreadable_vehicle_data_is_not_on_foot() {
        let mut arena = vec![0u8; PED_COMP_POOLS + 16];
        let base = arena.as_ptr() as usize;
        let (stride, ent_idx) = (0x50usize, 3usize);
        let at = ent_idx * stride;

        let mut vehicle = vec![0u64; 32];
        vehicle[6] = u64::from(ENTITY_TYPE_VEHICLE); // +0x30
        let vehicle_ptr = vehicle.as_ptr() as u64;
        let mut player = vec![0u64; 32];
        player[6] = u64::from(ENTITY_TYPE_PED);
        player[0x98 / 8] = u64::from(0x0006_0000u32 | ent_idx as u32) << 32; // +0x9c

        // One element of each component.
        let comps = [vec![0u64; 0x200], vec![0u64; 0x200]];
        let mut pools = vec![0u64; stride * 2];
        for (comp, id) in comps.iter().zip([PED_COMP_VEHICLE, PED_COMP_VEH_ALT]) {
            pools[id * 2] = comp.as_ptr() as u64;
            pools[id * 2 + 1] = 0x1000;
        }
        let mut comp_map = vec![0xffffu16; (ent_idx + 1) * stride];
        let set = |comp: usize, offset: usize, value: u64| unsafe {
            ((comps[comp].as_ptr() as usize + offset) as *mut u64).write_unaligned(value);
        };

        // Surely on foot: in play, in no vehicle, and in no seat.
        // SAFETY: every table is local to this test.
        let on_foot = |base: usize| unsafe {
            base != 0 && in_play(base) && matches!(in_vehicle(base), Ok(false)) && matches!(seat_in(base), Some(Seat::None))
        };
        // SAFETY: as above.
        let check = |arena: &[u8]| unsafe {
            (on_foot(arena.as_ptr() as usize), in_vehicle(arena.as_ptr() as usize).map_err(|unknown| unknown.check))
        };
        let unknown = |check| (false, Err(check));
        let on_foot_now = (true, Ok(false));
        assert_eq!(base, arena.as_ptr() as usize);

        // SAFETY: no player is out of play, before any vehicle data is read.
        assert!(!on_foot(0) && !on_foot(base));
        write_u64(&mut arena, LOCAL_PLAYER, player.as_ptr() as u64);
        assert_eq!(check(&arena), unknown(Check::Tables), "no tables");
        write_u32(&mut arena, PED_COMP_STRIDE, stride as u32);
        write_u64(&mut arena, PED_COMP_MAP, comp_map.as_ptr() as u64);
        assert_eq!(check(&arena), unknown(Check::Tables), "no pools");
        write_u64(&mut arena, PED_COMP_POOLS, pools.as_ptr() as u64);
        // Without the components, or with them and nothing set: on foot.
        assert_eq!(check(&arena), on_foot_now);
        comp_map[at + PED_COMP_VEHICLE] = 0;
        comp_map[at + PED_COMP_VEH_ALT] = 0;
        assert_eq!(check(&arena), on_foot_now);

        // Either component says in a vehicle: with one, with none, and with
        // something else.
        let components = [(0, 0x10, 0x20, 0x898, Check::Vehicle), (1, 0xdb2, 1, 0xda0, Check::AltVehicle)];
        for (comp, flag, value, at, nonsense) in components {
            set(comp, flag, value);
            assert_eq!(check(&arena), on_foot_now, "the flag with an empty pointer");
            // Not aligned, no address, and a ped.
            for bad in [vehicle_ptr + 1, 0x20, player.as_ptr() as u64] {
                set(comp, at, bad);
                assert_eq!(check(&arena), unknown(nonsense), "{bad:#x}");
            }
            set(comp, at, vehicle_ptr);
            assert_eq!(check(&arena), (false, Ok(true)));
            // What keyboard driving reads stays as it was.
            assert!(unsafe { seat_in(base) }.is_some_and(|seat| seat == Seat::Passenger));
            set(comp, at, 0);
            assert!(unsafe { seat_in(base) }.is_some_and(|seat| seat == Seat::None));
            set(comp, flag, 0);
            assert_eq!(check(&arena), on_foot_now);
        }
        // A flag with nothing behind it does not hide the other's vehicle, nor
        // does one with something else.
        for (empty, other) in [(0, 1), (1, 0)] {
            let [(_, flag, value, at, _), (_, flag2, value2, at2, _)] = [components[empty], components[other]];
            set(empty, flag, value);
            set(other, flag2, value2);
            set(other, at2, vehicle_ptr);
            for pointer in [0, 0x20] {
                set(empty, at, pointer);
                assert_eq!(check(&arena), (false, Ok(true)));
            }
            for (comp, offset) in [(empty, flag), (empty, at), (other, flag2), (other, at2)] {
                set(comp, offset, 0);
            }
        }
        assert_eq!(check(&arena), on_foot_now);

        pools[PED_COMP_VEHICLE * 2 + 1] = 0;
        assert_eq!(check(&arena), unknown(Check::Component), "a pool without a size");
        pools[PED_COMP_VEHICLE * 2 + 1] = 0x1000;
        for bad in [0, PED_COMP_VEHICLE as u32, 0x401] {
            write_u32(&mut arena, PED_COMP_STRIDE, bad);
            assert_eq!(check(&arena), unknown(Check::Tables), "stride {bad:#x}");
        }
        write_u32(&mut arena, PED_COMP_STRIDE, stride as u32);
        player[0x98 / 8] = u64::from(0x0004_0000u32 | ent_idx as u32) << 32;
        assert_eq!(check(&arena), unknown(Check::Handle), "a vehicle's handle");
        player[6] = 0;
        assert_eq!(check(&arena), unknown(Check::Player), "not a ped");
    }
}
