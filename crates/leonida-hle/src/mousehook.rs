//! Direct 1:1 mouse camera (`LEONIDA_MOUSE_CAMERA=direct`, default on when MnK is
//! active), for build 1.0.2.1 (RVAs from the preferred base `0x140000000`). Set
//! `LEONIDA_MOUSE_CAMERA=stick` (or `0`/`off`) to restore emulated right-stick
//! camera control (`gameinput::mouse`).
//!
//! Ported from Darner (`crates/darner-hle/src/mousehook.rs`, GPL-3.0,
//! TrustNo1, git.gtahub.st/trustno1/Darner): the look hook and the radial
//! wheel check.
//!
//! Hooks `look_pull` (`0x140e4e3d0`), the one consumer that fills the
//! `LookInputBlock` `(dHeading, dPitch)` radian deltas for both of the
//! title's look cameras. When it returns, the raw mouse motion since the last
//! call, times the sensitivity and the title's own zoom scale (`[block +
//! 0x30]`, `[block + 0x34]`), is added to the deltas `[block + 0x00]`
//! (heading) and `[block + 0x04]` (pitch): no stick, no dead zone, no
//! smoothing, no acceleration. While the weapon / radio wheel is open, or
//! the title has not asked for the camera lately (menus, the map), the mouse
//! goes to the right stick as before. Nothing is hooked unless the hook's
//! prologue is that build's.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;

use leonida_core::title_code::Code;
use leonida_loader::callhook::{self, Regs};

use crate::modules::gameinput::mouse;

mod shares;
pub(crate) mod steps;

const PREFERRED: usize = 0x1_4000_0000;
const LOOK_PULL: usize = 0x00e4_e3d0;
const LOOK_PULL_PROLOGUE: Code = Code::new(8, 0x98a9_81f6_60ac_e64d);

const ENGINE_TIME_MS: usize = 0x0abb_ef40;
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

/// How fast the world goes, a float: 1, and 0.1 while the arrow down is held in a vehicle, the world blurred behind
/// the camera's choices and the landmarks (seen three times out of three, cpt14, 23/12/2026).
const TIME_SCALE: usize = 0x06df_5b80;
/// The scene being played (0: none), and whether its camera is the one on the screen (a byte).
const CUTSCENE: usize = 0x0800_2edc;
const CUTSCENE_CAMERA: usize = 0x0801_29dc;
/// How the screen's fade stands: 2 out (black), 3 going out, 4 in, 5 coming in.
const SCREEN_FADE: usize = 0x098c_1444;

const HUD_QUICK_SELECT: u32 = 0x2c79_0e9c; // joaat("hud_quick_select"): weapon / equipment / radio wheel
const HUD_PAUSE_MENU: u32 = 0x01c4_6ad2; // joaat("pause_menu")
const HUD_SHOP_MENU: u32 = 0x4ce0_2008; // joaat("shop_menu")
/// The pages that hide the world: the title asks for the first four at one place (`0x144ec8ab0`: one whose name is not
/// known, `help_menu` and `progress` beside `pause_menu`), and for `map` beside them wherever it asks for those
/// (`0x144ec8a80`; `0x14123de70` puts the two and the pause bytes together).
const HUD_PAGES: [u32; 5] = [HUD_PAUSE_MENU, 0x7b28_cd27, 0xd18a_333e, 0x40f5_7733, 0x8646_b488];
const HUD_CELLPHONE: u32 = 0xc44a_10d7; // joaat("cellphone"): the player's phone, held up

/// Radians per mouse count at `sensitivity = 1.0` (Darner's default).
const DEFAULT_CAMERA_SENS: f32 = 0.0015;
/// Maximum age of the cached radial-wheel hint before falling back to a live HUD check.
const RADIAL_HINT_MAX_AGE_US: u64 = 50_000;

/// The image, once the look hook is in (0: not hooked).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The image of the build the HUD table and the pause flags are known for, with or
/// without the look hook (0: another build).
static KNOWN: AtomicUsize = AtomicUsize::new(0);
static AFTER: AtomicUsize = AtomicUsize::new(0);
/// Cached radial-wheel flag refreshed on the 8 ms poll so `look_returned` avoids
/// walking the HUD table on the camera thread.
static RADIAL_WHEEL_CACHED: AtomicBool = AtomicBool::new(false);
static RADIAL_WHEEL_CACHED_US: AtomicU64 = AtomicU64::new(0);
/// The mouse's counts, right and down: running sums, never set back ([`shares`]).
static SUMS: [AtomicI64; 2] = [const { AtomicI64::new(0) }; 2];
/// What each look camera has had of them.
static SHARES: Mutex<shares::Shares> = Mutex::new(shares::Shares::new());
/// When the title last asked for the camera (µs since [`START`]; 0: never), and how many frames it had shown by then.
static LAST_LOOK_US: AtomicU64 = AtomicU64::new(0);
static LAST_LOOK_FRAME: AtomicU64 = AtomicU64::new(0);
/// How evenly the camera gets the motion, for the log.
static STEPS: Mutex<steps::Steps> = Mutex::new(steps::Steps::new());
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn parse_direct_camera(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()) {
        None => true,
        Some(v) if v.is_empty() => true,
        Some(v) => !matches!(v.as_str(), "0" | "off" | "false" | "no" | "stick" | "emulated"),
    }
}

/// Direct 1:1 mouse camera is on by default when mouse and keyboard are active,
/// unless opted out via `LEONIDA_MOUSE_CAMERA=stick|0|off|false|emulated`. Its hook is
/// put in where F1 may let them in while the title runs, too: with the mouse not
/// captured it changes nothing ([`look_returned`]).
static WANTED: LazyLock<bool> = LazyLock::new(|| {
    mouse::mnk_may_play() && parse_direct_camera(std::env::var("LEONIDA_MOUSE_CAMERA").ok().as_deref())
});
/// Radians per count at `sensitivity = 1.0` (`LEONIDA_MOUSE_CAMERA_SENS`).
static CAMERA_SENS: LazyLock<f32> = LazyLock::new(|| {
    std::env::var("LEONIDA_MOUSE_CAMERA_SENS")
        .ok()
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && (0.00005..=0.05).contains(v))
        .unwrap_or(DEFAULT_CAMERA_SENS)
});

/// The angle a count of the mouse turns the camera by with `sensitivity = 1`; none where the mouse does not turn it
/// itself.
pub(crate) fn radians_per_count() -> Option<f32> {
    WANTED.then(|| *CAMERA_SENS)
}

thread_local! {
    /// Calls of `look_pull` under way on this thread: `(real_ret, block)`.
    static LOOK_CALLS: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
}

fn now_us() -> u64 {
    START.elapsed().as_micros() as u64 + 1
}

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

/// The mapped image's size, from its headers.
fn image_size(base: usize) -> usize {
    // SAFETY: a mapped image keeps its headers: `e_lfanew` at 0x3c, and the
    // 64-bit optional header's `SizeOfImage` at NT headers + 0x50.
    unsafe {
        let nt = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
        ((nt + 0x50) as *const u32).read_unaligned() as usize
    }
}

fn bytes(base: usize, rva: usize, n: usize) -> Vec<u8> {
    if rva.saturating_add(n) > image_size(base) {
        return Vec::new();
    }
    // SAFETY: inside the mapped image, whose headers gave its size.
    unsafe { std::slice::from_raw_parts((base + rva) as *const u8, n) }.to_vec()
}

/// Whether the direct 1:1 mouse camera hook is installed (`LEONIDA_MOUSE_CAMERA=direct`).
pub fn active() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

/// Refreshes the cached radial-wheel state from the 8 ms input poll thread.
pub fn refresh_radial_wheel_cache() -> bool {
    #[cfg(test)]
    if let Some(place) = crate::pretend::now() {
        return place.wheel;
    }
    let open = is_radial_wheel_active();
    RADIAL_WHEEL_CACHED.store(open, Ordering::Relaxed);
    RADIAL_WHEEL_CACHED_US.store(now_us(), Ordering::Release);
    open
}

fn cached_radial_wheel_active() -> bool {
    let last = RADIAL_WHEEL_CACHED_US.load(Ordering::Acquire);
    if last != 0 && now_us().saturating_sub(last) <= RADIAL_HINT_MAX_AGE_US {
        RADIAL_WHEEL_CACHED.load(Ordering::Relaxed)
    } else {
        is_radial_wheel_active()
    }
}

/// Raw mouse motion (counts), from `WM_INPUT` while the mouse is captured.
pub fn add_motion(dx: i32, dy: i32) {
    if BASE.load(Ordering::Relaxed) != 0 {
        SUMS[0].fetch_add(dx.into(), Ordering::Relaxed);
        SUMS[1].fetch_add(dy.into(), Ordering::Relaxed);
        // Frame Warp's predictor reads the same counts, timed.
        leonida_gpu::framewarp::record_mouse_counts(dx, dy);
    }
}

/// Drops motion not yet given to the camera (the mouse was let go).
pub fn clear_motion() {
    SHARES.lock().unwrap_or_else(|e| e.into_inner()).forget(sums());
}

fn sums() -> [i64; 2] {
    [0, 1].map(|n| SUMS[n].load(Ordering::Relaxed))
}

/// The title asks for the camera at `now`: whether it did lately ([`shares::lately`]).
fn asked(now: u64) -> bool {
    let live = asked_lately(now);
    LAST_LOOK_FRAME.store(leonida_gpu::queue::presented(), Ordering::Relaxed);
    LAST_LOOK_US.store(now, Ordering::Relaxed);
    live
}

fn asked_lately(now: u64) -> bool {
    let last = LAST_LOOK_US.load(Ordering::Relaxed);
    let frames = leonida_gpu::queue::presented().saturating_sub(LAST_LOOK_FRAME.load(Ordering::Relaxed));
    last != 0 && shares::lately(now.saturating_sub(last), frames)
}

/// Whether the mouse turns the camera directly now: the hook is in, the
/// title asked for the camera lately, and no weapon / radio wheel, pause
/// menu or map is open. Otherwise the mouse goes to the right stick.
pub fn camera_live() -> bool {
    if BASE.load(Ordering::Relaxed) == 0 || mouse::right_stick_mouse_active() {
        return false;
    }
    asked_lately(now_us()) && !cached_radial_wheel_active() && !is_title_menu_open()
}

/// The camera of `block`'s share of the motion, in the title's update `update` ([`shares::Shares::take`]). Motion gathered
/// while no camera was asked for (menus, the map) is dropped, so the view does not jump afterwards.
fn take_motion(block: usize, update: u32) -> [i32; 2] {
    let now = now_us();
    let live = asked(now);
    let (motion, first) = SHARES.lock().unwrap_or_else(|e| e.into_inner()).take(block, update, sums(), live);
    if first {
        let counts = motion.iter().map(|m| u64::from(m.unsigned_abs())).sum();
        let line = STEPS.lock().unwrap_or_else(|e| e.into_inner()).ask(now, counts, steps::reports());
        if let Some(line) = line {
            line.say();
        }
    }
    motion
}

unsafe extern "C" fn look_entered(regs: *mut Regs) {
    // SAFETY: `callhook`'s saved volatile registers and stack return slot.
    let regs = unsafe { &mut *regs };
    let block = regs.rcx;
    if !ptr_ok(block) {
        return;
    }
    LOOK_CALLS.with(|c| c.borrow_mut().push((regs.ret, block)));
    regs.ret = AFTER.load(Ordering::Relaxed) as u64;
}

unsafe extern "C" fn look_returned(_rax: u64, slot: *mut u64) {
    let Some((ret, block)) = LOOK_CALLS.with(|c| c.borrow_mut().pop()) else {
        crate::hook_return_lost("the mouse look hook (mousehook)");
    };
    // SAFETY: `after_code`'s return-address slot on the stack.
    unsafe { *slot = ret };

    // The world goes on behind its menu ([`is_title_menu_open`]). The camera it asks for is not told of the mouse, and
    // counts as not asked for: Frame Warp then holds the picture still under the mouse and the pad's stick.
    if is_title_menu_open() {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!("controls: the world goes on behind the title's menu; the mouse and the keys are the menu's (said once)");
        }
        clear_motion();
        leonida_gpu::framewarp::discard_mouse();
        return;
    }
    if !mouse::mouse_captured() {
        clear_motion();
        leonida_gpu::framewarp::discard_mouse();
        asked(now_us());
        return;
    }
    if cached_radial_wheel_active() || mouse::right_stick_mouse_active() {
        clear_motion();
        leonida_gpu::framewarp::discard_mouse();
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: `base` is the known build's image, and the word lies in its mapped `.data`.
    let now_ms = unsafe { ((base + ENGINE_TIME_MS) as *const u32).read_unaligned() };
    let [dx, dy] = take_motion(block as usize, now_ms);
    if dx == 0 && dy == 0 {
        // Nothing new: Frame Warp's predictor takes the camera's input as read.
        leonida_gpu::framewarp::mark_input_consumed(consumed_scale(block));
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        let sens = *CAMERA_SENS * mouse::camera_look_sensitivity();
        let invert_y = mouse::look_invert_y();
        // SAFETY: `block` is the live `LookInputBlock` whose callee just
        // filled `+0x00..+0x38`.
        unsafe {
            let zoom_x = (block as *const u8).add(0x30).cast::<f32>().read_unaligned();
            let zoom_y = (block as *const u8).add(0x34).cast::<f32>().read_unaligned();
            let sx = if zoom_x.is_finite() && (0.02..=2.0).contains(&zoom_x) { zoom_x } else { 1.0 };
            let sy = if zoom_y.is_finite() && (0.02..=2.0).contains(&zoom_y) { zoom_y } else { 1.0 };
            // Z up, right handed: the mouse right (+dx) turns clockwise
            // (-heading), the mouse up (-dy) raises the pitch.
            let dh = -(dx as f32) * sens * sx;
            let dp = if invert_y { dy as f32 } else { -(dy as f32) } * sens * sy;
            // Radians a count, right and up, for Frame Warp's predictor.
            leonida_gpu::framewarp::mark_input_consumed([sens * sx, if invert_y { sens * sy } else { -sens * sy }]);
            let heading_ptr = (block as *mut u8).cast::<f32>();
            let pitch_ptr = (block as *mut u8).add(0x04).cast::<f32>();
            let cur_h = heading_ptr.read_unaligned();
            let cur_p = pitch_ptr.read_unaligned();
            heading_ptr.write_unaligned(if cur_h.is_finite() { cur_h + dh } else { dh });
            pitch_ptr.write_unaligned(if cur_p.is_finite() { cur_p + dp } else { dp });
            // The block's "looked lately" fields, as a stick that moved.
            (block as *mut u8).add(0x8c).cast::<f32>().write_unaligned(1.0);
            (block as *mut u8).add(0x90).cast::<u32>().write_unaligned(now_ms);
            (block as *mut u8).add(0x94).write(1);
        }
    });
}

/// Radians a mouse count turns the camera of `block` now, right and up
/// (as [`look_returned`] gives it), for Frame Warp's predictor; only while it is on.
fn consumed_scale(block: u64) -> [f32; 2] {
    if !leonida_gpu::framewarp::active() {
        return [0.0; 2];
    }
    let sens = *CAMERA_SENS * mouse::camera_look_sensitivity();
    // SAFETY: as in `look_returned`: the live `LookInputBlock`.
    let zoom = |at: usize| unsafe { (block as *const u8).add(at).cast::<f32>().read_unaligned() };
    let scale = |z: f32| if z.is_finite() && (0.02..=2.0).contains(&z) { z } else { 1.0 };
    let (sx, sy) = (scale(zoom(0x30)), scale(zoom(0x34)));
    [sens * sx, if mouse::look_invert_y() { sens * sy } else { -sens * sy }]
}

/// Whether the title asked for the camera lately (false before the hook is
/// in): Frame Warp treats look as locked otherwise.
pub fn camera_asked_lately() -> bool {
    BASE.load(Ordering::Relaxed) != 0 && asked_lately(now_us())
}

/// The HUD component `hash`, from the HUD manager's sorted table (`count` entries at `entries`), when it keeps its state
/// where the standard ones do.
unsafe fn hud_comp(base: usize, entries: u64, count: usize, hash: u32) -> Option<u64> {
    let (mut lo, mut hi) = (0usize, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let entry = entries + (mid * 16) as u64;
        // SAFETY: the caller checked `entries` points at a table of `count` entries.
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                // SAFETY: each pointer is checked before it is read through.
                return unsafe {
                    let comp = ((entry + 8) as *const u64).read_unaligned();
                    let vtbl = if ptr_ok(comp) { (comp as *const u64).read_unaligned() } else { 0 };
                    let standard = ptr_ok(vtbl)
                        && ((vtbl + 0x28) as *const u64).read_unaligned() == (base + HUD_STD_STATE_VFN) as u64;
                    standard.then_some(comp)
                };
            }
        }
    }
    None
}

/// Whether the HUD component `hash` is shown.
unsafe fn hud_comp_visible(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    // SAFETY: the caller's table; the component was checked by `hud_comp`.
    unsafe {
        hud_comp(base, entries, count, hash).is_some_and(|comp| {
            let vis = ((comp + 0x34) as *const u32).read_unaligned();
            ((comp + 0x3a) as *const u8).read() == 2
                && ((comp + 0x38) as *const u16).read_unaligned() == 0
                && ((vis & 2) != 0 || (vis & 1) == 0)
        })
    }
}

/// Whether the page `hash` is open or on its way out, as the title asks it of its pages: its state is 2 or more.
unsafe fn hud_page_up(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    // SAFETY: as above.
    unsafe { hud_comp(base, entries, count, hash).is_some_and(|comp| ((comp + 0x3a) as *const u8).read() >= 2) }
}

/// The HUD table, when it is there: `(entries, count)`.
unsafe fn hud_table(base: usize) -> Option<(u64, usize)> {
    // SAFETY: `base + UI_HUD_MGR` lies in the known build's `.data`; the
    // manager is checked before it is read through.
    unsafe {
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if !ptr_ok(mgr) {
            return None;
        }
        let entries = ((mgr + 0x20) as *const u64).read_unaligned();
        let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
        ((1..=4096).contains(&count) && ptr_ok(entries)).then_some((entries, count))
    }
}

/// Whether the title shows its weapon / equipment / radio wheel
/// (`hud_quick_select`), and no pause or shop menu.
pub fn is_radial_wheel_active() -> bool {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `BASE` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || ((base + LOCAL_PLAYER) as *const u64).read_unaligned() == 0
        {
            return false;
        }
        if let Some((entries, count)) = hud_table(base) {
            if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                || hud_comp_visible(base, entries, count, HUD_SHOP_MENU)
            {
                return false;
            }
            return hud_comp_visible(base, entries, count, HUD_QUICK_SELECT);
        }
    }
    false
}

/// Whether the title's pause menu, its map or a page beside them is open, as the
/// title asks it itself ([`HUD_PAGES`]). Not told by a pause: with a friend in the
/// session none of them stops the world (`leonida-coop`, `leonida_pause.rs`), so
/// that none of the pause bytes is set and the camera goes on being asked for. Nor
/// by the map's own hooks (`crate::mapmouse`), which `LEONIDA_MAP_MOUSE=0` leaves
/// out. Always false on a build the HUD table is not known for.
pub fn is_title_menu_open() -> bool {
    let base = KNOWN.load(Ordering::Acquire);
    // SAFETY: `KNOWN` is set only for the known build; the table is checked by `hud_table`.
    base != 0
        && unsafe {
            hud_table(base)
                .is_some_and(|(entries, count)| HUD_PAGES.iter().any(|page| hud_page_up(base, entries, count, *page)))
        }
}

/// Whether the title's pause menu itself is open, as [`is_title_menu_open`] tells it with the map and the other pages.
pub fn is_pause_menu_open() -> bool {
    let base = KNOWN.load(Ordering::Acquire);
    // SAFETY: as in [`is_title_menu_open`].
    base != 0
        && unsafe { hud_table(base).is_some_and(|(entries, count)| hud_page_up(base, entries, count, HUD_PAUSE_MENU)) }
}

/// Whether this build's menus are known: else none of them is ever said to be open.
pub fn knows_the_menus() -> bool {
    known_image() != 0
}

/// The title's image once it is known to be build 1.0.2.1; 0 else.
pub(crate) fn known_image() -> usize {
    KNOWN.load(Ordering::Acquire)
}

/// Whether the title is paused or shows its own menu over the world (the map
/// among them): no name of a player belongs over that. Always false on a
/// build these are not known for.
pub fn is_world_covered() -> bool {
    let base = KNOWN.load(Ordering::Acquire);
    if base == 0 {
        return false;
    }
    // SAFETY: `KNOWN` is set only for the known build; the RVAs lie in its `.data`.
    unsafe {
        [UI_FRONTEND_ACTIVE, USER_PAUSE, MENU_PAUSE, SYS_PAUSE]
            .into_iter()
            .any(|at| *((base + at) as *const u8) != 0)
            || is_title_menu_open()
    }
}

/// Whether the player is not playing, from how fast the world goes ([`TIME_SCALE`]; the F4 menu's slowest is 0.25),
/// the scene being played, whether its camera is on the screen, and the fade.
fn is_not_played(speed: f32, scene: u32, scene_camera: u8, fade: u32) -> bool {
    speed < 0.11 || scene != 0 && scene_camera != 0 || matches!(fade, 2 | 3 | 5)
}

/// Whether the player has something else than the world to look at or cannot play: what [`is_world_covered`] says,
/// a shop's menu, the weapon and radio wheel, the blurred screen of the camera's choices, a cutscene, a black screen.
/// A picture a mod keeps on the screen (a speedometer) is out of place then.
pub fn is_menu_shown() -> bool {
    let base = KNOWN.load(Ordering::Acquire);
    if is_world_covered() {
        return true;
    }
    // SAFETY: as in [`is_world_covered`]: values of the known build's `.data`; the table is checked by `hud_table`.
    base != 0
        && unsafe {
            is_not_played(
                *((base + TIME_SCALE) as *const f32),
                *((base + CUTSCENE) as *const u32),
                *((base + CUTSCENE_CAMERA) as *const u8),
                *((base + SCREEN_FADE) as *const u32),
            ) || hud_table(base).is_some_and(|(entries, count)| {
                [HUD_SHOP_MENU, HUD_QUICK_SELECT]
                    .into_iter()
                    .any(|menu| hud_comp_visible(base, entries, count, menu))
            })
        }
}

/// Whether the title shows a shop's menu (`shop_menu`). Always false on a
/// build the HUD table is not known for.
pub fn is_shop_menu_active() -> bool {
    static LAST: AtomicBool = AtomicBool::new(false);
    let open = known_hud_comp_visible(HUD_SHOP_MENU);
    if LAST.swap(open, Ordering::Relaxed) != open {
        tracing::debug!(open, "vehicle controls: shop menu changed");
    }
    open
}

/// Whether the player holds the phone up (`cellphone`). The title asks the two
/// the same way, one after the other, at `0x143d3c457`. Always false on a
/// build the HUD table is not known for.
pub fn is_phone_open() -> bool {
    #[cfg(test)]
    if let Some(place) = crate::pretend::now() {
        return place.phone;
    }
    static LAST: AtomicBool = AtomicBool::new(false);
    static SAID: AtomicBool = AtomicBool::new(false);
    let open = known_hud_comp_visible(HUD_CELLPHONE);
    if LAST.swap(open, Ordering::Relaxed) != open {
        tracing::debug!(open, "vehicle controls: phone changed");
        if open && !SAID.swap(true, Ordering::Relaxed) {
            tracing::info!("vehicle controls: the phone is open at the wheel, a Back on Ctrl goes back (said once)");
        }
    }
    open
}

/// Whether the HUD component `hash` is shown, with or without the direct
/// camera (false on a build the HUD table is not known for).
fn known_hud_comp_visible(hash: u32) -> bool {
    let base = KNOWN.load(Ordering::Acquire);
    // SAFETY: `KNOWN` is set only for the known build; the table is checked by `hud_table`.
    base != 0
        && unsafe { hud_table(base).is_some_and(|(entries, count)| hud_comp_visible(base, entries, count, hash)) }
}

/// Places the look hook when `LEONIDA_MOUSE_CAMERA=direct` and the image is
/// build 1.0.2.1 (its hook's prologue matches).
///
/// # Safety
/// `base` is the mapped title image and no title thread runs yet.
pub unsafe fn install(base: usize) {
    let known = LOOK_PULL_PROLOGUE.is(&bytes(base, LOOK_PULL, LOOK_PULL_PROLOGUE.length()));
    if known {
        KNOWN.store(base, Ordering::Release);
        leonida_menu::knobs::provide_title_menu(is_menu_shown);
    }
    if !*WANTED {
        return;
    }
    if !known {
        tracing::warn!(
            "mouse camera: the title's look function differs (another build?): the mouse stays on the right stick"
        );
        return;
    }
    let stub = match callhook::after_stub(look_returned) {
        Ok(stub) => stub,
        Err(e) => {
            tracing::warn!(error = %e, "mouse camera: no direct camera (after_stub failed)");
            return;
        }
    };
    AFTER.store(stub, Ordering::Relaxed);
    BASE.store(base, Ordering::Release);
    // SAFETY: the caller's promise; `hook_entry` checks the 8-byte prologue again.
    match unsafe { callhook::hook_entry(base + LOOK_PULL, &LOOK_PULL_PROLOGUE, look_entered) } {
        Ok(()) => tracing::info!(
            at = format_args!("{:#x}", PREFERRED + LOOK_PULL),
            radians_per_count = *CAMERA_SENS,
            "mouse camera: direct 1:1 camera hook installed (LEONIDA_MOUSE_CAMERA=direct)"
        ),
        Err(e) => {
            BASE.store(0, Ordering::Release);
            tracing::warn!(error = %e, "mouse camera: hook not placed; the mouse stays on the right stick");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HUD_PAGES, HUD_PAUSE_MENU, HUD_SHOP_MENU, HUD_STD_STATE_VFN, hud_comp_visible, hud_page_up,
        parse_direct_camera,
    };

    #[test]
    fn the_player_plays_at_any_speed_but_the_blurred_screens() {
        use super::is_not_played;
        for speed in [1.0, 0.75, 0.5, 0.25] {
            assert!(!is_not_played(speed, 0, 0, 4), "{speed}");
        }
        assert!(is_not_played(f32::from_bits(0x3dcc_cccd), 0, 0, 4), "the camera's choices");
        assert!(is_not_played(1.0, 3, 1, 4), "a cutscene");
        assert!(!is_not_played(1.0, 3, 0, 4) && !is_not_played(1.0, 0, 1, 4), "a scene seen while playing");
        assert!([2, 3, 5].iter().all(|fade| is_not_played(1.0, 0, 0, *fade)), "a black screen");
    }

    #[test]
    fn a_hud_component_is_found_by_its_hash_and_its_visible_bits() {
        let base = super::PREFERRED;
        let mut vtbl = [0u64; 6];
        vtbl[5] = (base + HUD_STD_STATE_VFN) as u64; // +0x28
        let shown = |vis: u32| {
            let mut comp = [0u64; 8];
            comp[0] = vtbl.as_ptr() as u64;
            comp[6] = u64::from(vis) << 32; // +0x34
            comp[7] = 2 << 16; // +0x38: 0, +0x3a: 2
            let table = [u64::from(HUD_SHOP_MENU), comp.as_ptr() as u64];
            let at = table.as_ptr() as u64;
            // SAFETY: a table of one entry, whose component and vtable live here.
            unsafe {
                assert!(!hud_comp_visible(base, at, 1, HUD_PAUSE_MENU), "not in the table");
                hud_comp_visible(base, at, 1, HUD_SHOP_MENU)
            }
        };
        assert!(shown(2));
        assert!(!shown(1));
    }

    #[test]
    fn a_page_is_up_from_when_it_is_open_until_it_is_gone() {
        let base = super::PREFERRED;
        let mut vtbl = [0u64; 6];
        vtbl[5] = (base + HUD_STD_STATE_VFN) as u64;
        for page in HUD_PAGES {
            let up = [0u64, 1, 2, 3].map(|state| {
                let mut comp = [0u64; 8];
                (comp[0], comp[7]) = (vtbl.as_ptr() as u64, state << 16);
                let table = [u64::from(page), comp.as_ptr() as u64];
                // SAFETY: a table of one entry, whose component and vtable live here.
                unsafe { hud_page_up(base, table.as_ptr() as u64, 1, page) }
            });
            assert_eq!(up, [false, false, true, true]);
        }
    }

    /// A hand that turns the mouse steadily, 1,000 reports a second, at sixty frames: the title empties its window on one
    /// thread and asks for its camera on another, each a little early or late. `heard`: the motion the camera can have at
    /// `now`, the window last emptied at `emptied`.
    fn a_minute_of_mouse_look(heard: impl Fn(u64, u64) -> u64) -> super::steps::Steps {
        let (mut steps, mut shares) = (super::steps::Steps::new(), super::shares::Shares::new());
        let mut seed = 1u64;
        let mut early_or_late = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % 3_000
        };
        let (mut emptied, mut line) = (0, None);
        for frame in 1..=3_700u64 {
            let (empties, asks) = (frame * 16_667 + early_or_late(), frame * 16_667 + early_or_late());
            if empties <= asks {
                emptied = empties;
            }
            let ([dx, _], _) = shares.take(0x1000, frame as u32, [heard(asks, emptied) as i64, 0], frame > 1);
            line = steps.ask(asks, dx as u64, 0).or(line);
            emptied = empties;
        }
        line.expect("a minute's line")
    }

    #[test]
    fn motion_taken_as_it_comes_does_not_beat_with_the_frames() {
        let with_the_window = a_minute_of_mouse_look(|_, emptied| emptied / 1_000);
        let as_it_comes = a_minute_of_mouse_look(|now, _| now / 1_000);
        println!("with the window: {} stops of {}, {} % of change; as it comes: {} stops, {} %",
            with_the_window.stops, with_the_window.asks, with_the_window.change(), as_it_comes.stops, as_it_comes.change());
        assert!(with_the_window.stops > with_the_window.asks / 10 && with_the_window.change() > 60);
        assert!(as_it_comes.stops == 0 && as_it_comes.change() < 15);
    }

    #[test]
    fn direct_camera_defaults_on_with_stick_opt_out() {
        assert!(parse_direct_camera(None));
        assert!(parse_direct_camera(Some("")));
        assert!(parse_direct_camera(Some("direct")));
        assert!(parse_direct_camera(Some("1")));
        assert!(parse_direct_camera(Some("native")));
        assert!(!parse_direct_camera(Some("stick")));
        assert!(!parse_direct_camera(Some("emulated")));
        assert!(!parse_direct_camera(Some("0")));
        assert!(!parse_direct_camera(Some("off")));
        assert!(!parse_direct_camera(Some("false")));
        assert!(!parse_direct_camera(Some(" OFF ")));
    }
}

/// The memory of a title whose pause menu is on the screen while its world goes on: every pause byte is 0, and only the
/// interface says that there is a menu.
#[cfg(test)]
pub(crate) mod a_menu_without_a_stop {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};

    /// `f` with that title, whose menu is `shown`. One at a time, and none beside the mouse's own tests.
    pub(crate) fn with<R>(shown: bool, f: impl FnOnce(usize) -> R) -> R {
        let _one = mouse::tests::MOUSE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (base, state) = title();
        // SAFETY: the menu's component, made for the run in [`title`]; its state is read by the known title's readers alone.
        unsafe { (state as *mut u64).write_volatile(if shown { 2 << 16 } else { 1 << 16 }) };
        KNOWN.store(base, Ordering::Release);
        BASE.store(base, Ordering::Release);
        let done = f(base);
        BASE.store(0, Ordering::Release);
        KNOWN.store(0, Ordering::Release);
        LAST_LOOK_US.store(0, Ordering::Relaxed);
        done
    }

    /// Its base, and where its menu's state is (`hud_page_up`, +0x38).
    fn title() -> (usize, usize) {
        static TITLE: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
        *TITLE.get_or_init(|| {
            const SIZE: usize = 0x0ac0_0000;
            // SAFETY: addresses reserved, of which the pages the globals lie on are given memory, zeroed; what is written
            // lies in them, and what they point to is never freed.
            unsafe {
                let base = VirtualAlloc(std::ptr::null(), SIZE, MEM_RESERVE, PAGE_READWRITE) as usize;
                assert_ne!(base, 0);
                for at in [
                    UI_FRONTEND_ACTIVE, USER_PAUSE, SYS_PAUSE, LOCAL_PLAYER, UI_HUD_MGR, TIME_SCALE, CUTSCENE, CUTSCENE_CAMERA,
                    SCREEN_FADE,
                ] {
                    assert!(!VirtualAlloc((base + at) as *const _, 8, MEM_COMMIT, PAGE_READWRITE).is_null());
                }
                let vtable = Box::leak(Box::new([0u64; 6]));
                vtable[5] = (base + HUD_STD_STATE_VFN) as u64;
                let menu = Box::leak(Box::new([0u64; 8]));
                menu[0] = vtable.as_ptr() as u64;
                let table = Box::leak(Box::new([u64::from(HUD_PAUSE_MENU), menu.as_ptr() as u64]));
                let manager = Box::leak(Box::new([0u64; 8]));
                (manager[4], manager[5]) = (table.as_ptr() as u64, 1);
                ((base + UI_HUD_MGR) as *mut u64).write_unaligned(manager.as_ptr() as u64);
                ((base + LOCAL_PLAYER) as *mut u64).write_unaligned(table.as_ptr() as u64);
                ((base + TIME_SCALE) as *mut f32).write(1.0);
                ((base + SCREEN_FADE) as *mut u32).write(4);
                (base, menu.as_mut_ptr() as usize + 0x38)
            }
        })
    }

    #[test]
    fn the_mouse_is_the_menus_and_not_the_cameras() {
        for menu in [false, true] {
            with(menu, |_| {
                // The world goes on: its camera asked for the mouse just now.
                asked(now_us());
                assert_eq!((is_title_menu_open(), is_world_covered(), camera_live()), (menu, menu, !menu));
            });
        }
    }
}
