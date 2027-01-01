//! `gameinput.dll`: input devices from the host. Gamepads (host slots 0-3)
//! come from SDL3 when its DLL is there and starts (`sdl`: XInput's pads
//! and the DualShock 4 and DualSense too), else from XInput (`host`);
//! while none is connected, the keyboard drives one
//! stand-in gamepad (`FALLBACK_BUTTONS`), held back while the pad in use is
//! gone (`drop_pause`); a pad that connects beside it goes on its device
//! (`takeover`). A pad that goes is gone for the title only after a grace
//! period (`grace`); `LEONIDA_PAD_DROP_PAUSE=0` turns these three off. The
//! keyboard is a device of its own too. With the gamepad only (F1's choice, `LEONIDA_CONTROLS=pad`) the title gets no
//! key and no mouse at all (`for_title`). A poll thread turns host state into
//! readings (a new one per change)
//! and runs device callbacks on connect and disconnect. `LEONIDA_INPUT_SCRIPT`
//! plays a script of presses on host slot 0 (`script`).
#![allow(non_snake_case)]
// Title code calls these through the objects, passing pointers the real API
// would trust.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use super::xasync::{E_INVALIDARG, E_NOTIMPL};
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleExport, HleModule};
pub(crate) use feedback::set_feedback_strength;
use feedback::Feedback;

mod awake;
mod both;
pub mod mouse;
mod drop_pause;
#[cfg(any(windows, test))]
mod edge;
#[cfg(any(windows, test))]
pub(crate) mod endpoint;
mod engine_haptics;
mod feedback;
mod grace;
mod haptics;
mod takeover;
mod taps;
pub(crate) mod options;
mod playstation;
mod ps5_rumble;
mod ps5_trigger;
#[cfg(any(windows, test))]
pub(crate) mod remap;
mod script;
mod seat;
mod speaker;
/// `LEONIDA_INPUT_RECORD` / `LEONIDA_INPUT_REPLAY`: the pads taped and played back.
mod tape;
mod sdl;
mod stats;
#[cfg(any(windows, test))]
mod touchpad;

/// Whether headphones are in the jack of the DualSense whose USB sound output
/// is that of the device `container`. Its first report comes a little after the
/// pad, so while one is listed and has not said, this waits for it, at most
/// `most`: not for a thread that must not.
#[cfg(windows)]
pub(crate) fn headphones_within(container: endpoint::Container, most: Duration) -> Option<bool> {
    let began = Instant::now();
    loop {
        let said = speaker::usb_headphones(container);
        if said.is_some() || !playstation::connected_now() || began.elapsed() >= most {
            return said;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether a PlayStation pad (DualSense, DualSense Edge, or DualShock 4) is connected over HID.
pub fn playstation_pad_present() -> bool {
    playstation::present()
}

/// Whether PlayStation capacitive touchpad world-map navigation should keep
/// the `mapmouse` camera hooks installed even under `LEONIDA_CONTROLS=pad`.
pub(crate) fn playstation_touchpad_map_enabled() -> bool {
    playstation::touchpad_map_enabled()
}

/// Stops rumble and releases DualSense adaptive trigger resistance on all open
/// PlayStation pads before process exit (#875).
pub fn stop_playstation_rumble() -> bool {
    #[cfg(windows)]
    {
        playstation::stop_rumble()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether an XInput pad (an Xbox pad, or one a remapper shows as one) is in
/// any of the four slots right now. Asked once at start for the prompt style:
/// an empty slot can take up to ~67 ms to answer.
#[cfg(windows)]
pub fn xinput_pad_present() -> bool {
    use windows_sys::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    (0..4u32).any(|slot| {
        let mut state = XINPUT_STATE::default();
        // SAFETY: room for the state.
        unsafe { XInputGetState(slot, &mut state) == 0 }
    })
}

#[cfg(not(windows))]
pub fn xinput_pad_present() -> bool {
    false
}

/// Installs the DualSense adaptive-trigger, R2 vehicle notch, PS5 rumble curve,
/// dynamic lightbar, and USB PadHaptics audio hooks (`hash`: the image's BLAKE3; the parts that patch code go in
/// only for the build they were read in), and registers a console
/// control handler so Ctrl+C / console close releases active triggers cleanly.
pub fn install_dualsense_triggers(hash: &str) {
    #[cfg(windows)]
    {
        let exact = hash.to_ascii_lowercase().starts_with(crate::vehicle::BUILD_1_0_2_1);
        playstation::install_hook(exact);
        haptics::install(exact);
        install_console_ctrl_handler();
    }
}

/// Updates the DualSense LED light bar colour live from the F10 menu
/// (`None` or `"dynamic"` returns control to the title's live light bar).
pub fn set_dualsense_lightbar(spec: Option<&str>) {
    playstation::set_live_lightbar(spec);
}

/// Toggles USB PadHaptics live from the F10 menu when the mixer hook is active.
/// Returns `false` if haptics was disabled at startup and requires a restart.
pub fn set_dualsense_haptics(mode: &str) -> bool {
    #[cfg(windows)]
    {
        haptics::set_live_mode(mode)
    }
    #[cfg(not(windows))]
    {
        let _ = mode;
        false
    }
}

/// Whether the PadHaptics mixer hook is installed for live toggling.
pub fn dualsense_haptics_live() -> bool {
    #[cfg(windows)]
    {
        haptics::is_hooked()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// F1 turned the DualSense's adaptive triggers on or off (`LEONIDA_DS_TRIGGERS`): their hooks follow.
pub(crate) fn dualsense_triggers_changed() {
    #[cfg(windows)]
    playstation::triggers_changed();
}

/// Whether that reaches the triggers in this run.
pub(crate) fn dualsense_triggers_live() -> bool {
    playstation::triggers_live()
}

/// Updates the DualSense adaptive trigger effect intensity live from the F10 menu
/// (`"strong"`, `"medium"`, `"weak"`, or `"off"`).
pub fn set_dualsense_trigger_intensity(spec: &str) {
    playstation::set_live_trigger_intensity(spec);
}

/// Releases DualSense adaptive triggers (`0x05`), stops rumble motors on all
/// connected PlayStation and XInput pads, and stops USB PadHaptics streaming.
/// Safe to call from any exit path (`lifecycle::end`, `kernel::exit`, crashes).
pub fn shutdown() {
    #[cfg(windows)]
    {
        haptics::stop();
        playstation::stop_rumble();
        // With SDL reading the pads no HID reader of ours runs: the SDL
        // thread releases them.
        sdl::release();
        host::stop_xinput_rumble();
    }
}

#[cfg(windows)]
fn install_console_ctrl_handler() {
    static INSTALLED: std::sync::Once = std::sync::Once::new();
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }
    unsafe extern "system" fn on_ctrl(ctrl_type: u32) -> i32 {
        leonida_loader::last_steps::said(format_args!(
            "the end: the console window says stop ({ctrl_type}: 0 Ctrl+C, 1 Ctrl+Break, 2 closed, 5 log-off, 6 shutdown)"
        ));
        // CTRL_C_EVENT (0), CTRL_BREAK_EVENT (1), CTRL_CLOSE_EVENT (2).
        if ctrl_type <= 2 {
            shutdown();
        }
        // The process ends when this returns: a save under way is written first (3 s at most, Windows gives 5).
        // (5 and 6 do not reach a program that has loaded user32: `lifecycle` waits on `WM_ENDSESSION`.)
        crate::modules::xgamesave::settle();
        0 // FALSE: continue to default handler after pads are released and the save is written.
    }
    INSTALLED.call_once(|| {
        // SAFETY: valid process-lifetime console control handler.
        unsafe {
            SetConsoleCtrlHandler(Some(on_ctrl), 1);
        }
    });
}

/// The documented errors.
pub const DEVICE_DISCONNECTED: HRESULT = 0x838A_0001_u32 as i32;
pub const DEVICE_NOT_FOUND: HRESULT = 0x838A_0002_u32 as i32;
pub const READING_NOT_FOUND: HRESULT = 0x838A_0003_u32 as i32;
pub const REFERENCE_TOO_OLD: HRESULT = 0x838A_0004_u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;

/// Input kinds (bits) our devices have.
const KEYBOARD_KIND: u32 = 0x10;
const GAMEPAD_KIND: u32 = 0x4_0000;
/// Device status of a connected device: connected, input enabled.
const STATUS_CONNECTED: u32 = 0x3;
const ASYNC_ENUMERATION: u32 = 1;

/// Gamepad buttons; the title maps each bit to one of its pad buttons.
const MENU: u32 = 0x1;
const VIEW: u32 = 0x2;
const A: u32 = 0x4;
const B: u32 = 0x8;
const X: u32 = 0x10;
const Y: u32 = 0x20;
const UP: u32 = 0x40;
const DOWN: u32 = 0x80;
const LEFT: u32 = 0x100;
const RIGHT: u32 = 0x200;
const LEFT_SHOULDER: u32 = 0x400;
const RIGHT_SHOULDER: u32 = 0x800;
const LEFT_STICK: u32 = 0x1000;
const RIGHT_STICK: u32 = 0x2000;
/// The chords that open and close the settings menu (F1): View + Menu
/// (Back + Start, Create + Options) and LB + RB + View (L1 + R1 + Create).
/// No d-pad: players reported that RB with the d-pad switches the character
/// in game, and opened our menus instead while it was one of ours.
const CHORD_VIEW_MENU: u32 = VIEW | MENU;
const CHORD_BUMPERS_VIEW: u32 = LEFT_SHOULDER | RIGHT_SHOULDER | VIEW;

/// The buttons of the settings menu's chords held in `buttons`: those that
/// opened it are kept from acting until let go (`crate::settings`), unlike
/// the others held then (LB and RB held to aim, with View + Menu).
pub(crate) fn opening_chord(buttons: u32) -> u32 {
    [CHORD_VIEW_MENU, CHORD_BUMPERS_VIEW]
        .into_iter()
        .filter(|&chord| buttons & chord == chord)
        .fold(0, |all, chord| all | chord)
}

/// Devices: host pad slots, the keyboard's stand-in pad, the keyboard.
const PADS: usize = 4;
const FALLBACK: usize = PADS;
const KEYBOARD: usize = PADS + 1;
const DEVICES: usize = PADS + 2;

/// Readings kept per device for next/previous lookups.
const HISTORY: usize = 32;
const POLL: Duration = Duration::from_millis(8);

/// The keyboard's stand-in gamepad (virtual key, button); README lists it.
/// Sticks: W/A/S/D left, I/J/K/L right; triggers Z and C.
const FALLBACK_BUTTONS: [(u8, u32); 14] = [
    (0x1B, MENU), // Esc
    (0x09, VIEW), // Tab
    (0x0D, A),    // Enter
    (0x08, B),    // Backspace
    (b'X', X),
    (b'Y', Y),
    (0x26, UP), // arrows
    (0x28, DOWN),
    (0x25, LEFT),
    (0x27, RIGHT),
    (b'Q', LEFT_SHOULDER),
    (b'E', RIGHT_SHOULDER),
    (b'F', LEFT_STICK),
    (b'H', RIGHT_STICK),
];

/// A gamepad reading: triggers 0 to 1, sticks -1 to 1 (up positive).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PadState {
    buttons: u32,
    left_trigger: f32,
    right_trigger: f32,
    left_x: f32,
    left_y: f32,
    right_x: f32,
    right_y: f32,
}

impl PadState {
    /// Whether anything on the pad is pressed or held off its rest.
    fn pressed(&self) -> bool {
        self.buttons != 0
            || [self.left_trigger, self.right_trigger, self.left_x, self.left_y, self.right_x, self.right_y]
                .iter()
                .any(|v| v.abs() > 0.25)
    }
}

/// The kind of device the player used last, for live auto-switching prompts
/// (`LEONIDA_PROMPTS=auto`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastInput {
    /// A key, a mouse button/wheel, or deliberate mouse movement.
    KeyboardMouse,
    /// An Xbox / generic host pad read through XInput or SDL.
    Pad,
    /// A DualSense / DualSense Edge / DualShock 4 read over native HID or SDL.
    PlayStationPad,
}

/// [`LastInput`] encoded as a u8; 0 until any input is seen.
static LAST_INPUT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// The kind of pad used last ([`LastInput::Pad`] or
/// [`LastInput::PlayStationPad`]), kept while the keyboard and mouse are used.
static LAST_PAD: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

impl LastInput {
    const fn code(self) -> u8 {
        match self {
            Self::KeyboardMouse => 1,
            Self::Pad => 2,
            Self::PlayStationPad => 3,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::KeyboardMouse),
            2 => Some(Self::Pad),
            3 => Some(Self::PlayStationPad),
            _ => None,
        }
    }
}

/// The device the player uses now is `input`, for the prompts; `why` says
/// what told it, in the log when the device changes.
pub(crate) fn note_input(input: LastInput, why: &'static str) {
    static LINES: AtomicU32 = AtomicU32::new(0);
    const MOST_LINES: u32 = 300;
    let before = LastInput::from_code(LAST_INPUT.swap(input.code(), Ordering::Relaxed));
    if input != LastInput::KeyboardMouse {
        LAST_PAD.store(input.code(), Ordering::Relaxed);
    }
    if before != Some(input) {
        #[cfg(windows)]
        leonida_game::prompts::hook::note_switch();
        #[cfg(windows)]
        if input != LastInput::KeyboardMouse && matches!(before, None | Some(LastInput::KeyboardMouse)) {
            mouse::pad_taken_up();
        }
        if LINES.fetch_add(1, Ordering::Relaxed) < MOST_LINES {
            tracing::info!(from = ?before, to = ?input, why, "prompts: the device in use changed");
        }
    }
}

/// How far a stick or trigger moves, from where it last told something,
/// before it tells that the pad is in use: a worn stick's drift and a
/// trigger held still tell it once, not on every poll.
const PAD_MOVE: f32 = 0.25;

/// Per pad, where its buttons, sticks and triggers were when they last told
/// that the pad is in use.
#[derive(Default)]
struct PadMotion {
    slots: [Option<PadState>; PADS],
}

impl PadMotion {
    /// Whether `now` is a new press or a move of the pad last seen as `seen`:
    /// a button that was up, or a stick or trigger [`PAD_MOVE`] from where it
    /// last told. A pad just come is where it rests.
    fn moved(seen: &mut Option<PadState>, now: Option<PadState>) -> bool {
        let Some(now) = now else {
            *seen = None;
            return false;
        };
        let Some(was) = seen else {
            *seen = Some(now);
            return now.buttons != 0;
        };
        let mut moved = now.buttons & !was.buttons != 0;
        was.buttons = now.buttons;
        for (was, now) in [
            (&mut was.left_trigger, now.left_trigger),
            (&mut was.right_trigger, now.right_trigger),
            (&mut was.left_x, now.left_x),
            (&mut was.left_y, now.left_y),
            (&mut was.right_x, now.right_x),
            (&mut was.right_y, now.right_y),
        ] {
            if (now - *was).abs() > PAD_MOVE {
                *was = now;
                moved = true;
            }
        }
        moved
    }

    /// The kind of pad the player newly pressed or moved this poll, of the
    /// host's pads (`ps_slots` marks the PlayStation ones); a PlayStation pad
    /// first.
    fn activity(&mut self, pads: &[Option<PadState>; PADS], ps_slots: &[bool; PADS]) -> Option<LastInput> {
        let mut activity = None;
        for ((seen, &pad), &is_ps) in self.slots.iter_mut().zip(pads).zip(ps_slots) {
            if Self::moved(seen, pad) {
                activity = match activity {
                    Some(LastInput::PlayStationPad) => activity,
                    _ if is_ps => Some(LastInput::PlayStationPad),
                    _ => Some(LastInput::Pad),
                };
            }
        }
        activity
    }
}

static PAD_MOTION: LazyLock<Mutex<PadMotion>> = LazyLock::new(Mutex::default);

/// Keys that say nothing of a keyboard in the player's hands: the Windows
/// and menu keys, Alt (Alt-Tab), Print Screen, the browser, volume and media
/// keys, the gamepad's keys Windows names (0x88 to 0x8F are those for menus), and the IME's and typed
/// characters' stand-ins.
fn says_keyboard(virtual_key: u8) -> bool {
    !matches!(virtual_key, 0x2C | 0x5B..=0x5D | 0xA4 | 0xA5 | 0xA6..=0xB7 | 0x88..=0x8F | 0xC3..=0xDA | 0xE5 | 0xE7 | 0xFF)
}

/// Whether `keys` holds a key newly pressed since the last poll (`held`, the
/// keys down then, is brought up to date) that [`says_keyboard`].
fn new_key(held: &mut [u64; 4], keys: &[KeyState]) -> bool {
    let mut now = [0u64; 4];
    for key in keys {
        now[usize::from(key.virtual_key >> 6)] |= 1 << (key.virtual_key & 63);
    }
    let new = keys.iter().any(|key| {
        let (word, bit) = (usize::from(key.virtual_key >> 6), key.virtual_key & 63);
        held[word] & (1 << bit) == 0 && says_keyboard(key.virtual_key)
    });
    *held = now;
    new
}

static KEYS_HELD: Mutex<[u64; 4]> = Mutex::new([0; 4]);

/// The mouse tells that it is in use once it moves this many counts
/// (|x| + |y|), in this many packets at least, within [`MOUSE_WINDOW`]: a
/// hand on it, not a desk's knock or a sensor's jitter.
const MOUSE_COUNTS: u32 = 60;
const MOUSE_PACKETS: u32 = 4;
const MOUSE_WINDOW: Duration = Duration::from_millis(300);

/// A mouse's motion within one [`MOUSE_WINDOW`].
#[derive(Default)]
struct MouseMotion {
    since: Option<Instant>,
    counts: u32,
    packets: u32,
}

impl MouseMotion {
    /// Adds `packets` that moved `counts` in all at `now`; whether the hand is
    /// on the mouse.
    fn add(&mut self, counts: u32, packets: u32, now: Instant) -> bool {
        if packets == 0 {
            return false;
        }
        if self.since.is_none_or(|since| now.saturating_duration_since(since) > MOUSE_WINDOW) {
            *self = MouseMotion { since: Some(now), counts: 0, packets: 0 };
        }
        self.counts = self.counts.saturating_add(counts);
        self.packets = self.packets.saturating_add(packets);
        if self.counts >= MOUSE_COUNTS && self.packets >= MOUSE_PACKETS {
            *self = MouseMotion::default();
            return true;
        }
        false
    }
}

static MOUSE_MOTION: Mutex<MouseMotion> = Mutex::new(MouseMotion { since: None, counts: 0, packets: 0 });

/// `packets` of the mouse's relative motion, `counts` in all, read together.
/// Those no mouse sent (another program's, such as a pad mapped to the mouse)
/// say nothing of the player's hands and are left out by the caller.
pub(crate) fn mouse_moved(counts: u32, packets: u32) {
    if packets != 0
        && last_input() != Some(LastInput::KeyboardMouse)
        && lock(&MOUSE_MOTION).add(counts, packets, Instant::now())
    {
        note_input(LastInput::KeyboardMouse, "mouse moved");
    }
}

/// The kind of device the player used last; `None` until any input is seen.
pub fn last_input() -> Option<LastInput> {
    LastInput::from_code(LAST_INPUT.load(Ordering::Relaxed))
}

#[cfg(test)]
#[test]
fn prompts_follow_a_pad_pressed_or_moved_not_one_held_or_drifting() {
    let mut motion = PadMotion::default();
    let ps = [true, false, false, false];
    let rest = PadState::default();
    let one = |pad| [Some(pad), None, None, None];
    // A pad that comes with a worn stick past the line, and stays there.
    let drift = PadState { right_x: 0.3, left_y: -0.28, ..rest };
    assert_eq!(motion.activity(&one(drift), &ps), None);
    for _ in 0..50 {
        assert_eq!(motion.activity(&one(PadState { right_x: 0.34, ..drift }), &ps), None);
    }
    // A button, once; held, nothing more.
    let cross = PadState { buttons: A, ..drift };
    assert_eq!(motion.activity(&one(cross), &ps), Some(LastInput::PlayStationPad));
    assert_eq!(motion.activity(&one(cross), &ps), None);
    // A trigger floored and held: once.
    let floored = PadState { right_trigger: 1.0, ..drift };
    assert_eq!(motion.activity(&one(floored), &ps), Some(LastInput::PlayStationPad));
    assert_eq!(motion.activity(&one(floored), &ps), None);
    // Steering while it is held does tell.
    let steered = PadState { left_x: -0.6, ..floored };
    assert_eq!(motion.activity(&one(steered), &ps), Some(LastInput::PlayStationPad));
    // An Xbox pad beside it; a PlayStation one goes first.
    let mut host = one(steered);
    host[1] = Some(rest);
    assert_eq!(motion.activity(&host, &ps), None);
    host[1] = Some(PadState { buttons: B, ..rest });
    assert_eq!(motion.activity(&host, &ps), Some(LastInput::Pad));
    host[1] = Some(rest);
    assert_eq!(motion.activity(&host, &ps), None);
    host[1] = Some(PadState { buttons: B, ..rest });
    host[0] = Some(PadState { buttons: A, ..steered });
    assert_eq!(motion.activity(&host, &ps), Some(LastInput::PlayStationPad));
    // A pad gone and back starts at its rest again.
    assert_eq!(motion.activity(&[None; PADS], &ps), None);
    assert_eq!(motion.activity(&one(steered), &ps), None);
}

#[cfg(test)]
#[test]
fn prompts_follow_a_key_newly_pressed_not_one_held_or_a_system_key() {
    let key = |virtual_key| KeyState { virtual_key, ..Default::default() };
    let mut held = [0; 4];
    assert!(new_key(&mut held, &[key(b'W')]));
    assert!(!new_key(&mut held, &[key(b'W')]), "held");
    assert!(new_key(&mut held, &[key(b'W'), key(0x20)]));
    assert!(!new_key(&mut held, &[]));
    // Alt-Tab, the Windows key, Print Screen, volume and media keys, and the
    // gamepad keys Windows names: a keyboard is not in the hands for them.
    for system in [0xA4, 0xA5, 0x5B, 0x5C, 0x5D, 0x2C, 0xAD, 0xAE, 0xAF, 0xB3, 0x88, 0x8F, 0xC3, 0xC4, 0xDA, 0xE7, 0xFF] {
        assert!(!new_key(&mut held, &[key(system)]), "{system:#x}");
        assert!(!new_key(&mut held, &[]));
    }
    // But with one of them held, a key does tell; and every other key does.
    assert!(!new_key(&mut held, &[key(0xA4)]));
    assert!(new_key(&mut held, &[key(0xA4), key(b'C')]));
    for other in (0x08..=0xFEu8).filter(|&vk| says_keyboard(vk)) {
        assert!(!new_key(&mut held, &[]));
        assert!(new_key(&mut held, &[key(other)]), "{other:#x}");
    }
    assert!(says_keyboard(0x1B) && says_keyboard(0x79) && says_keyboard(0xA0) && says_keyboard(0xA2));
}

#[cfg(test)]
#[test]
fn prompts_follow_a_hand_on_the_mouse_not_its_jitter() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut mouse = MouseMotion::default();
    // A sensor's jitter and a knock on the desk: a few counts, now and then.
    for i in 0..200 {
        assert!(!mouse.add(if i % 3 == 0 { 3 } else { 2 }, 1, at(i * 40)), "{i}");
    }
    assert!(!mouse.add(55, 1, at(9000)), "one knock");
    assert!(!mouse.add(0, 0, at(9001)));
    // One hard knock is one packet, however many counts.
    assert!(!MouseMotion::default().add(200, 1, at(9000)));
    // A hand: counts in packet after packet, within the window.
    let mut mouse = MouseMotion::default();
    let told: Vec<bool> = (0..8).map(|i| mouse.add(15, 1, at(10_000 + i))).collect();
    assert_eq!(told, [false, false, false, true, false, false, false, true]);
    // Slow, past the window: each window starts over.
    let mut mouse = MouseMotion::default();
    assert!((0..20).all(|i| !mouse.add(20, 1, at(20_000 + i * 400))));
    // Read together or one by one, the same packets tell the same.
    for packets in 1..=8u32 {
        for each in [2, 10, 15, 40, 200] {
            let mut single = MouseMotion::default();
            let one_by_one = (0..packets).any(|_| single.add(each, 1, at(30_000)));
            assert_eq!(MouseMotion::default().add(each * packets, packets, at(30_000)), one_by_one, "{packets} of {each}");
        }
    }
}

/// Whether the keyboard and mouse are what the player uses now, as the
/// prompts tell it: the motors then stop ([`PadAside`]) until a pad is
/// pressed or moved again.
pub(crate) fn keyboard_in_use() -> bool {
    last_input() == Some(LastInput::KeyboardMouse)
}

/// Whether the PlayStation pad is not the one in use: the keyboard and mouse,
/// or another pad that is still connected, was used last. It then gives
/// nothing back (no haptics, trigger resistance or speaker) until it is
/// pressed or moved again.
#[cfg(not(test))]
pub(crate) fn playstation_aside() -> bool {
    playstation_aside_of(last_input(), HOST_OTHER_PAD.load(Ordering::Relaxed))
}

/// The tests of the pads and those of the mouse run at the same time.
#[cfg(test)]
pub(crate) fn playstation_aside() -> bool {
    false
}

/// [`playstation_aside`] for the device used last, with another pad
/// connected or not.
fn playstation_aside_of(last: Option<LastInput>, other: bool) -> bool {
    match last {
        Some(LastInput::KeyboardMouse) => true,
        Some(LastInput::Pad) => other,
        Some(LastInput::PlayStationPad) | None => false,
    }
}

#[cfg(test)]
#[test]
fn the_playstation_pad_steps_aside_for_the_keyboard_and_another_pad_in_use() {
    assert!(playstation_aside_of(Some(LastInput::KeyboardMouse), false));
    assert!(playstation_aside_of(Some(LastInput::Pad), true));
    // The other pad gone: the PlayStation pad is all there is.
    assert!(!playstation_aside_of(Some(LastInput::Pad), false));
    assert!(!playstation_aside_of(Some(LastInput::PlayStationPad), true));
    assert!(!playstation_aside_of(None, true));
}

/// Whether an Xbox or other pad, still connected, is the pad used last, also
/// while the keyboard and mouse are used after it. A PlayStation pad that is
/// connected too then has none of the PS5's ways with the title's rumble
/// (`ps5_rumble`, `engine_haptics`): the other pad gets the title's own.
pub(crate) fn other_pad_in_use() -> bool {
    other_pad_in_use_of(LastInput::from_code(LAST_PAD.load(Ordering::Relaxed)), HOST_OTHER_PAD.load(Ordering::Relaxed))
}

/// [`other_pad_in_use`] for the kind of pad used last, with another pad
/// connected or not.
fn other_pad_in_use_of(last_pad: Option<LastInput>, other: bool) -> bool {
    last_pad == Some(LastInput::Pad) && other
}

#[cfg(test)]
#[test]
fn the_ps5_ways_step_aside_while_another_pad_is_in_hand() {
    assert!(other_pad_in_use_of(Some(LastInput::Pad), true));
    // The other pad gone, the PlayStation pad used, or nothing used yet.
    assert!(!other_pad_in_use_of(Some(LastInput::Pad), false));
    assert!(!other_pad_in_use_of(Some(LastInput::PlayStationPad), true));
    assert!(!other_pad_in_use_of(None, true));
}

/// Whether a pad that is no PlayStation one is connected.
static HOST_OTHER_PAD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A pad of the host's (not the script, not the keyboard) has pressed
/// something since the start.
static HOST_PAD_USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the keys and the mouse press the pad's buttons: with a pad in use beside them too, a hand on each (the weapon
/// wheel held with the one and gone through with the other). Not with the gamepad only.
fn maps_keys() -> bool {
    mouse::controls_mode() != mouse::ControlsMode::Pad
}

/// The keys the title gets of those held: none with the gamepad only (`mouse::pad_only`). Ours have had theirs by then.
fn for_title(keys: Vec<KeyState>) -> Vec<KeyState> {
    if mouse::pad_only() { Vec::new() } else { keys }
}

/// Per host slot: the times the host's state for it changed (its packet
/// number), since the last report.
static HOST_PACKETS: [AtomicU64; PADS] = [const { AtomicU64::new(0) }; PADS];
/// Per host slot: by how much its packet number rose, since the last
/// report (above [`HOST_PACKETS`]: the host's state changed more than once
/// between two polls).
static HOST_PACKET_STEPS: [AtomicU64; PADS] = [const { AtomicU64::new(0) }; PADS];

/// What a read of a host slot with a pad feeds besides its state, for
/// either host source: the counts of its packet number ([`HOST_PACKETS`],
/// [`HOST_PACKET_STEPS`]), a debug line per press and release, and
/// [`HOST_PAD_USED`].
#[derive(Default)]
struct Packets {
    /// The packet number last seen per slot.
    packet: [Option<u32>; PADS],
    /// Per slot, what was down when last read: XInput's button bits, and
    /// above them the two triggers past half way.
    down: [u32; PADS],
}

impl Packets {
    /// A read of `slot`: its packet number (a count of the host state's
    /// changes), what is down (in [`Packets::down`]'s layout), its state.
    fn read(&mut self, slot: usize, packet: u32, down: u32, pad: &PadState) {
        let steps = self.packet[slot].map_or(0, |before| packet.wrapping_sub(before));
        if self.packet[slot] != Some(packet) {
            self.packet[slot] = Some(packet);
            stats::host_packet(slot, steps);
        }
        // A line per press and release, with the log's own time: beside
        // the kernel's time for the same event (`evtest` on the pad) it
        // gives the delay below this read.
        if down != self.down[slot] {
            tracing::debug!(
                "input edge: host slot {slot} buttons {:#06x} -> {:#06x}, triggers down (left, right) {:?} -> {:?}, \
                 packet number up {steps}",
                self.down[slot] & 0xffff,
                down & 0xffff,
                (self.down[slot] >> 16 & 1, self.down[slot] >> 17 & 1),
                (down >> 16 & 1, down >> 17 & 1),
            );
            self.down[slot] = down;
        }
        if !HOST_PAD_USED.load(Ordering::Relaxed) && pad.pressed() {
            HOST_PAD_USED.store(true, Ordering::Relaxed);
            tracing::debug!(slot, "input: first activity on a host pad");
        }
    }

    /// `slot` was found empty: the next pad there starts a count of its own.
    fn gone(&mut self, slot: usize) {
        self.packet[slot] = None;
    }
}

/// One key held down: scan code (0xE0xx when extended), character, key.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct KeyState {
    scan_code: u32,
    code_point: u32,
    virtual_key: u8,
    dead_key: bool,
}

const _: () = assert!(size_of::<KeyState>() == 12 && size_of::<PadState>() == 28);

/// The host's input.
trait Source: Send {
    /// The pad in host slot `slot`, `None` when the slot is empty.
    fn pad(&mut self, slot: usize) -> Option<PadState>;
    /// Whether the pad last read in host slot `slot` is a PlayStation one.
    fn pad_is_playstation(&self, _slot: usize) -> bool {
        false
    }
    /// Whether a script or a tape plays the pads: the player's hands are not
    /// on them, and the prompts do not follow them.
    fn played(&self) -> bool {
        false
    }
    /// Keys held down; none while the title's window lacks focus.
    fn keys(&mut self) -> Vec<KeyState>;
    /// What sets a pad's motor speeds on the host (slot; low frequency,
    /// left; high frequency, right). Apart from the source: the host's call
    /// can block, and must not hold up the readings.
    fn rumbler(&self) -> Rumbler;
}

type Rumbler = Box<dyn FnMut(usize, u16, u16) + Send>;

fn fallback(keys: &[KeyState]) -> PadState {
    if mouse::mnk_enabled() {
        return mouse::mnk_pad(keys);
    }
    let on = |vk: u8| {
        if keys.iter().any(|k| k.virtual_key == vk) {
            1.0
        } else {
            0.0
        }
    };
    PadState {
        buttons: FALLBACK_BUTTONS
            .iter()
            .filter(|(vk, _)| on(*vk) != 0.0)
            .fold(0, |all, (_, bit)| all | bit),
        left_trigger: on(b'Z'),
        right_trigger: on(b'C'),
        left_x: on(b'D') - on(b'A'),
        left_y: on(b'W') - on(b'S'),
        right_x: on(b'L') - on(b'J'),
        right_y: on(b'I') - on(b'K'),
    }
}

/// A script's push on the right stick (`leonida.look`, the Lua mods), the
/// two axes' bits; zero is none.
static SCRIPTED_LOOK: AtomicU64 = AtomicU64::new(0);

/// Sets the script's push on the right stick, each axis in -1..=1 (what is
/// not a number is 0); `(0, 0)` ends it.
pub fn set_scripted_look(x: f32, y: f32) {
    let axis = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
    let bits = u64::from(axis(x).to_bits()) | (u64::from(axis(y).to_bits()) << 32);
    SCRIPTED_LOOK.store(bits, Ordering::Relaxed);
}

/// The script's push, none while the title's input is blocked.
fn scripted_look(blocked: bool) -> (f32, f32) {
    if blocked {
        return (0.0, 0.0);
    }
    let bits = SCRIPTED_LOOK.load(Ordering::Relaxed);
    (f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32))
}

/// A pad with a script's push added to its right stick.
fn with_look(mut pad: PadState, (x, y): (f32, f32)) -> PadState {
    if x != 0.0 || y != 0.0 {
        pad.right_x = (pad.right_x + x).clamp(-1.0, 1.0);
        pad.right_y = (pad.right_y + y).clamp(-1.0, 1.0);
    }
    pad
}

/// A push of our own on the left stick, forward, as an f32's bits: the smallest step, which keeps the title's idle camera
/// away while F1 measures (`crate::settings::tune`).
static STEP: AtomicU32 = AtomicU32::new(0);

/// Our window is in front.
pub(crate) fn in_front() -> bool {
    host::focused()
}

/// Sets that push; 0 ends it.
pub(crate) fn set_step(forward: f32) {
    STEP.store(forward.to_bits(), Ordering::Relaxed);
}

/// A pad with that push, where the player does not move the stick.
fn with_step(mut pad: PadState, forward: f32) -> PadState {
    if forward != 0.0 && pad.left_x.abs().max(pad.left_y.abs()) < forward.abs() {
        pad.left_y = forward;
    }
    pad
}

#[cfg(test)]
#[test]
fn a_step_of_ours_gives_way_to_the_players() {
    let pad = |left_x, left_y| PadState { left_x, left_y, ..Default::default() };
    assert_eq!(with_step(pad(0.05, 0.0), 0.35).left_y, 0.35);
    assert_eq!(with_step(pad(0.05, 0.0), 0.0).left_y, 0.0);
    assert_eq!(with_step(pad(0.9, 0.1), -0.35).left_y, 0.1);
}

/// A pad with the keyboard's stand-in state on top: its buttons added, and
/// a trigger the keys drive taking the keys' value while held, and each stick
/// the one pushed further, the pad's own or that of the keys and the mouse.
/// Unless the player chose the keyboard, the pad's goes first as soon as it is
/// pushed: programs that make a mouse or keys of a stick move with it.
fn with_keys(pad: PadState, keys: &PadState) -> PadState {
    let or = |pad: f32, key: f32| if key != 0.0 { key } else { pad };
    let first = if mouse::controls_mode() == mouse::ControlsMode::Mnk { f32::INFINITY } else { both::PUSHED };
    let further = |pad: (f32, f32), keys: (f32, f32)| {
        let pushed = pad.0.hypot(pad.1);
        if pushed > first || pushed > keys.0.hypot(keys.1) { pad } else { keys }
    };
    let (left_x, left_y) = further((pad.left_x, pad.left_y), (keys.left_x, keys.left_y));
    let (right_x, right_y) = further((pad.right_x, pad.right_y), (keys.right_x, keys.right_y));
    PadState {
        buttons: pad.buttons | keys.buttons,
        left_trigger: or(pad.left_trigger, keys.left_trigger),
        right_trigger: or(pad.right_trigger, keys.right_trigger),
        left_x,
        left_y,
        right_x,
        right_y,
    }
}

/// `made` ([`with_keys`]) while the keyboard's gas eases (`mouse::gas_ramped`): the trigger is the one
/// pressed further, the pad's own or the key's.
fn with_ramped_gas(mut made: PadState, pad: &PadState, ramped: bool) -> PadState {
    if ramped {
        made.right_trigger = made.right_trigger.max(pad.right_trigger);
    }
    made
}

#[cfg(test)]
#[test]
fn only_a_ramped_gas_shares_its_pressure_with_the_pad() {
    let pad = PadState { left_trigger: 0.8, right_trigger: 0.9, ..Default::default() };
    let keys = PadState { left_trigger: 0.2, right_trigger: 0.3, ..Default::default() };
    let made = |ramped| with_ramped_gas(with_keys(pad, &keys), &pad, ramped);
    assert_eq!((made(false).left_trigger, made(false).right_trigger), (0.2, 0.3));
    assert_eq!((made(true).left_trigger, made(true).right_trigger), (0.2, 0.9));
}

/// The performance panel's key, F3 or the player's (`leonida_gpu::overlay::perf`):
/// each press shows the next size or hides the panel.
/// The title is not given the key; the menu is, while a key is chosen there.
fn perf_key(mut keys: Vec<KeyState>) -> Vec<KeyState> {
    let panel = mouse::panel_key();
    // (The panel also reads the key itself now and then, for when the title does not poll.)
    leonida_gpu::overlay::perf::key(panel != 0 && keys.iter().any(|k| k.virtual_key == panel));
    if panel != 0 && !mouse::capturing_rebind() {
        keys.retain(|k| k.virtual_key != panel);
    }
    keys
}

/// The performance alerts' key (`leonida_gpu::overlay::advisor::hotkey`):
/// a press puts the alert shown away for the rest of the session, or with
/// `perf_alerts = always` hides and shows the line. The title keeps the key
/// when the press did nothing (the option off, or no alert shown), and F1's
/// menu hears it first.
pub(crate) const ALERT_KEY: u8 = 0x7A;

fn alert_key(mut keys: Vec<KeyState>) -> Vec<KeyState> {
    static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let held = keys.iter().any(|k| k.virtual_key == ALERT_KEY);
    if HELD.swap(held, Ordering::Relaxed) != held && held {
        TAKEN.store(leonida_gpu::overlay::advisor::hotkey(), Ordering::Relaxed);
    }
    if held && TAKEN.load(Ordering::Relaxed) {
        keys.retain(|k| k.virtual_key != ALERT_KEY);
    }
    keys
}

#[test]
fn the_alert_key_is_the_one_the_alerts_name_and_the_titles_with_nothing_shown() {
    let name = leonida_menu::input::function_name(ALERT_KEY);
    assert_eq!(name.as_deref(), Some(leonida_gpu::overlay::advisor::DISMISS_KEY));
    let key = |virtual_key| KeyState { scan_code: 0, code_point: 0, virtual_key, dead_key: false };
    let kept = alert_key(vec![key(ALERT_KEY), key(b'W')]);
    assert_eq!(kept.iter().map(|k| k.virtual_key).collect::<Vec<_>>(), [ALERT_KEY, b'W']);
    assert_eq!(alert_key(Vec::new()).len(), 0);
}

/// The diagnostics keys: F7 (frame capture), F8 (pass recorder).
#[cfg(any(test, feature = "diagnostics"))]
const RECORD_KEYS: [u8; 2] = [0x76, 0x77];

/// The keys left once the diagnostics keys in use (`taken`, in the order
/// of [`RECORD_KEYS`]) are taken out.
#[cfg(any(test, feature = "diagnostics"))]
fn without_record_keys(mut keys: Vec<KeyState>, taken: [bool; 2]) -> Vec<KeyState> {
    keys.retain(|k| !RECORD_KEYS.iter().zip(taken).any(|(&key, taken)| taken && k.virtual_key == key));
    keys
}

/// Which diagnostics keys are in use, in the order of [`RECORD_KEYS`]:
/// F7 while frames are captured, F8 while the pass recorder is on.
#[cfg(any(test, feature = "diagnostics"))]
fn record_keys_taken() -> [bool; 2] {
    #[cfg(feature = "diagnostics")]
    let recorder = leonida_gpu::passrec::on();
    #[cfg(not(feature = "diagnostics"))]
    let recorder = false;
    [leonida_gpu::capture::on(), recorder]
}

/// Diagnostics: F7, while frames are captured (`LEONIDA_CAPTURE`,
/// `leonida_gpu::capture::on`), captures the next frame with its targets
/// (`leonida_gpu::capture::key`); F8, while the pass recorder is on
/// (`leonida_gpu::passrec`), starts or stops its continuous recording. The
/// title and the settings menu are not given a key taken here; a key not
/// in use stays theirs (F7 also switches the first-person view).
#[cfg(feature = "diagnostics")]
fn record_keys(keys: Vec<KeyState>) -> Vec<KeyState> {
    static HELD: [std::sync::atomic::AtomicBool; 2] = [const { std::sync::atomic::AtomicBool::new(false) }; 2];
    let taken = record_keys_taken();
    for (i, key) in RECORD_KEYS.into_iter().enumerate() {
        if !taken[i] {
            continue;
        }
        let held = keys.iter().any(|k| k.virtual_key == key);
        if HELD[i].swap(held, Ordering::Relaxed) != held && held {
            if i == 0 {
                leonida_gpu::capture::key();
            } else {
                leonida_gpu::passrec::key();
            }
        }
    }
    without_record_keys(keys, taken)
}

/// Extracts the settings-menu action bitmask, digital gamepad button bitmask
/// (excluding analog stick/trigger axes), and raw keyboard virtual keys for
/// a single poll.
fn menu_poll_state(pads: &[Option<PadState>; PADS], keys: &[KeyState]) -> (u32, u32, Vec<u8>) {
    use crate::settings as menu;
    // Virtual keys: the arrows, Enter, Escape,
    // Tab, Page Up, Page Down, Q and E (the menu's tabs), Space and F
    // (back to the default: the row, the tab), and C held (the picture
    // without its style).
    const KEYS: [(u8, u32); 14] = [
        (0x26, menu::UP),
        (0x28, menu::DOWN),
        (0x25, menu::LEFT),
        (0x27, menu::RIGHT),
        (0x0D, menu::CONFIRM),
        (0x1B, menu::BACK),
        (0x09, menu::NEXT_PAGE),
        (0x21, menu::PREV_PAGE),
        (0x22, menu::NEXT_PAGE),
        (0x51, menu::PREV_PAGE),
        (0x45, menu::NEXT_PAGE),
        (0x20, menu::RESET),
        (0x46, menu::RESET_ALL),
        (0x43, menu::COMPARE),
    ];
    const BUTTONS: [(u32, u32); 10] = [
        (UP, menu::UP),
        (DOWN, menu::DOWN),
        (LEFT, menu::LEFT),
        (RIGHT, menu::RIGHT),
        (A, menu::CONFIRM),
        (B, menu::BACK),
        (LEFT_SHOULDER, menu::PREV_PAGE),
        (RIGHT_SHOULDER, menu::NEXT_PAGE),
        (X, menu::RESET),
        (Y, menu::RESET_ALL),
    ];
    let mut held = KEYS
        .iter()
        .filter(|(vk, _)| keys.iter().any(|k| k.virtual_key == *vk))
        .fold(0, |all, (_, action)| all | action);
    // (F1, unless the player chose another.)
    let toggle = mouse::menu_key();
    if keys.iter().any(|k| k.virtual_key == toggle) {
        held |= menu::TOGGLE;
    }
    // (F7, unless the player chose another; 0 for none is no key held.)
    let first_person = mouse::first_person_key();
    if keys.iter().any(|k| k.virtual_key == first_person) {
        held |= menu::FIRST_PERSON;
    }
    for pad in pads.iter().flatten() {
        // Controller toggle for the settings menu (Issue #32): View + Menu
        // (Back+Start / Create+Options) or LB + RB + View. Not RB with the
        // d-pad (players reported it switches the character in game).
        if opening_chord(pad.buttons) != 0 {
            held |= menu::TOGGLE;
        }
        held |= BUTTONS.iter().filter(|(bit, _)| pad.buttons & bit != 0).fold(0, |all, (_, action)| all | action);
        if pad.left_trigger > 0.5 {
            held |= menu::COMPARE;
        }
        // The left stick as a d-pad.
        for (on, action) in [(pad.left_y > 0.5, menu::UP), (pad.left_y < -0.5, menu::DOWN), (pad.left_x < -0.5, menu::LEFT), (pad.left_x > 0.5, menu::RIGHT)] {
            if on {
                held |= action;
            }
        }
    }
    let raw_vks: Vec<u8> = keys.iter().map(|k| k.virtual_key).collect();
    let pad_buttons = pads.iter().flatten().fold(0u32, |all, p| all | p.buttons);
    (held, pad_buttons, raw_vks)
}

/// What Frame Warp's predictor reads at each poll (`leonida_gpu::framewarp`):
/// whether our menu takes the input, the seat, the view, whether the title
/// takes camera input at all, and the right stick of the pad that turns it
/// most. Adapted from skuza-oss/vodka (`modules/gameinput.rs`),
/// GPL-3.0-or-later.
fn frame_warp_input(pads: &[Option<PadState>; PADS], blocked: bool) {
    use leonida_gpu::framewarp;
    framewarp::set_menu_locked(blocked);
    if !framewarp::active() {
        return;
    }
    framewarp::set_vehicle(!matches!(crate::vehicle::seat(), crate::vehicle::Seat::None));
    framewarp::set_first_person(crate::firstperson::on());
    if crate::mousehook::active() {
        framewarp::set_look_locked(!crate::mousehook::camera_asked_lately());
    }
    let stick = pads
        .iter()
        .flatten()
        .map(|p| (p.right_x, p.right_y))
        .max_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)))
        .unwrap_or_default();
    framewarp::record_stick(stick.0, stick.1);
}

/// The settings menu's share of a poll (`crate::settings`): the actions
/// held on the host's pads and keyboard. While the menu takes the input
/// the title gets pads at rest and no keys.
fn menu_input(pads: &[Option<PadState>; PADS], keys: &[KeyState]) -> bool {
    use crate::settings as menu;
    let (held, pad_buttons, raw_vks) = menu_poll_state(pads, keys);
    let pad_pressed = pads.iter().flatten().any(PadState::pressed);
    if pad_pressed || !keys.is_empty() {
        menu::from_pad(pad_pressed && keys.is_empty());
    }
    menu::input_with_state(held, pad_buttons, &raw_vks)
}

#[cfg(test)]
#[test]
fn the_menu_opens_on_f1_and_its_pad_chords_not_rb_with_the_d_pad() {
    use crate::settings as menu;
    let key = |vk| KeyState {
        scan_code: 0,
        code_point: 0,
        virtual_key: vk,
        dead_key: false,
    };
    let pad = |buttons| {
        [
            Some(PadState {
                buttons,
                ..Default::default()
            }),
            None,
            None,
            None,
        ]
    };
    assert_eq!(
        menu_poll_state(&[None; PADS], &[key(0x70)]).0,
        menu::TOGGLE,
        "F1"
    );
    assert_eq!(
        menu_poll_state(&[None; PADS], &[key(0x79)]).0,
        0,
        "F10 opens nothing"
    );
    assert_eq!(
        menu_poll_state(&[None; PADS], &[key(0x72)]).0,
        0,
        "F3 is the panel's"
    );
    assert_eq!(
        menu_poll_state(&[None; PADS], &[key(0x78)]).0,
        0,
        "F9 is nobody's"
    );
    assert_eq!(menu_poll_state(&[None; PADS], &[key(0x43)]).0, menu::COMPARE, "C");
    let mut trigger = pad(0);
    trigger[0].as_mut().unwrap().left_trigger = 0.8;
    assert_eq!(menu_poll_state(&trigger, &[]).0, menu::COMPARE, "LT");
    // RB with the d-pad (players reported it switches the character in
    // game) is the title's: no toggle, in game or in the open menu (the
    // next tab and a change of the row there).
    let (held, buttons, _) = menu_poll_state(&pad(RIGHT_SHOULDER | RIGHT), &[]);
    assert_eq!((held, buttons), (menu::NEXT_PAGE | menu::RIGHT, RIGHT_SHOULDER | RIGHT));
    assert_eq!(menu_poll_state(&pad(RIGHT_SHOULDER | LEFT), &[]).0, menu::NEXT_PAGE | menu::LEFT);
    assert_eq!(
        menu_poll_state(&pad(RIGHT_SHOULDER), &[]).0,
        menu::NEXT_PAGE
    );
    assert_eq!(menu_poll_state(&pad(RIGHT), &[]).0, menu::RIGHT);
    assert_eq!(
        menu_poll_state(&pad(VIEW | MENU), &[]).0,
        menu::TOGGLE,
        "View + Menu"
    );
    let (held, buttons, _) = menu_poll_state(&pad(LEFT_SHOULDER | RIGHT_SHOULDER | VIEW), &[]);
    assert_eq!(held & menu::TOGGLE, menu::TOGGLE, "LB + RB + View");
    assert_eq!(opening_chord(buttons), LEFT_SHOULDER | RIGHT_SHOULDER | VIEW, "held until let go");
    // Only the chord that opened it: LB and RB held to aim are not kept with View + Menu.
    let both = LEFT_SHOULDER | RIGHT_SHOULDER | VIEW | MENU;
    assert_eq!(opening_chord(both), both, "both chords held: both kept");
    assert_eq!(opening_chord(LEFT_SHOULDER | VIEW | MENU | A), VIEW | MENU);
    assert_eq!(opening_chord(RIGHT_SHOULDER | VIEW | MENU), VIEW | MENU);
    // The trainer's chord (LB + RB, then Menu) and parts of ours open nothing here.
    for buttons in [LEFT_SHOULDER | RIGHT_SHOULDER | MENU, VIEW, MENU, LEFT_SHOULDER | RIGHT_SHOULDER, RIGHT_SHOULDER | VIEW] {
        assert_eq!(menu_poll_state(&pad(buttons), &[]).0 & menu::TOGGLE, 0, "{buttons:#x}");
    }
    assert_eq!((CHORD_VIEW_MENU | CHORD_BUMPERS_VIEW) & (UP | DOWN | LEFT | RIGHT), 0, "no d-pad in the chords");
}

#[cfg(test)]
#[test]
fn menu_poll_state_boundary_between_analog_drift_and_digital_close_button() {
    use crate::settings as menu;
    use std::time::{Duration, Instant};

    let t0 = Instant::now();
    let t1 = t0 + Duration::from_millis(20);

    // Analog drift above the old 0.25 PadState::pressed() threshold (and up to
    // the 0.5 stick-to-direction boundary) must not hold title input after the
    // digital close button releases, while the held digital close button itself
    // remains swallowed until release (#1254).
    let drifting_close = PadState {
        buttons: B,
        left_x: 0.35,
        right_y: -0.35,
        left_trigger: 0.35,
        ..Default::default()
    };
    assert!(drifting_close.pressed());
    let pads_closing = [Some(drifting_close), None, None, None];
    let (held_close, btns_close, vks_close) = menu_poll_state(&pads_closing, &[]);
    assert_eq!(held_close, menu::BACK);
    assert_eq!(btns_close, B);
    let sw = menu::Swallow::start(held_close, btns_close, &vks_close, t0);
    // Digital close button still held: stays swallowed.
    assert!(sw.active(held_close, btns_close, &vks_close, t1));

    // Release B while keeping analog drift above 0.25: PadState::pressed() is
    // still true, but menu_poll_state emits no action or digital button, so
    // swallow ends immediately.
    let drifting_idle = PadState {
        buttons: 0,
        ..drifting_close
    };
    assert!(drifting_idle.pressed());
    let (held_drift, btns_drift, vks_drift) = menu_poll_state(&[Some(drifting_idle), None, None, None], &[]);
    assert_eq!((held_drift, btns_drift), (0, 0));
    assert!(!sw.active(held_drift, btns_drift, &vks_drift, t1));

    // Exact 0.5 boundary still emits no direction; above 0.5 maps to RIGHT
    // without setting pad_buttons, and does not keep a B-close swallow active.
    let at_half = PadState { left_x: 0.5, ..Default::default() };
    assert!(at_half.pressed());
    assert_eq!(menu_poll_state(&[Some(at_half), None, None, None], &[]).0, 0);

    let past_half = PadState { left_x: 0.55, ..Default::default() };
    let (held_past, btns_past, vks_past) = menu_poll_state(&[Some(past_half), None, None, None], &[]);
    assert_eq!((held_past, btns_past), (menu::RIGHT, 0));
    assert!(!sw.active(held_past, btns_past, &vks_past, t1));

    // Even if the stick was deflected past 0.5 at the moment of close, the
    // swallow still clears cleanly at SWALLOW_MAX.
    let held_past_close = PadState { buttons: B, left_x: 0.55, ..Default::default() };
    let (h, b, v) = menu_poll_state(&[Some(held_past_close), None, None, None], &[]);
    assert_eq!((h, b), (menu::BACK | menu::RIGHT, B));
    let sw_deflected = menu::Swallow::start(h, b, &v, t0);
    assert!(sw_deflected.active(held_past, btns_past, &vks_past, t1));
    assert!(!sw_deflected.active(held_past, btns_past, &vks_past, t0 + menu::SWALLOW_MAX));

    // Controller close chord (View+Menu) with analog drift stays swallowed
    // across a slow (~1 s) hold while either chord button is held, then
    // releases despite ongoing drift (or at SWALLOW_MAX if held past the cap).
    let chord_close = PadState { buttons: VIEW | MENU, left_x: 0.35, ..Default::default() };
    let (ch, cb, cv) = menu_poll_state(&[Some(chord_close), None, None, None], &[]);
    assert_eq!((ch, cb), (menu::TOGGLE, VIEW | MENU));
    let sw_chord = menu::Swallow::start(ch, cb, &cv, t0);
    let at_1s = t0 + Duration::from_secs(1);
    assert!(sw_chord.active(ch, cb, &cv, at_1s));
    let view_only = PadState { buttons: VIEW, left_x: 0.35, ..Default::default() };
    let (vh, vb, vv) = menu_poll_state(&[Some(view_only), None, None, None], &[]);
    assert!(sw_chord.active(vh, vb, &vv, at_1s));
    let menu_only = PadState { buttons: MENU, left_x: 0.35, ..Default::default() };
    let (mh, mb, mv) = menu_poll_state(&[Some(menu_only), None, None, None], &[]);
    assert!(sw_chord.active(mh, mb, &mv, at_1s));
    assert!(!sw_chord.active(held_drift, btns_drift, &vks_drift, at_1s + Duration::from_millis(50)));
    assert!(!sw_chord.active(ch, cb, &cv, t0 + menu::SWALLOW_MAX));
}

#[cfg(test)]
#[test]
fn f7_switches_first_person_unless_frame_capture_is_on() {
    use crate::settings as menu;
    let key = |virtual_key| KeyState { virtual_key, ..Default::default() };
    let first_person = |keys: Vec<KeyState>| menu_poll_state(&[None; PADS], &keys).0 & menu::FIRST_PERSON;
    // No capture folder, recorder off: F7 and F8 are left alone, and F7
    // reaches the first-person switch.
    let kept = without_record_keys(vec![key(0x76), key(0x77), key(b'W')], [false, false]);
    assert_eq!(kept.iter().map(|k| k.virtual_key).collect::<Vec<_>>(), [0x76, 0x77, b'W']);
    assert_eq!(first_person(kept), menu::FIRST_PERSON);
    // Capturing: F7 is the capture key's alone.
    let kept = without_record_keys(vec![key(0x76), key(0x77), key(b'W')], [true, false]);
    assert_eq!(kept.iter().map(|k| k.virtual_key).collect::<Vec<_>>(), [0x77, b'W']);
    assert_eq!(first_person(kept), 0);
    // Recorder on: only F8 is taken.
    let kept = without_record_keys(vec![key(0x76), key(0x77)], [false, true]);
    assert_eq!(kept.iter().map(|k| k.virtual_key).collect::<Vec<_>>(), [0x76]);
    // What record_keys takes: F7 only with a capture folder, so with
    // LEONIDA_CAPTURE unset (as in CI) F7 reaches the first-person switch.
    let capturing = std::env::var_os("LEONIDA_CAPTURE").is_some();
    assert_eq!(record_keys_taken()[0], capturing);
    if !capturing {
        assert_eq!(first_person(without_record_keys(vec![key(0x76)], record_keys_taken())), menu::FIRST_PERSON);
    }
}

#[repr(C)]
struct Table<const N: usize>([*const (); N]);
// SAFETY: function addresses only.
unsafe impl<const N: usize> Sync for Table<N> {}

/// The input object; one per hub.
#[repr(C)]
pub struct Object {
    vtable: &'static Table<22>,
    hub: *const Hub,
}

#[repr(C)]
pub struct Device {
    vtable: &'static Table<21>,
    hub: *const Hub,
    index: usize,
    info: DeviceInfo,
}

/// What a device says about itself. The title reads `id` (+0x20); the rest
/// follows the public layout and is zero where we have nothing to say.
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)] // read by title code
struct DeviceInfo {
    size: u32,
    vendor: u16,
    product: u16,
    revision: u16,
    interface: u8,
    collection: u8,
    usage: [u16; 2],
    versions: [u16; 8],
    id: [u8; 32],
    root_id: [u8; 32],
    family: i32,
    capabilities: u32,
    supported_input: u32,
    rumble_motors: u32,
    /// Counts and optional detail pointers.
    rest: [u64; 26],
}

const _: () = assert!(std::mem::offset_of!(DeviceInfo, id) == 0x20);

fn kind(index: usize) -> u32 {
    if index == KEYBOARD {
        KEYBOARD_KIND
    } else {
        GAMEPAD_KIND
    }
}

impl Device {
    fn new(index: usize) -> Device {
        let mut id = [0; 32];
        id[..7].copy_from_slice(b"leonida");
        id[31] = index as u8 + 1;
        let info = DeviceInfo {
            size: size_of::<DeviceInfo>() as u32,
            id,
            root_id: id,
            supported_input: kind(index),
            // Low and high frequency, plus trigger motors when DualSense
            // adaptive triggers are not explicitly disabled (allows late-connected
            // PlayStation pads to receive trigger rumble fallback too). The
            // stand-in's device has them for a pad that takes it over
            // (`takeover`; not with `LEONIDA_PAD_DROP_PAUSE=0`).
            rumble_motors: if index < PADS || (index == FALLBACK && grace::switch_on()) {
                if playstation::hooks_enabled() { 0xF } else { 0x3 }
            } else {
                0
            },
            ..Default::default()
        };
        Device {
            vtable: &DEVICE,
            hub: std::ptr::null(),
            index,
            info,
        }
    }

    fn hub(&self) -> &'static Hub {
        // SAFETY: set by `Hub::new`; hubs are never freed.
        unsafe { &*self.hub }
    }
}

#[derive(PartialEq)]
enum Value {
    Pad(PadState),
    Keys(Vec<KeyState>),
}

#[repr(C)]
pub struct Reading {
    vtable: &'static Table<25>,
    refs: AtomicU32,
    device: *const Device,
    sequence: u64,
    timestamp: u64,
    value: Value,
}

impl Reading {
    fn kind(&self) -> u32 {
        match self.value {
            Value::Pad(_) => GAMEPAD_KIND,
            Value::Keys(_) => KEYBOARD_KIND,
        }
    }
}

/// A counted reference to a reading.
struct Ref(NonNull<Reading>);

impl Ref {
    fn new(reading: Reading) -> Ref {
        Ref(NonNull::from(Box::leak(Box::new(reading))))
    }

    /// Another reference, for the title.
    fn share(&self) -> *const Reading {
        reading_add_ref(self.0.as_ptr());
        self.0.as_ptr()
    }
}

impl Deref for Ref {
    type Target = Reading;
    fn deref(&self) -> &Reading {
        // SAFETY: we hold a reference, so it is alive.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for Ref {
    fn drop(&mut self) {
        reading_release(self.0.as_ptr());
    }
}

type DeviceCallback = extern "system" fn(u64, *mut c_void, *const Device, u64, u32, u32);

#[derive(Clone, Copy)]
struct Registration {
    token: u64,
    /// One device's address, or 0 for any.
    device: usize,
    kind: u32,
    status: u32,
    context: usize,
    callback: DeviceCallback,
}

impl Registration {
    fn matches(&self, devices: &[Device; DEVICES], index: usize) -> bool {
        kind(index) & self.kind != 0
            && (self.device == 0 || self.device == &devices[index] as *const Device as usize)
    }

    fn event(&self, device: usize, timestamp: u64, current: u32, previous: u32) -> Event {
        Event {
            registration: *self,
            device,
            timestamp,
            current,
            previous,
        }
    }
}

struct Event {
    registration: Registration,
    device: usize,
    timestamp: u64,
    current: u32,
    previous: u32,
}

#[derive(Default)]
struct Slot {
    connected: bool,
    sequence: u64,
    history: VecDeque<Ref>,
}

struct State {
    mapped: bool,
    both: both::Both,
    grace: grace::Grace,
    drop_pause: drop_pause::DropPause,
    takeover: takeover::Takeover,
    taps: [taps::Taps; FALLBACK + 1],
    pad_taps: [taps::PadTaps; FALLBACK + 1],
    slots: [Slot; DEVICES],
    callbacks: Vec<Registration>,
    /// Asynchronous enumerations, delivered by the next poll.
    pending: Vec<Event>,
    /// Device callbacks running now: token and thread.
    running: Vec<(u64, ThreadId)>,
}

pub struct Hub {
    object: Object,
    devices: [Device; DEVICES],
    /// Apart from the state: XInput can be slow, and the title reads
    /// readings every frame.
    source: Mutex<Box<dyn Source>>,
    /// Sets motor speeds on the host; taken by the rumble thread alone.
    rumbler: Mutex<Rumbler>,
    /// The motor levels the title asked for last on each pad and the rumble
    /// thread has not set yet: [`RUMBLE_SET`], the low motor's level << 16,
    /// the high's.
    rumble: [AtomicU64; PADS],
    /// Per pad device and the stand-in's: the host slot its rumble goes to,
    /// plus one (0: none), published by each poll ([`State::rumble_hosts`])
    /// so that `set_rumble` never waits on the state's lock.
    rumble_to: [AtomicU8; FALLBACK + 1],
    state: Mutex<State>,
    /// A device callback returned.
    returned: Condvar,
    /// The trainer menu's and the settings menu's pad chords, per host pad
    /// ([`TrainerChord`], [`ViewChord`]).
    chords: Mutex<[PadChords; PADS]>,
    /// What outlives a poll of the remapped buttons.
    remaps: Mutex<remap::PadRemaps>,
    /// Whether the trainer menu takes its chord now ([`trainer_takes_its_chord`]).
    trainer_on: fn() -> bool,
}

/// The motors while the keyboard and mouse are in use: stopped once as they
/// take over, then left still; the title's newest request is kept and sent
/// as soon as the pad is touched again.
#[derive(Default)]
struct PadAside {
    aside: bool,
    held: Option<(u16, u16)>,
}

impl PadAside {
    /// What to send now of `asked` (`None`: nothing new), with the keyboard
    /// in use or not.
    fn request(&mut self, keyboard: bool, asked: Option<(u16, u16)>) -> Option<(u16, u16)> {
        if keyboard {
            if asked.is_some() {
                self.held = asked;
            }
            let stop = !self.aside;
            self.aside = true;
            return stop.then_some((0, 0));
        }
        let held = self.held.take();
        if std::mem::take(&mut self.aside) { asked.or(held) } else { asked }
    }
}

#[cfg(test)]
#[test]
fn the_motors_stop_for_the_keyboard_and_come_back_with_the_pad() {
    let mut aside = PadAside::default();
    let (first, newest) = ((0x1234, 0), (0, 0xffff));
    assert_eq!(aside.request(false, Some(first)), Some(first));
    assert_eq!(aside.request(false, None), None);
    // The keyboard takes over: one stop, then nothing while the title asks.
    assert_eq!(aside.request(true, None), Some((0, 0)));
    assert_eq!(aside.request(true, Some(first)), None);
    assert_eq!(aside.request(true, Some(newest)), None);
    assert_eq!(aside.request(true, None), None);
    // The pad again: the newest request at once, then as before.
    assert_eq!(aside.request(false, None), Some(newest));
    assert_eq!(aside.request(false, None), None);
    assert_eq!(aside.request(false, Some(first)), Some(first));
    // A request on the very poll the pad comes back is the one sent.
    assert_eq!(aside.request(true, Some(newest)), Some((0, 0)));
    assert_eq!(aside.request(false, Some(first)), Some(first));
    // Nothing asked while the keyboard was in use: nothing to send back.
    assert_eq!(aside.request(true, None), Some((0, 0)));
    assert_eq!(aside.request(false, None), None);
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// SAFETY: the back pointers are set before the hub is shared and never
// change; what changes sits behind the mutex or is atomic.
unsafe impl Send for Hub {}
// SAFETY: as above.
unsafe impl Sync for Hub {}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// Microseconds, the clock of every timestamp we hand out.
fn now() -> u64 {
    START.elapsed().as_micros() as u64
}

impl Hub {
    fn new(source: Box<dyn Source>) -> &'static Hub {
        Hub::with_trainer(source, trainer_takes_its_chord)
    }

    /// A hub whose trainer menu is on when `trainer_on` says so.
    fn with_trainer(source: Box<dyn Source>, trainer_on: fn() -> bool) -> &'static Hub {
        let hub = Box::into_raw(Box::new(Hub {
            object: Object {
                vtable: &INPUT,
                hub: std::ptr::null(),
            },
            devices: std::array::from_fn(Device::new),
            rumbler: Mutex::new(source.rumbler()),
            rumble: [const { AtomicU64::new(0) }; PADS],
            rumble_to: std::array::from_fn(|index| AtomicU8::new(if index < PADS { index as u8 + 1 } else { 0 })),
            source: Mutex::new(source),
            state: Mutex::new(State {
                mapped: true,
                both: Default::default(),
                grace: grace::Grace::new(grace::from_env()),
                drop_pause: Default::default(),
                takeover: Default::default(),
                taps: Default::default(),
                pad_taps: Default::default(),
                slots: Default::default(),
                callbacks: Vec::new(),
                pending: Vec::new(),
                running: Vec::new(),
            }),
            returned: Condvar::new(),
            chords: Mutex::new([PadChords::default(); PADS]),
            remaps: Default::default(),
            trainer_on,
        }));
        // SAFETY: just allocated and never freed; nothing else sees it yet.
        unsafe {
            (*hub).object.hub = hub;
            for device in &mut (*hub).devices {
                device.hub = hub;
            }
            &*hub
        }
    }

    /// A hub over the host's input, polled from now on.
    fn start(source: Box<dyn Source>) -> &'static Hub {
        let hub = Hub::new(source);
        leonida_gpu::on_every_report(stats::report);
        leonida_gpu::queue::on_present(stats::presented);
        hub.poll();
        if let Err(why) = std::thread::Builder::new().spawn(move || {
            leonida_tracy::thread_name("gameinput: poll");
            super::placement::title_thread();
            loop {
                std::thread::sleep(POLL);
                hub.poll();
            }
        }) {
            tracing::warn!("gameinput: could not start poll worker: {why}");
        }
        if let Err(why) = std::thread::Builder::new().spawn(move || {
            leonida_tracy::thread_name("gameinput: rumble");
            let mut aside: [PadAside; PADS] = Default::default();
            loop {
                std::thread::sleep(POLL);
                hub.rumble(&mut aside);
            }
        }) {
            tracing::warn!("gameinput: could not start rumble worker: {why}");
        }
        hub
    }

    /// Sets on the host the motor levels the title asked for since the last
    /// time, the newest per pad; none while the keyboard and mouse are in use.
    fn rumble(&self, aside: &mut [PadAside; PADS]) {
        let keyboard = keyboard_in_use();
        for (slot, (wanted, aside)) in self.rumble.iter().zip(aside).enumerate() {
            let wanted = wanted.swap(0, Ordering::Relaxed);
            let asked = (wanted & RUMBLE_SET != 0).then_some(((wanted >> 16) as u16, wanted as u16));
            if let Some((low, high)) = aside.request(keyboard, asked) {
                (lock(&self.rumbler))(slot, low, high);
            }
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Reads the host once; device callbacks run on the calling thread.
    fn poll(&self) {
        stats::poll_begins();
        let (mut pads, keys, for_menu) = self.read_host(Instant::now());
        seat::sample(crate::vehicle::player_plays);
        #[cfg(feature = "diagnostics")]
        let keys = record_keys(keys);
        let keys = perf_key(keys);
        // Neutralise mapped mouse buttons as well as host keys/pads while
        // the settings overlay owns input.
        let blocked = menu_input(&for_menu, &keys);
        // The alerts' key, once the menu had them all (a key being chosen there is its own).
        let keys = for_title(if blocked { keys } else { alert_key(keys) });
        // The buttons the player gave another press, last: the menus read them as they are.
        let wanted = remap::wanted(crate::vehicle::pad_set);
        lock(&self.remaps).apply(&wanted, &mut pads, !blocked, crate::settings::is_open(), crate::vehicle::player_plays);
        frame_warp_input(&pads, blocked);
        awake::poll(&for_menu, now() / 1000);
        let (events, rumble_to) = {
            let mut state = self.state();
            let events = state.poll(&self.devices, pads, keys, blocked);
            (events, state.rumble_hosts())
        };
        for (to, host) in self.rumble_to.iter().zip(rumble_to) {
            to.store(host.map_or(0, |slot| slot as u8 + 1), Ordering::Relaxed);
        }
        stats::polled();
        self.deliver(events);
    }

    /// The host's pads, as the title is to get them, its keys, and its pads
    /// as the settings menu reads them (View as pressed, not as kept from
    /// the title or handed back: [`ViewChord`]), read at `now`.
    fn read_host(&self, now: Instant) -> ([Option<PadState>; PADS], Vec<KeyState>, [Option<PadState>; PADS]) {
        let asked = Instant::now();
        let mut source = lock(&self.source);
        let wait = asked.elapsed();
        let mut pads: [_; PADS] = std::array::from_fn(|slot| source.pad(slot));
        // The prompts follow a pad newly pressed or moved, not one held.
        let ps_slots: [bool; PADS] = std::array::from_fn(|slot| source.pad_is_playstation(slot));
        let other = pads.iter().zip(&ps_slots).any(|(pad, ps)| pad.is_some() && !ps);
        HOST_OTHER_PAD.store(other, Ordering::Relaxed);
        let moved = if source.played() {
            None
        } else {
            lock(&PAD_MOTION).activity(&pads, &ps_slots)
        };
        if let Some(input) = moved {
            note_input(input, "pad pressed or moved");
        }
        // `LEONIDA_TRAINER=1`: publish host pad buttons to Z-ROX's shared page and hold menu buttons while open.
        let all_buttons = pads.iter().flatten().fold(0u32, |b, p| b | p.buttons);
        let held_by_trainer = menu_share::exchange(all_buttons);
        // Leonida's trainer menu navigates with every pad's buttons, read here (as XInput's bits).
        leonida_menu::set_host_pad_buttons(host::xinput_buttons(all_buttons));
        // Leonida's trainer menu (F4): its pad chord, read here alone, on every pad whatever reads it
        // (XInput, native PlayStation, SDL3 or a script); the menu is told, and Menu kept or handed back.
        // The settings menu's chords (F1): View kept from the title a little
        // while, so the title gets no View before a chord's Menu.
        let on = (self.trainer_on)();
        let mut toggle = false;
        let mut for_menu = pads;
        for ((pad, seen), chords) in pads.iter_mut().zip(for_menu.iter_mut()).zip(lock(&self.chords).iter_mut()) {
            match (pad, seen) {
                (Some(pad), Some(seen)) => {
                    let (buttons, toggled) = chords.trainer.step(pad.buttons, on, now);
                    seen.buttons = buttons;
                    pad.buttons = chords.view.step(pad.buttons, buttons, now);
                    toggle |= toggled;
                }
                _ => *chords = PadChords::default(),
            }
        }
        if toggle {
            leonida_menu::pad_toggle();
        }
        // And the buttons the trainer menu reads while it is open.
        let held = held_by_trainer | host::our_buttons(leonida_menu::withheld_pad());
        hold_buttons(&mut pads, held);
        hold_buttons(&mut for_menu, held);
        let typed = Instant::now();
        let keys = source.keys();
        // A key newly pressed: a key held from before tells nothing new.
        if new_key(&mut lock(&KEYS_HELD), &keys) && moved.is_none() && !mouse::pad_only() {
            note_input(LastInput::KeyboardMouse, "key pressed");
        }
        stats::poll_host(wait, typed.elapsed());
        (pads, keys, for_menu)
    }

    /// Runs callbacks, never under our lock: they call back into us. One
    /// unregistered since the event was taken does not run, and
    /// `UnregisterCallback` waits for one that runs.
    fn deliver(&self, events: Vec<Event>) {
        let me = std::thread::current().id();
        for e in events {
            let r = e.registration;
            {
                let mut state = self.state();
                if !state.callbacks.iter().any(|c| c.token == r.token) {
                    continue;
                }
                state.running.push((r.token, me));
            }
            (r.callback)(
                r.token,
                r.context as *mut c_void,
                &self.devices[e.device],
                e.timestamp,
                e.current,
                e.previous,
            );
            let mut state = self.state();
            if let Some(i) = state.running.iter().position(|&x| x == (r.token, me)) {
                state.running.swap_remove(i);
            }
            self.returned.notify_all();
        }
    }

    fn index(&self, device: *const Device) -> Option<usize> {
        self.devices.iter().position(|d| std::ptr::eq(d, device))
    }
}

impl State {
    fn poll(
        &mut self,
        devices: &[Device; DEVICES],
        pads: [Option<PadState>; PADS],
        keys: Vec<KeyState>,
        blocked: bool,
    ) -> Vec<Event> {
        self.poll_at(devices, pads, keys, blocked, Instant::now())
    }

    /// [`State::poll`] at `at`, the time the grace period counts in.
    fn poll_at(
        &mut self,
        devices: &[Device; DEVICES],
        pads: [Option<PadState>; PADS],
        mut keys: Vec<KeyState>,
        blocked: bool,
        at: Instant,
    ) -> Vec<Event> {
        let now = now();
        let mut events = std::mem::take(&mut self.pending);
        // A host pad gone for less than the grace period is still there, at
        // rest: an emulator making its virtual pad again is no disconnect.
        let mut pads = self.grace.poll(pads, at);
        let on = self.grace.on();
        // While the pad in use is gone, no stand-in: the title shows its own
        // "controller disconnected" screen.
        let held_back = on && self.drop_pause.poll(&pads, &keys, mouse::activity(), blocked, at);
        if blocked {
            pads = pads.map(|p| p.map(|_| PadState::default()));
            keys.clear();
        }
        let any_pad = pads.iter().any(Option::is_some);
        let mapped = !blocked && maps_keys();
        if std::mem::replace(&mut self.mapped, mapped) != mapped {
            // Relative mouse packets received while the mouse was not the title's
            // must not all become one turn of the camera when it is again.
            mouse::discard_motion();
        }
        #[cfg(windows)]
        mouse::look_for_a_closed_menu();
        // (Only by itself: who chose the mouse and keyboard has every key counted.)
        let echoes = mapped && mouse::controls_mode() == mouse::ControlsMode::Auto;
        let typed = match mapped {
            true if echoes => fallback(&self.both.poll(&pads, &keys, now)),
            true => fallback(&keys),
            false => PadState::default(),
        };
        let capture = mapped && mouse::mouse_captured();
        let ramped = mapped && mouse::gas_ramped();
        // A pad connecting beside the stand-in goes on its device: the
        // gamepad the title took stays connected.
        let own = std::array::from_fn(|slot| self.slots[slot].connected);
        let taken_over = if on { self.takeover.poll(&mut pads, own, self.slots[FALLBACK].connected) } else { None };
        let fallback = taken_over.or_else(|| (!any_pad && !held_back).then(PadState::default));
        // What every pad and the keyboard ask together, for the trainer's free flight.
        let mut axes = [0.0f32; 4];
        for (slot, pad) in pads.into_iter().chain([fallback]).enumerate() {
            // The keyboard also presses every connected pad: hosts list
            // pads that press nothing (a keyboard's analog-joystick
            // interface, a virtual copy of a pad), and with one listed the
            // stand-in is gone, so a title waiting on "its" pad (at its
            // start screen) never heard the keyboard.
            let mut keys = self.taps[slot].poll(typed, capture && pad.is_some(), now);
            // The pad's own presses too: none falls between two of the title's
            // reads unseen. Not while a menu of ours has the pads.
            let own = &mut self.pad_taps[slot];
            let kept = !blocked && taps::of_pads();
            let pad = pad.map(|p| own.poll(p, kept, now));
            if pad.is_none() {
                *own = Default::default();
            }
            if ramped {
                // A tap kept for the next reading is kept as a full press: not of a gas that eases.
                keys.right_trigger = typed.right_trigger;
            }
            let pad = pad.map(|p| with_look(with_ramped_gas(with_keys(p, &keys), &p, ramped), scripted_look(blocked)))
                .map(|p| with_step(p, if blocked { 0.0 } else { f32::from_bits(STEP.load(Ordering::Relaxed)) }));
            if let Some(p) = &pad {
                for (held, now) in axes.iter_mut().zip([p.left_x, p.left_y, p.left_trigger, p.right_trigger]) {
                    if now.abs() > held.abs() {
                        *held = now;
                    }
                }
            }
            self.update(devices, slot, pad.map(Value::Pad), now, &mut events);
        }
        leonida_menu::flight::set_axes(axes, crate::mousehook::is_title_menu_open());
        self.update(devices, KEYBOARD, Some(Value::Keys(keys)), now, &mut events);
        events
    }

    /// Per pad device and the stand-in's: the host slot its rumble goes to.
    /// A pad's own, or for the stand-in's device the pad on it (`takeover`),
    /// wherever the grace period moved either (`grace`).
    fn rumble_hosts(&self) -> [Option<usize>; FALLBACK + 1] {
        std::array::from_fn(|index| {
            takeover::rumble_slot(index, FALLBACK, || self.takeover.slot()).map(|seat| self.grace.host(seat))
        })
    }

    /// Records a device's state: a reading when it changed, callbacks when
    /// the device came or went.
    fn update(
        &mut self,
        devices: &[Device; DEVICES],
        index: usize,
        value: Option<Value>,
        now: u64,
        events: &mut Vec<Event>,
    ) {
        let slot = &mut self.slots[index];
        let was = slot.connected;
        slot.connected = value.is_some();
        if let Some(value) = value
            && (!was || slot.history.back().is_none_or(|r| r.value != value))
        {
            slot.sequence += 1;
            if let Value::Pad(pad) = &value {
                stats::changed(index, slot.sequence, now, pad);
                crate::online::pad(pad.buttons, pad.left_trigger, pad.right_trigger);
            }
            if slot.history.len() == HISTORY {
                slot.history.pop_front();
            }
            slot.history.push_back(Ref::new(Reading {
                vtable: &READING,
                refs: AtomicU32::new(1),
                device: &devices[index],
                sequence: slot.sequence,
                timestamp: now,
                value,
            }));
        }
        if was != slot.connected {
            tracing::debug!(device = index, connected = !was, "input device: connection changed");
            let (current, previous) = if was {
                (0, STATUS_CONNECTED)
            } else {
                (STATUS_CONNECTED, 0)
            };
            events.extend(
                self.callbacks
                    .iter()
                    .filter(|r| r.matches(devices, index) && r.status & STATUS_CONNECTED != 0)
                    .map(|r| r.event(index, now, current, previous)),
            );
        }
    }
}

/// The host's input: pads from SDL when it starts, else from XInput; the
/// keyboard either way.
/// SDL's pads, once it has listed them; none when it does not start.
static SDL: LazyLock<Option<std::sync::Arc<sdl::Shared>>> = LazyLock::new(|| match sdl::start() {
    Ok(sdl) => Some(sdl),
    Err(why) => {
        tracing::warn!("host pads: from XInput, which sees no DualShock 4 or DualSense: {why}");
        grace::XINPUT_HOST.store(true, Ordering::Relaxed);
        None
    }
});

/// What the prompts of `LEONIDA_PROMPTS=auto` show: the last device used, and
/// until one is, the pad connected (a PlayStation one first), else the
/// keyboard when the mouse and keyboard play. With `pads_alone`, F1's "Gamepad",
/// the keyboard and mouse are passed over: the pad used before them.
pub fn auto_prompt_input() -> impl Fn(bool) -> LastInput {
    let native = playstation_pad_present();
    let xbox = !native && xinput_pad_present();
    // Wait for the first SDL enumeration here, never inside the movie hook.
    let mapped = if native || xbox { None } else { SDL.as_deref() };
    move |pads_alone| {
        let last = if pads_alone { LastInput::from_code(LAST_PAD.load(Ordering::Relaxed)) } else { last_input() };
        prompt_input(last, native, xbox, mouse::mnk_enabled(), || mapped.and_then(sdl::Shared::prompt_pad))
    }
}

fn prompt_input(
    last: Option<LastInput>, native: bool, xbox: bool, keys: bool, mapped: impl FnOnce() -> Option<LastInput>,
) -> LastInput {
    if let Some(input) = last {
        input
    } else if native {
        LastInput::PlayStationPad
    } else if xbox {
        LastInput::Pad
    } else {
        mapped().unwrap_or(if keys { LastInput::KeyboardMouse } else { LastInput::Pad })
    }
}

#[cfg(test)]
#[test]
fn auto_prompts_use_presence_only_until_real_input() {
    use LastInput::{KeyboardMouse, Pad, PlayStationPad};
    let idle = |native, xbox, keys, mapped| prompt_input(None, native, xbox, keys, || mapped);
    assert_eq!(idle(false, false, true, None), KeyboardMouse);
    assert_eq!(idle(false, false, false, None), Pad);
    assert_eq!(idle(false, false, true, Some(Pad)), Pad);
    assert_eq!(idle(false, false, true, Some(PlayStationPad)), PlayStationPad);
    assert_eq!(idle(false, true, true, None), Pad);
    assert_eq!(idle(true, true, true, Some(Pad)), PlayStationPad);
    for last in [KeyboardMouse, Pad, PlayStationPad, KeyboardMouse] {
        for (native, xbox) in [(false, false), (true, false), (false, true)] {
            assert_eq!(prompt_input(Some(last), native, xbox, true, || panic!("polled SDL")), last);
        }
    }
}

fn host() -> Box<dyn Source> {
    match SDL.as_ref() {
        Some(shared) => shared.source(),
        None => Box::new(host::Host::default()),
    }
}

static HUB: LazyLock<&'static Hub> = LazyLock::new(|| {
    // While the F1 settings menu is open (or an online chat line is typed) the trainer (F4) reads neither keys nor
    // pad, and keeps none from it.
    leonida_menu::knobs::provide_keyboard_elsewhere(crate::settings::keyboard_taken);
    Hub::start(tape::wrap(script::wrap(host())))
});

type This = *const Object;
type Out = *mut *const c_void;

/// The DLL's only export (ordinal 1): the input object, static and shared.
pub extern "system" fn GameInputCreate(out: *mut This) -> HRESULT {
    tracing::debug!("GameInputCreate: called");
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes room for a pointer.
    unsafe { out.write(&HUB.object) };
    S_OK
}

fn hub(this: This) -> &'static Hub {
    // SAFETY: `this` is a hub's object; hubs are never freed.
    unsafe { &*(*this).hub }
}

/// Clears a COM out pointer and returns `hr`.
fn fail(out: Out, hr: HRESULT) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a pointer.
        unsafe { out.write(std::ptr::null()) };
    }
    hr
}

/// Gives the title a reference to `reading`, or fails as with none.
fn hand(out: Out, reading: Option<&Ref>) -> HRESULT {
    match reading {
        _ if out.is_null() => E_INVALIDARG,
        Some(reading) => {
            // SAFETY: checked non-null; the title passes room for a pointer.
            unsafe { out.write(reading.share().cast()) };
            S_OK
        }
        None => fail(out, READING_NOT_FOUND),
    }
}

extern "system" fn no_interface(_: *const c_void, _iid: *const c_void, out: Out) -> HRESULT {
    tracing::warn!("input: QueryInterface not implemented");
    fail(out, E_NOINTERFACE)
}
/// The input object and devices live as long as the process.
extern "system" fn add_ref(_: *const c_void) -> u32 {
    1
}

extern "system" fn timestamp(_: This) -> u64 {
    stats::timestamp();
    now()
}

extern "system" fn current_reading(
    this: This,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    stats::call(stats::Call::Current, hub.index(device));
    let mut state = hub.state();
    let newest = |i: usize| {
        state.slots[i]
            .history
            .back()
            .filter(|r| r.kind() & kind != 0)
    };
    let found = if device.is_null() {
        (0..DEVICES)
            .filter(|&i| state.slots[i].connected)
            .filter_map(newest)
            .max_by_key(|r| r.timestamp)
    } else {
        match hub.index(device) {
            None => return fail(out, E_INVALIDARG),
            Some(i) if !state.slots[i].connected => return fail(out, DEVICE_DISCONNECTED),
            Some(i) => newest(i),
        }
    };
    tracing::trace!(
        kind = format_args!("{kind:#x}"),
        device = ?hub.index(device),
        sequence = found.map(|r| r.sequence),
        "input: current reading"
    );
    counted(&state, hub.index(device), found, true);
    let seen = found.and_then(|r| match r.value {
        Value::Pad(p) => Some((hub.index(r.device)?, p)),
        _ => None,
    });
    let result = hand(out, found);
    if result == S_OK && let Some((slot, pad)) = seen {
        state.taps[slot].read(pad);
        state.pad_taps[slot].read(pad);
    }
    result
}

/// Counts what a reading call on `device` answers (`stats`).
fn counted(state: &State, device: Option<usize>, found: Option<&Ref>, current: bool) {
    match found {
        Some(r) if matches!(r.value, Value::Pad(_)) => {
            // SAFETY: our readings name one of the hub's devices.
            let index = unsafe { (*r.device).index };
            let newest = state.slots[index].sequence;
            stats::pad_reading(index, r.sequence, r.timestamp, newest, current);
        }
        Some(_) => {}
        None => stats::failed(device, false),
    }
}

/// The reading after (`forward`) or before `reference` on its device.
fn relative(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
    forward: bool,
) -> HRESULT {
    if reference.is_null() {
        return fail(out, E_INVALIDARG);
    }
    let hub = hub(this);
    // SAFETY: a reading we handed out and the title still holds.
    let reference = unsafe { &*reference };
    let call = if forward {
        stats::Call::Next
    } else {
        stats::Call::Previous
    };
    stats::call(call, hub.index(reference.device));
    // shortcut: with no device given only the reference's device is walked,
    // not every device's readings in time order; the title walks
    // only keyboard readings (one device) and the current pad's previous one.
    let Some(index) = hub.index(reference.device) else {
        return fail(out, E_INVALIDARG);
    };
    if !device.is_null() && !std::ptr::eq(device, reference.device) {
        return fail(out, E_INVALIDARG);
    }
    let state = hub.state();
    let history = &state.slots[index].history;
    if history
        .front()
        .is_none_or(|oldest| reference.sequence < oldest.sequence)
    {
        stats::failed(Some(index), true);
        return fail(out, REFERENCE_TOO_OLD);
    }
    let wanted = |r: &&Ref| r.kind() & kind != 0;
    let found = if forward {
        history
            .iter()
            .filter(|r| r.sequence > reference.sequence)
            .find(wanted)
    } else {
        history
            .iter()
            .rev()
            .filter(|r| r.sequence < reference.sequence)
            .find(wanted)
    };
    counted(&state, Some(index), found, false);
    hand(out, found)
}
extern "system" fn next_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, true)
}
extern "system" fn previous_reading(
    this: This,
    reference: *const Reading,
    kind: u32,
    device: *const Device,
    out: Out,
) -> HRESULT {
    relative(this, reference, kind, device, out, false)
}
/// The device's reading at `time`, among those still kept.
extern "system" fn temporal_reading(
    this: This,
    time: u64,
    device: *const Device,
    out: Out,
) -> HRESULT {
    let hub = hub(this);
    stats::call(stats::Call::Temporal, hub.index(device));
    let Some(index) = hub.index(device) else {
        return fail(out, E_INVALIDARG);
    };
    let state = hub.state();
    let history = &state.slots[index].history;
    let found = history.iter().rev().find(|r| r.timestamp <= time);
    counted(&state, Some(index), found, false);
    hand(out, found)
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn token(out: *mut u64) -> HRESULT {
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)) };
    }
    S_OK
}

// shortcut: reading callbacks never run; the title registers none
// (it polls).
extern "system" fn register_reading(
    _: This,
    _device: *const c_void,
    _kind: u32,
    _threshold: f32,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    tracing::warn!("input: reading callbacks are never called");
    token(out)
}

/// Device callbacks run on our poll thread when a device comes or goes.
/// Enumeration reports the devices already there: blocking on the caller's
/// thread before we return (the title registers holding a lock its callback
/// takes again), asynchronous on the next poll.
extern "system" fn register_device(
    this: This,
    device: *const Device,
    kind: u32,
    status: u32,
    enumeration: u32,
    context: *mut c_void,
    callback: Option<DeviceCallback>,
    out: *mut u64,
) -> HRESULT {
    let Some(callback) = callback else {
        return E_INVALIDARG;
    };
    let hub = hub(this);
    let registration = Registration {
        token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
        device: device as usize,
        kind,
        status,
        context: context as usize,
        callback,
    };
    let mut found = Vec::new();
    {
        let mut state = hub.state();
        if enumeration != 0 && status & STATUS_CONNECTED != 0 {
            let now = now();
            found = (0..DEVICES)
                .filter(|&i| state.slots[i].connected && registration.matches(&hub.devices, i))
                .map(|i| registration.event(i, now, STATUS_CONNECTED, 0))
                .collect();
        }
        tracing::debug!(
            kind = format_args!("{kind:#x}"),
            enumeration,
            devices = found.len(),
            "input: device callback registered"
        );
        state.callbacks.push(registration);
        if enumeration == ASYNC_ENUMERATION {
            state.pending.append(&mut found);
        }
    }
    if !out.is_null() {
        // SAFETY: checked non-null.
        unsafe { out.write(registration.token) };
    }
    hub.deliver(found);
    S_OK
}
/// Guide button and keyboard layout callbacks: neither ever changes here.
extern "system" fn register_other(
    _: This,
    _device: *const c_void,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    token(out)
}

fn forget(this: This, token: u64) {
    let mut state = hub(this).state();
    state.callbacks.retain(|r| r.token != token);
    state.pending.retain(|e| e.registration.token != token);
}
extern "system" fn stop_callback(this: This, token: u64) {
    forget(this, token);
}
/// Stops the callback, then waits up to `timeout` µs for a call of it that
/// is running; false on time-out, or from inside that callback (it cannot
/// wait for itself), as documented. Either way it is never called again.
extern "system" fn unregister_callback(this: This, token: u64, timeout: u64) -> bool {
    forget(this, token);
    let hub = hub(this);
    let me = std::thread::current().id();
    let deadline = Instant::now().checked_add(Duration::from_micros(timeout));
    let mut state = hub.state();
    loop {
        let running = state.running.iter().filter(|r| r.0 == token);
        if running.clone().any(|r| r.1 == me) {
            return false;
        }
        if running.count() == 0 {
            return true;
        }
        state = match deadline {
            None => hub.returned.wait(state).unwrap_or_else(PoisonError::into_inner),
            Some(deadline) => {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                    return false;
                };
                let waited = hub.returned.wait_timeout(state, left);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
        };
    }
}

/// Dispatcher and aggregate device: no title of ours asks for them.
extern "system" fn create_dispatcher(_: This, out: Out) -> HRESULT {
    tracing::warn!("input: dispatcher not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn create_aggregate(_: This, _kind: u32, out: Out) -> HRESULT {
    tracing::warn!("input: aggregate device not implemented");
    fail(out, E_NOTIMPL)
}
extern "system" fn find_by_id(this: This, id: *const [u8; 32], out: Out) -> HRESULT {
    if id.is_null() || out.is_null() {
        return fail(out, E_INVALIDARG);
    }
    // SAFETY: checked non-null; the title passes a device id.
    let id = unsafe { &*id };
    match hub(this).devices.iter().find(|d| d.info.id == *id) {
        Some(device) => {
            // SAFETY: checked non-null.
            unsafe { out.write((device as *const Device).cast()) };
            S_OK
        }
        None => fail(out, DEVICE_NOT_FOUND),
    }
}
/// Lookup by object, platform handle or platform string: our devices have
/// none of these.
extern "system" fn find_device(_: This, _value: *const c_void, out: Out) -> HRESULT {
    fail(out, DEVICE_NOT_FOUND)
}
extern "system" fn enable_oem_device(
    _: This,
    _vendor: u16,
    _product: u16,
    _interface: u8,
    _collection: u8,
) -> HRESULT {
    S_OK
}
extern "system" fn set_focus_policy(_: This, _policy: u32) {}

static INPUT: Table<22> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    timestamp as *const (),           // 0x18
    current_reading as *const (),     // 0x20
    next_reading as *const (),        // 0x28
    previous_reading as *const (),    // 0x30
    temporal_reading as *const (),    // 0x38
    register_reading as *const (),    // 0x40
    register_device as *const (),     // 0x48
    register_other as *const (),      // 0x50 guide button
    register_other as *const (),      // 0x58 keyboard layout
    stop_callback as *const (),       // 0x60
    unregister_callback as *const (), // 0x68
    create_dispatcher as *const (),   // 0x70
    create_aggregate as *const (),    // 0x78
    find_by_id as *const (),          // 0x80
    find_device as *const (),         // 0x88 by object
    find_device as *const (),         // 0x90 by platform handle
    find_device as *const (),         // 0x98 by platform string
    enable_oem_device as *const (),   // 0xa0
    set_focus_policy as *const (),    // 0xa8
]);

extern "system" fn device_info(this: *const Device) -> *const DeviceInfo {
    // SAFETY: one of our devices.
    unsafe { &(*this).info }
}
extern "system" fn device_status(this: *const Device) -> u32 {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    if device.hub().state().slots[device.index].connected {
        STATUS_CONNECTED
    } else {
        0
    }
}
// The levels of the triggers' motors go to a PlayStation pad's adaptive triggers, and to the motors of the pads SDL knows
// some of (`sdl::trigger_levels`). XInput drives none.
extern "system" fn set_rumble(this: *const Device, params: *const [f32; 4]) {
    // SAFETY: one of our devices.
    let device = unsafe { &*this };
    // The device's host slot: a pad's own, or for the stand-in's device the
    // pad on it, and wherever the grace period moved either, as the last
    // poll published it (no wait on the state's lock). With
    // `LEONIDA_PAD_DROP_PAUSE=0` neither moves a pad.
    let slot = if grace::switch_on() {
        device
            .hub()
            .rumble_to
            .get(device.index)
            .and_then(|to| usize::from(to.load(Ordering::Relaxed)).checked_sub(1))
    } else {
        (device.index < PADS).then_some(device.index)
    };
    let Some(slot) = slot else {
        return;
    };
    let [low, high, left_trigger, right_trigger] = if params.is_null() {
        [0.0; 4]
    } else {
        // SAFETY: checked non-null; four motor levels.
        unsafe { *params }
    };
    if playstation::enabled() {
        playstation::set_levels(left_trigger, right_trigger);
    }
    let speed = |level: f32| (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
    // The call returns at once, as the API's does: the levels are left for
    // the rumble thread, which sets the newest on the host. The title calls
    // this from its input update; the host's call can block, and under the
    // source's lock it held up the readings as well.
    let asked = Instant::now();
    let wanted = RUMBLE_SET | u64::from(speed(low)) << 16 | u64::from(speed(high));
    device.hub().rumble[slot].store(wanted, Ordering::Relaxed);
    sdl::trigger_levels(slot, speed(left_trigger), speed(right_trigger));
    stats::rumble(asked.elapsed());
}

const RUMBLE_SET: u64 = 1 << 32;
extern "system" fn unsupported<const SLOT: usize>(_: *const c_void) -> HRESULT {
    tracing::warn!(
        slot = format_args!("{SLOT:#x}"),
        "input device: method not implemented"
    );
    E_NOTIMPL
}

static DEVICE: Table<21> = Table([
    no_interface as *const (),        // 0x00
    add_ref as *const (),             // 0x08 AddRef
    add_ref as *const (),             // 0x10 Release
    device_info as *const (),         // 0x18
    device_status as *const (),       // 0x20
    unsupported::<0x28> as *const (), // battery
    unsupported::<0x30> as *const (), // force feedback
    unsupported::<0x38> as *const (), //
    unsupported::<0x40> as *const (), //
    unsupported::<0x48> as *const (), // haptics
    set_rumble as *const (),          // 0x50
    unsupported::<0x58> as *const (), // input synchronization
    unsupported::<0x60> as *const (), //
    unsupported::<0x68> as *const (), // power off
    unsupported::<0x70> as *const (), // raw device access
    unsupported::<0x78> as *const (), //
    unsupported::<0x80> as *const (), //
    unsupported::<0x88> as *const (), //
    unsupported::<0x90> as *const (), //
    unsupported::<0x98> as *const (), //
    unsupported::<0xa0> as *const (), //
]);

fn reading<'a>(this: *const Reading) -> &'a Reading {
    // SAFETY: a reading we handed out and the title still holds.
    unsafe { &*this }
}
extern "system" fn reading_add_ref(this: *const Reading) -> u32 {
    reading(this).refs.fetch_add(1, Ordering::Relaxed) + 1
}
extern "system" fn reading_release(this: *const Reading) -> u32 {
    let left = reading(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference is gone; `Ref::new` boxed it.
        drop(unsafe { Box::from_raw(this.cast_mut()) });
    }
    left
}
extern "system" fn input_kind(this: *const Reading) -> u32 {
    reading(this).kind()
}
extern "system" fn sequence_number(this: *const Reading, kind: u32) -> u64 {
    let reading = reading(this);
    if reading.kind() & kind != 0 {
        reading.sequence
    } else {
        0
    }
}
extern "system" fn reading_timestamp(this: *const Reading) -> u64 {
    reading(this).timestamp
}
extern "system" fn reading_device(this: *const Reading, out: *mut *const Device) {
    if !out.is_null() {
        // SAFETY: checked non-null; devices need no reference.
        unsafe { out.write(reading(this).device) };
    }
}
extern "system" fn key_count(this: *const Reading) -> u32 {
    match &reading(this).value {
        Value::Keys(keys) => keys.len() as u32,
        Value::Pad(_) => 0,
    }
}
extern "system" fn key_state(this: *const Reading, count: u32, out: *mut KeyState) -> u32 {
    let Value::Keys(keys) = &reading(this).value else {
        return 0;
    };
    if out.is_null() {
        return 0;
    }
    let n = keys.len().min(count as usize);
    // SAFETY: the title passes room for `count` keys.
    unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), out, n) };
    n as u32
}
extern "system" fn gamepad_state(this: *const Reading, out: *mut PadState) -> bool {
    match &reading(this).value {
        Value::Pad(state) if !out.is_null() => {
            // SAFETY: checked non-null.
            unsafe { out.write(*state) };
            true
        }
        _ => false,
    }
}
/// Kinds our devices do not have: no count, no state.
extern "system" fn nothing(_: *const c_void) -> usize {
    0
}

static READING: Table<25> = Table([
    no_interface as *const (),      // 0x00
    reading_add_ref as *const (),   // 0x08
    reading_release as *const (),   // 0x10
    input_kind as *const (),        // 0x18
    sequence_number as *const (),   // 0x20
    reading_timestamp as *const (), // 0x28
    reading_device as *const (),    // 0x30
    nothing as *const (),           // 0x38 raw report
    nothing as *const (),           // 0x40 controller axes, buttons, switches
    nothing as *const (),           // 0x48
    nothing as *const (),           // 0x50
    nothing as *const (),           // 0x58
    nothing as *const (),           // 0x60
    nothing as *const (),           // 0x68
    key_count as *const (),         // 0x70
    key_state as *const (),         // 0x78
    nothing as *const (),           // 0x80 mouse
    nothing as *const (),           // 0x88 touch
    nothing as *const (),           // 0x90
    nothing as *const (),           // 0x98 motion
    nothing as *const (),           // 0xa0 arcade stick
    nothing as *const (),           // 0xa8 flight stick
    gamepad_state as *const (),     // 0xb0
    nothing as *const (),           // 0xb8 racing wheel
    nothing as *const (),           // 0xc0 UI navigation
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "gameinput",
        dlls: &["gameinput.dll"],
        // Titles import it by ordinal only.
        exports: vec![HleExport {
            name: "#1",
            address: GameInputCreate as *const () as usize,
        }],
    }
}

/// Whether the trainer menu takes its pad chord now: on, and the settings
/// menu (F1, which has the whole pad while open) closed.
fn trainer_takes_its_chord() -> bool {
    leonida_menu::enabled() && !crate::settings::menu_open()
}

/// Held this long with LB and RB, Menu opens or closes the trainer menu;
/// let go sooner, it is the title's press (its pause menu).
const TRAINER_HOLD: Duration = Duration::from_millis(400);
/// A short press of Menu or View handed back to the title: held this long,
/// so a frame that takes long (a hitch) still sees it.
const REPLAY: Duration = Duration::from_millis(150);
/// Short presses handed back at most, one after the other.
const REPLAYS_QUEUED: u8 = 3;
/// View pressed alone waits this long for the rest of a settings-menu chord
/// (Menu, or LB and RB) before it is the title's.
const VIEW_WAIT: Duration = Duration::from_millis(100);

/// Short presses of one button kept from the title and handed back to it
/// after all: each pressed for [`REPLAY`], apart from any other by a poll
/// with the button up, so two never merge into one.
#[derive(Clone, Copy, Debug, Default)]
struct HandBack {
    /// A short press handed back: the button down for the title until then.
    replay: Option<Instant>,
    /// Short presses waiting to be handed back.
    queued: u8,
    /// A handed-back press just ended: the button up for the title this poll.
    rest: bool,
    /// The button as the title got it at the last poll.
    title_down: bool,
}

impl HandBack {
    /// A short press to hand back.
    fn queue(&mut self) {
        self.queued = (self.queued + 1).min(REPLAYS_QUEUED);
    }

    /// Whether a handed-back press is down for the title now.
    fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// The button the title has had down since `from`, let go: kept down
    /// for the title until [`REPLAY`] after `from`, so it is no shorter
    /// than a handed-back press.
    fn hold_from(&mut self, from: Instant, now: Instant) {
        if now < from + REPLAY {
            self.replay = Some(from + REPLAY);
        }
    }

    /// `out` with `bit` as the title is to get it at `now`.
    fn apply(&mut self, mut out: u32, bit: u32, now: Instant) -> u32 {
        if self.replay.is_some_and(|until| now >= until) {
            self.replay = None;
            self.rest = true;
        }
        if self.replay.is_some() {
            out |= bit;
        } else if std::mem::take(&mut self.rest) {
            out &= !bit;
        } else if self.queued > 0 && !self.title_down && out & bit == 0 {
            self.queued -= 1;
            self.replay = Some(now + REPLAY);
            out |= bit;
        }
        self.title_down = out & bit != 0;
        out
    }
}

/// The trainer menu's chord on one pad: LB + RB held, then Menu held for
/// [`TRAINER_HOLD`]. Only Menu is kept from the title, from its press until
/// let go: LB and RB stay the title's (no false release under a weapon
/// wheel). Menu let go sooner is the title's after all ([`HandBack`]). LB
/// or RB let go first, the trainer turned off, or Menu pressed before LB
/// and RB: Menu is the title's at once. No d-pad: players reported that RB
/// with the d-pad switches the character in game, and opened our menus
/// while it was one of ours.
#[derive(Clone, Copy, Debug, Default)]
struct TrainerChord {
    /// Menu went down with LB and RB held and the trainer on: when.
    since: Option<Instant>,
    /// The hold opened or closed the trainer menu.
    toggled: bool,
    /// Short presses of Menu handed back.
    hand_back: HandBack,
    /// Menu down at the last poll.
    menu_was: bool,
}

impl TrainerChord {
    /// The pad's `buttons` as the title is to get them at `now`, and
    /// whether the trainer menu is to open or close, the trainer `on`.
    fn step(&mut self, buttons: u32, on: bool, now: Instant) -> (u32, bool) {
        const BUMPERS: u32 = LEFT_SHOULDER | RIGHT_SHOULDER;
        let menu = buttons & MENU != 0;
        let was = std::mem::replace(&mut self.menu_was, menu);
        let pressed = menu && !was;
        let bumpers = buttons & BUMPERS == BUMPERS;
        let mut toggle = false;
        if let Some(since) = self.since {
            if !menu {
                // Let go: a short press is the title's after all.
                self.since = None;
                if !self.toggled {
                    self.hand_back.queue();
                }
            } else if !self.toggled && (!on || !bumpers) {
                // LB or RB let go first (or the trainer gone): Menu, still
                // down, is the title's from now on, a press of its own.
                self.since = None;
            } else if !self.toggled && now.duration_since(since) >= TRAINER_HOLD {
                self.toggled = true;
                toggle = true;
            }
        } else if pressed && on && bumpers {
            // A press handed back meanwhile is not lost.
            self.since = Some(now);
            self.toggled = false;
        }
        let mut out = buttons;
        if self.since.is_some() {
            out &= !MENU;
        }
        (self.hand_back.apply(out, MENU, now), toggle)
    }
}

/// View on one pad, as the settings menu's chords (View + Menu, LB + RB +
/// View) need it: pressed alone, it is kept from the title for
/// [`VIEW_WAIT`], so that Menu (or LB and RB) pressed a little after it
/// make the chord without the title seeing View first (its map, behind the
/// menu). The chord made, View and Menu are kept from the title until View
/// is let go (LB and RB stay the title's). No chord by then: View is the
/// title's, down for as long as it is held, and at least [`REPLAY`]; let
/// go sooner, it is handed back ([`HandBack`]), after any press handed
/// back before it and a poll with View up. Menu pressed first is the
/// trainer's business ([`TrainerChord`]); View joining it is the chord at
/// once.
#[derive(Clone, Copy, Debug, Default)]
struct ViewChord {
    /// View went down without the rest of a chord: when.
    since: Option<Instant>,
    /// View is part of a settings-menu chord: kept until let go.
    chord: bool,
    /// The wait is over without a chord: View held is the title's press.
    waited: bool,
    /// That press reached the title on its own (no press handed back
    /// down then): when.
    seen: Option<Instant>,
    /// Short presses of View handed back.
    hand_back: HandBack,
    /// View down at the last poll.
    view_was: bool,
}

impl ViewChord {
    /// `title`, the pad's buttons as the title is to get them so far, with
    /// View (and Menu, in a chord) as it is to get them at `now`; `buttons`,
    /// the pad's own.
    fn step(&mut self, buttons: u32, title: u32, now: Instant) -> u32 {
        let view = buttons & VIEW != 0;
        let was = std::mem::replace(&mut self.view_was, view);
        let chord = opening_chord(buttons) & VIEW != 0;
        if !view {
            if self.since.take().is_some() {
                // Let go before the wait was over and no chord: the title's press.
                self.hand_back.queue();
            } else if self.waited {
                match self.seen {
                    // Seen a moment only: kept down for the title a while.
                    Some(from) => self.hand_back.hold_from(from, now),
                    // Hidden by a press handed back: a press of its own after it.
                    None => self.hand_back.queue(),
                }
            }
            self.chord = false;
            self.waited = false;
            self.seen = None;
        } else if chord {
            // Pressed with the rest of a chord, or the rest came while it
            // waited. View held long as the title's stays the title's.
            if !was || self.since.is_some() {
                self.chord = true;
            }
            self.since = None;
        } else if !was {
            self.since = Some(now);
        } else if self.since.is_some_and(|since| now.duration_since(since) >= VIEW_WAIT) {
            // No chord: the title's from now on, held as long as it is.
            self.since = None;
            self.waited = true;
        }
        let mut out = title;
        if self.since.is_some() {
            out &= !VIEW;
        }
        if self.chord {
            out &= !(VIEW | MENU);
        }
        let out = self.hand_back.apply(out, VIEW, now);
        if self.waited && self.seen.is_none() && out & VIEW != 0 && !self.hand_back.replaying() {
            self.seen = Some(now);
        }
        out
    }
}

/// The settings-menu and trainer chords of one pad.
#[derive(Clone, Copy, Debug, Default)]
struct PadChords {
    trainer: TrainerChord,
    view: ViewChord,
}

#[cfg(test)]
mod trainer_chord_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    const BUMPERS: u32 = LEFT_SHOULDER | RIGHT_SHOULDER;
    const CHORD: u32 = BUMPERS | MENU;

    /// A host with pads in slots 0 and 1 pressing what the test sets (no
    /// pad where it sets `None`): pads of no XInput slot, as native
    /// PlayStation and SDL3 pads are.
    struct Pads(Arc<[AtomicU64; 2]>);

    /// A slot's buttons as the test sets them, `GONE` for no pad.
    const GONE: u64 = u64::MAX;

    impl Source for Pads {
        fn pad(&mut self, slot: usize) -> Option<PadState> {
            let b = self.0.get(slot)?.load(Ordering::Relaxed);
            (b != GONE).then(|| PadState { buttons: b as u32, ..PadState::default() })
        }
        fn keys(&mut self) -> Vec<KeyState> {
            Vec::new()
        }
        fn rumbler(&self) -> Rumbler {
            Box::new(|_, _, _| {})
        }
    }

    static TRAINER: AtomicBool = AtomicBool::new(false);
    /// The hub tests share the count of the pad's opens and closes, the
    /// trainer switch and the device used last.
    pub(super) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn trainer() -> bool {
        TRAINER.load(Ordering::Relaxed)
    }

    /// Polls a fresh hub at each `(ms, slot 0, slot 1)` (`None`: no pad):
    /// what the title got from both pads (`None`: no pad), how many opens
    /// and closes the trainer menu was told of, and what every pad pressed
    /// as the trainer menu reads them (`leonida_menu::host_pad_buttons`).
    fn run2(polls: &[(u64, Option<u32>, Option<u32>)]) -> (Vec<[Option<u32>; 2]>, u32, Vec<Option<u16>>) {
        let slots = Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]);
        let hub = Hub::with_trainer(Box::new(Pads(slots.clone())), trainer);
        let t0 = Instant::now();
        let asked = leonida_menu::pad_toggles();
        let mut published = Vec::new();
        let got = polls
            .iter()
            .map(|&(ms, a, b)| {
                for (slot, v) in slots.iter().zip([a, b]) {
                    slot.store(v.map_or(GONE, u64::from), Ordering::Relaxed);
                }
                let pads = hub.read_host(t0 + Duration::from_millis(ms)).0;
                published.push(leonida_menu::host_pad_buttons());
                [pads[0].map(|p| p.buttons), pads[1].map(|p| p.buttons)]
            })
            .collect();
        (got, leonida_menu::pad_toggles().wrapping_sub(asked), published)
    }

    /// [`run2`] with one pad, in slot 0.
    fn run(polls: &[(u64, u32)]) -> (Vec<u32>, u32) {
        let two: Vec<_> = polls.iter().map(|&(ms, b)| (ms, Some(b), None)).collect();
        let (got, toggles, _) = run2(&two);
        (got.iter().map(|g| g[0].unwrap()).collect(), toggles)
    }

    #[test]
    fn the_trainer_chord_through_the_hub() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // Held long, trainer on: it opens once; Menu never reaches the
        // title, LB and RB always do (no false release).
        TRAINER.store(true, Ordering::Relaxed);
        let (got, toggles) = run(&[(0, BUMPERS), (8, CHORD), (200, CHORD), (420, CHORD), (600, CHORD), (700, BUMPERS), (800, 0)]);
        assert_eq!(got, [BUMPERS, BUMPERS, BUMPERS, BUMPERS, BUMPERS, BUMPERS, 0]);
        assert_eq!(toggles, 1, "a long hold opens or closes the trainer, once");
        // Open, then close on the same pad, a pause press between them:
        // each Menu let go makes the next press a fresh one.
        let (got, toggles) = run(&[
            (0, CHORD), (420, CHORD), (500, 0),
            (600, MENU), (700, 0),
            (800, CHORD), (1220, CHORD), (1300, 0),
        ]);
        assert_eq!(got, [BUMPERS, BUMPERS, 0, MENU, 0, BUMPERS, BUMPERS, 0]);
        assert_eq!(toggles, 2, "opened, then closed");
        // The threshold: 399 ms is not yet a hold, 400 ms is.
        assert_eq!(run(&[(0, CHORD), (399, CHORD), (450, 0)]).1, 0, "399 ms");
        assert_eq!(run(&[(0, CHORD), (400, CHORD), (450, 0)]).1, 1, "400 ms");
        // A short press: no trainer, and the title gets its Menu press once let go.
        let (got, toggles) = run(&[(0, BUMPERS), (8, CHORD), (150, BUMPERS), (250, BUMPERS), (300, BUMPERS), (310, 0)]);
        assert_eq!(got, [BUMPERS, BUMPERS, CHORD, CHORD, BUMPERS, 0], "Menu handed back for 150 ms");
        assert_eq!(toggles, 0);
        // Menu pressed before LB and RB: the title's at once, no trainer.
        let (got, toggles) = run(&[(0, MENU), (8, CHORD), (600, CHORD), (700, 0)]);
        assert_eq!(got, [MENU, CHORD, CHORD, 0]);
        assert_eq!(toggles, 0);
        // LB let go first while Menu is held: Menu is the title's from then on.
        let (got, toggles) = run(&[(0, BUMPERS), (8, CHORD), (100, RIGHT_SHOULDER | MENU), (600, RIGHT_SHOULDER | MENU), (700, 0)]);
        assert_eq!(got, [BUMPERS, BUMPERS, RIGHT_SHOULDER | MENU, RIGHT_SHOULDER | MENU, 0]);
        assert_eq!(toggles, 0);
        // The trainer turned off during the hold: Menu, still down, is the title's (a press), no trainer.
        let polls = [(0, BUMPERS), (8, CHORD), (100, CHORD), (500, CHORD), (600, 0)];
        let two: Vec<(u64, Option<u32>, Option<u32>)> = polls.iter().map(|&(ms, b)| (ms, Some(b), None)).collect();
        let slots = Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]);
        let hub = Hub::with_trainer(Box::new(Pads(slots.clone())), trainer);
        let (t0, asked) = (Instant::now(), leonida_menu::pad_toggles());
        let mut got = Vec::new();
        for (i, &(ms, a, _)) in two.iter().enumerate() {
            TRAINER.store(i < 2, Ordering::Relaxed);
            slots[0].store(u64::from(a.unwrap()), Ordering::Relaxed);
            got.push(hub.read_host(t0 + Duration::from_millis(ms)).0[0].unwrap().buttons);
        }
        assert_eq!(got, [BUMPERS, BUMPERS, CHORD, CHORD, 0]);
        assert_eq!(leonida_menu::pad_toggles().wrapping_sub(asked), 0);
        // The trainer off: nothing kept, nothing opened, the pause works.
        TRAINER.store(false, Ordering::Relaxed);
        let (got, toggles) = run(&[(0, BUMPERS), (8, CHORD), (600, CHORD), (700, 0)]);
        assert_eq!(got, [BUMPERS, CHORD, CHORD, 0]);
        assert_eq!(toggles, 0);
        // RB with the d-pad (a player's report: the character switch): the title's.
        TRAINER.store(true, Ordering::Relaxed);
        for buttons in [RIGHT_SHOULDER | RIGHT, RIGHT_SHOULDER | LEFT] {
            let (got, toggles) = run(&[(0, buttons), (600, buttons), (700, 0)]);
            assert_eq!((got, toggles), (vec![buttons, buttons, 0], 0), "{buttons:#x}");
        }
        // The settings menu's chords: not the trainer's; View and Menu are
        // kept from the title (F1 has them), LB and RB are not.
        for (buttons, title) in [(VIEW | MENU, 0), (BUMPERS | VIEW, BUMPERS)] {
            let (got, toggles) = run(&[(0, buttons), (600, buttons), (700, 0)]);
            assert_eq!((got, toggles), (vec![title, title, 0], 0), "{buttons:#x}");
        }
        TRAINER.store(false, Ordering::Relaxed);
    }

    #[test]
    fn handed_back_presses_never_merge_with_another() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        TRAINER.store(true, Ordering::Relaxed);
        // A double press of the chord: two presses for the title, a poll
        // with Menu up between them, and the second chord's own press does
        // not cut the first one short.
        let (got, toggles) = run(&[
            (0, CHORD),
            (50, BUMPERS),  // first let go: handed back from here
            (60, CHORD),    // pressed again during it: kept, the hand-back goes on
            (120, BUMPERS), // let go: queued
            (150, BUMPERS),
            (200, BUMPERS), // the first ends: Menu up
            (208, BUMPERS), // the second
            (300, BUMPERS),
            (358, BUMPERS), // ends
            (366, 0),
        ]);
        assert_eq!(got, [BUMPERS, CHORD, CHORD, CHORD, CHORD, BUMPERS, CHORD, CHORD, BUMPERS, 0]);
        assert_eq!(toggles, 0);
        // Menu pressed alone while a press is handed back (no chord): the
        // title gets both, apart.
        let (got, _) = run(&[(0, CHORD), (50, BUMPERS), (60, MENU), (200, MENU), (208, MENU), (300, 0)]);
        assert_eq!(got, [BUMPERS, CHORD, MENU, 0, MENU, 0], "up for a poll, then the title's own press");
        // The hand-back cut short by the pad leaving: nothing left over when it comes back.
        let (got, _, _) = run2(&[(0, Some(CHORD), None), (50, Some(BUMPERS), None), (60, None, None), (70, Some(0), None), (300, Some(0), None)]);
        assert_eq!(got.iter().map(|g| g[0]).collect::<Vec<_>>(), [Some(BUMPERS), Some(CHORD), None, Some(0), Some(0)]);
        TRAINER.store(false, Ordering::Relaxed);
    }

    #[test]
    fn each_pad_has_its_chord_and_the_trainer_reads_every_pad() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        TRAINER.store(true, Ordering::Relaxed);
        // The second pad holds the chord: its Menu is kept and the trainer
        // opens; the first pad's Menu, pressed meanwhile, is the title's.
        let (got, toggles, published) = run2(&[
            (0, Some(0), Some(BUMPERS)),
            (8, Some(0), Some(CHORD)),
            (200, Some(MENU), Some(CHORD)),
            (420, Some(0), Some(CHORD | DOWN)),
            (500, Some(0), Some(0)),
        ]);
        assert_eq!(
            got,
            [[Some(0), Some(BUMPERS)], [Some(0), Some(BUMPERS)], [Some(MENU), Some(BUMPERS)], [Some(0), Some(BUMPERS | DOWN)], [Some(0), Some(0)]]
        );
        assert_eq!(toggles, 1);
        // What the trainer menu navigates with: every pad's buttons as XInput's bits, before any is held back.
        assert_eq!(published[3], Some(host::xinput_buttons(CHORD | DOWN)));
        assert_eq!(published[2], Some(host::xinput_buttons(CHORD | MENU)));
        // A pad gone during the 400 ms: no trainer; back with the chord held, a new hold starts.
        let (got, toggles, _) = run2(&[
            (0, Some(CHORD), None),
            (200, None, None),
            (420, Some(CHORD), None),
            (700, Some(CHORD), None),
            (820, Some(CHORD), None),
            (900, Some(0), None),
        ]);
        assert_eq!(got.iter().map(|g| g[0]).collect::<Vec<_>>(), [Some(BUMPERS), None, Some(BUMPERS), Some(BUMPERS), Some(BUMPERS), Some(0)]);
        assert_eq!(toggles, 1, "400 ms after it came back");
        TRAINER.store(false, Ordering::Relaxed);
    }

    /// [`run`], with whether the settings menu (F1) reads its toggle at
    /// each poll, from the pads as [`Hub::read_host`] gives them to it.
    fn run_f1(polls: &[(u64, u32)]) -> (Vec<u32>, Vec<bool>, u32) {
        let slots = Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]);
        let hub = Hub::with_trainer(Box::new(Pads(slots.clone())), trainer);
        let t0 = Instant::now();
        let asked = leonida_menu::pad_toggles();
        let (mut title, mut f1) = (Vec::new(), Vec::new());
        for &(ms, buttons) in polls {
            slots[0].store(u64::from(buttons), Ordering::Relaxed);
            let (pads, _, for_menu) = hub.read_host(t0 + Duration::from_millis(ms));
            title.push(pads[0].unwrap().buttons);
            f1.push(menu_poll_state(&for_menu, &[]).0 & crate::settings::TOGGLE != 0);
        }
        (title, f1, leonida_menu::pad_toggles().wrapping_sub(asked))
    }

    /// A player's tape: View a little before Menu (30 ms) opened F1 and,
    /// behind it, the title's map. View waits for the chord: the title gets
    /// neither button, F1 opens, nothing is handed back after.
    #[test]
    fn view_then_menu_is_f1_alone() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let (title, f1, toggles) = run_f1(&[
            (0, VIEW),
            (8, VIEW),
            (30, VIEW | MENU),
            (100, VIEW | MENU),
            (500, VIEW | MENU),
            (600, 0),
            (700, 0),
            (900, 0),
        ]);
        assert_eq!(title, [0; 8], "no View, no Menu for the title");
        assert_eq!(f1, [false, false, true, true, true, false, false, false], "F1 reads the chord at 30 ms");
        assert_eq!(toggles, 0, "not the trainer's");
        // Menu let go first: View, still down, stays kept until let go, and is no press.
        let (title, f1, _) = run_f1(&[(0, VIEW), (30, VIEW | MENU), (200, VIEW), (300, VIEW), (400, 0), (600, 0)]);
        assert_eq!(title, [0; 6]);
        assert_eq!(f1, [false, true, false, false, false, false]);
        // View, then LB and RB one after the other: the other chord.
        let (title, f1, _) = run_f1(&[(0, VIEW), (20, LEFT_SHOULDER | VIEW), (40, BUMPERS | VIEW), (300, BUMPERS | VIEW), (400, 0), (600, 0)]);
        assert_eq!(title, [0, LEFT_SHOULDER, BUMPERS, BUMPERS, 0, 0], "LB and RB stay the title's, View does not reach it");
        assert_eq!(f1, [false, false, true, true, false, false]);
    }

    #[test]
    fn view_alone_reaches_the_title() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // A short press: let go before the wait is over, handed back for 150 ms.
        let (title, f1, _) = run_f1(&[(0, VIEW), (8, VIEW), (50, 0), (100, 0), (199, 0), (200, 0), (208, 0)]);
        assert_eq!(title, [0, 0, VIEW, VIEW, VIEW, 0, 0]);
        assert_eq!(f1, [false; 7]);
        // Held a second: the title's from 100 ms, held for as long as it is.
        let (title, f1, _) = run_f1(&[(0, VIEW), (50, VIEW), (99, VIEW), (100, VIEW), (500, VIEW), (1000, VIEW), (1008, 0), (1100, 0)]);
        assert_eq!(title, [0, 0, 0, VIEW, VIEW, VIEW, 0, 0]);
        assert_eq!(f1, [false; 8]);
        // Menu pressed once View is the title's: F1 as before (it reads both), View stays the title's.
        let (title, f1, _) = run_f1(&[(0, VIEW), (100, VIEW), (200, VIEW | MENU), (300, 0)]);
        assert_eq!(title, [0, VIEW, VIEW | MENU, 0]);
        assert_eq!(f1, [false, false, true, false]);
        // With LB alone (no chord): View waits, then is the title's; LB is the title's throughout.
        let (title, _, _) = run_f1(&[(0, LEFT_SHOULDER | VIEW), (100, LEFT_SHOULDER | VIEW), (300, 0)]);
        assert_eq!(title, [LEFT_SHOULDER, LEFT_SHOULDER | VIEW, 0]);
        // Two short presses: two presses for the title, apart.
        let (title, _, _) = run_f1(&[(0, VIEW), (30, 0), (60, VIEW), (90, 0), (180, 0), (188, 0), (300, 0), (338, 0), (346, 0)]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, 0, VIEW, VIEW, 0, 0]);
        // Let go just after the wait (108 ms): seen at 100 ms, kept down
        // for the title until 250 ms (150 ms, a frame at 15 fps sees it).
        let (title, _, _) = run_f1(&[(0, VIEW), (100, VIEW), (108, 0), (200, 0), (249, 0), (250, 0), (258, 0)]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, VIEW, 0, 0]);
        // Held 140 ms: down for the title from 100 to 250 ms too.
        let (title, _, _) = run_f1(&[(0, VIEW), (100, VIEW), (140, 0), (249, 0), (250, 0)]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, 0]);
        // A tap (0-30 ms), then a press from 60 to 170 ms whose wait ends
        // while the tap is handed back (30-180 ms): two presses for the
        // title, a poll with View up between them, the second 150 ms.
        let (title, _, _) = run_f1(&[
            (0, VIEW),
            (30, 0),
            (60, VIEW),
            (100, VIEW),
            (160, VIEW),
            (170, 0),
            (180, 0),
            (188, 0),
            (300, 0),
            (338, 0),
            (346, 0),
        ]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, VIEW, VIEW, 0, VIEW, VIEW, 0, 0]);
        // The same second press held on past the hand-back: up for a poll,
        // then the title's, kept down 150 ms from when it shows.
        let (title, _, _) = run_f1(&[(0, VIEW), (30, 0), (60, VIEW), (160, VIEW), (180, VIEW), (188, VIEW), (200, 0), (337, 0), (338, 0)]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, 0, VIEW, VIEW, VIEW, 0]);
    }

    #[test]
    fn a_pad_gone_or_a_chord_during_a_hand_back() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // The pad gone while View waits: nothing handed back when it comes
        // back; View held then is a fresh press that waits again.
        let (got, _, _) = run2(&[(0, Some(VIEW), None), (30, None, None), (60, Some(0), None), (300, Some(0), None)]);
        assert_eq!(got.iter().map(|g| g[0]).collect::<Vec<_>>(), [Some(0), None, Some(0), Some(0)]);
        let (got, _, _) = run2(&[(0, Some(VIEW), None), (30, None, None), (60, Some(VIEW), None), (140, Some(VIEW), None), (160, Some(VIEW), None)]);
        assert_eq!(got.iter().map(|g| g[0]).collect::<Vec<_>>(), [Some(0), None, Some(0), Some(0), Some(VIEW)]);
        // A tap handed back (30-180 ms), then View + Menu during it: F1
        // reads the chord; the title keeps the tap it was given, gets no
        // Menu, and nothing more once the chord is let go.
        let (title, f1, _) = run_f1(&[(0, VIEW), (30, 0), (60, VIEW), (80, VIEW | MENU), (180, VIEW | MENU), (188, VIEW | MENU), (400, 0), (500, 0)]);
        assert_eq!(title, [0, VIEW, VIEW, VIEW, 0, 0, 0, 0]);
        assert_eq!(f1, [false, false, false, true, true, true, false, false]);
    }

    #[test]
    fn menu_then_view_is_unchanged() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        // Menu first is the title's at once, as before; View joining it is
        // the chord: F1 reads it, the title gets neither from then on.
        let (title, f1, toggles) = run_f1(&[(0, MENU), (30, MENU | VIEW), (200, MENU | VIEW), (300, 0), (500, 0)]);
        assert_eq!(title, [MENU, 0, 0, 0, 0]);
        assert_eq!(f1, [false, true, true, false, false]);
        assert_eq!(toggles, 0);
        // LB + RB held, then View: the chord at once.
        let (title, f1, _) = run_f1(&[(0, BUMPERS), (30, BUMPERS | VIEW), (200, BUMPERS | VIEW), (300, 0)]);
        assert_eq!(title, [BUMPERS, BUMPERS, BUMPERS, 0]);
        assert_eq!(f1, [false, true, true, false]);
    }

    /// A DualSense (USB) and a DualShock 4: Create (Share) before Options,
    /// Create alone, as their reports read.
    #[test]
    fn create_waits_for_options_on_a_playstation_pad() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        use playstation::{Sony, parse};
        // Report 0x01, sticks centred; the second button byte has Create (0x10) and Options (0x20).
        let dualsense = |second: u8| {
            let mut r = vec![0u8; 64];
            r[0] = 0x01;
            r[1..5].copy_from_slice(&[128; 4]);
            r[8] = 0x08; // d-pad at rest
            r[9] = second;
            parse(Sony::DualSense, &r, false).unwrap().buttons
        };
        let dualshock = |second: u8| {
            let mut r = vec![0u8; 64];
            r[0] = 0x01;
            r[1..5].copy_from_slice(&[128; 4]);
            r[5] = 0x08;
            r[6] = second;
            parse(Sony::DualShock4, &r, false).unwrap().buttons
        };
        for read in [&dualsense as &dyn Fn(u8) -> u32, &dualshock] {
            let (create, both, none) = (read(0x10), read(0x30), read(0));
            assert_eq!((create, both, none), (VIEW, VIEW | MENU, 0));
            let (title, f1, _) = run_f1(&[(0, create), (30, both), (300, both), (400, none), (600, none)]);
            assert_eq!(title, [0; 5], "Create + Options: neither reaches the title");
            assert_eq!(f1, [false, true, true, false, false]);
            let (title, _, _) = run_f1(&[(0, create), (50, none), (200, none), (208, none)]);
            assert_eq!(title, [0, VIEW, 0, 0], "a short Create: handed back");
            let (title, _, _) = run_f1(&[(0, create), (100, create), (1000, create), (1008, none)]);
            assert_eq!(title, [0, VIEW, VIEW, 0], "Create held: the title's, held");
        }
    }

    /// The gamepad only: a key held reaches neither the title's keyboard nor its pads, with a pad connected or none, while
    /// F1's menu still reads it; what the title is given with the other choices is as before.
    #[test]
    fn with_the_gamepad_only_the_title_gets_no_key_and_f1_still_does() {
        use mouse::ControlsMode::{Auto, Pad};
        let _mouse = mouse::tests::MOUSE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let key = |virtual_key| KeyState { scan_code: 0, code_point: 0, virtual_key, dead_key: false };
        let held = || vec![key(b'W'), key(mouse::menu_key())];
        // Whether the title's keyboard has these keys, and whether its pad is at rest.
        let given = |mode, pad: Option<PadState>, keys: Vec<KeyState>| {
            mouse::MODE_IN_TEST.set(Some(mode));
            let hub = Hub::with_trainer(Box::new(Pads(Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]))), trainer);
            let mut state = hub.state();
            state.poll_at(&hub.devices, [pad, None, None, None], for_title(held()), false, Instant::now());
            mouse::MODE_IN_TEST.set(None);
            let has = |index: usize, value| state.slots[index].history.back().is_some_and(|r| r.value == value);
            let pad = if pad.is_some() { 0 } else { FALLBACK };
            (has(KEYBOARD, Value::Keys(keys)), has(pad, Value::Pad(PadState::default())))
        };
        for pad in [None, Some(PadState::default())] {
            assert_eq!(given(Pad, pad, Vec::new()), (true, true), "no key, and none for the pads");
            assert_eq!(given(Auto, pad, held()), (true, false), "as before: W pushes the stick");
        }
        // F1's menu reads the keys before they are taken from the title.
        assert_ne!(menu_poll_state(&[None; PADS], &held()).0 & crate::settings::TOGGLE, 0);
    }

    /// The weapon wheel held on the one device and gone through with the other: the title's pad has both, poll after poll.
    #[test]
    fn a_pad_and_the_keyboard_and_mouse_play_at_the_same_time() {
        use mouse::ControlsMode::{Auto, Mnk, Pad};
        let _mouse = mouse::tests::MOUSE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tab = || vec![KeyState { scan_code: 0, code_point: 0, virtual_key: 0x09, dead_key: false }];
        let lb = PadState { buttons: LEFT_SHOULDER, right_x: 0.05, ..Default::default() };
        let other = PadState { buttons: X, right_x: -0.8, ..Default::default() };
        let given = |mode, pad: PadState, keys: Vec<KeyState>, dx: i32| {
            mouse::MODE_IN_TEST.set(Some(mode));
            let hub = Hub::with_trainer(Box::new(Pads(Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]))), trainer);
            let mut state = hub.state();
            // The key first, as a hand has it; then the pad, held, and the mouse that goes on.
            state.poll_at(&hub.devices, [Some(PadState::default()), None, None, None], keys.clone(), false, Instant::now());
            for _ in 0..4 {
                mouse::tests::push(dx, 0);
                state.poll_at(&hub.devices, [Some(pad), None, None, None], keys.clone(), false, Instant::now());
            }
            let Some(&Value::Pad(read)) = state.slots[0].history.back().map(|r| &r.value) else { panic!("no reading of the pad") };
            // (All let go at the end: the wheel would stay open for what comes after, and the mouse go on.)
            mouse::tests::rest();
            state.poll_at(&hub.devices, [Some(PadState::default()), None, None, None], Vec::new(), false, Instant::now());
            mouse::MODE_IN_TEST.set(None);
            read
        };
        // A key that comes with a button is the button's, but not for who chose the keyboard.
        let with_a_button = |mode| {
            mouse::MODE_IN_TEST.set(Some(mode));
            let hub = Hub::with_trainer(Box::new(Pads(Arc::new([AtomicU64::new(GONE), AtomicU64::new(GONE)]))), trainer);
            let mut state = hub.state();
            let mut buttons = 0;
            // (Let go at the end: the wheel would stay open for what comes after.)
            for keys in [tab(), tab(), Vec::new()] {
                state.poll_at(&hub.devices, [Some(PadState { buttons: X, ..Default::default() }), None, None, None], keys, false, Instant::now());
                match state.slots[0].history.back().map(|r| &r.value) {
                    Some(Value::Pad(pad)) => buttons |= pad.buttons,
                    _ => panic!("no reading of the pad"),
                }
            }
            mouse::MODE_IN_TEST.set(None);
            buttons
        };
        assert_eq!((with_a_button(Auto), with_a_button(Mnk)), (X, LEFT_SHOULDER | X));
        for mode in [Auto, Mnk] {
            // LB of the pad, the mouse to the right: past the stick's dead zone, where the pad's own rests.
            let wheel = given(mode, lb, Vec::new(), 40);
            assert!(wheel.buttons == LEFT_SHOULDER && wheel.right_x > 0.24, "{wheel:?}");
            // The wheel's key, and a button and the stick of the pad.
            let wheel = given(mode, other, tab(), 0);
            assert_eq!((wheel.buttons, wheel.right_x), (LEFT_SHOULDER | X, -0.8));
            // A knock of the mouse does not take a stick that is pushed.
            assert_eq!(given(mode, other, Vec::new(), 1).right_x, -0.8);
            // One pushed a little stays the pad's against a fast mouse, but for who chose the mouse.
            let little = given(mode, PadState { right_x: -0.4, ..Default::default() }, Vec::new(), 400).right_x;
            assert_eq!(little == -0.4, mode == Auto, "{little} with the keyboard chosen: {}", mode == Mnk);
        }
        assert_eq!(given(Pad, lb, tab(), 40), lb, "the gamepad only");
    }

    /// The real switch: off while the settings menu (F1) is open, whatever the trainer says.
    #[test]
    fn the_trainer_takes_no_chord_while_f1_is_open() {
        let _mouse = super::mouse::tests::MOUSE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::settings::set_menu_open_for_test(true);
        let open = trainer_takes_its_chord();
        crate::settings::set_menu_open_for_test(false);
        assert!(!open);
        assert_eq!(trainer_takes_its_chord(), leonida_menu::enabled());
    }

    #[test]
    fn once_toggled_menu_stays_kept_until_let_go() {
        let mut chord = TrainerChord::default();
        let t0 = Instant::now();
        assert_eq!(chord.step(CHORD, true, t0), (BUMPERS, false));
        // Toggled, then LB and RB let go with Menu still down: Menu stays kept until let go.
        assert_eq!(chord.step(CHORD, true, t0 + TRAINER_HOLD), (BUMPERS, true));
        assert_eq!(chord.step(MENU, true, t0 + TRAINER_HOLD * 2), (0, false));
        assert_eq!(chord.step(0, true, t0 + TRAINER_HOLD * 3), (0, false), "no press handed back");
        assert_eq!(chord.step(MENU, true, t0 + TRAINER_HOLD * 4), (MENU, false), "a fresh Menu is the title's");
    }
}

/// `held` kept from every pad the title reads.
fn hold_buttons(pads: &mut [Option<PadState>; PADS], held: u32) {
    if held != 0 {
        for pad in pads.iter_mut().flatten() {
            pad.buttons &= !held;
        }
    }
}

#[cfg(test)]
#[test]
fn an_emptied_xinput_slot_is_asked_about_often_through_the_grace_period() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    assert_eq!(host::recheck_after(None), ms(1000), "no slot emptied: once a second");
    for since in [0, 100, 1500, 2500, 2999] {
        assert_eq!(host::recheck_after(Some(ms(since))), ms(100), "{since} ms after");
    }
    assert!(ms(2999) > grace::GRACE_XINPUT, "fast for the whole grace period");
    assert_eq!(host::recheck_after(Some(ms(3000))), ms(1000));
    // Four slots at XInput's worst 67 ms each plus the wait: a copy is
    // seen well inside the grace period after a second of coming.
    assert!(ms(1000) + ms(100) + 4 * ms(67) < grace::GRACE_XINPUT);
}

#[cfg(test)]
#[test]
fn switched_off_the_stand_in_device_has_no_motors() {
    // As before the pad-drop handling: only a pad's own device has them.
    assert_eq!(Device::new(FALLBACK).info.rumble_motors != 0, grace::switch_on());
    assert_ne!(Device::new(0).info.rumble_motors, 0);
    assert_eq!(Device::new(KEYBOARD).info.rumble_motors, 0);
}

#[cfg(test)]
#[test]
fn the_buttons_the_trainer_reads_are_kept_from_every_pad() {
    use leonida_menu::input::PAD_MENU;
    let all = PadState { buttons: host::our_buttons(u16::MAX), ..PadState::default() };
    let mut pads: [Option<PadState>; PADS] = std::array::from_fn(|slot| (slot != 1).then_some(all));
    hold_buttons(&mut pads, host::our_buttons(PAD_MENU));
    let menu = host::our_buttons(PAD_MENU);
    assert_eq!(menu.count_ones(), 7, "the d-pad, A, B and X");
    for pad in pads.iter().flatten() {
        assert_eq!(pad.buttons & menu, 0, "none of the menu's buttons");
        assert_eq!(pad.buttons, all.buttons & !menu, "every other button");
    }
    assert!(pads[1].is_none());
    // XInput's bits and ours map both ways.
    assert_eq!(host::xinput_buttons(host::our_buttons(PAD_MENU)), PAD_MENU);
}

/// Host input: XInput pads, the keyboard while our process has focus.
mod host {
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW,
    };
    use windows_sys::Win32::UI::Input::XboxController::{
        XINPUT_GAMEPAD, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
        XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
        XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_LEFT_THUMB,
        XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START,
        XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState,
        XInputSetState,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    use super::*;

    /// Asking XInput about an empty slot is slow (up to 67 ms),
    /// so a thread of its own does it, this often
    /// ([`empty_slots`]); the poll thread asks only about slots with a pad.
    const EMPTY_SLOT_RECHECK: Duration = Duration::from_secs(1);
    /// For this long after a slot emptied, empty slots are asked about every
    /// [`EMPTY_SLOT_FAST`]: an emulator making its virtual pad again is seen
    /// inside the grace period (`grace::GRACE_XINPUT`), not a second late.
    const EMPTY_SLOT_FAST_FOR: Duration = Duration::from_secs(3);
    const EMPTY_SLOT_FAST: Duration = Duration::from_millis(100);
    /// When a slot last emptied ([`now`] + 1), 0 if none has.
    static EMPTIED_AT: AtomicU64 = AtomicU64::new(0);
    /// The thread asking about empty slots, woken when one empties.
    static EMPTY_SLOTS_THREAD: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

    /// How long the empty-slot thread waits before asking again, a slot
    /// having emptied `since_emptied` ago (`None`: none has).
    pub(super) fn recheck_after(since_emptied: Option<Duration>) -> Duration {
        match since_emptied {
            Some(since) if since < EMPTY_SLOT_FAST_FOR => EMPTY_SLOT_FAST,
            _ => EMPTY_SLOT_RECHECK,
        }
    }

    /// A slot emptied: ask about the empty slots now, then often.
    fn slot_emptied() {
        if !grace::switch_on() {
            return;
        }
        EMPTIED_AT.store(now().saturating_add(1), Ordering::Relaxed);
        if let Some(thread) = EMPTY_SLOTS_THREAD.get() {
            thread.unpark();
        }
    }
    /// Per host slot: a pad was there when it was last asked about.
    static CONNECTED: [std::sync::atomic::AtomicBool; PADS] = [const { std::sync::atomic::AtomicBool::new(false) }; PADS];
    /// A trigger pressed past this counts as down in the edge lines.
    const TRIGGER_DOWN: u8 = 128;

    /// Asks XInput about every slot that had no pad when last asked.
    fn empty_slots() {
        for (slot, connected) in CONNECTED.iter().enumerate() {
            if connected.load(Ordering::Relaxed) {
                continue;
            }
            let mut state = XINPUT_STATE::default();
            let asked = Instant::now();
            // SAFETY: room for the state.
            let found = unsafe { XInputGetState(slot as u32, &mut state) } == 0;
            stats::get_state(asked.elapsed(), false);
            connected.store(found, Ordering::Relaxed);
        }
    }

    const BUTTONS: [(u16, u32); 14] = [
        (XINPUT_GAMEPAD_START, MENU),
        (XINPUT_GAMEPAD_BACK, VIEW),
        (XINPUT_GAMEPAD_A, A),
        (XINPUT_GAMEPAD_B, B),
        (XINPUT_GAMEPAD_X, X),
        (XINPUT_GAMEPAD_Y, Y),
        (XINPUT_GAMEPAD_DPAD_UP, UP),
        (XINPUT_GAMEPAD_DPAD_DOWN, DOWN),
        (XINPUT_GAMEPAD_DPAD_LEFT, LEFT),
        (XINPUT_GAMEPAD_DPAD_RIGHT, RIGHT),
        (XINPUT_GAMEPAD_LEFT_SHOULDER, LEFT_SHOULDER),
        (XINPUT_GAMEPAD_RIGHT_SHOULDER, RIGHT_SHOULDER),
        (XINPUT_GAMEPAD_LEFT_THUMB, LEFT_STICK),
        (XINPUT_GAMEPAD_RIGHT_THUMB, RIGHT_STICK),
    ];

    /// Raw values, no dead zone: titles apply their own.
    pub(super) fn convert(pad: &XINPUT_GAMEPAD) -> PadState {
        let stick = |v: i16| (f32::from(v) / 32767.0).max(-1.0);
        PadState {
            buttons: BUTTONS
                .iter()
                .filter(|(host, _)| pad.wButtons & host != 0)
                .fold(0, |all, (_, bit)| all | bit),
            left_trigger: f32::from(pad.bLeftTrigger) / 255.0,
            right_trigger: f32::from(pad.bRightTrigger) / 255.0,
            left_x: stick(pad.sThumbLX),
            left_y: stick(pad.sThumbLY),
            right_x: stick(pad.sThumbRX),
            right_y: stick(pad.sThumbRY),
        }
    }

    /// XInput's button bits as ours.
    pub(super) fn our_buttons(buttons: u16) -> u32 {
        BUTTONS.iter().filter(|(host, _)| buttons & host != 0).fold(0, |all, (_, bit)| all | bit)
    }

    /// Our button bits as XInput's.
    pub(super) fn xinput_buttons(buttons: u32) -> u16 {
        BUTTONS.iter().filter(|(_, bit)| buttons & bit != 0).fold(0, |all, (host, _)| all | host)
    }

    /// Native PlayStation HID pad IDs currently assigned to each slot.
    static PS_SLOT_IDS: [AtomicU64; PADS] = [const { AtomicU64::new(u64::MAX) }; PADS];

    fn ps_slot(slot: usize, id: u64) {
        if PS_SLOT_IDS[slot].load(Ordering::Relaxed) != id {
            PS_SLOT_IDS[slot].store(id, Ordering::Relaxed);
        }
    }

    #[derive(Default)]
    pub(super) struct Host {
        packets: Packets,
        ps_cache: Vec<(u64, PadState)>,
    }

    impl Source for Host {
        fn pad(&mut self, slot: usize) -> Option<PadState> {
            // The slots are asked about once here, so that the first poll
            // sees the pads there are, then by a thread of their own.
            static EMPTY: std::sync::Once = std::sync::Once::new();
            EMPTY.call_once(|| {
                empty_slots();
                if let Err(why) = std::thread::Builder::new().spawn(|| {
                    leonida_tracy::thread_name("gameinput: empty slots");
                    let _ = EMPTY_SLOTS_THREAD.set(std::thread::current());
                    loop {
                        if grace::switch_on() {
                            let emptied = EMPTIED_AT.load(Ordering::Relaxed);
                            let since = (emptied != 0).then(|| Duration::from_micros(now().saturating_sub(emptied - 1)));
                            // Woken early when a slot empties (a spurious wake
                            // only asks once more).
                            std::thread::park_timeout(recheck_after(since));
                        } else {
                            // `LEONIDA_PAD_DROP_PAUSE=0`: once a second, as before.
                            std::thread::sleep(EMPTY_SLOT_RECHECK);
                        }
                        empty_slots();
                    }
                }) {
                    tracing::warn!("gameinput: could not start empty slots worker: {why}");
                }
            });
            if slot == 0 {
                if super::playstation::mode() == super::playstation::Mode::Off {
                    self.ps_cache.clear();
                } else {
                    super::playstation::pads_into(&mut self.ps_cache);
                }
            }
            if CONNECTED[slot].load(Ordering::Relaxed) {
                let mut state = XINPUT_STATE::default();
                let asked = Instant::now();
                // SAFETY: room for the state.
                let failed = unsafe { XInputGetState(slot as u32, &mut state) } != 0;
                stats::get_state(asked.elapsed(), !failed);
                if !failed {
                    ps_slot(slot, u64::MAX);
                    let down = u32::from(state.Gamepad.wButtons)
                        | (u32::from(state.Gamepad.bLeftTrigger >= TRIGGER_DOWN) << 16)
                        | (u32::from(state.Gamepad.bRightTrigger >= TRIGGER_DOWN) << 17);
                    let pad = convert(&state.Gamepad);
                    self.packets.read(slot, state.dwPacketNumber, down, &pad);
                    return Some(pad);
                }
                CONNECTED[slot].store(false, Ordering::Relaxed);
                self.packets.gone(slot);
                slot_emptied();
            }
            // Fall back to native PlayStation HID pads (DualSense / DualShock 4) in empty slots.
            let empty_before = (0..slot)
                .filter(|&i| !CONNECTED[i].load(Ordering::Relaxed))
                .count();
            if let Some(&(ps_id, ps_pad)) = self.ps_cache.get(empty_before) {
                ps_slot(slot, ps_id);
                return Some(ps_pad);
            }
            ps_slot(slot, u64::MAX);
            None
        }

        fn pad_is_playstation(&self, slot: usize) -> bool {
            PS_SLOT_IDS[slot].load(Ordering::Relaxed) != u64::MAX
        }

        fn keys(&mut self) -> Vec<KeyState> {
            keys()
        }

        fn rumbler(&self) -> Rumbler {
            Box::new(|slot, low, high| {
                let ps_id = PS_SLOT_IDS[slot].load(Ordering::Relaxed);
                if ps_id != u64::MAX {
                    super::playstation::rumble(ps_id, low, high);
                    return;
                }
                let speeds = XINPUT_VIBRATION {
                    wLeftMotorSpeed: low,
                    wRightMotorSpeed: high,
                };
                let asked = Instant::now();
                // SAFETY: a valid vibration; an empty slot just fails.
                unsafe { XInputSetState(slot as u32, &speeds) };
                stats::set_state(asked.elapsed());
            })
        }
    }

    /// Stops motors on any connected XInput pad on exit (idempotent; no-op when
    /// no XInput slot was marked connected).
    pub(super) fn stop_xinput_rumble() {
        let zero = XINPUT_VIBRATION {
            wLeftMotorSpeed: 0,
            wRightMotorSpeed: 0,
        };
        for (slot, connected) in CONNECTED.iter().enumerate() {
            if connected.swap(false, Ordering::AcqRel) {
                // SAFETY: plain struct; an empty slot just fails.
                unsafe { XInputSetState(slot as u32, &zero) };
            }
        }
    }

    /// Keys held down while our process has focus, none without it, and the
    /// keys the Lua mods hold for the title (`leonida.hold_keys`), with or
    /// without focus.
    pub(super) fn keys() -> Vec<KeyState> {
        let mut held: Vec<u8> = if focused() {
            // Left/right modifier keys only, as devices report them; no mouse buttons (below 0x08).
            (0x08..=0xFE_u8)
                .filter(|vk| !(0x10..=0x12).contains(vk))
                // The keys the trainer menu (F4) reads, while it is open.
                .filter(|&vk| !leonida_menu::withheld_key(vk))
                // SAFETY: plain queries.
                .filter(|&vk| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0)
                .collect()
        } else {
            Vec::new()
        };
        for vk in leonida_menu::knobs::injected_keys() {
            if !held.contains(&vk) {
                held.push(vk);
            }
        }
        key_states(held.into_iter())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn key_states_preserve_order_and_virtual_keys() {
            let keys = key_states([b'A', b'B', b'Z'].into_iter());

            assert_eq!(
                keys.iter().map(|key| key.virtual_key).collect::<Vec<_>>(),
                [b'A', b'B', b'Z']
            );
            assert!(keys.iter().all(|key| key.code_point == 0 && !key.dead_key));
        }
    }

    fn key_states(held: impl Iterator<Item = u8>) -> Vec<KeyState> {
        held.map(|vk| KeyState {
            // SAFETY: plain query.
            scan_code: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC_EX) },
            virtual_key: vk,
            // shortcut: no characters (code point 0);
            // the title reads scan codes and virtual keys only.
            ..Default::default()
        })
        .collect()
    }

    /// The foreground window is one of ours (the title's or our fallback).
    pub(super) fn focused() -> bool {
        let mut process = 0;
        // SAFETY: plain queries; a null window gives process 0.
        unsafe {
            GetWindowThreadProcessId(GetForegroundWindow(), &mut process);
            process == GetCurrentProcessId()
        }
    }

}

/// `LEONIDA_TRAINER=1` (off by default): a page shared with a mod menu running inside the title
/// (the Z-ROX trainer). We publish the host pads' buttons there, and while the menu says it is
/// open, the buttons that drive it (D-pad, A, B, LB, RB) are held back from the title, so they
/// move the menu and not the game. The menu writes a heartbeat; one that stops (the menu gone)
/// ends the hold within a second. Without the switch no page is mapped and nothing changes.
///
/// Ported from Darner / Zettrox's `cgbj-controller-hold.patch` (Z-ROX), GPL-3.0.
mod menu_share {
    use super::{A, B, DOWN, LEFT, LEFT_SHOULDER, RIGHT, RIGHT_SHOULDER, UP};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{LazyLock, Mutex};
    use std::time::{Duration, Instant};

    /// "ZROX" in the address, 64 KiB aligned; the menu looks for the page here.
    pub const ADDRESS: usize = 0x5A52_4F58_0000;
    const MAGIC: u32 = 0x5A52_4F58;
    const MENU_BUTTONS: u32 = UP | DOWN | LEFT | RIGHT | A | B | LEFT_SHOULDER | RIGHT_SHOULDER;

    #[repr(C)]
    struct Page {
        magic: AtomicU32,
        version: AtomicU32,
        buttons: AtomicU32,
        menu_open: AtomicU32,
        heartbeat: AtomicU32,
    }

    static PAGE: LazyLock<Option<&'static Page>> =
        LazyLock::new(|| if super::super::trainer() { map() } else { None });
    static BEAT: Mutex<(u32, Option<Instant>)> = Mutex::new((0, None));

    #[cfg(windows)]
    fn map() -> Option<&'static Page> {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
        // SAFETY: a fresh committed page at a fixed address, or null if it is taken.
        let at = unsafe { VirtualAlloc(ADDRESS as *const _, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        if at as usize != ADDRESS {
            tracing::info!("trainer menu page not mapped (address taken)");
            return None;
        }
        // SAFETY: committed, zeroed, ours for the process' life; only atomics live there.
        let page = unsafe { &*(at as *const Page) };
        page.version.store(1, Ordering::Relaxed);
        page.magic.store(MAGIC, Ordering::Release);
        tracing::info!("trainer menu page mapped (LEONIDA_TRAINER=1)");
        Some(page)
    }

    #[cfg(not(windows))]
    fn map() -> Option<&'static Page> {
        None
    }

    /// Publishes the host pads' `buttons`; returns the buttons to hold back from the title.
    pub fn exchange(buttons: u32) -> u32 {
        let Some(page) = *PAGE else { return 0 };
        page.buttons.store(buttons, Ordering::Release);
        if page.menu_open.load(Ordering::Acquire) != 1 {
            return 0;
        }
        let beat = page.heartbeat.load(Ordering::Acquire);
        let mut last = BEAT.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if last.0 != beat || last.1.is_none() {
            *last = (beat, Some(now));
        }
        if last.1.is_some_and(|t| now.duration_since(t) > Duration::from_secs(1)) {
            return 0;
        }
        MENU_BUTTONS
    }
}
