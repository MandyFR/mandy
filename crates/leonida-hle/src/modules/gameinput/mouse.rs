//! Full Mouse & Keyboard support for `leonida` (`LEONIDA_CONTROLS=auto|mnk|pad`).
//!
//! - Raw Input (`WM_INPUT`) mouse look mapped smoothly to the right analog stick
//! - Mouse buttons: LMB = Right Trigger (Shoot/Gas), RMB = Left Trigger (Aim/Brake),
//!   MMB = Right Stick Click, XButton1 = LB, XButton2 = RB
//! - Scroll wheel (`WM_MOUSEWHEEL`) for weapon/radio cycling (`LEONIDA_WHEEL_SENS`, `LEONIDA_WHEEL_SCROLL_INVERT`)
//! - Natural PC action-game keybinds + customizable `controls.ini` beside `leonida`
//! - Auto cursor capture on window click (when in `mnk` mode or no controller used),
//!   auto release on focus loss, `F1` menu open, or `Alt+Tab`
//! - In gamepad-only mode, hide the OS cursor only over the client area while
//!   the game window is foreground; keep title-bar and resize cursors visible
//! - While captured, the OS cursor is centre-locked (`ClipCursor` 1×1) so relative
//!   Raw Input look does not stall at the window edges (#1063)
//! - Windows gives a process's raw mouse motion to one window, the last that asked: an overlay
//!   in the game's process that asks for it takes the look away, and one that lets it go leaves
//!   nobody with it. While the mouse is captured the registration is looked at once a second and
//!   taken back ([`keep_raw_mouse`]), and again each time the window comes to the front
//! - The motion is asked for by a window of a thread of its own and taken as it comes (`listener`);
//!   the game's window, emptied once a frame, does the rest
//! - On the world map the mouse is let go and drives the map (`crate::mapmouse`:
//!   click = waypoint, drag = pan, wheel = zoom); it is taken back when the map closes.
//!   With `LEONIDA_MAP_MOUSE=wheel` it stays captured there (no cursor): the wheel
//!   zooms and the buttons press what they press in play

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering,
};
use std::time::Instant;

use leonida_core::pad::{Letters, US_LETTERS, beside, letters_in_layout};

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK,
    UP, VIEW, X, Y, KeyState,
};

#[cfg(windows)]
mod listener;
pub(crate) mod other_keys;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControlsMode {
    Auto,
    Mnk,
    Pad,
}

/// The variable of "What you play with" in F1.
const CONTROLS_VAR: &str = "LEONIDA_CONTROLS";

#[cfg(test)]
thread_local! {
    /// What a test's own thread has for [`controls_mode`].
    pub(super) static MODE_IN_TEST: std::cell::Cell<Option<ControlsMode>> = const { std::cell::Cell::new(None) };
}

/// `LEONIDA_CONTROLS`, as F1 has it now (`leonida_core::live`).
pub fn controls_mode() -> ControlsMode {
    #[cfg(test)]
    if let Some(mode) = MODE_IN_TEST.get() {
        return mode;
    }
    static MODE: leonida_core::live::Live = leonida_core::live::Live::new(|| {
        let said = std::env::var(CONTROLS_VAR).or_else(|_| std::env::var("DARNER_CONTROLS"));
        controls_mode_of(said.ok().as_deref()) as u32
    });
    match MODE.get() {
        m if m == ControlsMode::Mnk as u32 => ControlsMode::Mnk,
        m if m == ControlsMode::Pad as u32 => ControlsMode::Pad,
        _ => ControlsMode::Auto,
    }
}

/// [`controls_mode`] for the variable's text.
fn controls_mode_of(said: Option<&str>) -> ControlsMode {
    match said.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "mnk" | "kbm" | "kb" | "mouse" | "keyboard" => ControlsMode::Mnk,
        "pad" | "controller" | "gamepad" => ControlsMode::Pad,
        _ => ControlsMode::Auto,
    }
}

/// Whether the player chose the gamepad only: the title then gets nothing of the keyboard and the mouse, not even where no
/// pad is connected, and the pointer is never held in the window. Our own keys, and F1 with the mouse, stay.
pub(super) fn pad_only() -> bool {
    controls_mode() == ControlsMode::Pad
}

/// Whether the mouse and the keyboard play now.
pub fn mnk_enabled() -> bool {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    plays_with_mouse(controls_mode(), MNK_LIVE_ENABLED.load(Ordering::Relaxed))
}

/// [`mnk_enabled`] under F1's `mode`, with `switch` the `enabled` of `controls.ini`: a gamepad alone keeps them out
/// whatever it says. Asked at each use, for F1 changes the mode in play.
fn plays_with_mouse(mode: ControlsMode, switch: bool) -> bool {
    mode != ControlsMode::Pad && switch
}

/// Whether the mouse and the keyboard play in this run, or may be let in by F1 while the title runs: what they need of
/// the title is put in its code before it runs, and stands by until then.
pub fn mnk_may_play() -> bool {
    mnk_enabled() || crate::settings::follows(CONTROLS_VAR)
}

static RAW_DX: AtomicI32 = AtomicI32::new(0);
static RAW_DY: AtomicI32 = AtomicI32::new(0);
static WHEEL_ACCUM: AtomicI32 = AtomicI32::new(0);
static MOUSE_BUTTONS: AtomicU32 = AtomicU32::new(0);
/// Mouse button-down messages on the window, every one: the click that
/// captures the mouse never reaches [`MOUSE_BUTTONS`].
static BUTTON_PRESSES: AtomicU32 = AtomicU32::new(0);

/// Raw mouse travel while captured, |dx| + |dy| in counts, and
/// [`WHEEL_TRAVEL`] per wheel message (wraps): aiming or scrolling is using
/// the mouse as much as a click is.
static MOUSE_TRAVEL: AtomicU32 = AtomicU32::new(0);
/// The travel a wheel message counts for: enough on its own.
pub(super) const WHEEL_TRAVEL: u32 = 1 << 10;

/// How many mouse button-down messages the window has had, and the mouse's
/// travel ([`MOUSE_TRAVEL`]); both wrap.
pub(super) fn activity() -> (u32, u32) {
    (BUTTON_PRESSES.load(Ordering::Relaxed), MOUSE_TRAVEL.load(Ordering::Relaxed))
}
static CAPTURED: AtomicBool = AtomicBool::new(false);
static RAW_INPUT_HWND: Mutex<usize> = Mutex::new(0);
static CAPTURE_HWND: AtomicUsize = AtomicUsize::new(0);
/// The looks at who gets the raw mouse motion ([`keep_raw_mouse`]).
static RAW_WATCH: RawWatch = RawWatch::new();
#[cfg(windows)]
static CAPTURE_STATE_LOCK: Mutex<()> = Mutex::new(());
static STORE_INIT: AtomicBool = AtomicBool::new(false);
static MNK_LIVE_ENABLED: AtomicBool = AtomicBool::new(true);
static REBIND_CAPTURING: AtomicBool = AtomicBool::new(false);
static REBIND_MOUSE_VK: AtomicU8 = AtomicU8::new(0);
static CONFIG_REV: AtomicU64 = AtomicU64::new(0);
static SENS_BITS: AtomicU32 = AtomicU32::new(0);
static INVERT_Y: AtomicBool = AtomicBool::new(false);
static WHEEL_INVERT: AtomicBool = AtomicBool::new(false);
/// The keyboard gas's ramp (`controls.ini` `gas_rise_ms`, default 0, off): the milliseconds a held key takes from 0
/// to full gas, at the wheel with `keyboard_driving`; and `gas_fall_ms` (default 250, 0 at once) back down.
static GAS_RISE_MS: AtomicU32 = AtomicU32::new(0);
static GAS_FALL_MS: AtomicU32 = AtomicU32::new(GAS_FALL_DEFAULT_MS as u32);
const GAS_FALL_DEFAULT_MS: u16 = 250;
/// Longest gas ramp `controls.ini` may ask for.
pub(crate) const GAS_RAMP_MAX_MS: u16 = 5000;
/// `lmb_melee` / `LEONIDA_LMB_MELEE` (off by default): on foot and unarmed, the
/// left mouse button also presses X (melee). Needs the weapon read
/// (`crate::vehicle::is_unarmed`, build 1.0.2.1).
static LMB_MELEE: AtomicBool = AtomicBool::new(false);
/// `ads_sensitivity` / `LEONIDA_ADS_SENS` (1.0 by default: no change): the look
/// sensitivity multiplier while aiming a weapon on foot (stick and direct camera).
static ADS_SENS_BITS: AtomicU32 = AtomicU32::new(0);
/// Aiming a weapon on foot now (set by `mnk_pad`).
static ARMED_AIMING: AtomicBool = AtomicBool::new(false);
/// `walk_scale` / `LEONIDA_WALK_SCALE`: the left stick's length while the walk key is held.
static WALK_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
const DEFAULT_WALK_SCALE: f32 = 0.4;
/// Vehicle camera auto-center mode (`vehicle_auto_center` / `LEONIDA_VEHICLE_AUTO_CENTER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AutoCenterMode {
    /// Stock title behavior: auto-center vehicle camera normally.
    On = 0,
    /// Hold camera free for 1.5 s after mouse motion, then auto-center
    /// smoothly. The default: the mouse looks around, and the camera comes
    /// back behind the vehicle.
    #[default]
    Auto = 1,
    /// Never auto-center vehicle camera while in a vehicle.
    Off = 2,
}

impl AutoCenterMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }

    pub fn ini_value(self) -> &'static str {
        match self {
            Self::On => "1",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }

    /// A value read from a saved controls file. Before 2.1.1 off was saved as
    /// `0`, and many players had the camera stay where the mouse left it,
    /// never behind the vehicle: a `0` from then is read as `auto` once (the
    /// file is saved with the new values at the next change), and off is now
    /// saved as `off`, which stays off.
    pub fn parse_saved(v: &str) -> Option<Self> {
        if v.trim() == "0" {
            return Some(Self::Auto);
        }
        Self::parse(v)
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Auto,
            2 => Self::Off,
            _ => Self::On,
        }
    }

    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "auto" | "delay" | "pc" => Some(Self::Auto),
            "0" | "off" | "false" | "no" => Some(Self::Off),
            "1" | "on" | "true" | "yes" => Some(Self::On),
            _ => None,
        }
    }
}

static VEHICLE_AUTO_CENTER_MODE: AtomicU8 = AtomicU8::new(AutoCenterMode::Auto as u8);
/// `keyboard_driving` / `LEONIDA_KEYBOARD_DRIVING` (on by default in Classic PC; `crate::vehicle`).
static KEYBOARD_DRIVING: AtomicBool = AtomicBool::new(false);
/// The capture was let go because the world map opened; taken back when it closes.
static MAP_RELEASED: AtomicBool = AtomicBool::new(false);
/// Capture handoff across the F1 settings menu open/close lifecycle (matching
/// `MAP_RELEASED`): 0 = idle, 1 = F1 released capture before the 8 ms poll
/// thread opened the menu, 2 = menu observed open (re-capture once it closes).
const MENU_CAP_IDLE: u8 = 0;
const MENU_CAP_F1_PENDING: u8 = 1;
const MENU_CAP_OPEN: u8 = 2;
static MENU_CAPTURE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(MENU_CAP_IDLE);
/// The player let the mouse go with F6: the cursor shows over the window
/// until the capture is taken again.
static MOUSE_LET_GO: AtomicBool = AtomicBool::new(false);
/// True while the player holds `right_stick_mouse` (default Alt) under
/// `LEONIDA_MOUSE_CAMERA=direct` to steer the 360-degree Right Stick with the mouse.
static RIGHT_STICK_MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Cached map-open flag updated every 8 ms poll so high-rate `WM_INPUT` packets
/// avoid calling `mapmouse::is_map_active()` during live captured gameplay (with
/// a 50 ms staleness guard for hybrid `HOST_PAD_USED` sessions).
static MAP_OPEN_HINT: AtomicBool = AtomicBool::new(false);
static LAST_MAP_POLL_US: AtomicU64 = AtomicU64::new(0);
const MAP_HINT_MAX_AGE_US: u64 = 50_000;

pub fn right_stick_mouse_active() -> bool {
    RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed)
}

pub(crate) const MIN_SENS: f32 = 0.05;
pub(crate) const MAX_SENS: f32 = 10.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ControlMeta {
    pub(crate) key: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) default_text: &'static str,
}

/// The controls `controls.ini` binds and F1's keys page rebinds, in order.
pub(crate) const CONTROLS: &[ControlMeta] = &[
    ControlMeta {
        key: "move_up",
        aliases: &["moveup"],
        default_text: "W",
    },
    ControlMeta {
        key: "move_down",
        aliases: &["movedown"],
        default_text: "S",
    },
    ControlMeta {
        key: "move_left",
        aliases: &["moveleft"],
        default_text: "A",
    },
    ControlMeta {
        key: "move_right",
        aliases: &["moveright"],
        default_text: "D",
    },
    ControlMeta {
        key: "sprint",
        aliases: &["a"],
        default_text: "Shift",
    },
    ControlMeta {
        key: "jump",
        aliases: &["x"],
        default_text: "Space",
    },
    ControlMeta {
        key: "reload",
        aliases: &["b"],
        default_text: "R",
    },
    ControlMeta {
        key: "enter_vehicle",
        aliases: &["y"],
        default_text: "F",
    },
    ControlMeta {
        key: "interact",
        aliases: &[],
        default_text: "E",
    },
    ControlMeta {
        key: "weapon_wheel",
        aliases: &["lb"],
        default_text: "Tab",
    },
    ControlMeta {
        key: "cover",
        aliases: &["rb"],
        default_text: "Q",
    },
    ControlMeta {
        key: "crouch",
        aliases: &["ls"],
        default_text: "Ctrl",
    },
    ControlMeta {
        key: "look_behind",
        aliases: &["rs"],
        default_text: "C",
    },
    ControlMeta {
        key: "focus",
        aliases: &[],
        default_text: "CapsLock",
    },
    ControlMeta {
        key: "menu",
        aliases: &["start"],
        default_text: "Esc",
    },
    ControlMeta {
        key: "view",
        aliases: &["back", "select"],
        default_text: "V",
    },
    ControlMeta {
        key: "dpad_up",
        aliases: &["dpadup"],
        default_text: "Up",
    },
    ControlMeta {
        key: "dpad_down",
        aliases: &["dpaddown"],
        default_text: "Down",
    },
    ControlMeta {
        key: "dpad_left",
        aliases: &["dpadleft"],
        default_text: "Left",
    },
    ControlMeta {
        key: "dpad_right",
        aliases: &["dpadright"],
        default_text: "Right",
    },
    ControlMeta {
        key: "shoot_key",
        aliases: &["rt"],
        default_text: "X",
    },
    ControlMeta {
        key: "aim_key",
        aliases: &["lt"],
        default_text: "Z",
    },
    ControlMeta {
        key: "handbrake",
        aliases: &[],
        default_text: "Space",
    },
    ControlMeta {
        key: "right_stick_mouse",
        aliases: &["rightstickmouse"],
        default_text: "Alt",
    },
    ControlMeta {
        key: "walk",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "horn",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "radio_wheel",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "headlights",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "left_stick_drag",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "right_stick_drag",
        aliases: &[],
        default_text: "none",
    },
    ControlMeta {
        key: "flight_throttle_up",
        aliases: &["flightthrottleup"],
        default_text: "MOUSE1, NUMADD",
    },
    ControlMeta {
        key: "flight_throttle_down",
        aliases: &["flightthrottledown"],
        default_text: "MOUSE2, NUMSUBTRACT",
    },
    ControlMeta {
        key: "flight_yaw_left",
        aliases: &["flightyawleft"],
        default_text: "Q, NUM7",
    },
    ControlMeta {
        key: "flight_yaw_right",
        aliases: &["flightyawright"],
        default_text: "E, NUM9",
    },
    ControlMeta {
        key: "flight_pitch_down",
        aliases: &["flightpitchdown"],
        default_text: "W, NUM8",
    },
    ControlMeta {
        key: "flight_pitch_up",
        aliases: &["flightpitchup"],
        default_text: "S, NUM5",
    },
    ControlMeta {
        key: "flight_roll_left",
        aliases: &["flightrollleft"],
        default_text: "A, NUM4",
    },
    ControlMeta {
        key: "flight_roll_right",
        aliases: &["flightrollright"],
        default_text: "D, NUM6",
    },
    ControlMeta {
        key: "flight_fire",
        aliases: &["flightfire"],
        default_text: "SPACE, NUM0",
    },
    ControlMeta {
        key: "flight_gear",
        aliases: &["flightgear"],
        default_text: "G",
    },
    // Writes to the players of an online session (`crate::online_hud`): the title is never given it
    // then, and without a session the key does what it did.
    ControlMeta {
        key: "online_chat",
        aliases: &["onlinechat"],
        default_text: CHAT_KEY,
    },
    // Takes what another player holds out (`crate::online::together`); nothing without that.
    ControlMeta {
        key: "online_accept",
        aliases: &["onlineaccept"],
        default_text: ACCEPT_KEY,
    },
    // Keys of this program's own ([`FUNCTION_KEYS`]), no control of the title's.
    ControlMeta {
        key: "first_person_key",
        aliases: &[],
        default_text: "F7",
    },
    ControlMeta {
        key: "trainer_key",
        aliases: &[],
        default_text: "F4",
    },
    ControlMeta {
        key: "menu_key",
        aliases: &[],
        default_text: "F1",
    },
    ControlMeta {
        key: "panel_key",
        aliases: &[],
        default_text: "F3",
    },
];

/// The function keys that can be changed, for a mod may have the same one: what switches the first-person view, what
/// opens the trainer menu, what opens the settings menu and what shows the frame-rate counter. One of F1 to F12 that
/// nothing else here uses ([`refused`]), or none, but for the settings menu, which always has one
/// ([`always_has_a_key`]). They are of no layout: a change of one leaves the layout what it is, and a layout chosen
/// leaves them.
const FUNCTION_KEYS: [(&str, u8); 4] =
    [("first_person_key", 0x76), ("trainer_key", 0x73), ("menu_key", 0x70), ("panel_key", 0x72)];
/// Their places in it.
const EYES: usize = 0;
const TRAINER: usize = 1;
const SETTINGS: usize = 2;
const PANEL: usize = 3;

/// Those of the player now, 0 for none.
static FUNCTION_VKS: [AtomicU8; 4] = [
    AtomicU8::new(FUNCTION_KEYS[EYES].1),
    AtomicU8::new(FUNCTION_KEYS[TRAINER].1),
    AtomicU8::new(FUNCTION_KEYS[SETTINGS].1),
    AtomicU8::new(FUNCTION_KEYS[PANEL].1),
];

fn function_place(control: &str) -> Option<usize> {
    FUNCTION_KEYS.iter().position(|(key, _)| *key == control)
}

/// Whether the control is one of this program's own keys ([`FUNCTION_KEYS`]).
pub(crate) fn is_function_key(control: &str) -> bool {
    function_place(control).is_some()
}

/// Whether the control can never be left without a key: the settings menu, where the keys are chosen.
pub(crate) fn always_has_a_key(control: &str) -> bool {
    control == FUNCTION_KEYS[SETTINGS].0
}

fn function_vk(place: usize) -> u8 {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    FUNCTION_VKS[place].load(Ordering::Relaxed)
}

/// The key that switches the first-person view; 0 for none.
pub(crate) fn first_person_key() -> u8 {
    function_vk(EYES)
}

/// The key that opens and closes the settings menu; there always is one.
pub(crate) fn menu_key() -> u8 {
    function_vk(SETTINGS)
}

/// The key that shows the frame-rate counter; 0 for none.
pub(crate) fn panel_key() -> u8 {
    function_vk(PANEL)
}

/// [`refused`] of the key a control has by itself: another one was given it.
pub(crate) fn refused_default(control: &str) -> Option<&'static str> {
    refused(control, FUNCTION_KEYS[function_place(control)?].1)
}

/// Whether `vk` can be one of [`FUNCTION_KEYS`]: F1 to F12.
fn of_function_keys(vk: u8) -> bool {
    matches!(vk, 0x70..=0x7B)
}

/// What the file's text for one of [`FUNCTION_KEYS`] gives it, 0 for none; nothing for a key it cannot be.
fn function_key(text: &str) -> Option<u8> {
    match clean_binding(text)?.as_str() {
        "none" => Some(0),
        name => parse_vk(name).filter(|&vk| of_function_keys(vk)),
    }
}

/// [`FUNCTION_KEYS`] by the file's lines, their own without one.
///
/// The settings menu has its key first, always one, and nothing takes it: a menu that cannot be opened could not be
/// used to mend it. Then the counter. Another that names a key of these two keeps its own, or has none where that one
/// is gone too. Of the other two on the same key, the one that is there by itself gives way, else the first.
fn function_keys(entries: &HashMap<String, String>) -> [u8; 4] {
    let named = FUNCTION_KEYS.map(|(key, _)| entries.get(key).and_then(|text| function_key(text)));
    // The key a place has beside those `taken`, and whether the file named it.
    let beside = |place: usize, taken: &[u8]| {
        let free = |vk: &u8| *vk == 0 || !taken.contains(vk);
        let asked = named[place].filter(free);
        (asked.or(Some(FUNCTION_KEYS[place].1).filter(free)).unwrap_or(0), asked.is_some())
    };
    let menu = named[SETTINGS].filter(|&vk| vk != 0).unwrap_or(FUNCTION_KEYS[SETTINGS].1);
    let panel = beside(PANEL, &[menu]).0;
    let [(mut view, _), (mut trainer, asked)] = [EYES, TRAINER].map(|place| beside(place, &[menu, panel]));
    if view == trainer {
        if asked { view = 0 } else { trainer = 0 }
    }
    [view, trainer, menu, panel]
}

/// Why the control cannot have the key `vk` (a text of the catalogs); nothing where it can.
pub(crate) fn refused(control: &str, vk: u8) -> Option<&'static str> {
    function_place(control)?;
    if !of_function_keys(vk) {
        return Some("look.key.function_only");
    }
    // F5 on foot, F6 the mouse, F8 the vehicle's camera (`handle_window_message`).
    let ours = match vk {
        0x74 | 0x75 => mnk_enabled(),
        0x77 => crate::vehicle::auto_center_hook_active(),
        _ => false,
    };
    let others = CONTROLS.iter().filter(|m| m.key != control).filter_map(|m| binding_text(m.key));
    let taken = ours || others.into_iter().any(|text| text.split(',').any(|name| parse_vk(name.trim()) == Some(vk)));
    taken.then_some("look.key.taken")
}

/// The key that writes to an online session's players: Y has no use in either
/// ready-made layout (T is the phone in Classic PC).
const CHAT_KEY: &str = "Y";
/// The key that takes what another player holds out: U has no use in them either.
const ACCEPT_KEY: &str = "U";

/// The keys that fly an aircraft from the pilot's seat (`flight_*`,
/// `flight_gear` in `controls.ini`). All unbound by default (the Modern PC
/// profile): mouse & keyboard then flies as before, through the on-foot keys.
#[derive(Clone, Debug, Default, PartialEq)]
struct FlightBinds {
    throttle_up: Vec<u8>,
    throttle_down: Vec<u8>,
    yaw_left: Vec<u8>,
    yaw_right: Vec<u8>,
    pitch_down: Vec<u8>,
    pitch_up: Vec<u8>,
    roll_left: Vec<u8>,
    roll_right: Vec<u8>,
    fire: Vec<u8>,
    gear: Vec<u8>,
}

impl FlightBinds {
    fn all(&self) -> impl Iterator<Item = u8> + '_ {
        [
            &self.throttle_up,
            &self.throttle_down,
            &self.yaw_left,
            &self.yaw_right,
            &self.pitch_down,
            &self.pitch_up,
            &self.roll_left,
            &self.roll_right,
            &self.fire,
            &self.gear,
        ]
        .into_iter()
        .flatten()
        .copied()
    }

    /// Any flight key is bound: only then is the pilot's seat read and flown.
    fn any(&self) -> bool {
        self.all().next().is_some()
    }

    fn claims(&self, vk: u8) -> bool {
        self.all().any(|k| k == vk)
    }
}

const MB_LEFT: u32 = 1 << 0;
const MB_RIGHT: u32 = 1 << 1;
const MB_MIDDLE: u32 = 1 << 2;
const MB_X1: u32 = 1 << 3;
const MB_X2: u32 = 1 << 4;

#[derive(Clone, Debug, PartialEq)]
struct Bindings {
    // Map of virtual key code -> button bit
    buttons: Vec<(u8, u32)>,
    /// Keys or side mouse buttons that press LS + RS simultaneously (Focus / Special).
    focus_vks: Vec<u8>,
    left_trigger_vk: u8,
    right_trigger_vk: u8,
    move_up: Vec<u8>,
    move_down: Vec<u8>,
    move_left: Vec<u8>,
    move_right: Vec<u8>,
    /// Vehicle handbrake key when `keyboard_driving = 1` (default Space -> Xbox A,
    /// yielding back to Xbox X in Cinematic Camera so holding Space enables Auto Drive).
    handbrake_vk: u8,
    /// Modifier held under `LEONIDA_MOUSE_CAMERA=direct` to steer the analog Right Stick
    /// with the mouse (carjacking, lockpicking, fishing; default Alt).
    right_stick_mouse_vk: u8,
    /// Held: walk (the left stick shortened to `walk_scale`). None unless
    /// `walk` in controls.ini or `LEONIDA_WALK_KEY` names keys.
    walk_vks: Vec<u8>,
    /// Held while driving (`keyboard_driving`): sounds the horn (presses LS). None by default.
    horn_vks: Vec<u8>,
    /// Held while driving: radio / vehicle menu (presses D-pad Left). None by default.
    radio_vks: Vec<u8>,
    /// Held while driving: headlights (presses X). None by default.
    headlights_vks: Vec<u8>,
    /// Held: the mouse places the left / right stick (puzzle drag). None by default.
    left_drag_vks: Vec<u8>,
    right_drag_vks: Vec<u8>,
    /// Pilot-seat keys. None by default.
    flight: FlightBinds,
    /// Opens the online chat over the game ([`chat_key_held`]).
    chat_vks: Vec<u8>,
    /// Takes what another player holds out ([`accept_key_held`]).
    accept_vks: Vec<u8>,
    /// Turn the camera as a right stick does: up, left, down, right.
    look: [u8; 4],
    /// Of the left and right click (Mouse1, Mouse2), those that a line of a control on foot has, but for shooting and
    /// aiming.
    clicks: Vec<u8>,
}

impl Bindings {
    /// Whether the left or right click `vk` shoots or aims by itself. A control that has it has it alone: another one on
    /// foot, one of the wheel's at the wheel, or the other of the two.
    fn click_is_free(&self, vk: u8, driving: bool) -> bool {
        let other = if vk == 0x01 { self.left_trigger_vk } else { self.right_trigger_vk };
        let wheel = [&self.horn_vks, &self.radio_vks, &self.headlights_vks];
        let at_the_wheel = || self.handbrake_vk == vk || wheel.iter().any(|keys| keys.contains(&vk));
        other != vk && !self.clicks.contains(&vk) && !(driving && at_the_wheel())
    }

    /// The left click where it shoots on foot by itself, the right one where it aims: not where that is a button of the
    /// mouse by its line.
    fn click_of(&self, vk: u8) -> Vec<u8> {
        let own = if vk == 0x01 { self.right_trigger_vk } else { self.left_trigger_vk };
        Vec::from_iter((!is_mouse_vk(own) && self.click_is_free(vk, false)).then_some(vk))
    }

    /// Whether the button of the mouse that shoots is down.
    fn shoot_click(&self, mb: u32, driving: bool) -> bool {
        match self.right_trigger_vk {
            own if is_mouse_vk(own) => bound_vk_held(&[], mb, own),
            _ => mb & MB_LEFT != 0 && self.click_is_free(0x01, driving),
        }
    }

    /// Whether the title is given something for the key `vk`.
    fn plays(&self, vk: u8) -> bool {
        self.buttons.iter().any(|&(k, _)| k == vk)
            || [self.left_trigger_vk, self.right_trigger_vk, self.handbrake_vk, self.right_stick_mouse_vk].contains(&vk)
            || self.flight.claims(vk)
            || [
                &self.focus_vks,
                &self.move_up,
                &self.move_down,
                &self.move_left,
                &self.move_right,
                &self.walk_vks,
                &self.horn_vks,
                &self.radio_vks,
                &self.headlights_vks,
                &self.left_drag_vks,
                &self.right_drag_vks,
            ]
            .into_iter()
            .any(|keys| keys.contains(&vk))
    }
}

/// Whether a key that opens the online chat is among the keys down, `vks`.
pub(crate) fn chat_key_held(vks: &[u8]) -> bool {
    any_held(&load_config().chat_vks, vks)
}

/// Whether a key that takes what another player holds out is among the keys down.
pub(crate) fn accept_key_held(vks: &[u8]) -> bool {
    any_held(&load_config().accept_vks, vks)
}

fn any_held(keys: &[u8], vks: &[u8]) -> bool {
    vks.iter().any(|vk| keys.contains(vk) || side_of(*vk).is_some_and(|both| keys.contains(&both)))
}

/// Either Shift, Ctrl or Alt as the key that names both.
fn side_of(vk: u8) -> Option<u8> {
    matches!(vk, 0xA0..=0xA5).then(|| 0x10 + (vk - 0xA0) / 2)
}

fn parse_vk(name: &str) -> Option<u8> {
    let s = name.trim().to_ascii_uppercase();
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b);
        }
    }
    if let Some(hex) = s.strip_prefix("0X") {
        if let Ok(v) = u8::from_str_radix(hex, 16) {
            return Some(v);
        }
    }
    match s.as_str() {
        "MOUSE1" | "LMB" | "LEFTMOUSE" => Some(0x01),
        "MOUSE2" | "RMB" | "RIGHTMOUSE" => Some(0x02),
        "MOUSE3" | "MMB" => Some(0x04),
        "MOUSE4" | "XBUTTON1" => Some(0x05),
        "MOUSE5" | "XBUTTON2" => Some(0x06),
        "SPACE" | "SPACEBAR" => Some(0x20),
        "SHIFT" => Some(0x10),
        "LSHIFT" | "LEFT_SHIFT" | "LEFTSHIFT" => Some(0xA0),
        "RSHIFT" | "RIGHT_SHIFT" | "RIGHTSHIFT" => Some(0xA1),
        "CTRL" | "CONTROL" => Some(0x11),
        "LCTRL" | "LCONTROL" | "LEFT_CTRL" | "LEFTCTRL" => Some(0xA2),
        "RCTRL" | "RCONTROL" | "RIGHT_CTRL" | "RIGHTCTRL" => Some(0xA3),
        "ALT" | "MENU" => Some(0x12),
        "LALT" | "LMENU" | "LEFT_ALT" | "LEFTALT" => Some(0xA4),
        "RALT" | "RMENU" | "RIGHT_ALT" | "RIGHTALT" => Some(0xA5),
        "TAB" => Some(0x09),
        "ENTER" | "RETURN" => Some(0x0D),
        "ESC" | "ESCAPE" => Some(0x1B),
        "BACKSPACE" | "BACK" => Some(0x08),
        "UP" | "ARROW_UP" => Some(0x26),
        "DOWN" | "ARROW_DOWN" => Some(0x28),
        "LEFT" | "ARROW_LEFT" => Some(0x25),
        "RIGHT" | "ARROW_RIGHT" => Some(0x27),
        "CAPSLOCK" | "CAPS" => Some(0x14),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        "NUM0" | "NUMPAD0" => Some(0x60),
        "NUM1" | "NUMPAD1" => Some(0x61),
        "NUM2" | "NUMPAD2" => Some(0x62),
        "NUM3" | "NUMPAD3" => Some(0x63),
        "NUM4" | "NUMPAD4" => Some(0x64),
        "NUM5" | "NUMPAD5" => Some(0x65),
        "NUM6" | "NUMPAD6" => Some(0x66),
        "NUM7" | "NUMPAD7" => Some(0x67),
        "NUM8" | "NUMPAD8" => Some(0x68),
        "NUM9" | "NUMPAD9" => Some(0x69),
        "NUMMULTIPLY" | "NUMPADMULTIPLY" | "NUM*" => Some(0x6A),
        "NUMADD" | "NUMPADADD" | "NUMPLUS" | "NUM+" => Some(0x6B),
        "NUMSUBTRACT" | "NUMPADSUBTRACT" | "NUMMINUS" | "NUM-" => Some(0x6D),
        "NUMDECIMAL" | "NUMPADDECIMAL" | "NUM." => Some(0x6E),
        "NUMDIVIDE" | "NUMPADDIVIDE" | "NUM/" => Some(0x6F),
        "MINUS" | "-" => Some(0xBD),
        "EQUALS" | "PLUS" | "=" => Some(0xBB),
        "COMMA" | "," => Some(0xBC),
        "PERIOD" | "DOT" | "." => Some(0xBE),
        "SLASH" | "/" => Some(0xBF),
        "SEMICOLON" | ";" => Some(0xBA),
        "LBRACKET" | "[" => Some(0xDB),
        "RBRACKET" | "]" => Some(0xDD),
        "BACKSLASH" | "\\" => Some(0xDC),
        "GRAVE" | "TILDE" | "`" => Some(0xC0),
        "QUOTE" | "'" => Some(0xDE),
        _ => None,
    }
}

fn vk_name(vk: u8) -> String {
    if vk.is_ascii_uppercase() || vk.is_ascii_digit() {
        return (vk as char).to_string();
    }
    match vk {
        0x01 => "Mouse1".to_owned(),
        0x02 => "Mouse2".to_owned(),
        0x04 => "Mouse3".to_owned(),
        0x05 => "Mouse4".to_owned(),
        0x06 => "Mouse5".to_owned(),
        0x20 => "Space".to_owned(),
        0x10 => "Shift".to_owned(),
        0xA0 => "LShift".to_owned(),
        0xA1 => "RShift".to_owned(),
        0x11 => "Ctrl".to_owned(),
        0xA2 => "LCtrl".to_owned(),
        0xA3 => "RCtrl".to_owned(),
        0x12 => "Alt".to_owned(),
        0xA4 => "LAlt".to_owned(),
        0xA5 => "RAlt".to_owned(),
        0x09 => "Tab".to_owned(),
        0x0D => "Enter".to_owned(),
        0x1B => "Esc".to_owned(),
        0x08 => "Backspace".to_owned(),
        0x26 => "Up".to_owned(),
        0x28 => "Down".to_owned(),
        0x25 => "Left".to_owned(),
        0x27 => "Right".to_owned(),
        0x14 => "CapsLock".to_owned(),
        0x2D => "Insert".to_owned(),
        0x2E => "Delete".to_owned(),
        0x24 => "Home".to_owned(),
        0x23 => "End".to_owned(),
        0x21 => "PageUp".to_owned(),
        0x22 => "PageDown".to_owned(),
        0x70..=0x7B => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "NumMultiply".to_owned(),
        0x6B => "NumAdd".to_owned(),
        0x6D => "NumSubtract".to_owned(),
        0x6E => "NumDecimal".to_owned(),
        0x6F => "NumDivide".to_owned(),
        0xBD => "Minus".to_owned(),
        0xBB => "Equals".to_owned(),
        0xBC => "Comma".to_owned(),
        0xBE => "Period".to_owned(),
        0xBF => "Slash".to_owned(),
        0xBA => "Semicolon".to_owned(),
        0xDB => "LBracket".to_owned(),
        0xDD => "RBracket".to_owned(),
        0xDC => "Backslash".to_owned(),
        0xC0 => "Grave".to_owned(),
        0xDE => "Quote".to_owned(),
        other => format!("0x{other:02X}"),
    }
}

/// What the player's own keyboard prints on key `vk`, where that is a sign of its layout: the keys right of the letters,
/// left of the 1 and beside the left Shift. Their names here are a US keyboard's: on an AZERTY one `$` was called
/// "Semicolon", and `!` had no name at all. `to_char` is the layout's (`MapVirtualKeyExW`): the character without
/// Shift, its highest bit set for an accent that waits for a letter. None for a key with no sign, which keeps its name.
fn sign_on_key(vk: u8, to_char: impl Fn(u8) -> u32) -> Option<String> {
    if !matches!(vk, 0xBA..=0xC2 | 0xDB..=0xDF | 0xE1 | 0xE2) {
        return None;
    }
    let sign = char::from_u32(to_char(vk) & 0xFFFF).filter(|c| !c.is_control() && !c.is_whitespace())?;
    // A letter as the other keys' (`Ù`), unless its capital is two (`ß`).
    let mut capital = sign.to_uppercase();
    match (capital.next(), capital.next()) {
        (Some(one), None) => Some(one.to_string()),
        _ => Some(sign.to_string()),
    }
}

/// What the layout of the window in front (none: this thread's) has on key `vk` ([`sign_on_key`]).
#[cfg(windows)]
fn layout_char(vk: u8) -> u32 {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain queries; with no window in front the thread is 0, which is this one.
    unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut()));
        MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_CHAR, layout)
    }
}

#[cfg(not(windows))]
fn layout_char(_: u8) -> u32 {
    0
}

/// The keys the layout `layout` of Windows' (a handle, `HKL`) has where a US keyboard has its letters.
#[cfg(windows)]
fn letters_of(layout: isize) -> Letters {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK, MapVirtualKeyExW};
    // SAFETY: a plain query.
    letters_in_layout(|scan| unsafe { MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK, layout as _) })
}

/// The layout of the thread that asks: its window's, on the window's thread.
#[cfg(windows)]
fn layout_here() -> isize {
    // SAFETY: a plain query about this thread.
    unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout(0) as isize }
}

/// The letters of the keyboard before there is a window: this thread has the player's layout. (Those of a US one in the
/// tests, on whatever PC they run.)
fn letters_at_start() -> Letters {
    #[cfg(windows)]
    if !cfg!(test) {
        return letters_of(layout_here());
    }
    US_LETTERS
}

/// The first six letters of the keyboard, which it is called by: QWERTY, AZERTY.
fn keyboard_name(letters: &Letters) -> String {
    b"QWERTY".map(|letter| vk_name(letters[usize::from(letter - b'A')])).concat()
}

/// The window's keyboard has another layout, or may have: the ready-made keys go to their places on it. Nothing is
/// written to the player's file.
#[cfg(windows)]
fn follow_keyboard(layout: isize) {
    let letters = letters_of(layout);
    let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
    if guard.has_keyboard(letters) {
        tracing::info!(
            keyboard = %keyboard_name(&letters),
            "mouse & keyboard: the keyboard's layout changed, the keys keep their places"
        );
        sync_atomics(&guard);
    }
}

/// The keys whose sign is the layout's, with it: for the button pictures of the game (`leonida_game::prompts`).
pub fn printed_signs() -> Vec<(u8, String)> {
    (0xBA..=0xE2).filter_map(|vk| Some((vk, sign_on_key(vk, layout_char)?))).collect()
}

/// `text` ([`binding_text`]) with each key as the player's keyboard has it ([`sign_on_key`]). Signs stand between
/// points: a comma among commas is not seen.
fn as_printed(text: &str, to_char: impl Fn(u8) -> u32) -> String {
    let mut apart = ", ";
    let keys: Vec<String> = text
        .split(',')
        .map(str::trim)
        .map(|name| match parse_vk(name).and_then(|vk| sign_on_key(vk, &to_char)) {
            Some(sign) => {
                apart = " \u{b7} ";
                sign
            }
            None => name.to_owned(),
        })
        .collect();
    keys.join(apart)
}

/// The name of the key `vk`, as shown.
pub(crate) fn key_name(vk: u8) -> String {
    as_printed(&vk_name(vk), layout_char)
}

fn normalize_rebind_vk(vk: u8) -> u8 {
    match vk {
        0xA0 | 0xA1 => 0x10, // LShift / RShift -> Shift
        0xA2 | 0xA3 => 0x11, // LCtrl / RCtrl -> Ctrl
        0xA4 | 0xA5 => 0x12, // LAlt / RAlt -> Alt
        other => other,
    }
}

pub(crate) fn parse_ini_text(text: &str) -> HashMap<String, String> {
    let mut custom = HashMap::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.split([';', '#']).next().unwrap_or("").trim();
        if t.is_empty() || t.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                custom.insert(key, val);
            }
        }
    }
    custom
}

/// The text of the `controls.ini` at `path`, or none when it cannot be read:
/// UTF-16 by its byte order mark (LE or BE), else UTF-8 with any byte that
/// is not (a code page's accented letter in a comment) replaced. The keys
/// and values are ASCII, so no binding is lost to the encoding.
fn read_controls(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|bytes| decode_controls(&bytes))
}

/// A `controls.ini`'s bytes as text, as [`read_controls`] decodes them.
pub(crate) fn decode_controls(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], word: fn([u8; 2]) -> u16| {
        let words = rest.chunks_exact(2).map(|c| word([c[0], c[1]]));
        char::decode_utf16(words)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn key_held(keys: &[KeyState], vk: u8) -> bool {
    // `gameinput::host::keys()` intentionally omits generic VK_SHIFT/CONTROL/MENU
    // (0x10..=0x12) and reports left/right virtual keys (0xA0..=0xA5) instead.
    match vk {
        0x10 => keys.iter().any(|k| matches!(k.virtual_key, 0x10 | 0xA0 | 0xA1)),
        0x11 => keys.iter().any(|k| matches!(k.virtual_key, 0x11 | 0xA2 | 0xA3)),
        0x12 => keys.iter().any(|k| matches!(k.virtual_key, 0x12 | 0xA4 | 0xA5)),
        _ => keys.iter().any(|k| k.virtual_key == vk),
    }
}

struct LiveStore {
    path: PathBuf,
    raw_text: String,
    /// The file as it was last read or written here; none where there was none.
    disk: Option<String>,
    entries: HashMap<String, String>,
    bindings: Arc<Bindings>,
    /// The keys the player's keyboard has where a US one has its letters ([`follow_keyboard`]).
    letters: Letters,
    /// The same for the keys the file does not name ([`build_bindings_on`]).
    defaults: Letters,
    sens: f32,
    invert_y: bool,
    wheel_invert: bool,
    vehicle_auto_center: AutoCenterMode,
    keyboard_driving: bool,
    enabled: bool,
    profile: Profile,
}

impl LiveStore {
    /// The bindings of what the file says now, on the keyboard there is.
    fn rebuild(&mut self) {
        let (bindings, defaults) = bindings_of(&self.entries, self.profile, &self.letters);
        (self.bindings, self.defaults) = (Arc::new(bindings), defaults);
    }

    /// The player's keyboard has these letters from now on; whether that is another one than before. The file stays as
    /// it is: a ready-made layout is in it by the names of a US keyboard, the player's own keys by those they gave.
    fn has_keyboard(&mut self, letters: Letters) -> bool {
        if self.letters == letters {
            return false;
        }
        self.letters = letters;
        self.rebuild();
        true
    }
}

/// The places a `controls.ini` is looked for, in order: `searched` (the
/// environment's, the Leonida folder's, the folder of `leonida.exe`, the working
/// folder), then the folder of the title's `settings.ini` (its data folder,
/// by `LEONIDA_DATA_DIR` or in the user's folder), each place once (the folder
/// of `leonida.exe` is often the working folder).
/// The first of `candidates` that can be read, with its text (an empty
/// file counts: it is the user's, and says "no custom keys"); and the
/// places tried, in order, up to and with it.
fn first_controls(candidates: &[PathBuf]) -> (Option<(PathBuf, String)>, Vec<String>) {
    let mut tried = Vec::new();
    for path in candidates {
        tried.push(path.display().to_string());
        if let Some(text) = read_controls(path) {
            return (Some((path.clone(), text)), tried);
        }
    }
    (None, tried)
}

fn controls_candidates(mut searched: Vec<PathBuf>, settings: &std::path::Path) -> Vec<PathBuf> {
    if let Some(dir) = settings.parent().filter(|d| !d.as_os_str().is_empty()) {
        searched.push(dir.join("controls.ini"));
    }
    let mut seen = std::collections::HashSet::new();
    searched.retain(|p| seen.insert(place_key(p)));
    searched
}

/// What makes two candidate paths one place on Windows: its paths ignore
/// case and take either slash, so `C:\Games\Leonida` and `c:/games/leonida` name
/// the same folder.
fn place_key(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn default_controls_save_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("LEONIDA_CONTROLS_INI") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            if bin
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                && let Some(root) = bin.parent()
            {
                return root.join("controls.ini");
            }
            return bin.join("controls.ini");
        }
    }
    PathBuf::from("controls.ini")
}

/// The walk keys: `walk` in controls.ini, else `LEONIDA_WALK_KEY`, else none.
fn walk_keys(custom: &HashMap<String, String>) -> Vec<u8> {
    let raw = custom
        .get("walk")
        .cloned()
        .or_else(|| std::env::var("LEONIDA_WALK_KEY").ok())
        .unwrap_or_default();
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unbound")
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        if let Some(vk) = parse_vk(part.trim())
            && !out.contains(&vk)
        {
            out.push(vk);
        }
    }
    out
}

fn key_list(custom: &HashMap<String, String>, names: &[&str], default: impl Fn() -> u8) -> Vec<u8> {
    for &name in names {
        if let Some(raw) = custom.get(name) {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("unbound") {
                return Vec::new();
            }
            let mut parsed = Vec::new();
            for part in trimmed.split(',') {
                if let Some(vk) = parse_vk(part.trim())
                    && !parsed.contains(&vk)
                {
                    parsed.push(vk);
                }
            }
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    vec![default()]
}

/// The words of the keys' lines that name no key, each with its control, in the order of [`CONTROLS`]. Such a word
/// is passed over, and a line with nothing else leaves the control its default key ([`key_list`]): nothing but that
/// one key is lost.
fn not_keys(custom: &HashMap<String, String>) -> Vec<(&'static str, String)> {
    let line = |c: &ControlMeta| std::iter::once(&c.key).chain(c.aliases).find_map(|&name| custom.get(name));
    let words = CONTROLS.iter().filter_map(|c| Some((c.key, line(c)?))).flat_map(|(control, line)| {
        line.split(',').map(move |word| (control, word.trim()))
    });
    let none = |word: &str| word.is_empty() || word.eq_ignore_ascii_case("none") || word.eq_ignore_ascii_case("unbound");
    words.filter(|(_, word)| !none(word) && parse_vk(word).is_none()).map(|(control, word)| (control, word.to_owned())).collect()
}

fn build_bindings(custom: &HashMap<String, String>) -> Bindings {
    build_bindings_on(custom, &US_LETTERS).0
}

/// The bindings of the lines `custom` on a keyboard with `letters`, and the letters as the controls on foot without a
/// line have them: at their places, but where a line of another one has that key ([`beside`]).
fn build_bindings_on(custom: &HashMap<String, String>, letters: &Letters) -> (Bindings, Letters) {
    let used = std::cell::Cell::new(0u32);
    let at = |vk: u8| usize::from(vk - b'A');
    let as_they_are = bindings_with(custom, letters, &|vk| {
        if vk.is_ascii_uppercase() {
            used.set(used.get() | 1 << at(vk));
        }
        vk
    });
    if *letters == US_LETTERS {
        return (as_they_are, US_LETTERS);
    }
    let named = keys_named(custom, &lines_on_foot(&[]));
    let defaults = beside(*letters, |letter| used.get() >> at(letter) & 1 != 0, &named);
    let place = |vk: u8| if vk.is_ascii_uppercase() { defaults[at(vk)] } else { vk };
    (bindings_with(custom, letters, &place), defaults)
}

/// The bindings of the lines `custom`. A control on foot without a line has its own key, which `place` puts where it is;
/// what flies then, and the two keys of a session, are at their places by `letters`.
fn bindings_with(custom: &HashMap<String, String>, letters: &Letters, place: &dyn Fn(u8) -> u8) -> Bindings {
    let key_for = |names: &[&str], default: u8| -> Vec<u8> {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return Vec::new();
                }
                let parsed: Vec<u8> = trimmed
                    .split(',')
                    .filter_map(|part| parse_vk(part.trim()))
                    .collect();
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
        vec![place(default)]
    };

    // Supports both leonida controls.ini names (sprint, jump, enter_vehicle, ...)
    // and Darner bindings.ini names (A, X, Y, B, LB, RB, LS, RS, Menu, View, DpadUp, MoveUp, ...),
    // including comma-separated multi-key binds (e.g. `A = Shift, Enter`).
    let mut buttons: Vec<(u8, u32)> = Vec::new();
    let mut push_bind = |names: &[&str], default: u8, bit: u32| {
        for vk in key_for(names, default) {
            buttons.push((vk, bit));
        }
    };
    push_bind(&["menu", "start"], 0x1B, MENU);
    push_bind(&["pause"], b'P', MENU);
    push_bind(&["view", "back", "select"], b'V', VIEW);
    push_bind(&["map"], b'M', MENU);
    push_bind(&["a", "sprint"], 0x10, A);
    push_bind(&["confirm"], 0x0D, A);
    push_bind(&["x", "jump"], 0x20, X);
    push_bind(&["b", "reload"], b'R', B);
    push_bind(&["cancel"], 0x08, B);
    push_bind(&["y", "enter_vehicle"], b'F', Y);
    push_bind(&["interact"], b'E', RIGHT);
    push_bind(&["lb", "weapon_wheel"], 0x09, LEFT_SHOULDER);
    push_bind(&["rb", "cover"], b'Q', RIGHT_SHOULDER);
    push_bind(&["ls", "crouch"], 0x11, LEFT_STICK);
    push_bind(&["rs", "look_behind"], b'C', RIGHT_STICK);
    push_bind(&["dpadup", "dpad_up"], 0x26, UP);
    push_bind(&["dpaddown", "dpad_down"], 0x28, DOWN);
    push_bind(&["dpadleft", "dpad_left"], 0x25, LEFT);
    push_bind(&["dpadright", "dpad_right"], 0x27, RIGHT);
    // `melee`: more keys for X beside jump's, none by default.
    for vk in key_for(&["melee"], 0) {
        if vk != 0 {
            buttons.push((vk, X));
        }
    }
    buttons.push((b'1', UP));
    buttons.push((b'2', DOWN));
    buttons.push((b'3', LEFT));
    buttons.push((b'4', RIGHT));

    let single_key = |names: &[&str], default: u8| -> u8 {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return 0;
                }
                if let Some(vk) = trimmed.split(',').find_map(|part| parse_vk(part.trim())) {
                    return vk;
                }
            }
        }
        place(default)
    };

    // Keys that are unbound unless the file names them.
    let optional_keys = |names: &[&str]| -> Vec<u8> {
        key_for(names, 0).into_iter().filter(|&vk| vk != 0).collect()
    };
    // A file that names no pilot-seat flight key (Modern, or a Custom layout
    // made before them) flies on the Classic PC keys, so a plane takes WASD out
    // of the box. Once the file names one, it is the whole flight layout.
    let names_flight = custom.keys().any(|key| flies(key));
    let flight_keys = |names: &[&str]| -> Vec<u8> {
        if names_flight {
            return optional_keys(names);
        }
        CLASSIC_PRESET
            .iter()
            .find(|(key, _)| *key == names[0])
            .map(|(_, value)| {
                let here = placed(value, letters);
                here.split(',').filter_map(|part| parse_vk(part.trim())).filter(|&vk| vk != 0).collect()
            })
            .unwrap_or_default()
    };

    let mut bindings = Bindings {
        buttons,
        focus_vks: key_for(&["focus"], 0x14),
        left_trigger_vk: single_key(&["lt", "aim_key"], b'Z'),
        right_trigger_vk: single_key(&["rt", "shoot_key"], b'X'),
        move_up: key_list(custom, &["moveup", "move_up"], || place(b'W')),
        move_down: key_list(custom, &["movedown", "move_down"], || place(b'S')),
        move_left: key_list(custom, &["moveleft", "move_left"], || place(b'A')),
        move_right: key_list(custom, &["moveright", "move_right"], || place(b'D')),
        handbrake_vk: single_key(&["handbrake"], 0x20),
        right_stick_mouse_vk: single_key(&["rightstickmouse", "right_stick_mouse"], 0x12),
        walk_vks: walk_keys(custom),
        horn_vks: optional_keys(&["horn"]),
        radio_vks: optional_keys(&["radio_wheel"]),
        headlights_vks: optional_keys(&["headlights"]),
        left_drag_vks: optional_keys(&["left_stick_drag"]),
        right_drag_vks: optional_keys(&["right_stick_drag"]),
        flight: FlightBinds {
            throttle_up: flight_keys(&["flight_throttle_up", "flightthrottleup"]),
            throttle_down: flight_keys(&["flight_throttle_down", "flightthrottledown"]),
            yaw_left: flight_keys(&["flight_yaw_left", "flightyawleft"]),
            yaw_right: flight_keys(&["flight_yaw_right", "flightyawright"]),
            pitch_down: flight_keys(&["flight_pitch_down", "flightpitchdown"]),
            pitch_up: flight_keys(&["flight_pitch_up", "flightpitchup"]),
            roll_left: flight_keys(&["flight_roll_left", "flightrollleft"]),
            roll_right: flight_keys(&["flight_roll_right", "flightrollright"]),
            fire: flight_keys(&["flight_fire", "flightfire"]),
            gear: flight_keys(&["flight_gear", "flightgear"]),
        },
        chat_vks: optional_keys(&["online_chat", "onlinechat"]),
        accept_vks: optional_keys(&["online_accept", "onlineaccept"]),
        look: b"IJKL".map(place),
        // (Enter's and Backspace's lines are the menus': a click there takes nothing away.)
        clicks: keys_named(custom, &lines_on_foot(&["shoot_key", "aim_key", "confirm", "cancel"]))
            .into_iter()
            .filter(|vk| matches!(vk, 0x01 | 0x02))
            .collect(),
    };
    // The keys these have by themselves give way to what a player's own layout does with them.
    let own = |key: &str, alias: &str| custom.contains_key(key) || custom.contains_key(alias);
    let free = |key: &str| parse_vk(&placed(key, letters)).filter(|vk| !bindings.plays(*vk));
    let chat = free(CHAT_KEY).filter(|_| !own("online_chat", "onlinechat"));
    let accept = free(ACCEPT_KEY).filter(|_| !own("online_accept", "onlineaccept"));
    bindings.chat_vks.extend(chat);
    bindings.accept_vks.extend(accept.filter(|vk| !bindings.chat_vks.contains(vk)));
    bindings
}

/// The keys `text` of a ready-made layout, by the names of a US keyboard, as they are on one with `letters`: the same
/// places, under the same fingers.
fn placed(text: &str, letters: &Letters) -> String {
    let one = |name: &str| match parse_vk(name) {
        Some(vk @ b'A'..=b'Z') => vk_name(letters[usize::from(vk - b'A')]),
        _ => name.to_owned(),
    };
    text.split(',').map(|name| one(name.trim())).collect::<Vec<_>>().join(", ")
}

/// What a file's `entries` bind on a keyboard with `letters` ([`build_bindings_on`]). The lines of a ready-made layout
/// are places; those of the player's own are the keys they name.
fn bindings_of(entries: &HashMap<String, String>, profile: Profile, letters: &Letters) -> (Bindings, Letters) {
    if profile == Profile::Custom {
        return build_bindings_on(entries, letters);
    }
    let mut here = entries.clone();
    for name in binding_key_names() {
        if let Some(text) = here.get_mut(name) {
            *text = placed(text, letters);
        }
    }
    build_bindings_on(&here, letters)
}

/// The controls that do something in a seat or a puzzle only: their keys do another thing on foot, in the ready-made
/// layouts too.
fn not_on_foot(control: &str) -> bool {
    control.starts_with("flight")
        || control.starts_with("online")
        || matches!(control, "handbrake" | "horn" | "radio_wheel" | "headlights" | "left_stick_drag" | "right_stick_drag")
}

/// The lines of the controls on foot, by all their names, without those of `but`.
fn lines_on_foot(but: &[&str]) -> Vec<&'static str> {
    let rows = CONTROLS.iter().filter(|m| !is_function_key(m.key) && !not_on_foot(m.key) && !but.contains(&m.key));
    let names = rows.flat_map(|m| std::iter::once(m.key).chain(m.aliases.iter().copied()));
    names.chain(ROWLESS.iter().map(|(key, _)| *key).filter(|key| !but.contains(key))).collect()
}

/// The keys that `lines` of a file name.
fn keys_named(custom: &HashMap<String, String>, lines: &[&str]) -> Vec<u8> {
    let texts = lines.iter().filter_map(|line| custom.get(*line));
    texts.flat_map(|text| text.split(',').filter_map(|name| parse_vk(name.trim()))).collect()
}

/// Updates `key = value` inside an INI text in place while preserving comments,
/// sections, and unrelated lines. Removes duplicate `aliases` so old alias keys
/// cannot shadow a newly edited value.
fn upsert_ini_key(text: &str, key: &str, aliases: &[&str], value: &str) -> String {
    let matches_target = |k: &str| -> bool {
        k.eq_ignore_ascii_case(key) || aliases.iter().any(|a| k.eq_ignore_ascii_case(a))
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out_lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for raw_line in text.trim_start_matches('\u{FEFF}').lines() {
        let trimmed = raw_line.trim();
        let code = trimmed.split([';', '#']).next().unwrap_or("").trim();
        if !code.is_empty()
            && !code.starts_with('[')
            && let Some((lhs, _)) = code.split_once('=')
            && matches_target(lhs.trim())
        {
            if !replaced {
                out_lines.push(format!("{key} = {value}"));
                replaced = true;
            }
            continue;
        }
        out_lines.push(raw_line.to_owned());
    }
    if !replaced {
        if out_lines.is_empty() {
            out_lines.push(
                "# Mouse & Keyboard controls for leonida (editable live via F1 -> Keys)"
                    .to_owned(),
            );
        }
        out_lines.push(format!("{key} = {value}"));
    }
    let mut joined = out_lines.join(eol);
    joined.push_str(eol);
    joined
}

fn save_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("ini.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// The gas ramp's times in `controls.ini`; one that is no number of 0 to [`GAS_RAMP_MAX_MS`] is its default.
fn gas_times(entries: &HashMap<String, String>) -> (u16, u16) {
    let time = |key: &str, default: u16| {
        entries.get(key).and_then(|v| v.trim().parse::<u16>().ok()).filter(|ms| *ms <= GAS_RAMP_MAX_MS).unwrap_or(default)
    };
    (time("gas_rise_ms", 0), time("gas_fall_ms", GAS_FALL_DEFAULT_MS))
}

fn sync_atomics(s: &LiveStore) {
    SENS_BITS.store(s.sens.to_bits(), Ordering::Relaxed);
    INVERT_Y.store(s.invert_y, Ordering::Relaxed);
    WHEEL_INVERT.store(s.wheel_invert, Ordering::Relaxed);
    VEHICLE_AUTO_CENTER_MODE.store(s.vehicle_auto_center as u8, Ordering::Relaxed);
    crate::vehicle::set_auto_center_mode(s.vehicle_auto_center);
    KEYBOARD_DRIVING.store(s.keyboard_driving, Ordering::Relaxed);
    let (rise, fall) = gas_times(&s.entries);
    GAS_RISE_MS.store(u32::from(rise), Ordering::Relaxed);
    GAS_FALL_MS.store(u32::from(fall), Ordering::Relaxed);
    MNK_LIVE_ENABLED.store(s.enabled, Ordering::Relaxed);
    let functions = function_keys(&s.entries);
    for (to, vk) in FUNCTION_VKS.iter().zip(functions) {
        to.store(vk, Ordering::Relaxed);
    }
    leonida_menu::input::set_toggle_key(functions[TRAINER]);
    leonida_gpu::overlay::perf::set_key(functions[PANEL]);
    leonida_gpu::overlay::advisor::set_menu_key(functions[SETTINGS]);
    // (The alerts' own key, where the player gave it to one of these.)
    leonida_gpu::overlay::advisor::set_dismiss_overridden(functions.contains(&super::ALERT_KEY));
    CONFIG_REV.fetch_add(1, Ordering::Release);
    STORE_INIT.store(true, Ordering::Release);
    // (The pictures of the keys on the screen.)
    leonida_game::prompts::change_keys(bound_keys_of(&s.bindings), driving_keys_of(&s.bindings));
}

fn store() -> &'static Mutex<LiveStore> {
    static STORE: OnceLock<Mutex<LiveStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut sens = std::env::var("LEONIDA_MOUSE_SENS")
            .or_else(|_| std::env::var("DARNER_MOUSE_SENS"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.05)
            .unwrap_or(1.0);
        let mut invert_y = std::env::var("LEONIDA_MOUSE_INVERT_Y")
            .or_else(|_| std::env::var("DARNER_MOUSE_INVERT_Y"))
            .is_ok_and(|v| v.trim() == "1");
        let mut wheel_inv = std::env::var("LEONIDA_WHEEL_SCROLL_INVERT")
            .or_else(|_| std::env::var("DARNER_WHEEL_SCROLL_INVERT"))
            .is_ok_and(|v| v.trim() == "1");
        let mut auto_center = std::env::var("LEONIDA_VEHICLE_AUTO_CENTER")
            .or_else(|_| std::env::var("DARNER_VEHICLE_AUTO_CENTER"))
            .ok()
            .and_then(|v| AutoCenterMode::parse(&v))
            .unwrap_or_default();
        // (Under a gamepad alone too, which goes over it: [`plays_with_mouse`].)
        let mut enabled = true;

        let mut custom: HashMap<String, String> = HashMap::new();
        let mut raw_text = String::new();
        let mut disk = None;
        let mut loaded_path: Option<PathBuf> = None;
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("LEONIDA_CONTROLS_INI") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(root) = exe.parent().and_then(|p| p.parent()) {
                candidates.push(root.join("controls.ini"));
                candidates.push(root.join("data").join("7952987A").join("controls.ini"));
            }
            if let Some(bin) = exe.parent() {
                candidates.push(bin.join("controls.ini"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("controls.ini"));
        }
        let candidates = controls_candidates(candidates, &crate::runtime::title().settings_file());
        let (found, tried) = first_controls(&candidates);
        if let Some((path, text)) = found {
            custom = parse_ini_text(&text);
            disk = Some(text.clone());
            raw_text = text;
            tracing::info!(
                path = %path.display(),
                entries = custom.len(),
                "loaded custom controls.ini"
            );
            loaded_path = Some(path);
        }
        if loaded_path.is_none() {
            tracing::warn!(
                searched = %tried.join("; "),
                "no controls.ini found (default keybinds in use). To customise keys, copy controls.example.ini to controls.ini in your Leonida folder (next to options.ini), or set LEONIDA_CONTROLS_INI to its full path"
            );
        }

        if let Some(v) = custom
            .get("sensitivity")
            .or_else(|| custom.get("mouse_sensitivity"))
            .and_then(|s| s.parse::<f32>().ok())
        {
            if v.is_finite() && v >= 0.01 {
                sens = v;
            }
        }
        if let Some(v) = custom.get("invert_y") {
            invert_y = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("wheel_invert") {
            wheel_inv = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("vehicle_auto_center")
            && let Some(mode) = AutoCenterMode::parse_saved(v)
        {
            auto_center = mode;
        }
        if controls_mode() != ControlsMode::Mnk
            && let Some(v) = custom.get("enabled")
        {
            enabled = !(v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"));
        }
        let profile = load_profile(&mut raw_text, &mut custom);
        let on_off = |v: &str| v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        let keyboard_driving = keyboard_driving_of(profile, &mut raw_text, &mut custom);
        let env_f32 = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        };
        let lmb_melee = custom
            .get("lmb_melee")
            .map(|v| on_off(v))
            .unwrap_or_else(|| std::env::var("LEONIDA_LMB_MELEE").is_ok_and(|v| on_off(v.trim())));
        let ads_sens = custom
            .get("ads_sensitivity")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("LEONIDA_ADS_SENS"))
            .unwrap_or(1.0)
            .clamp(0.1, 2.0);
        let walk_scale = custom
            .get("walk_scale")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("LEONIDA_WALK_SCALE"))
            .unwrap_or(DEFAULT_WALK_SCALE)
            .clamp(0.1, 0.95);
        let flight_mouse = custom
            .get("flight_mouse")
            .map(|v| on_off(v))
            .unwrap_or_else(|| std::env::var("LEONIDA_FLIGHT_MOUSE").is_ok_and(|v| on_off(v.trim())));
        let drag_range = custom
            .get("stick_drag_range")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("LEONIDA_STICK_DRAG_RANGE"))
            .unwrap_or(DEFAULT_DRAG_RANGE)
            .clamp(50.0, 5000.0);
        FLIGHT_MOUSE.store(flight_mouse, Ordering::Relaxed);
        DRAG_RANGE_BITS.store(drag_range.to_bits(), Ordering::Relaxed);
        LMB_MELEE.store(lmb_melee, Ordering::Relaxed);
        ADS_SENS_BITS.store(ads_sens.to_bits(), Ordering::Relaxed);
        WALK_SCALE_BITS.store(walk_scale.to_bits(), Ordering::Relaxed);

        let letters = letters_at_start();
        let (bindings, defaults) = bindings_of(&custom, profile, &letters);
        let bindings = Arc::new(bindings);
        for (control, word) in not_keys(&custom) {
            tracing::warn!(control, word, "controls.ini: no such key, passed over (the other keys are kept)");
        }
        if lmb_melee || ads_sens != 1.0 || !bindings.walk_vks.is_empty() {
            tracing::info!(
                lmb_melee,
                ads_sensitivity = ads_sens,
                walk_keys = ?bindings.walk_vks.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>(),
                walk_scale,
                "mouse & keyboard extras on"
            );
        }
        if bindings.flight.any() || !bindings.left_drag_vks.is_empty() || !bindings.right_drag_vks.is_empty() {
            let names = |vks: &[u8]| vks.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>();
            tracing::info!(
                left_stick_drag = ?names(&bindings.left_drag_vks),
                right_stick_drag = ?names(&bindings.right_drag_vks),
                stick_drag_range = drag_range,
                flight_keys = bindings.flight.any(),
                flight_mouse,
                "mouse & keyboard: puzzle drag / pilot-seat flight keys"
            );
        }
        tracing::info!(
            sensitivity = sens,
            invert_y,
            wheel_invert = wheel_inv,
            binds = bindings.buttons.len(),
            profile = profile.as_str(),
            keyboard = %keyboard_name(&letters),
            "mouse & keyboard config ready"
        );

        let path = loaded_path.clone().unwrap_or_else(default_controls_save_path);
        // There, but not read: written from nothing, it would lose its lines.
        UNREAD.store(loaded_path.is_none() && path.exists(), Ordering::Relaxed);
        let live = LiveStore {
            path,
            raw_text,
            disk,
            entries: custom,
            bindings,
            letters,
            defaults,
            sens,
            invert_y,
            wheel_invert: wheel_inv,
            vehicle_auto_center: auto_center,
            keyboard_driving,
            enabled,
            profile,
        };
        sync_atomics(&live);
        Mutex::new(live)
    })
}

/// Returns the active bindings snapshot (cached per thread via `CONFIG_REV` so
/// the 8 ms poll never contends on `store()` unless settings were edited).
fn load_config() -> Arc<Bindings> {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, Arc<Bindings>)>> = const { std::cell::RefCell::new(None) };
    }
    let rev = CONFIG_REV.load(Ordering::Acquire);
    CACHE.with(|cell| {
        if let Some((cached_rev, ref b)) = *cell.borrow()
            && cached_rev == rev
        {
            return Arc::clone(b);
        }
        let guard = store().lock().unwrap_or_else(|e| e.into_inner());
        let b = Arc::clone(&guard.bindings);
        let cur_rev = CONFIG_REV.load(Ordering::Acquire);
        drop(guard);
        *cell.borrow_mut() = Some((cur_rev, Arc::clone(&b)));
        b
    })
}

/// A `controls.ini` is there that could not be read: it is left as it is.
static UNREAD: AtomicBool = AtomicBool::new(false);

fn mutate_and_save(f: impl FnOnce(&mut LiveStore)) -> Result<PathBuf, String> {
    edit_and_save(store(), &UNREAD, f, sync_atomics)
}

/// Makes the change `f` in `store`, has it known (`publish`) and written. The file is read first: what was changed in
/// it with the game open (in an editor, say) is the player's, and the change is made to that. It was made to the text
/// of the start, whose lines then replaced theirs. Adapted from a GPL-3.0-or-later port (docs/credits.md).
fn edit_and_save(
    store: &Mutex<LiveStore>,
    unread: &AtomicBool,
    f: impl FnOnce(&mut LiveStore),
    publish: impl FnOnce(&LiveStore),
) -> Result<PathBuf, String> {
    let (path, text) = {
        let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(text) = read_controls(&guard.path) {
            unread.store(false, Ordering::Relaxed);
            follow_file(&mut guard, text);
        }
        f(&mut guard);
        guard.rebuild();
        publish(&guard);
        (guard.path.clone(), guard.raw_text.clone())
    };
    if unread.load(Ordering::Relaxed) {
        return Err(format!("{} is there but could not be read", path.display()));
    }
    save_atomic(&path, &text).map_err(|e| e.to_string())?;
    // Only once it is written: after a write that failed the file is still the one before.
    store.lock().unwrap_or_else(|e| e.into_inner()).disk = Some(text);
    Ok(path)
}

/// Takes in the file's `text` if it is not the one last read or written here: its keys count from this change on, the
/// options beside them (`sensitivity`...) stay in the file and count at the next start. An empty file is one an editor
/// is still writing, and is not taken.
fn follow_file(s: &mut LiveStore, text: String) {
    if s.disk.as_deref() == Some(text.as_str()) || text.trim().is_empty() {
        return;
    }
    let mut entries = parse_ini_text(&text);
    let mut raw = text.clone();
    s.profile = load_profile(&mut raw, &mut entries);
    if !entries.contains_key("keyboard_driving") {
        // As at the start: a change of profile must not change it.
        let value = if s.keyboard_driving { "1" } else { "0" };
        entries.insert("keyboard_driving".to_owned(), value.to_owned());
        raw = upsert_ini_key(&raw, "keyboard_driving", &[], value);
    }
    tracing::info!("controls.ini was changed outside the game: its lines are kept");
    (s.raw_text, s.entries, s.disk) = (raw, entries, Some(text));
    s.rebuild();
}

pub(crate) fn capturing_rebind() -> bool {
    REBIND_CAPTURING.load(Ordering::Relaxed)
}

pub(crate) fn set_capturing_rebind(capturing: bool) {
    REBIND_CAPTURING.store(capturing, Ordering::Relaxed);
    // (The counter's key, which its present reads too, is a key like another then.)
    leonida_gpu::overlay::perf::choosing(capturing);
    REBIND_MOUSE_VK.store(0, Ordering::Relaxed);
}

pub(crate) fn take_rebind_mouse_vk() -> Option<u8> {
    match REBIND_MOUSE_VK.swap(0, Ordering::Relaxed) {
        0 => None,
        vk => Some(vk),
    }
}

pub(crate) fn live_enabled() -> bool {
    mnk_enabled()
}

/// Mouse & keyboard let in again after a `controls.ini` that turned them off.
pub(crate) fn enable() -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.enabled = true;
        s.entries.insert("enabled".to_owned(), "1".to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "enabled", &[], "1");
    })
}

pub(crate) fn set_sensitivity(sens: f32) -> Result<PathBuf, String> {
    let clamped = sens.clamp(MIN_SENS, MAX_SENS);
    mutate_and_save(|s| {
        s.sens = clamped;
        let val = format!("{clamped:.2}");
        s.entries.insert("sensitivity".to_owned(), val.clone());
        s.entries.remove("mouse_sensitivity");
        s.raw_text = upsert_ini_key(&s.raw_text, "sensitivity", &["mouse_sensitivity"], &val);
    })
}

pub(crate) fn adjust_sensitivity(factor: f32) -> f32 {
    let cur = look_sensitivity();
    let next = (cur * factor).clamp(MIN_SENS, MAX_SENS);
    let _ = set_sensitivity(next);
    next
}

pub(crate) fn set_invert_y(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.invert_y = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("invert_y".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "invert_y", &[], val);
    })
}

pub(crate) fn wheel_invert() -> bool {
    let _ = load_config();
    WHEEL_INVERT.load(Ordering::Relaxed)
}

pub(crate) fn set_wheel_invert(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.wheel_invert = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("wheel_invert".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "wheel_invert", &[], val);
    })
}

/// Milliseconds the held keyboard gas takes to reach full throttle (`gas_rise_ms`, 0 = off).
pub(crate) fn gas_rise_ms() -> u16 {
    let _ = load_config();
    GAS_RISE_MS.load(Ordering::Relaxed) as u16
}

pub(crate) fn set_gas_rise_ms(ms: u16) -> Result<PathBuf, String> {
    mutate_and_save(|s| keep_gas_rise(s, ms))
}

fn keep_gas_rise(s: &mut LiveStore, ms: u16) {
    let val = ms.min(GAS_RAMP_MAX_MS).to_string();
    s.raw_text = upsert_ini_key(&s.raw_text, "gas_rise_ms", &[], &val);
    s.entries.insert("gas_rise_ms".to_owned(), val);
}

pub(crate) fn set_vehicle_auto_center_mode(mode: AutoCenterMode) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.vehicle_auto_center = mode;
        let val = mode.ini_value();
        s.entries
            .insert("vehicle_auto_center".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], val);
    })
}

/// Saves whether W/S should drive the vehicle throttle and brake. The hook
/// reads this preference at title startup, so the setting takes effect after a restart.
pub(crate) fn set_keyboard_driving(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.keyboard_driving = on;
        let val = if on { "1" } else { "0" };
        s.entries
            .insert("keyboard_driving".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "keyboard_driving", &[], val);
    })
}

pub(crate) fn format_binding(control_key: &str) -> String {
    keys_text(&store().lock().unwrap_or_else(|e| e.into_inner()), control_key)
}

/// The keys of a control as they are played: their names joined by `, `, `(unbound)` for none.
fn keys_text(s: &LiveStore, control_key: &str) -> String {
    let Some(meta) = CONTROLS.iter().find(|m| m.key == control_key) else {
        return "(unknown)".to_owned();
    };
    if let Some(i) = function_place(control_key) {
        let vk = function_keys(&s.entries)[i];
        return if vk == 0 { "(unbound)".to_owned() } else { vk_name(vk) };
    }
    // (As [`bindings_of`] has them: the lines of a ready-made layout, and what has no line, are places.)
    let lookup = std::iter::once(meta.key)
        .chain(meta.aliases.iter().copied())
        .find_map(|k| s.entries.get(k))
        .map(|raw| if s.profile == Profile::Custom { raw.clone() } else { placed(raw, &s.letters) });
    // (Where the file has some of the aircraft's lines, what they do not say has no key: [`bindings_with`].)
    let silent = flies(meta.key) && s.entries.keys().any(|key| flies(key));
    let usual = || if silent { "(unbound)".to_owned() } else { placed(meta.default_text, if not_on_foot(meta.key) { &s.letters } else { &s.defaults }) };
    match lookup {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("unbound") {
                "(unbound)".to_owned()
            } else {
                let names: Vec<String> = trimmed
                    .split(',')
                    .filter_map(|p| parse_vk(p.trim()).map(vk_name))
                    .collect();
                if names.is_empty() { usual() } else { names.join(", ") }
            }
        }
        None if meta.key == "walk" => {
            let names: Vec<String> = s.bindings.walk_vks.iter().map(|&vk| vk_name(vk)).collect();
            if names.is_empty() { "(unbound)".to_owned() } else { names.join(", ") }
        }
        None if meta.default_text == "none" => "(unbound)".to_owned(),
        None if meta.key == "online_chat" && s.bindings.chat_vks.is_empty() => "(unbound)".to_owned(),
        None if meta.key == "online_accept" && s.bindings.accept_vks.is_empty() => "(unbound)".to_owned(),
        None => usual(),
    }
}

/// Whether the line `key` is one of the aircraft's keys (`flight_mouse` is a switch).
fn flies(key: &str) -> bool {
    key.starts_with("flight") && !matches!(key, "flight_mouse" | "flightmouse")
}

/// One of the aircraft's keys in a file and it is the whole of them ([`bindings_with`]): before a file gets its first, it says
/// them all, as they are on a keyboard with `letters`.
fn say_what_flies(raw_text: &mut String, entries: &mut HashMap<String, String>, letters: &Letters) {
    if parse_ini_text(raw_text).keys().any(|key| flies(key)) {
        return;
    }
    for (key, keys) in CLASSIC_PRESET.iter().filter(|(key, _)| flies(key)) {
        let here = placed(keys, letters);
        *raw_text = upsert_ini_key(raw_text, key, &[], &here);
        entries.insert((*key).to_owned(), here);
    }
}

/// Whether a line of `entries` says the keys of the control `key`, or that it has none: `none` is the whole of a line, and
/// one of which no key is known leaves a control on foot where it is without one ([`key_list`]).
fn says_keys(entries: &HashMap<String, String>, key: &str) -> bool {
    let aliases = CONTROLS.iter().find(|m| m.key == key).map_or(&[][..], |m| m.aliases);
    let mut lines = std::iter::once(key).chain(aliases.iter().copied()).filter_map(|name| entries.get(name));
    lines.any(|line| clean_binding(line).is_some() || line.split(',').any(|name| parse_vk(name.trim()).is_some()))
}

/// Before one key changes, the file says the others as they are on this keyboard: from then on its lines are the player's
/// own, and count as they are written. On a US keyboard they say that already.
fn say_the_keys_here(s: &mut LiveStore) {
    let moved = |keys: &str| placed(keys, &s.letters) != keys;
    let rows = || {
        let rows = CONTROLS.iter().filter(|m| !is_function_key(m.key) && !m.key.starts_with("online"));
        rows.map(|m| (m.key, m.default_text)).chain(ROWLESS)
    };
    let said: Vec<(&str, String)> = if s.profile == Profile::Custom {
        // (Its lines are said. A control on foot without one would go back to its US letter, and the one that has its
        // place there too, once a line has either key.)
        let unsaid = rows().filter(|(key, keys)| !not_on_foot(key) && !says_keys(&s.entries, key) && moved(keys));
        unsaid.map(|(key, keys)| (key, placed(keys, &s.defaults))).collect()
    } else {
        let lines: Vec<(&str, &str)> = if s.profile == Profile::Classic { CLASSIC_PRESET.to_vec() } else { rows().collect() };
        // (One line of the aircraft's in a file, and it is the whole of them.)
        let flies = lines.iter().any(|(key, keys)| key.starts_with("flight") && moved(keys));
        // (Those of a session are said only where the file has them.)
        let online = CONTROLS.iter().filter(|m| m.key.starts_with("online") && moved(m.default_text) && has_binding(&s.entries, m.key));
        let lines = lines.into_iter().filter(|(key, keys)| moved(keys) || flies && key.starts_with("flight"));
        lines.chain(online.map(|m| (m.key, m.default_text))).map(|(key, keys)| (key, placed(keys, &s.letters))).collect()
    };
    for (key, here) in said {
        let aliases = CONTROLS.iter().find(|m| m.key == key).map_or(&[][..], |m| m.aliases);
        for &alias in aliases {
            s.entries.remove(alias);
        }
        s.raw_text = upsert_ini_key(&s.raw_text, key, aliases, &here);
        s.entries.insert(key.to_owned(), here);
    }
}

/// The key text `text` for a control, in the file's words and as it counts; the layout is the player's own from then on.
fn give_keys(s: &mut LiveStore, meta: &ControlMeta, text: &str) {
    if !is_function_key(meta.key) {
        say_the_keys_here(s);
    }
    if flies(meta.key) {
        say_what_flies(&mut s.raw_text, &mut s.entries, &s.letters);
    }
    for &alias in meta.aliases {
        s.entries.remove(alias);
    }
    s.entries.insert(meta.key.to_owned(), text.to_owned());
    s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, text);
    changed_layout(s, meta.key);
}

/// The key the Classic PC layout gives a control.
fn classic_keys(meta: &ControlMeta) -> &'static str {
    CLASSIC_PRESET.iter().find(|(k, _)| *k == meta.key).map_or(meta.default_text, |&(_, v)| v)
}

/// A control back on that key, at its place on this keyboard.
fn give_usual_keys(s: &mut LiveStore, meta: &ControlMeta) {
    let text = placed(classic_keys(meta), &s.letters);
    // (Already its key: the layout stays what it is, and so does the file.)
    if Some(keys_text(s, meta.key).replace("(unbound)", "none")) != clean_binding(&text) {
        give_keys(s, meta, &text);
    }
}

pub(crate) fn rebind_control(control_key: &str, raw_vk: u8) -> Result<(String, PathBuf), String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    let vk = normalize_rebind_vk(raw_vk);
    if let Some(why) = refused(control_key, vk) {
        return Err(leonida_core::i18n::format(why, &[&vk_name(vk)]));
    }
    let name = vk_name(vk);
    let path = mutate_and_save(|s| give_keys(s, meta, &name))?;
    Ok((name, path))
}

pub(crate) fn clear_control(control_key: &str) -> Result<PathBuf, String> {
    if always_has_a_key(control_key) {
        return Err(leonida_core::i18n::text("look.key.never_none").to_owned());
    }
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    mutate_and_save(|s| give_keys(s, meta, "none"))
}

/// A control back to the key the Classic PC layout gives it.
pub(crate) fn default_control(control_key: &str) -> Result<PathBuf, String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    if let Some(why) = refused_default(control_key) {
        return Err(leonida_core::i18n::format(why, &[&classic_keys(meta)]));
    }
    mutate_and_save(|s| give_usual_keys(s, meta))
}

/// The key text of a control as F1's keys page has it now, for the
/// settings export: key names joined by `, `, or `none` when unbound.
pub(crate) fn binding_text(control_key: &str) -> Option<String> {
    let shown = format_binding(control_key);
    match shown.as_str() {
        "(unknown)" => None,
        "(unbound)" => Some("none".to_owned()),
        _ => Some(shown),
    }
}

/// [`binding_text`] for the player to read: the keys as their own keyboard has them. The file keeps its names.
pub(crate) fn shown_binding(control_key: &str) -> Option<String> {
    let text = shown_keys(&store().lock().unwrap_or_else(|e| e.into_inner()), control_key)?;
    Some(as_printed(&text, layout_char))
}

/// [`binding_text`], and for shooting and aiming the click that does it by itself before the key; `none` for a control
/// without either.
fn shown_keys(s: &LiveStore, control_key: &str) -> Option<String> {
    let click = match control_key {
        "shoot_key" => s.bindings.click_of(0x01),
        "aim_key" => s.bindings.click_of(0x02),
        _ => Vec::new(),
    };
    let keys = match keys_text(s, control_key).as_str() {
        "(unknown)" => return None,
        "(unbound)" => None,
        text => Some(text.to_owned()),
    };
    let all: Vec<String> = click.into_iter().map(vk_name).chain(keys).collect();
    Some(if all.is_empty() { "none".to_owned() } else { all.join(", ") })
}

/// A key text from a settings file checked and written the way the file
/// keeps it: each key name known (`none` for unbound), none otherwise.
pub(crate) fn clean_binding(text: &str) -> Option<String> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("unbound") {
        return Some("none".to_owned());
    }
    let names: Option<Vec<String>> = t.split(',').map(|p| parse_vk(p.trim()).map(vk_name)).collect();
    names.filter(|n| !n.is_empty()).map(|n| n.join(", "))
}

/// What a settings import changes in `controls.ini` (F1's keys page's
/// own values, each checked by the caller); every part is optional.
#[derive(Default)]
pub(crate) struct ControlsImport {
    pub(crate) profile: Option<Profile>,
    pub(crate) enabled: Option<bool>,
    pub(crate) sensitivity: Option<f32>,
    pub(crate) invert_y: Option<bool>,
    pub(crate) wheel_invert: Option<bool>,
    pub(crate) vehicle_auto_center: Option<AutoCenterMode>,
    pub(crate) keyboard_driving: Option<bool>,
    pub(crate) gas_rise_ms: Option<u16>,
    /// Control key (`CONTROLS`) and its key text (`clean_binding`'s).
    pub(crate) binds: Vec<(&'static str, String)>,
}

impl ControlsImport {
    /// How many values it sets.
    pub(crate) fn count(&self) -> usize {
        [
            self.profile.is_some(),
            self.enabled.is_some(),
            self.sensitivity.is_some(),
            self.invert_y.is_some(),
            self.wheel_invert.is_some(),
            self.vehicle_auto_center.is_some(),
            self.keyboard_driving.is_some(),
            self.gas_rise_ms.is_some(),
        ]
        .into_iter()
        .filter(|&b| b)
        .count()
            + self.binds.len()
    }
}

/// Applies the import live and saves `controls.ini` once. A profile other
/// than Custom replaces every binding first; the listed bindings come after
/// and make the profile Custom.
pub(crate) fn import_controls(c: &ControlsImport) -> Result<PathBuf, String> {
    mutate_and_save(|s| import_into(s, c))
}

fn import_into(s: &mut LiveStore, c: &ControlsImport) {
    if let Some(p) = c.profile {
        take_profile(s, p);
    }
    if let Some(on) = c.enabled
        && controls_mode() != ControlsMode::Pad
    {
        s.enabled = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("enabled".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "enabled", &[], val);
    }
    if let Some(sens) = c.sensitivity {
        let clamped = sens.clamp(MIN_SENS, MAX_SENS);
        s.sens = clamped;
        let val = format!("{clamped:.2}");
        s.entries.insert("sensitivity".to_owned(), val.clone());
        s.entries.remove("mouse_sensitivity");
        s.raw_text = upsert_ini_key(&s.raw_text, "sensitivity", &["mouse_sensitivity"], &val);
    }
    if let Some(on) = c.invert_y {
        s.invert_y = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("invert_y".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "invert_y", &[], val);
    }
    if let Some(on) = c.wheel_invert {
        s.wheel_invert = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("wheel_invert".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "wheel_invert", &[], val);
    }
    if let Some(mode) = c.vehicle_auto_center {
        s.vehicle_auto_center = mode;
        let val = mode.ini_value();
        s.entries.insert("vehicle_auto_center".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], val);
    }
    if let Some(on) = c.keyboard_driving {
        s.keyboard_driving = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("keyboard_driving".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "keyboard_driving", &[], val);
    }
    if let Some(ms) = c.gas_rise_ms {
        keep_gas_rise(s, ms);
    }
    if c.binds.iter().any(|(key, _)| !is_function_key(key)) {
        say_the_keys_here(s);
    }
    if c.binds.iter().any(|(key, _)| flies(key)) {
        say_what_flies(&mut s.raw_text, &mut s.entries, &s.letters);
    }
    for (key, value) in &c.binds {
        let Some(meta) = CONTROLS.iter().find(|m| m.key == *key) else { continue };
        if is_function_key(key) && function_key(value).is_none() {
            continue;
        }
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), value.clone());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, value);
    }
    if c.binds.iter().any(|(key, _)| !is_function_key(key)) {
        mark_custom(s);
    }
}

/// A set of key & mouse bindings F1's keys page can switch between.
///
/// `Modern` is the built-in layout (a file without binding keys); `Classic` is the
/// classic PC action-game layout (`CLASSIC_PRESET`); `Custom` is whatever the file
/// says, and is what any single rebind, clear or hand-edit turns the profile into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    Modern,
    Classic,
    Custom,
}

impl Profile {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Profile::Modern => "modern",
            Profile::Classic => "classic",
            Profile::Custom => "custom",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Profile> {
        match text.trim().to_ascii_lowercase().as_str() {
            "modern" | "default" => Some(Profile::Modern),
            "classic" => Some(Profile::Classic),
            "custom" => Some(Profile::Custom),
            _ => None,
        }
    }

    /// The `controls.ini` entries the profile sets (every binding key it does
    /// not list is unbound from the file, i.e. at the built-in default).
    fn preset(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Profile::Classic => CLASSIC_PRESET,
            Profile::Modern | Profile::Custom => &[],
        }
    }
}

/// The Classic PC layout, mapped onto the title's Default pad scheme.
///
/// `controls.ini` names follow the pad buttons (`sprint` is Xbox A, ...).
/// Under the title's Default pad scheme those buttons perform different actions
/// (A jumps, L3 sprints, B crouches, X is melee, Y interacts). This table binds
/// traditional PC keys to the ini names that emit the matching pad button.
const CLASSIC_PRESET: &[(&str, &str)] = &[
    ("move_up", "W"),
    ("move_down", "S"),
    ("move_left", "A"),
    ("move_right", "D"),
    ("walk", "G"),
    // Space -> A (jump / climb; handbrake in a vehicle): the ini's `sprint`.
    ("sprint", "SPACE"),
    // X is melee in the game's Default layout.
    ("jump", "B"),
    // Shift -> L3 (run). Not `sprint` (that is A).
    ("crouch", "SHIFT"),
    // Ctrl -> B (crouch / rest).
    ("reload", "CTRL"),
    // F / E -> Y (interact on foot, enter / exit vehicle).
    ("enter_vehicle", "F, E"),
    ("interact", "none"),
    ("weapon_wheel", "TAB"),
    // The middle button can press RB while the other hand holds Tab (LB).
    ("cover", "Q, MOUSE3"),
    ("look_behind", "C"),
    ("focus", "CAPSLOCK"),
    ("confirm", "ENTER"),
    ("cancel", "BACKSPACE"),
    ("view", "V, M"),
    ("menu", "ESC"),
    ("pause", "P"),
    ("map", "none"),
    ("dpad_up", "UP, T"),
    ("dpad_down", "DOWN"),
    ("dpad_left", "LEFT"),
    ("dpad_right", "RIGHT"),
    ("aim_key", "Z"),
    ("shoot_key", "X"),
    ("handbrake", "SPACE"),
    ("right_stick_mouse", "ALT"),
    ("horn", "G"),
    // Q in a vehicle -> D-pad Left (radio on foot; indicator / vehicle menu at the wheel).
    ("radio_wheel", "Q"),
    ("headlights", "H"),
    // Added after the profile shipped (see `PRESET_ADDITIONS`): puzzle drag
    // on the mouse's side buttons, and classic PC flight keys (pilot seat only).
    ("left_stick_drag", "MOUSE4"),
    ("right_stick_drag", "R, MOUSE5"),
    // The two clicks work the throttle, as the game's prompt says; W/S lower and raise the nose, A/D roll,
    // Q/E work the rudder. The numpad has all of it too.
    ("flight_throttle_up", "MOUSE1, NUMADD"),
    ("flight_throttle_down", "MOUSE2, NUMSUBTRACT"),
    ("flight_yaw_left", "Q, NUM7"),
    ("flight_yaw_right", "E, NUM9"),
    ("flight_pitch_down", "W, NUM8"),
    ("flight_pitch_up", "S, NUM5"),
    ("flight_roll_left", "A, NUM4"),
    ("flight_roll_right", "D, NUM6"),
    ("flight_fire", "SPACE, NUM0"),
    ("flight_gear", "G"),
];

/// Preset keys added after `profile = classic` files were already written. A
/// file that names the profile but not these keys is still that profile:
/// the missing keys take the preset's value (filled in at load, so the
/// Classic PC profile picks up new bindings without turning Custom).
const PRESET_ADDITIONS: &[&str] = &[
    "left_stick_drag",
    "right_stick_drag",
    "flight_throttle_up",
    "flight_throttle_down",
    "flight_yaw_left",
    "flight_yaw_right",
    "flight_pitch_down",
    "flight_pitch_up",
    "flight_roll_left",
    "flight_roll_right",
    "flight_fire",
    "flight_gear",
];

fn has_binding(entries: &HashMap<String, String>, key: &str) -> bool {
    entries.contains_key(key)
        || CONTROLS.iter().any(|meta| meta.key == key && meta.aliases.iter().any(|alias| entries.contains_key(*alias)))
}

/// `entries` with every [`PRESET_ADDITIONS`] key it lacks set to `p`'s value.
fn with_preset_additions(entries: &HashMap<String, String>, p: Profile) -> HashMap<String, String> {
    let mut filled = entries.clone();
    for &(k, v) in p.preset() {
        if PRESET_ADDITIONS.contains(&k) && !has_binding(entries, k) {
            filled.insert(k.to_owned(), v.to_owned());
        }
    }
    filled
}

/// Lines of the layouts that have no row in F1, and the keys they have without one.
const ROWLESS: [(&str, &str); 5] = [("melee", "none"), ("confirm", "ENTER"), ("cancel", "BACKSPACE"), ("pause", "P"), ("map", "M")];

/// Every `controls.ini` key (and alias) that binds a key or mouse button in a layout.
fn binding_key_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for m in CONTROLS.iter().filter(|m| !is_function_key(m.key)) {
        names.push(m.key);
        names.extend(m.aliases.iter().copied());
    }
    names.extend(ROWLESS.map(|(key, _)| key));
    names
}

/// `text` without the lines that set any of `names` (comments and the rest stay).
fn remove_ini_keys(text: &str, names: &[&str]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let kept: Vec<&str> = text
        .trim_start_matches('\u{FEFF}')
        .lines()
        .filter(|raw_line| {
            let code = raw_line.split([';', '#']).next().unwrap_or("").trim();
            if code.is_empty() || code.starts_with('[') {
                return true;
            }
            match code.split_once('=') {
                Some((lhs, _)) => !names.iter().any(|n| lhs.trim().eq_ignore_ascii_case(n)),
                None => true,
            }
        })
        .collect();
    let mut joined = kept.join(eol);
    if !joined.is_empty() {
        joined.push_str(eol);
    }
    joined
}

fn preset_entries(p: Profile) -> HashMap<String, String> {
    p.preset().iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()
}

fn matches_preset(entries: &HashMap<String, String>, p: Profile) -> bool {
    build_bindings(&preset_entries(p)) == build_bindings(&with_preset_additions(entries, p))
}

/// Classic PC's flight keys in 2.1.0 (W / S throttle, IJKL pitch and roll),
/// written into players' files then; they move to the current ones.
const CLASSIC_FLIGHT_210: &[(&str, &str)] = &[
    ("flight_throttle_up", "W, NUMADD"),
    ("flight_throttle_down", "S, NUMSUBTRACT"),
    ("flight_yaw_left", "A, NUM7"),
    ("flight_yaw_right", "D, NUM9"),
    ("flight_pitch_down", "NUM8, I"),
    ("flight_pitch_up", "NUM5, K"),
    ("flight_roll_left", "NUM4, J"),
    ("flight_roll_right", "NUM6, L"),
];

const PREVIOUS_CLASSIC_FLIGHT: &[(&str, &str)] = &[
    ("flight_throttle_up", "NUMADD"),
    ("flight_throttle_down", "NUMSUBTRACT"),
    ("flight_yaw_left", "Q, NUM7"),
    ("flight_yaw_right", "E, NUM9"),
    ("flight_pitch_down", "W, NUM8"),
    ("flight_pitch_up", "S, NUM5"),
    ("flight_roll_left", "A, NUM4"),
    ("flight_roll_right", "D, NUM6"),
];

/// Recognize older stock layouts without treating edited layouts as presets.
fn matches_previous_classic(entries: &HashMap<String, String>) -> bool {
    let current = preset_entries(Profile::Classic);
    let filled = with_preset_additions(entries, Profile::Classic);
    let explicit_drag = entries.contains_key("right_stick_drag");
    if matches_classic_before_drag_update(filled.clone(), current.clone(), explicit_drag) {
        return true;
    }

    [PREVIOUS_CLASSIC_FLIGHT, CLASSIC_FLIGHT_210].into_iter().any(|flight| {
        let mut previous = current.clone();
        let mut actual = filled.clone();
        for &(key, value) in flight {
            previous.insert(key.into(), value.into());
            if !has_binding(entries, key) {
                actual.insert(key.into(), value.into());
            }
        }
        build_bindings(&actual) == build_bindings(&previous)
            || matches_classic_before_drag_update(actual, previous, explicit_drag)
    })
}

fn matches_classic_before_drag_update(
    mut actual: HashMap<String, String>,
    mut previous: HashMap<String, String>,
    explicit_drag: bool,
) -> bool {
    previous.insert("right_stick_drag".into(), "MOUSE5".into());
    if !explicit_drag {
        actual.insert("right_stick_drag".into(), "MOUSE5".into());
    }
    let actual = build_bindings(&actual);
    if actual == build_bindings(&previous) {
        return true;
    }
    previous.insert("cover".into(), "Q".into());
    previous.insert("jump".into(), "MOUSE3, B".into());
    if actual == build_bindings(&previous) {
        return true;
    }
    // Some older files set the same keys in the separate melee entry.
    previous.insert("jump".into(), "none".into());
    previous.insert("melee".into(), "MOUSE3, B".into());
    actual == build_bindings(&previous)
}

/// Read presets by name or exact layout. Keep edited and explicitly custom
/// files as they are. A file with only non-binding options uses Classic PC.
fn infer_profile(entries: &HashMap<String, String>) -> Profile {
    let no_bindings = || !binding_key_names().iter().any(|key| entries.contains_key(*key));
    let classic = || {
        no_bindings()
            || matches_preset(entries, Profile::Classic)
            || matches_previous_classic(entries)
    };
    match entries.get("profile").and_then(|v| Profile::parse(v)) {
        Some(Profile::Classic) | None if classic() => Profile::Classic,
        Some(Profile::Modern) | None if matches_preset(entries, Profile::Modern) => Profile::Modern,
        _ => Profile::Custom,
    }
}

fn load_profile(raw_text: &mut String, entries: &mut HashMap<String, String>) -> Profile {
    let profile = infer_profile(entries);
    if profile == Profile::Classic {
        if matches_preset(entries, profile) {
            // Older Classic files may omit the puzzle and flight keys.
            for &(key, value) in profile.preset() {
                if PRESET_ADDITIONS.contains(&key) && !has_binding(entries, key) {
                    entries.insert(key.to_owned(), value.to_owned());
                    *raw_text = upsert_ini_key(raw_text, key, &[], value);
                }
            }
        } else {
            apply_profile_to(raw_text, entries, profile);
        }
    }
    profile
}

/// Whether the keys drive with a file that does not say so (`keyboard_driving`): those of Classic do. So do those of a
/// Classic file that the Native engine of 2.2.2 to 2.2.4 made the player's own, which it did without that line: it says every
/// control of Classic, as no file written by hand is likely to without the line.
fn drives_unsaid(profile: Profile, entries: &HashMap<String, String>) -> bool {
    profile == Profile::Classic
        || profile == Profile::Custom && CLASSIC_PRESET.iter().all(|(control, _)| entries.contains_key(*control))
}

/// Whether the keys drive, as the file has it, or the environment. With neither the file says it from now on: another layout
/// or another key must not change it.
fn keyboard_driving_of(profile: Profile, raw_text: &mut String, entries: &mut HashMap<String, String>) -> bool {
    if let Some(v) = entries.get("keyboard_driving") {
        return v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
    }
    if let Ok(v) = std::env::var("LEONIDA_KEYBOARD_DRIVING") {
        return v.trim() == "1";
    }
    let on = drives_unsaid(profile, entries);
    let value = if on { "1" } else { "0" };
    entries.insert("keyboard_driving".to_owned(), value.to_owned());
    *raw_text = upsert_ini_key(raw_text, "keyboard_driving", &[], value);
    on
}

fn set_profile_entry(s: &mut LiveStore, p: Profile) {
    s.profile = p;
    s.entries.insert("profile".to_owned(), p.as_str().to_owned());
    s.raw_text = upsert_ini_key(&s.raw_text, "profile", &[], p.as_str());
}

/// Any edit of a single binding makes the profile Custom.
fn mark_custom(s: &mut LiveStore) {
    set_profile_entry(s, Profile::Custom);
}

/// [`mark_custom`] after a change of the control `key`, but for a key that is of no layout ([`FUNCTION_KEYS`]).
fn changed_layout(s: &mut LiveStore, key: &str) {
    if !is_function_key(key) {
        mark_custom(s);
    }
}

/// Makes `p` the active profile in the file's text and entries: a preset
/// replaces every binding (options such as sensitivity stay), Custom only
/// names the bindings as they are.
fn apply_profile_to(raw_text: &mut String, entries: &mut HashMap<String, String>, p: Profile) {
    if p != Profile::Custom {
        let names = binding_key_names();
        *raw_text = remove_ini_keys(raw_text, &names);
        entries.retain(|k, _| !names.contains(&k.as_str()));
        for &(k, v) in p.preset() {
            entries.insert(k.to_owned(), v.to_owned());
            *raw_text = upsert_ini_key(raw_text, k, &[], v);
        }
    }
    entries.insert("profile".to_owned(), p.as_str().to_owned());
    *raw_text = upsert_ini_key(raw_text, "profile", &[], p.as_str());
}

/// The active profile.
pub(crate) fn profile() -> Profile {
    store().lock().unwrap_or_else(|e| e.into_inner()).profile
}

/// Switches to profile `p` and saves `controls.ini`.
pub(crate) fn set_profile(p: Profile) -> Result<PathBuf, String> {
    mutate_and_save(|s| take_profile(s, p))
}

fn take_profile(s: &mut LiveStore, p: Profile) {
    if p == Profile::Custom {
        say_the_keys_here(s);
    }
    apply_profile_to(&mut s.raw_text, &mut s.entries, p);
    s.profile = p;
}

fn default_controls_ini_text(keyboard_driving: bool) -> String {
    let mut lines = vec![
        "# Mouse & Keyboard controls for leonida (editable live via F1 -> Keys)".to_owned(),
        "enabled = 1".to_owned(),
        "sensitivity = 1.00".to_owned(),
        "invert_y = 0".to_owned(),
        "wheel_invert = 0".to_owned(),
        "vehicle_auto_center = 1".to_owned(),
        format!(
            "keyboard_driving = {}",
            if keyboard_driving { "1" } else { "0" }
        ),
    ];
    for m in CONTROLS.iter().filter(|m| m.default_text != "none") {
        lines.push(format!("{} = {}", m.key, m.default_text));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub(crate) fn reset_defaults() -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.raw_text = default_controls_ini_text(s.keyboard_driving);
        s.entries = parse_ini_text(&s.raw_text);
        s.sens = 1.0;
        s.invert_y = false;
        s.wheel_invert = false;
        s.vehicle_auto_center = AutoCenterMode::default();
        s.enabled = true;
        apply_profile_to(&mut s.raw_text, &mut s.entries, Profile::Classic);
        s.profile = Profile::Classic;
    })
}

/// The keys mouse & keyboard binds to each gamepad control (`controls.ini`,
/// or the defaults), first choice first: what the key-cap prompts show
/// (`leonida_game::prompts::use_bound_keys`). The right stick's directions are
/// the mouse and are left out, so their prompts keep the stick's picture.
pub fn bound_keys() -> Vec<(leonida_core::pad::PadControl, Vec<u8>)> {
    let cfg = load_config();
    bound_keys_of(&cfg)
}

fn bound_keys_of(cfg: &Bindings) -> Vec<(leonida_core::pad::PadControl, Vec<u8>)> {
    use leonida_core::pad::PadControl as C;
    // Virtual keys of the mouse buttons, as `prompts::key_label` names them.
    const VK_LBUTTON: u8 = 0x01;
    const VK_RBUTTON: u8 = 0x02;
    const VK_MBUTTON: u8 = 0x04;
    const VK_XBUTTON1: u8 = 0x05;
    const VK_XBUTTON2: u8 = 0x06;

    // In the order `load_config` binds them, which puts a control's named
    // action (sprint, enter_vehicle, interact, ...) before its extra keys.
    let keys = |bit: u32| -> Vec<u8> {
        let mut found: Vec<u8> = Vec::new();
        for &(vk, bound) in &cfg.buttons {
            if bound == bit && !found.contains(&vk) {
                found.push(vk);
            }
        }
        found
    };
    let then = |mut first: Vec<u8>, more: &[u8]| -> Vec<u8> {
        for &vk in more {
            if vk != 0 && !first.contains(&vk) {
                first.push(vk);
            }
        }
        first
    };
    let mouse_claimed = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || cfg.focus_vks.contains(&vk)
            || cfg.walk_vks.contains(&vk)
            || cfg.left_drag_vks.contains(&vk)
            || cfg.right_drag_vks.contains(&vk)
    };
    let then_mouse = |first: Vec<u8>, vk: u8| -> Vec<u8> {
        if mouse_claimed(vk) {
            first
        } else {
            then(first, &[vk])
        }
    };
    vec![
        (C::Menu, keys(MENU)),
        (C::View, keys(VIEW)),
        (C::A, keys(A)),
        (C::B, keys(B)),
        (C::X, keys(X)),
        (C::Y, keys(Y)),
        (C::Up, keys(UP)),
        (C::Down, keys(DOWN)),
        (C::Left, keys(LEFT)),
        (C::Right, keys(RIGHT)),
        (C::LeftShoulder, then_mouse(keys(LEFT_SHOULDER), VK_XBUTTON1)),
        (C::RightShoulder, then_mouse(keys(RIGHT_SHOULDER), VK_XBUTTON2)),
        (C::LeftStick, keys(LEFT_STICK)),
        (C::RightStick, then_mouse(keys(RIGHT_STICK), VK_MBUTTON)),
        // The mouse buttons are the triggers first (`mnk_pad`): aim and shoot.
        (C::LeftTrigger, then(cfg.click_of(VK_RBUTTON), &[cfg.left_trigger_vk])),
        (C::RightTrigger, then(cfg.click_of(VK_LBUTTON), &[cfg.right_trigger_vk])),
        (C::LeftStickUp, cfg.move_up.clone()),
        (C::LeftStickDown, cfg.move_down.clone()),
        (C::LeftStickLeft, cfg.move_left.clone()),
        (C::LeftStickRight, cfg.move_right.clone()),
    ]
}

/// Where the title's captions are looked at from, as the keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wheel {
    Road,
    Cinematic,
    /// On foot, in the air, and at the wheel with the map, a menu, a wheel or the phone over it: the keys are those on foot, or their captions' own.
    Elsewhere,
}

/// The keys of the title's controls at the wheel, first choice first, where they are not those on foot: its captions there
/// (`leonida_game::prompts::use_driving_keys`).
pub fn driving_keys() -> Vec<(leonida_core::pad::PadControl, Vec<u8>)> {
    driving_keys_of(&load_config())
}

fn driving_keys_of(cfg: &Bindings) -> Vec<(leonida_core::pad::PadControl, Vec<u8>)> {
    use leonida_core::pad::PadControl as C;
    let all = |lists: &[&[u8]]| -> Vec<u8> {
        let mut keys = Vec::new();
        for &vk in lists.iter().copied().flatten() {
            if vk != 0 && !keys.contains(&vk) {
                keys.push(vk);
            }
        }
        keys
    };
    let still = |bit: u32| -> Vec<u8> {
        cfg.buttons.iter().filter(|&&(vk, of)| of == bit && !is_the_wheels(cfg, vk)).map(|&(vk, _)| vk).collect()
    };
    // (A trigger on a button of the mouse shoots or does nothing there: it is no gas and no brake.)
    let pedal = |vk: u8| if is_mouse_vk(vk) { 0 } else { vk };
    let shoots = match cfg.right_trigger_vk {
        own if is_mouse_vk(own) => own,
        _ if cfg.click_is_free(0x01, true) => 0x01,
        _ => 0,
    };
    vec![
        (C::LeftStick, all(&[&cfg.horn_vks, &still(LEFT_STICK)])),
        (C::A, all(&[&[cfg.handbrake_vk], &still(A)])),
        (leonida_game::prompts::LITERAL_A_SLOT, still(A)),
        (C::X, all(&[&cfg.headlights_vks, &still(X)])),
        (C::B, still(B)),
        (C::LeftTrigger, all(&[&cfg.move_down, &[pedal(cfg.left_trigger_vk)]])),
        (C::RightTrigger, all(&[&cfg.move_up, &[pedal(cfg.right_trigger_vk)]])),
        (C::RightShoulder, all(&[&[shoots], &still(RIGHT_SHOULDER)])),
    ]
}

/// Whether a key does something of the wheel's own there, and not what it does on foot ([`eval_buttons`]).
fn is_the_wheels(cfg: &Bindings, vk: u8) -> bool {
    matches!(vk, 0x10 | 0x11 | 0xA0..=0xA3)
        || vk == cfg.handbrake_vk
        || [&cfg.horn_vks, &cfg.radio_vks, &cfg.headlights_vks].iter().any(|vks| vks.contains(&vk))
}

/// Which of the title's captions show a key of the wheel's own now, by the numbers it has for its pad's controls.
fn wheel_captions(cfg: &Bindings, at: Wheel) -> leonida_game::prompts::KeyCapLayout {
    use leonida_game::prompts::KeyCapLayout;
    const B_AND_X: [u8; 2] = [5, 7];
    const A_B_X: [u8; 3] = [6, 5, 7];
    match at {
        Wheel::Elsewhere => KeyCapLayout::default(),
        Wheel::Road if cfg.handbrake_vk != 0 => KeyCapLayout::driving_with_literals(Some, &B_AND_X),
        Wheel::Road => KeyCapLayout::driving_with_literals(|from| (from != 6).then_some(from), &A_B_X),
        // (The clicks are the camera's speeds, as on foot, and the handbrake gives its key back. Shift leans, and a Ctrl that is not B.)
        Wheel::Cinematic => {
            let first = |bit: u32| cfg.buttons.iter().find(|&&(_, of)| of == bit).map_or(0, |&(vk, _)| vk);
            let leans = matches!(first(A), 0x10 | 0x11 | 0xA0..=0xA3);
            KeyCapLayout::driving_with_literals(|from| (from == 10 && !cfg.horn_vks.is_empty()).then_some(10), if leans { &A_B_X[..1] } else { &[] })
        }
    }
}

pub fn mouse_captured() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

pub(super) fn discard_motion() {
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    WHEEL_ACCUM.store(0, Ordering::Relaxed);
    // The menu and other blocked input stop calling `mnk_pad`, which is what
    // otherwise clears this. Leave it set and the menu's sensitivity row (and
    // `[` / `]` adjustment) would read the ADS-scaled sensitivity.
    ARMED_AIMING.store(false, Ordering::Relaxed);
    crate::mousehook::clear_motion();
    GAS.lock().unwrap_or_else(|e| e.into_inner()).reset();
    let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
    f.vx = 0.0;
    f.vy = 0.0;
    f.last = None;
    f.last_motion = None;
}

/// The saved look sensitivity (`controls.ini` `sensitivity`, `LEONIDA_MOUSE_SENS`;
/// 1.0 by default). Used by F1 and the `[` / `]` adjustment; this is
/// never multiplied by `ads_sensitivity`.
pub fn look_sensitivity() -> f32 {
    let _ = load_config();
    f32::from_bits(SENS_BITS.load(Ordering::Relaxed)).max(0.01)
}

/// Runtime camera look: `look_sensitivity()` times `ads_sensitivity` while
/// aiming a weapon. Used by `mnk_pad` and the direct mouse camera.
pub fn camera_look_sensitivity() -> f32 {
    effective_look_sensitivity(
        look_sensitivity(),
        ads_multiplier(),
        ARMED_AIMING.load(Ordering::Relaxed),
    )
}

/// `base`, times `ads_mult` while aiming a weapon (`ads_sensitivity`).
fn effective_look_sensitivity(base: f32, ads_mult: f32, armed_aiming: bool) -> f32 {
    if armed_aiming { (base * ads_mult).max(0.01) } else { base.max(0.01) }
}

fn ads_multiplier() -> f32 {
    match ADS_SENS_BITS.load(Ordering::Relaxed) {
        0 => 1.0,
        bits => f32::from_bits(bits).clamp(0.1, 2.0),
    }
}

/// Whether the weapon-aware extras (`lmb_melee`, `ads_sensitivity`) want the
/// equipped weapon read (`crate::vehicle::install`).
pub fn weapon_read_wanted() -> bool {
    let _ = load_config();
    LMB_MELEE.load(Ordering::Relaxed) || ads_multiplier() != 1.0
}

/// On foot and unarmed, LMB also presses X (melee) when `lmb_melee` is on.
/// Unknown weapon state: nothing, so hip fire never reloads.
fn apply_lmb_melee(on_foot: bool, wheel_open: bool, mb: u32, enabled: bool, unarmed: Option<bool>, buttons: &mut u32) {
    if enabled && on_foot && !wheel_open && mb & MB_LEFT != 0 && unarmed == Some(true) {
        *buttons |= X;
    }
}

/// The left stick shortened to `scale` (its direction kept) while walking.
fn walk_stick(x: f32, y: f32, scale: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len <= 0.001 {
        return (x, y);
    }
    (x / len * scale, y / len * scale)
}

/// Vehicle camera auto-center mode (`vehicle_auto_center`, `LEONIDA_VEHICLE_AUTO_CENTER`).
pub fn vehicle_auto_center_mode() -> AutoCenterMode {
    let _ = load_config();
    AutoCenterMode::from_u8(VEHICLE_AUTO_CENTER_MODE.load(Ordering::Relaxed))
}

/// Whether the title's vehicle camera auto-center is enabled (`on` or `auto`).
pub fn vehicle_auto_center() -> bool {
    vehicle_auto_center_mode() != AutoCenterMode::Off
}

/// Whether keyboard driving is asked for (`keyboard_driving`,
/// `LEONIDA_KEYBOARD_DRIVING`; on by default in Classic PC). `crate::vehicle::keyboard_driving`
/// says whether it is on.
pub fn keyboard_driving_wanted() -> bool {
    let _ = load_config();
    KEYBOARD_DRIVING.load(Ordering::Relaxed)
}

/// Whether any pilot-seat flight key is bound (`flight_*` / `flight_gear`):
/// `crate::vehicle` then reads where the player sits.
pub fn flight_keys_wanted() -> bool {
    mnk_enabled() && load_config().flight.any()
}

/// Whether the mouse's vertical look is inverted (`invert_y`).
pub fn look_invert_y() -> bool {
    let _ = load_config();
    INVERT_Y.load(Ordering::Relaxed)
}

#[cfg(any(windows, test))]
fn needs_raw_input_registration(current_target: usize, hwnd: usize, force_retarget: bool) -> bool {
    if hwnd == 0 || current_target == hwnd {
        return false;
    }
    force_retarget || current_target == 0
}

/// Where Windows sends the mouse's raw motion: one place for the whole process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RawTarget {
    /// Windows did not say.
    Unknown,
    /// Nobody in this process has asked for it, or who had has let it go.
    Nobody,
    /// Whichever window has the keyboard.
    Focused,
    Window(usize),
}

impl RawTarget {
    /// Whether `hwnd`, in front, gets the motion. (What is not known is left as it is.)
    fn reaches(self, hwnd: usize) -> bool {
        match self {
            Self::Unknown | Self::Focused => true,
            Self::Nobody => false,
            Self::Window(target) => target == hwnd || is_listener(target),
        }
    }
}

/// Whether `hwnd` is the window that takes the raw motion for the game's (`listener`).
fn is_listener(hwnd: usize) -> bool {
    #[cfg(windows)]
    return listener::is(hwnd);
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

/// How often the raw mouse motion's window is looked at while the mouse is captured.
const RAW_LOOK_US: u64 = 1_000_000;
/// How many looks in a row take it back before whoever keeps asking for it is left with it.
const RAW_TAKES: u8 = 3;

/// The looks at who gets the raw mouse motion, and how many in a row took it back.
struct RawWatch {
    last_us: AtomicU64,
    takes: AtomicU8,
    /// The last look found it ours.
    settled: AtomicBool,
}

impl RawWatch {
    const fn new() -> Self {
        Self { last_us: AtomicU64::new(0), takes: AtomicU8::new(0), settled: AtomicBool::new(false) }
    }

    /// Whether a look is due at `now_us`; the next is then [`RAW_LOOK_US`] away.
    fn due(&self, now_us: u64) -> bool {
        let last = self.last_us.load(Ordering::Relaxed);
        now_us.saturating_sub(last) >= RAW_LOOK_US
            && self.last_us.compare_exchange(last, now_us, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }

    /// Whether to take the motion back after a look. Two looks in a row that find it ours forget
    /// the takes before them.
    fn takes_back(&self, ours: bool) -> bool {
        let settled = self.settled.swap(ours, Ordering::Relaxed);
        if ours {
            if settled {
                self.takes.store(0, Ordering::Relaxed);
            }
            return false;
        }
        self.takes.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < RAW_TAKES).then_some(n + 1)).is_ok()
    }

    /// The player is back in the window, or takes the mouse: it may be taken back again.
    fn forget(&self) {
        self.takes.store(0, Ordering::Relaxed);
    }
}

/// While the mouse turns the camera, once a second: the raw mouse motion taken back for the
/// captured window from an overlay of this process that took it or let it go, at most
/// [`RAW_TAKES`] looks in a row. Without it the look stays dead until the game is started again.
///
/// Adapted from a GPL-3.0 port (see docs/credits.md).
#[cfg(windows)]
fn keep_raw_mouse(now_us: u64) {
    let hwnd = capture_hwnd();
    if hwnd == 0 || raw_input_hwnd() != hwnd || !RAW_WATCH.due(now_us) {
        return;
    }
    let target = os_raw_mouse_target();
    if RAW_WATCH.takes_back(target.reaches(hwnd)) {
        take_raw_mouse_back(hwnd, target);
    }
}

/// Asks Windows for the raw mouse motion again, for `hwnd`; `lost_to` has it now.
#[cfg(windows)]
fn take_raw_mouse_back(hwnd: usize, lost_to: RawTarget) -> bool {
    let back = os_register_raw_mouse(hwnd as windows_sys::Win32::Foundation::HWND);
    if back {
        tracing::info!(?lost_to, "mouse: the raw motion was not the game's window's any more (an overlay?), taken back");
    } else {
        tracing::warn!(?lost_to, "mouse: the raw motion is not the game's window's any more and cannot be taken back");
    }
    back
}

#[cfg(any(windows, test))]
fn active_capture_matches(captured: bool, capture_hwnd: usize, hwnd: usize) -> bool {
    captured && hwnd != 0 && capture_hwnd == hwnd
}

#[cfg(any(windows, test))]
fn owns_window_focus(capture_hwnd: usize, raw_input_hwnd: usize, hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    if capture_hwnd != 0 {
        return capture_hwnd == hwnd;
    }
    raw_input_hwnd == 0 || raw_input_hwnd == hwnd
}

#[cfg(windows)]
thread_local! {
    static THREAD_HIDDEN_BY_HWND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(windows)]
fn thread_hidden_by_hwnd() -> usize {
    THREAD_HIDDEN_BY_HWND.with(std::cell::Cell::get)
}

#[cfg(all(windows, test))]
fn set_thread_hidden_by_hwnd_for_test(hwnd: usize) {
    THREAD_HIDDEN_BY_HWND.with(|cell| cell.set(hwnd));
}

#[cfg(windows)]
fn is_captured() -> bool {
    CAPTURED.load(Ordering::Acquire)
}

#[cfg(windows)]
fn capture_hwnd() -> usize {
    CAPTURE_HWND.load(Ordering::Acquire)
}

#[cfg(windows)]
fn raw_input_hwnd() -> usize {
    *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(windows)]
fn owns_capture(hwnd: usize) -> bool {
    active_capture_matches(is_captured(), capture_hwnd(), hwnd)
}

#[cfg(windows)]
fn hide_cursor_on_this_thread(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    let prev = THREAD_HIDDEN_BY_HWND.with(|cell| {
        let prev = cell.get();
        cell.set(hwnd);
        prev
    });
    if prev == 0 {
        os_hide_cursor();
    }
}

#[cfg(windows)]
fn show_cursor_on_this_thread() {
    if THREAD_HIDDEN_BY_HWND.with(|cell| cell.replace(0)) != 0 {
        os_show_cursor();
    }
}

#[cfg(windows)]
fn reconcile_thread_cursor() {
    let hidden_for = thread_hidden_by_hwnd();
    if hidden_for != 0 && !owns_capture(hidden_for) {
        show_cursor_on_this_thread();
    }
}

#[cfg(all(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MockOsOp {
    RegisterRaw(usize),
    ClipCenter(usize),
    HideCursor,
    ShowCursor,
    Unclip,
    PostCursorSync(usize),
    SetCursor(ClientCursor),
}

#[cfg(all(windows, test))]
type RegisterHook = Arc<dyn Fn(usize) -> bool + Send + Sync>;

#[cfg(all(windows, test))]
struct MockOsState {
    register_result: bool,
    raw_target: RawTarget,
    register_hook: Option<RegisterHook>,
    raw_mouse_delta: Option<(i32, i32)>,
    ops: Vec<MockOsOp>,
    thread_cursor_counts: HashMap<std::thread::ThreadId, (usize, usize)>,
    foreground: usize,
    pointer_over_client: bool,
}

#[cfg(all(windows, test))]
static MOCK_OS: Mutex<Option<MockOsState>> = Mutex::new(None);

#[cfg(all(windows, test))]
fn with_mock_os<R>(f: impl FnOnce(&mut MockOsState) -> R) -> Option<R> {
    let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
    guard.as_mut().map(f)
}

#[cfg(windows)]
fn os_register_raw_mouse(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    #[cfg(test)]
    if let Some((default_ok, hook)) = with_mock_os(|mock| {
        mock.ops.push(MockOsOp::RegisterRaw(hwnd as usize));
        (mock.register_result, mock.register_hook.clone())
    }) {
        return hook.map_or(default_ok, |f| f(hwnd as usize));
    }
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RegisterRawInputDevices};
    let sent_to = |hwnd, flags| {
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
            usUsage: 0x02,     // HID_USAGE_GENERIC_MOUSE
            dwFlags: flags,
            hwndTarget: hwnd,
        };
        // SAFETY: one device, of the size given.
        unsafe { RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
    };
    // To the window that takes it as it comes, for `hwnd`; else to `hwnd` itself.
    let listener = listener::window();
    (listener != 0 && sent_to(listener as _, RIDEV_INPUTSINK)) || sent_to(hwnd, 0)
}

/// Where Windows sends the mouse's raw motion now.
#[cfg(windows)]
fn os_raw_mouse_target() -> RawTarget {
    #[cfg(test)]
    if let Some(target) = with_mock_os(|mock| mock.raw_target) {
        return target;
    }
    use windows_sys::Win32::UI::Input::{GetRegisteredRawInputDevices, RAWINPUTDEVICE};
    let none = RAWINPUTDEVICE { usUsagePage: 0, usUsage: 0, dwFlags: 0, hwndTarget: std::ptr::null_mut() };
    let mut devices = [none; 32];
    let mut count = devices.len() as u32;
    // SAFETY: a buffer of `count` entries of the size given.
    let got = unsafe {
        GetRegisteredRawInputDevices(devices.as_mut_ptr(), &mut count, size_of::<RAWINPUTDEVICE>() as u32)
    };
    // (More than there is room for is `u32::MAX`: what is not known is left alone.)
    match devices.get(..got as usize) {
        Some(devices) => raw_target_in(devices.iter().map(|d| (d.usUsagePage, d.usUsage, d.hwndTarget as usize))),
        None => RawTarget::Unknown,
    }
}

/// The mouse's target among a process's raw input registrations: usage page, usage, window.
#[cfg(windows)]
fn raw_target_in(mut devices: impl Iterator<Item = (u16, u16, usize)>) -> RawTarget {
    match devices.find(|&(page, usage, _)| (page, usage) == (0x01, 0x02)) {
        None => RawTarget::Nobody,
        Some((.., 0)) => RawTarget::Focused,
        Some((.., hwnd)) => RawTarget::Window(hwnd),
    }
}

#[cfg(windows)]
fn os_clip_center(hwnd: windows_sys::Win32::Foundation::HWND) {
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::ClipCenter(hwnd as usize))).is_some() {
        return;
    }
    clip_cursor_to_client_center(hwnd);
}

#[cfg(windows)]
fn os_hide_cursor() {
    #[cfg(test)]
    if with_mock_os(|mock| {
        mock.ops.push(MockOsOp::HideCursor);
        let counts = mock
            .thread_cursor_counts
            .entry(std::thread::current().id())
            .or_insert((0, 0));
        counts.0 += 1;
    })
    .is_some()
    {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor;
    unsafe {
        while ShowCursor(0) >= 0 {}
    }
}

#[cfg(windows)]
fn os_show_cursor() {
    #[cfg(test)]
    if with_mock_os(|mock| {
        mock.ops.push(MockOsOp::ShowCursor);
        let counts = mock
            .thread_cursor_counts
            .entry(std::thread::current().id())
            .or_insert((0, 0));
        counts.1 += 1;
    })
    .is_some()
    {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ShowCursor;
    unsafe {
        while ShowCursor(1) < 0 {}
    }
}

#[cfg(windows)]
fn os_unclip() {
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::Unclip)).is_some() {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::ClipCursor;
    unsafe {
        ClipCursor(std::ptr::null());
    }
}

#[cfg(windows)]
fn os_is_foreground(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    #[cfg(test)]
    if let Some(foreground) = with_mock_os(|mock| mock.foreground) {
        return foreground != 0 && foreground == hwnd as usize;
    }
    // SAFETY: a plain query.
    !hwnd.is_null()
        && unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() == hwnd }
}

/// Whether the pointer is over `hwnd`'s client area, with no other window in between.
#[cfg(windows)]
fn os_pointer_over_client(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    #[cfg(test)]
    if let Some(over) = with_mock_os(|mock| mock.pointer_over_client) {
        return over;
    }
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, IsChild, WindowFromPoint};
    let mut at = POINT { x: 0, y: 0 };
    let mut client = RECT::default();
    // SAFETY: plain queries; a stale window handle fails them.
    unsafe {
        if GetCursorPos(&mut at) == 0 {
            return false;
        }
        let under = WindowFromPoint(at);
        (under == hwnd || IsChild(hwnd, under) != 0)
            && ScreenToClient(hwnd, &mut at) != 0
            && GetClientRect(hwnd, &mut client) != 0
            && (0..client.right).contains(&at.x)
            && (0..client.bottom).contains(&at.y)
    }
}

#[cfg(windows)]
fn os_set_cursor(cursor: ClientCursor) {
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::SetCursor(cursor))).is_some() {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{IDC_ARROW, LoadCursorW, SetCursor};
    // SAFETY: the system's shared arrow (never freed), or none.
    unsafe {
        let shape = match cursor {
            ClientCursor::Hidden => std::ptr::null_mut(),
            ClientCursor::Arrow => LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        };
        SetCursor(shape);
    }
}

#[cfg(windows)]
fn os_post_cursor_sync(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    #[cfg(test)]
    if with_mock_os(|mock| mock.ops.push(MockOsOp::PostCursorSync(hwnd))).is_some() {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};
    unsafe {
        let _ = PostMessageW(hwnd as windows_sys::Win32::Foundation::HWND, WM_NULL, 0, 0);
    }
}

#[cfg(windows)]
/// The packet's relative motion, and whether a mouse sent it: with no device behind
/// it, another program did (a pad mapped to the mouse).
fn os_raw_mouse_delta(lparam: isize) -> Option<(i32, i32, bool)> {
    #[cfg(test)]
    if let Some(delta) = with_mock_os(|mock| mock.raw_mouse_delta) {
        return delta.map(|(dx, dy)| (dx, dy, true));
    }
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE,
    };
    let mut raw = std::mem::MaybeUninit::<RAWINPUT>::zeroed();
    let mut size = size_of::<RAWINPUT>() as u32;
    let got = unsafe {
        GetRawInputData(
            lparam as HRAWINPUT,
            RID_INPUT,
            raw.as_mut_ptr().cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if got == u32::MAX {
        return None;
    }
    let raw = unsafe { raw.assume_init() };
    if raw.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    let m = unsafe { raw.data.mouse };
    if (m.usFlags & 1) != 0 {
        return None;
    }
    Some((m.lLastX, m.lLastY, !raw.header.hDevice.is_null()))
}

#[cfg(windows)]
pub fn register_raw_mouse(hwnd: windows_sys::Win32::Foundation::HWND) {
    let _ = register_raw_mouse_if_unset(hwnd as usize);
}

#[cfg(windows)]
fn register_raw_mouse_if_unset(hwnd: usize) -> bool {
    register_raw_mouse_inner(hwnd, false)
}

#[cfg(windows)]
fn register_raw_mouse_for(hwnd: usize) -> bool {
    register_raw_mouse_inner(hwnd, true)
}

#[cfg(windows)]
fn register_raw_mouse_inner(hwnd: usize, force_retarget: bool) -> bool {
    if hwnd == 0 || !mnk_enabled() {
        return false;
    }
    let _ = load_config();
    let raw_hwnd = hwnd as windows_sys::Win32::Foundation::HWND;
    let outcome = {
        let mut guard = RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner());
        let current = *guard;
        if current == hwnd {
            // Ours by our own count. Where the window comes to the front or takes the mouse, Windows is asked.
            if force_retarget {
                RAW_WATCH.forget();
                let target = os_raw_mouse_target();
                if !target.reaches(hwnd) {
                    return take_raw_mouse_back(hwnd, target);
                }
            }
            return true;
        }
        if !needs_raw_input_registration(current, hwnd, force_retarget) {
            return false;
        }
        if os_register_raw_mouse(raw_hwnd) {
            *guard = hwnd;
            Ok(current)
        } else {
            Err(())
        }
    };
    match outcome {
        Ok(0) => {
            tracing::info!(
                hwnd = format_args!("{raw_hwnd:p}"),
                "mouse: Raw Input registered for KB+M camera control"
            );
            true
        }
        Ok(prev) => {
            tracing::info!(
                from = format_args!("{prev:#x}"),
                to = format_args!("{raw_hwnd:p}"),
                "mouse: Raw Input retargeted to foreground window"
            );
            true
        }
        Err(()) => {
            tracing::warn!(
                hwnd = format_args!("{raw_hwnd:p}"),
                "mouse: RegisterRawInputDevices failed"
            );
            false
        }
    }
}

#[cfg(windows)]
fn clear_raw_input_hwnd(hwnd: usize) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut guard = RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner());
    if *guard == hwnd {
        *guard = 0;
        true
    } else {
        false
    }
}

/// Pins the OS cursor to a 1×1 clip at the client centre while captured.
/// Full-client `ClipCursor` lets the pointer ride the edges and stalls relative
/// Raw Input deltas; centre-lock matches Darner/FPS relative-mouse behaviour (#1063).
#[cfg(windows)]
fn clip_cursor_to_client_center(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClientRect, SetCursorPos};
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return;
        }
        let mut center = POINT {
            x: (rc.left + rc.right) / 2,
            y: (rc.top + rc.bottom) / 2,
        };
        ClientToScreen(hwnd, &mut center);
        let _ = SetCursorPos(center.x, center.y);
        let clip = RECT {
            left: center.x,
            top: center.y,
            right: center.x + 1,
            bottom: center.y + 1,
        };
        ClipCursor(&clip);
    }
}

/// Acquires, transfers, or releases relative mouse capture for `hwnd`.
///
/// Returns `true` when `capture` is `true` and `hwnd` holds active mouse capture
/// (with Raw Input registered to `hwnd`), or `false` when releasing capture
/// (`capture == false`) or when capture acquisition fails (`hwnd` is null,
/// KB+M is disabled, or `RegisterRawInputDevices` fails — leaving any existing
/// capture owner undisturbed).
#[cfg(windows)]
pub fn set_capture(hwnd: windows_sys::Win32::Foundation::HWND, capture: bool) -> bool {
    let target = hwnd as usize;
    if capture {
        if target == 0 {
            return false;
        }
        let _state_guard = CAPTURE_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !register_raw_mouse_for(target) {
            return false;
        }
        let hidden_here = thread_hidden_by_hwnd();
        MOUSE_LET_GO.store(false, Ordering::Relaxed);
        let prev_hwnd = CAPTURE_HWND.swap(target, Ordering::AcqRel);
        let prev = CAPTURED.swap(true, Ordering::AcqRel);
        if !prev {
            os_clip_center(hwnd);
            hide_cursor_on_this_thread(target);
            if prev_hwnd != 0 && prev_hwnd != target && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            tracing::debug!(
                hwnd = format_args!("{hwnd:p}"),
                "mouse: captured for camera look (centre-locked)"
            );
        } else if prev_hwnd != target {
            os_clip_center(hwnd);
            // Win32 ShowCursor maintains a per-thread display count: hide once on
            // this thread (or hand off ownership on the same thread without a second
            // hide) and post WM_NULL to prev_hwnd when it ran on another thread.
            hide_cursor_on_this_thread(target);
            if prev_hwnd != 0 && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            tracing::debug!(
                from = format_args!("{prev_hwnd:#x}"),
                to = format_args!("{hwnd:p}"),
                "mouse: capture transferred to foreground window"
            );
        } else {
            hide_cursor_on_this_thread(target);
        }
        true
    } else {
        let _state_guard = CAPTURE_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let current_hwnd = CAPTURE_HWND.load(Ordering::Acquire);
        if target != 0 && current_hwnd != 0 && current_hwnd != target {
            drop(_state_guard);
            reconcile_thread_cursor();
            return false;
        }
        let hidden_here = thread_hidden_by_hwnd();
        let prev_hwnd = CAPTURE_HWND.swap(0, Ordering::AcqRel);
        let prev = CAPTURED.swap(false, Ordering::AcqRel);
        if prev {
            os_unclip();
            if hidden_here != 0 {
                show_cursor_on_this_thread();
            }
            if prev_hwnd != 0 && hidden_here != prev_hwnd {
                os_post_cursor_sync(prev_hwnd);
            }
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
            discard_motion();
            tracing::debug!("mouse: released");
        } else if hidden_here != 0 {
            show_cursor_on_this_thread();
        }
        false
    }
}

/// What the open world map does with a window message: whether the mouse is
/// let go for it (and taken back once the map closes), and whether the
/// message goes to the map (`crate::mapmouse`) instead of the play handling.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MapRoute {
    let_go: bool,
    to_map: bool,
}

/// [`MapRoute`] of `message` while the map is open. With
/// `LEONIDA_MAP_MOUSE=wheel` (`wheel_only`) the mouse is never let go and the
/// map gets the wheel alone: moves, raw input and the buttons stay on the
/// captured path, as in play.
#[cfg(windows)]
fn map_route(wheel_only: bool, message: u32) -> MapRoute {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    if wheel_only {
        return MapRoute {
            let_go: false,
            to_map: message == wm::WM_MOUSEWHEEL,
        };
    }
    let to_map = matches!(
        message,
        wm::WM_MOUSEMOVE
            | wm::WM_LBUTTONDOWN
            | wm::WM_LBUTTONUP
            | wm::WM_RBUTTONDOWN
            | wm::WM_RBUTTONUP
            | wm::WM_MBUTTONDOWN
            | wm::WM_MBUTTONUP
            | wm::WM_XBUTTONDOWN
            | wm::WM_MOUSEWHEEL
    );
    MapRoute { let_go: true, to_map }
}

/// Whole notches of a wheel turn of `delta` (120 a notch), at least one
/// either way for a smaller turn; up positive.
fn wheel_notches(delta: i16) -> i32 {
    let d = i32::from(delta);
    if d == 0 {
        0
    } else if d.abs() < 120 {
        d.signum()
    } else {
        d / 120
    }
}

/// Where a mouse message's point falls in `hwnd`'s client area, as fractions
/// of its width and height (0 to 1); `None` outside it or with no area. The
/// wheel's point is on the screen, the others' on the client area.
#[cfg(windows)]
fn client_fraction(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    lparam: isize,
) -> Option<(f32, f32)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, WM_MOUSEWHEEL};
    let mut p = POINT {
        x: i32::from(lparam as u16 as i16),
        y: i32::from((lparam >> 16) as u16 as i16),
    };
    let mut rc = RECT::default();
    // SAFETY: plain queries on a window handle; a stale one fails and gives None.
    unsafe {
        if GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }
        if message == WM_MOUSEWHEEL && ScreenToClient(hwnd, &mut p) == 0 {
            return None;
        }
    }
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 0 || h <= 0 || p.x < 0 || p.y < 0 || p.x >= w || p.y >= h {
        return None;
    }
    Some((p.x as f32 / w as f32, p.y as f32 / h as f32))
}

/// The cursor over the game window's client area.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClientCursor {
    Hidden,
    Arrow,
}

/// The cursor `WM_SETCURSOR` puts over the client area: none while the
/// window is in front and the mouse is not wanted there (the camera holds
/// it, or the player is on a pad), else the arrow. `None` for anything
/// else (other messages, the borders and title bar), left to the title.
///
/// The title's window is answered here every time and never left to the
/// title, made for a console that shows no cursor: left to it, the shape
/// over the window stayed whatever Windows showed last (the busy arrow of
/// the start, or the wait cursor of a window that did not answer during
/// the load) for the whole game, with mouse and keyboard on (the default)
/// and the mouse never captured: a pad player, or before the first click.
#[cfg(windows)]
fn client_cursor(
    message: u32,
    lparam: isize,
    foreground: bool,
    mouse_shown: bool,
) -> Option<ClientCursor> {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    if message != wm::WM_SETCURSOR || (lparam as u16) != wm::HTCLIENT as u16 {
        return None;
    }
    Some(if foreground && !mouse_shown {
        ClientCursor::Hidden
    } else {
        ClientCursor::Arrow
    })
}

/// Answers `WM_SETCURSOR` over the client area ([`client_cursor`]); true if
/// it was answered.
#[cfg(windows)]
fn answer_set_cursor(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    lparam: isize,
    mouse_shown: bool,
) -> bool {
    match client_cursor(message, lparam, os_is_foreground(hwnd), mouse_shown) {
        Some(cursor) => {
            os_set_cursor(cursor);
            true
        }
        None => false,
    }
}

/// Whether the settings menu or the world map has the mouse now, though the game's window may not have let it go yet.
#[cfg(windows)]
fn held_by_a_menu() -> bool {
    crate::settings::is_open() || (MAP_OPEN_HINT.load(Ordering::Relaxed) && !crate::mapmouse::wheel_only())
}

/// Whether a hand is on the mouse: with a gamepad used last, a menu or the map shows no pointer, and the map's cursor is
/// not the mouse's, until the mouse is moved on purpose ([`super::mouse_moved`]).
#[cfg(windows)]
pub(crate) fn hand_on_the_mouse() -> bool {
    matches!(super::last_input(), None | Some(super::LastInput::KeyboardMouse))
}

/// Lets the mouse go for a menu or the map, without a pointer over it for a player on a gamepad.
#[cfg(windows)]
fn let_go_for_a_menu(hwnd: windows_sys::Win32::Foundation::HWND) {
    set_capture(hwnd, false);
    if !hand_on_the_mouse() && os_is_foreground(hwnd) {
        os_set_cursor(ClientCursor::Hidden);
    }
}

/// A report of the mouse while a menu or the map has it: moved on purpose, it is what the player uses from now on.
#[cfg(windows)]
fn moved_over_a_menu(lparam: isize) {
    if let Some((dx, dy, true)) = os_raw_mouse_delta(lparam)
        && (dx != 0 || dy != 0)
    {
        super::mouse_moved(dx.unsigned_abs().saturating_add(dy.unsigned_abs()), 1);
    }
}

/// Looks, with every reading of the pads, whether the settings menu or the world map has closed since the last one.
#[cfg(windows)]
pub(super) fn look_for_a_closed_menu() {
    static OPEN: AtomicBool = AtomicBool::new(false);
    let map = crate::mapmouse::is_map_active();
    // ([`mnk_pad`] is not asked for a while after a gamepad was used: the map such a player opens is seen here.)
    MAP_OPEN_HINT.store(map, Ordering::Relaxed);
    let open = crate::settings::is_open() || (map && !crate::mapmouse::wheel_only());
    if OPEN.swap(open, Ordering::Relaxed) && !open {
        listener::pointer_due();
    }
}

/// The player went from the mouse and keyboard to a gamepad: the map's cursor is no longer the mouse's, and a pointer
/// over the menu or the map goes, the mouse at rest.
#[cfg(windows)]
pub(super) fn pad_taken_up() {
    crate::mapmouse::leave_cursor();
    if held_by_a_menu() {
        listener::pointer_due();
    }
}

/// The relative motion of one report of a mouse (`lparam` of its `WM_INPUT`), given to the camera and the stick.
#[cfg(windows)]
fn take_raw_motion(lparam: isize) {
    let Some((dx, dy, hand)) = os_raw_mouse_delta(lparam) else { return };
    crate::mousehook::steps::reported();
    RAW_DX.fetch_add(dx, Ordering::Relaxed);
    RAW_DY.fetch_add(dy, Ordering::Relaxed);
    if dx != 0 || dy != 0 {
        crate::vehicle::note_mouse_motion();
        if hand {
            // The prompts go to keyboard/mouse once a hand moves the mouse.
            super::mouse_moved(dx.unsigned_abs().saturating_add(dy.unsigned_abs()), 1);
        }
        MOUSE_TRAVEL.fetch_add(dx.unsigned_abs().saturating_add(dy.unsigned_abs()), Ordering::Relaxed);
    }
    // The direct camera's share (LEONIDA_MOUSE_CAMERA=direct; nothing otherwise).
    if !RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed) {
        crate::mousehook::add_motion(dx, dy);
    }
}

#[cfg(windows)]
pub fn handle_window_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    match message {
        // (Its new layout is told; at the focus it is asked, as it may have changed elsewhere.)
        wm::WM_INPUTLANGCHANGE => follow_keyboard(lparam),
        wm::WM_SETFOCUS => follow_keyboard(layout_here()),
        _ => {}
    }
    if message == listener::MOVED {
        // The mouse moved, and its motion is taken already: the rest of what a report does here.
        listener::heard();
        crate::mousehook::steps::window_emptied();
        let _ = window_message(hwnd, wm::WM_INPUT, 0, NO_REPORT);
        if wparam == listener::POINTER_DUE
            && !owns_capture(hwnd as usize)
            && os_is_foreground(hwnd)
            && os_pointer_over_client(hwnd)
        {
            // Windows asks for a shape only when the mouse moves: asked here as it does, the menu's arrow goes now.
            let _ = window_message(hwnd, wm::WM_SETCURSOR, hwnd as usize, wm::HTCLIENT as isize);
        }
        return true;
    }
    window_message(hwnd, message, wparam, lparam)
}

/// `lparam` of a `WM_INPUT` that Windows did not send: it has no report with it.
#[cfg(windows)]
const NO_REPORT: isize = 0;

#[cfg(windows)]
fn window_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    reconcile_thread_cursor();
    if matches!(
        message,
        wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN | wm::WM_XBUTTONDOWN
    ) && !pad_only()
    {
        BUTTON_PRESSES.fetch_add(1, Ordering::Relaxed);
    }

    let target = hwnd as usize;
    let cleared_raw_target = if matches!(message, wm::WM_DESTROY | wm::WM_NCDESTROY) {
        clear_raw_input_hwnd(target)
    } else {
        false
    };
    // A control waits for its key in the settings menu: either click is one, and no click of the menu's then.
    let click = match message {
        wm::WM_LBUTTONDOWN => 0x01,
        wm::WM_RBUTTONDOWN => 0x02,
        _ => 0,
    };
    if click != 0 && REBIND_CAPTURING.load(Ordering::Relaxed) && mnk_enabled() {
        REBIND_MOUSE_VK.store(click, Ordering::Relaxed);
        return true;
    }
    // The settings menu's cards style takes the mouse while it is open (not
    // while the title still holds it clipped: the point means nothing then,
    // and the menu's release below comes first).
    if matches!(
        message,
        wm::WM_MOUSEMOVE | wm::WM_LBUTTONDOWN | wm::WM_MOUSEWHEEL
    ) && crate::settings::is_open()
        && !owns_capture(target)
        && let Some((fx, fy)) = client_fraction(hwnd, message, lparam)
    {
        let act = match message {
            // MK_LBUTTON: a slider is dragged.
            wm::WM_MOUSEMOVE if wparam & 1 != 0 => crate::settings::MouseAct::Drag,
            wm::WM_MOUSEMOVE => crate::settings::MouseAct::Move,
            wm::WM_LBUTTONDOWN => crate::settings::MouseAct::Click,
            _ => crate::settings::MouseAct::Wheel(wheel_notches(((wparam >> 16) as u16) as i16)),
        };
        if crate::settings::menu_mouse(act, fx, fy) {
            return true;
        }
    }
    if !mnk_enabled() {
        if owns_capture(target) {
            MAP_RELEASED.store(false, Ordering::Relaxed);
            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
            set_capture(hwnd, false);
        }
        // (The settings menu takes the mouse here too.)
        return answer_set_cursor(hwnd, message, lparam, crate::settings::is_open());
    }
    if matches!(
        message,
        wm::WM_LBUTTONDOWN | wm::WM_RBUTTONDOWN | wm::WM_MBUTTONDOWN | wm::WM_XBUTTONDOWN | wm::WM_MOUSEWHEEL
    ) {
        super::note_input(super::LastInput::KeyboardMouse, "mouse button or wheel");
    }
    if target != 0
        && !matches!(message, wm::WM_INPUT | wm::WM_DESTROY | wm::WM_NCDESTROY)
        && raw_input_hwnd() == 0
    {
        let _ = register_raw_mouse_if_unset(target);
    }

    // Fast path for high-rate captured `WM_INPUT` packets: skip `mapmouse::is_map_active()`
    // when the 8 ms poll recently confirmed the map is closed.
    let hint_fresh = {
        let last = LAST_MAP_POLL_US.load(Ordering::Acquire);
        last != 0 && super::now().saturating_sub(last) <= MAP_HINT_MAX_AGE_US
    };
    let on_map = if message == wm::WM_INPUT
        && owns_capture(target)
        && !MAP_RELEASED.load(Ordering::Relaxed)
        && hint_fresh
        && !MAP_OPEN_HINT.load(Ordering::Relaxed)
    {
        false
    } else {
        crate::mapmouse::is_map_active()
    };
    let menu_open = crate::settings::is_open();
    if menu_open {
        if owns_capture(target) {
            let_go_for_a_menu(hwnd);
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        } else if MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_F1_PENDING
            && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target)
        {
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        }
    }
    if on_map {
        let route = map_route(crate::mapmouse::wheel_only(), message);
        if route.let_go && owns_capture(target) {
            let_go_for_a_menu(hwnd);
            MAP_RELEASED.store(true, Ordering::Relaxed);
        }
        if route.to_map && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
            crate::mapmouse::on_message(hwnd, message, wparam, lparam);
            return false;
        }
    } else if (MAP_RELEASED.load(Ordering::Relaxed)
        || MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_OPEN)
        && matches!(message, wm::WM_MOUSEMOVE | wm::WM_INPUT)
        && !menu_open
        && owns_window_focus(capture_hwnd(), raw_input_hwnd(), target)
        && set_capture(hwnd, true)
    {
        MAP_RELEASED.store(false, Ordering::Relaxed);
        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
    }

    match message {
        wm::WM_SETCURSOR => {
            let mouse_used = ((menu_open || (on_map && !crate::mapmouse::wheel_only())) && hand_on_the_mouse())
                || MOUSE_LET_GO.load(Ordering::Relaxed);
            answer_set_cursor(hwnd, message, lparam, !owns_capture(target) && mouse_used)
        }
        wm::WM_SIZE | wm::WM_MOVE => {
            if owns_capture(target) {
                os_clip_center(hwnd);
            }
            false
        }
        wm::WM_SETFOCUS => {
            if target != 0 {
                let _ = register_raw_mouse_for(target);
            }
            if owns_capture(target) {
                os_clip_center(hwnd);
            }
            false
        }
        wm::WM_KILLFOCUS => {
            if owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_ACTIVATE => {
            if (wparam & 0xFFFF) == 0 {
                if owns_window_focus(capture_hwnd(), raw_input_hwnd(), target) {
                    MAP_RELEASED.store(false, Ordering::Relaxed);
                    MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                    crate::mapmouse::on_focus_lost();
                    set_capture(hwnd, false);
                }
            } else {
                if target != 0 {
                    let _ = register_raw_mouse_for(target);
                }
                if owns_capture(target) {
                    os_clip_center(hwnd);
                }
            }
            false
        }
        wm::WM_DESTROY | wm::WM_NCDESTROY => {
            let cap = capture_hwnd();
            let owns_focus = if cap != 0 {
                cap == target
            } else {
                cleared_raw_target || owns_window_focus(0, raw_input_hwnd(), target)
            };
            if target != 0 && owns_focus {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_LBUTTONDOWN => {
            if menu_open {
                return false;
            }
            if !owns_capture(target) {
                if super::maps_keys() && set_capture(hwnd, true) {
                    MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                    return true;
                }
                return false;
            }
            MOUSE_BUTTONS.fetch_or(MB_LEFT, Ordering::Relaxed);
            false
        }
        wm::WM_LBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_LEFT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_RBUTTONDOWN => {
            if owns_capture(target) {
                MOUSE_BUTTONS.fetch_or(MB_RIGHT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_RBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_RIGHT, Ordering::Relaxed);
            }
            false
        }
        wm::WM_MBUTTONDOWN => {
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                REBIND_MOUSE_VK.store(0x04, Ordering::Relaxed);
                return true;
            }
            if owns_capture(target) {
                MOUSE_BUTTONS.fetch_or(MB_MIDDLE, Ordering::Relaxed);
            }
            false
        }
        wm::WM_MBUTTONUP => {
            if !is_captured() || owns_capture(target) {
                MOUSE_BUTTONS.fetch_and(!MB_MIDDLE, Ordering::Relaxed);
            }
            false
        }
        wm::WM_XBUTTONDOWN => {
            let hi = (wparam >> 16) as u16;
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                if hi == 1 {
                    REBIND_MOUSE_VK.store(0x05, Ordering::Relaxed);
                    return true;
                } else if hi == 2 {
                    REBIND_MOUSE_VK.store(0x06, Ordering::Relaxed);
                    return true;
                }
            }
            if owns_capture(target) {
                if hi == 1 {
                    MOUSE_BUTTONS.fetch_or(MB_X1, Ordering::Relaxed);
                } else if hi == 2 {
                    MOUSE_BUTTONS.fetch_or(MB_X2, Ordering::Relaxed);
                }
            }
            false
        }
        wm::WM_XBUTTONUP => {
            let hi = (wparam >> 16) as u16;
            if !is_captured() || owns_capture(target) {
                if hi == 1 {
                    MOUSE_BUTTONS.fetch_and(!MB_X1, Ordering::Relaxed);
                } else if hi == 2 {
                    MOUSE_BUTTONS.fetch_and(!MB_X2, Ordering::Relaxed);
                }
            }
            false
        }
        wm::WM_MOUSEWHEEL => {
            if owns_capture(target) {
                let delta = ((wparam >> 16) as u16) as i16;
                let signed = if WHEEL_INVERT.load(Ordering::Relaxed) {
                    -i32::from(delta)
                } else {
                    i32::from(delta)
                };
                WHEEL_ACCUM.fetch_add(signed, Ordering::Relaxed);
                MOUSE_TRAVEL.fetch_add(WHEEL_TRAVEL, Ordering::Relaxed);
            }
            false
        }
        wm::WM_KEYDOWN => {
            // The settings menu's key (F1, or the player's) releases mouse capture cleanly (and re-captures
            // on close); F5 toggles force on-foot mode,
            // F6 toggles cursor capture, F8 cycles vehicle camera auto-center when hooked,
            // and '[' / ']' adjust look sensitivity live.
            let is_repeat = (lparam & (1 << 30)) != 0;
            if wparam == usize::from(menu_key()) {
                // (Held, it repeats: only its press counts.)
                if !is_repeat && owns_capture(target) && !menu_open {
                    set_capture(hwnd, false);
                    MENU_CAPTURE.store(MENU_CAP_F1_PENDING, Ordering::Relaxed);
                }
            } else if !is_repeat
                && !menu_open
                && !REBIND_CAPTURING.load(Ordering::Relaxed)
            {
                if wparam == 0x74 /* VK_F5 */ {
                    let next = !FORCE_ON_FOOT_MODE.fetch_xor(true, Ordering::SeqCst);
                    tracing::info!(active = next, "mouse: force on-foot mode toggled (F5)");
                    return true;
                } else if wparam == 0x75 /* VK_F6 */ {
                    if is_captured() {
                        if owns_capture(target) {
                            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                            set_capture(hwnd, false);
                            MOUSE_LET_GO.store(true, Ordering::Relaxed);
                            return true;
                        }
                    } else if set_capture(hwnd, true) {
                        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                        return true;
                    }
                } else if wparam == 0x77 /* VK_F8 */
                    && crate::vehicle::auto_center_hook_active()
                {
                    let next = crate::vehicle::cycle_auto_center();
                    let _ = set_vehicle_auto_center_mode(next);
                    return true;
                } else if owns_capture(target) {
                    if wparam == 0xDB /* '[' */ {
                        let next = adjust_sensitivity(1.0 / 1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity decreased");
                        return true;
                    } else if wparam == 0xDD /* ']' */ {
                        let next = adjust_sensitivity(1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity increased");
                        return true;
                    }
                }
            }
            false
        }
        wm::WM_INPUT => {
            if lparam != NO_REPORT && owns_capture(target) {
                crate::mousehook::steps::window_emptied();
                take_raw_motion(lparam);
            } else if lparam != NO_REPORT && held_by_a_menu() {
                moved_over_a_menu(lparam);
            }
            false
        }
        _ => false,
    }
}

struct LookFilter {
    vx: f32,
    vy: f32,
    last: Option<Instant>,
    last_motion: Option<Instant>,
}

static LOOK_FILTER: Mutex<LookFilter> = Mutex::new(LookFilter {
    vx: 0.0,
    vy: 0.0,
    last: None,
    last_motion: None,
});

/// Converts raw mouse counts into a responsive right-stick vector using Darner's
/// velocity-filtered radial deadzone-clear curve (`0.24 + 0.76 * len.min(1.0)`).
/// Clearing the game's ~0.24 right-stick deadzone radially preserves exact aim
/// direction while keeping slow and fast mouse sweeps responsive (Issues #11, #30).
fn smooth_mouse_stick(dx: f32, dy: f32, sens: f32, invert_y: bool) -> (f32, f32) {
    let now = Instant::now();
    let (vx, vy) = {
        let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
        let dt = f
            .last
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f32())
            .unwrap_or(0.004)
            .clamp(0.001, 0.05);
        if dx != 0.0 || dy != 0.0 {
            f.last_motion = Some(now);
        }
        if f.last_motion
            .is_none_or(|t| now.duration_since(t).as_millis() >= 40)
        {
            f.vx = 0.0;
            f.vy = 0.0;
            return (0.0, 0.0);
        }
        // Exponential smoothing (~20 ms tau, matching Darner's mnk.rs)
        let weight = 1.0 - (-dt / 0.020).exp();
        // Scale so `sensitivity = 1.0` maps ~800 counts/sec to full stick deflection
        // (responsive PC-like feel; scales linearly with `sensitivity` in controls.ini).
        let scale = sens * 0.00125 / dt;
        let y_sign = if invert_y { 1.0 } else { -1.0 };
        let target_x = dx * scale;
        let target_y = dy * y_sign * scale;
        f.vx += weight * (target_x - f.vx);
        f.vy += weight * (target_y - f.vy);
        (f.vx, f.vy)
    };

    let length = vx.hypot(vy);
    if length <= 0.001 {
        return (0.0, 0.0);
    }
    // Darner radial deadzone clear (0.24 floor, linear to 1.0) preserving exact angle.
    let gain = (0.24 + 0.76 * length.min(1.0)) / length;
    ((vx * gain).clamp(-1.0, 1.0), (vy * gain).clamp(-1.0, 1.0))
}

fn bound_vk_held(keys: &[KeyState], mb: u32, vk: u8) -> bool {
    match vk {
        0x01 => mb & MB_LEFT != 0,
        0x02 => mb & MB_RIGHT != 0,
        0x04 => mb & MB_MIDDLE != 0,
        0x05 => mb & MB_X1 != 0,
        0x06 => mb & MB_X2 != 0,
        _ => key_held(keys, vk),
    }
}

fn any_bound_vk_held(keys: &[KeyState], mb: u32, vks: &[u8]) -> bool {
    vks.iter().any(|&vk| bound_vk_held(keys, mb, vk))
}

/// Whether `vk` names a mouse button (Mouse1..Mouse5), not a keyboard key.
fn is_mouse_vk(vk: u8) -> bool {
    matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06)
}

/// `F5` temporarily overrides `keyboard_driving` back to on-foot bindings
/// (useful in scripted vehicle seats where the game expects normal prompts).
static FORCE_ON_FOOT_MODE: AtomicBool = AtomicBool::new(false);

fn normalize_unit_circle(x: f32, y: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len > 1.0 { (x / len, y / len) } else { (x, y) }
}

/// Whether the keys take their driving meaning: at the wheel, and no shop menu
/// open. In a mod shop the player still sits at the wheel, but the keys work a
/// menu there: Ctrl (Classic PC's B) has to go back, not lean.
fn driving_controls(
    wanted: bool,
    seat: crate::vehicle::Seat,
    shop_menu: impl FnOnce() -> bool,
) -> bool {
    wanted && seat == crate::vehicle::Seat::Driver && !shop_menu()
}

/// Whether Ctrl is B (Classic PC's Back). It then keeps its button in Cinematic
/// Camera, where the title asks to hold it (Enable Auto Drive), and does not
/// lean; bound to anything else it leans there as on the road.
fn ctrl_goes_back(cfg: &Bindings) -> bool {
    cfg.buttons.iter().any(|&(vk, bit)| matches!(vk, 0x11 | 0xA2 | 0xA3) && bit & B != 0)
}

fn eval_buttons(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    driving: bool,
    cinematic: bool,
    direct_active: bool,
) -> u32 {
    // Horn / radio / headlights keys act only at the wheel; their on-foot action stays on foot.
    let in_vehicle = driving;
    // At the wheel Shift / Ctrl lean, and the configurable handbrake key (default
    // Space) acts as Xbox A handbrake instead of its on-foot binding — yielding
    // back to its on-foot binding (Xbox X) in Cinematic Camera so holding Space
    // enables/disables Auto Drive as prompted on screen.
    let ctrl_leans = !(cinematic && ctrl_goes_back(cfg));
    let lean_key = |vk: u8| match vk {
        0x10 | 0xA0 | 0xA1 => true,
        0x11 | 0xA2 | 0xA3 => ctrl_leans,
        _ => false,
    };
    let handbrake_active = driving && !cinematic && cfg.handbrake_vk != 0;
    let mut buttons = cfg
        .buttons
        .iter()
        .filter(|&&(vk, _)| {
            !(driving && lean_key(vk))
                && !(handbrake_active && vk == cfg.handbrake_vk)
                // Horn / radio keys do that, not their on-foot action, at the wheel.
                && !(in_vehicle
                    && (cfg.horn_vks.contains(&vk)
                        || cfg.radio_vks.contains(&vk)
                        || cfg.headlights_vks.contains(&vk)))
                && bound_vk_held(keys, mb, vk)
        })
        .fold(0u32, |all, &(_, bit)| all | bit);
    if in_vehicle {
        if any_bound_vk_held(keys, mb, &cfg.horn_vks) {
            buttons |= LEFT_STICK;
        }
        // D-pad Left is radio on foot and the indicator / vehicle menu at the wheel.
        if any_bound_vk_held(keys, mb, &cfg.radio_vks) {
            buttons |= LEFT;
        }
        if any_bound_vk_held(keys, mb, &cfg.headlights_vks) {
            buttons |= X;
        }
    }
    if handbrake_active && bound_vk_held(keys, mb, cfg.handbrake_vk) {
        buttons |= A;
    }

    if cfg.focus_vks.iter().copied().any(|vk| bound_vk_held(keys, mb, vk)) {
        buttons |= LEFT_STICK | RIGHT_STICK;
    }

    let mouse_claimed = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || cfg.focus_vks.contains(&vk)
            || (handbrake_active && cfg.handbrake_vk == vk)
            || (direct_active && cfg.right_stick_mouse_vk == vk)
            || cfg.left_trigger_vk == vk
            || cfg.right_trigger_vk == vk
            || cfg.walk_vks.contains(&vk)
            || cfg.left_drag_vks.contains(&vk)
            || cfg.right_drag_vks.contains(&vk)
            || (in_vehicle
                && (cfg.horn_vks.contains(&vk)
                    || cfg.radio_vks.contains(&vk)
                    || cfg.headlights_vks.contains(&vk)))
    };
    if mb & MB_MIDDLE != 0 && !mouse_claimed(0x04) {
        buttons |= RIGHT_STICK;
    }
    if mb & MB_X1 != 0 && !mouse_claimed(0x05) {
        buttons |= LEFT_SHOULDER;
    }
    if mb & MB_X2 != 0 && !mouse_claimed(0x06) {
        buttons |= RIGHT_SHOULDER;
    }
    buttons
}

fn apply_driving_overrides(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    radial_wheel_active: bool,
    cinematic: bool,
    buttons: &mut u32,
    left_trigger: &mut f32,
    right_trigger: &mut f32,
    left_y: &mut f32,
) {
    let on = |vk: u8| -> f32 {
        if key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };
    let on_any = |vks: &[u8]| -> f32 {
        if any_bound_vk_held(keys, mb, vks) {
            1.0
        } else {
            0.0
        }
    };
    // Move up / down are gas / brake, Shift / Ctrl lean, and the handbrake key
    // sends A (in `eval_buttons`). In normal driving, LMB fires RB without RMB
    // strobing the LB wheel; in Cinematic Camera, RMB / LMB stay LT / RT so
    // `SPEED 1 / 2 / 3 [RMB] [LMB]` prompts work directly alongside W / S, and
    // so do the radial wheel's categories.
    if cinematic || radial_wheel_active {
        *left_trigger = (*left_trigger).max(on_any(&cfg.move_down));
        *right_trigger = (*right_trigger).max(on_any(&cfg.move_up));
    } else {
        *left_trigger = on(cfg.left_trigger_vk).max(on_any(&cfg.move_down));
        *right_trigger = on(cfg.right_trigger_vk).max(on_any(&cfg.move_up));
        if cfg.shoot_click(mb, true) {
            *buttons |= RIGHT_SHOULDER;
        }
    }
    *left_y = on(0x10) - if cinematic && ctrl_goes_back(cfg) { 0.0 } else { on(0x11) };
}

/// Attack and release for the keyboard gas at the wheel. Adapted from a GPL-3.0-or-later port (docs/credits.md).
#[derive(Default)]
struct GasRamp {
    level: f32,
    last: Option<Instant>,
}

static GAS: Mutex<GasRamp> = Mutex::new(GasRamp { level: 0.0, last: None });
/// Whether the right trigger of the last pad made here is the ramp's ([`gas_ramped`]).
static GAS_RAMPED: AtomicBool = AtomicBool::new(false);

impl GasRamp {
    fn reset(&mut self) {
        *self = Self::default();
    }

    /// The trigger to send for a keyboard gas `target` (0 or 1). With `rise_ms == 0` the target
    /// passes through unchanged, as before.
    fn step(&mut self, now: Instant, target: f32, rise_ms: u16, fall_ms: u16) -> f32 {
        if rise_ms == 0 {
            self.reset();
            return target;
        }
        let dt = self.last.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32().min(0.1));
        let target = target.clamp(0.0, 1.0);
        if target > self.level {
            self.level = (self.level + dt * 1000.0 / f32::from(rise_ms)).min(target);
        } else if fall_ms == 0 {
            self.level = target;
        } else {
            self.level = (self.level - dt * 1000.0 / f32::from(fall_ms)).max(target);
        }
        self.level
    }

    /// The gas of the keys held at the wheel: a mouse button bound to it is at once, and does not
    /// interrupt a held keyboard ramp.
    fn drive(&mut self, cfg: &Bindings, keys: &[KeyState], mb: u32, now: Instant, rise_ms: u16, fall_ms: u16) -> f32 {
        let keyboard = key_held(keys, cfg.right_trigger_vk)
            || cfg.move_up.iter().any(|&vk| !is_mouse_vk(vk) && key_held(keys, vk));
        let mouse = cfg.move_up.iter().any(|&vk| is_mouse_vk(vk) && bound_vk_held(keys, mb, vk));
        let pressure = self.step(now, f32::from(u8::from(keyboard)), rise_ms, fall_ms);
        if mouse { 1.0 } else { pressure }
    }
}

/// Whether the ramp drives the gas now: at the wheel in the world, never in cinematic cameras, the
/// radial wheel, the map or a menu.
fn routes_gas(driving: bool, cinematic: bool, radial_wheel: bool, map_or_menu: bool) -> bool {
    driving && !cinematic && !radial_wheel && !map_or_menu
}

/// Whether the right trigger of the last [`mnk_pad`] eases: a pad pressed further then keeps its own
/// pressure (`gameinput::with_ramped_gas`), and a tap is not held as a full press (`taps`).
pub(super) fn gas_ramped() -> bool {
    GAS_RAMPED.load(Ordering::Relaxed)
}

/// At the wheel with the phone up, Ctrl bound to B (Classic PC's Back) sends it
/// again and does not lean: it went nowhere in the phone. Gas, brake and the
/// handbrake keep their keys, as the car goes on. (Shift leans on: its button
/// at the wheel would be the horn's.)
fn phone_overrides(cfg: &Bindings, keys: &[KeyState], buttons: &mut u32, left_y: &mut f32) {
    if !ctrl_goes_back(cfg) {
        return;
    }
    for &(vk, bit) in cfg.buttons.iter().filter(|&&(vk, _)| matches!(vk, 0x11 | 0xA2 | 0xA3)) {
        if key_held(keys, vk) {
            *buttons |= bit;
        }
    }
    *left_y = if key_held(keys, 0x10) { 1.0 } else { 0.0 };
}

/// At the wheel with the weapon or radio wheel up, Shift and Ctrl press the buttons they are on foot and do not lean: its
/// captions name them by those keys. Everything else goes on as on the road.
fn wheel_overrides(cfg: &Bindings, keys: &[KeyState], buttons: &mut u32, left_y: &mut f32) {
    let of_the_wheels = |vk: &u8| {
        *vk == cfg.handbrake_vk || [&cfg.horn_vks, &cfg.radio_vks, &cfg.headlights_vks].iter().any(|vks| vks.contains(vk))
    };
    for &(vk, bit) in cfg.buttons.iter().filter(|(vk, _)| matches!(vk, 0x10 | 0x11 | 0xA0..=0xA3) && !of_the_wheels(vk)) {
        if key_held(keys, vk) {
            *buttons |= bit;
        }
    }
    *left_y = 0.0;
}

/// The game's stick dead zone, cleared radially for the puzzle drag (as the
/// mouse-look curve does) so a small drag already registers its direction.
const DRAG_DEAD_ZONE: f32 = 0.24;
/// Drags shorter than this (stick units) stay centered.
const DRAG_REST: f32 = 0.02;
const DEFAULT_DRAG_RANGE: f32 = 400.0;

/// `stick_drag_range` / `LEONIDA_STICK_DRAG_RANGE`: mouse counts from the center
/// to a full stick (400 by default: about half an inch at 800 DPI).
static DRAG_RANGE_BITS: AtomicU32 = AtomicU32::new(0);
/// `flight_mouse` / `LEONIDA_FLIGHT_MOUSE` (off by default): in the pilot's seat
/// (with flight keys bound) the mouse flies (pitch / roll on the left stick)
/// instead of turning the camera, like the classic PC "mouse control for flying".
static FLIGHT_MOUSE: AtomicBool = AtomicBool::new(false);

/// Where the puzzle drag has put each stick (raw, before the dead-zone clear).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct DragSticks {
    left: Option<(f32, f32)>,
    right: Option<(f32, f32)>,
}

static DRAG: Mutex<DragSticks> = Mutex::new(DragSticks { left: None, right: None });

/// The stick's place after `dx`, `dy` mouse counts: `range` counts make a
/// full stick, mouse up is stick up (unless `invert_y`), and it stays inside
/// the unit circle, so circling the mouse turns the stick round its rim.
fn drag_step(pos: (f32, f32), dx: f32, dy: f32, range: f32, invert_y: bool) -> (f32, f32) {
    let y_sign = if invert_y { 1.0 } else { -1.0 };
    normalize_unit_circle(pos.0 + dx / range, pos.1 + dy * y_sign / range)
}

/// The stick a drag place gives the game: centered while short, else its
/// direction kept and its length lifted past the dead zone.
fn drag_output(pos: (f32, f32)) -> (f32, f32) {
    let len = pos.0.hypot(pos.1);
    if len < DRAG_REST {
        return (0.0, 0.0);
    }
    let out = DRAG_DEAD_ZONE + (1.0 - DRAG_DEAD_ZONE) * len.min(1.0);
    (pos.0 / len * out, pos.1 / len * out)
}

/// Advances one stick's drag: held, it starts at the center and follows the
/// mouse; released, it is gone (the stick recenters).
fn advance_drag(slot: &mut Option<(f32, f32)>, held: bool, dx: f32, dy: f32, range: f32, invert_y: bool) -> Option<(f32, f32)> {
    if !held {
        *slot = None;
        return None;
    }
    let pos = drag_step(slot.unwrap_or((0.0, 0.0)), dx, dy, range, invert_y);
    *slot = Some(pos);
    Some(drag_output(pos))
}

fn drag_range() -> f32 {
    match DRAG_RANGE_BITS.load(Ordering::Relaxed) {
        0 => DEFAULT_DRAG_RANGE,
        bits => f32::from_bits(bits),
    }
}

/// `eval_buttons` in the pilot's seat: keys bound to flying do that only.
fn eval_flight_buttons(cfg: &Bindings, keys: &[KeyState], mb: u32, direct_active: bool) -> u32 {
    let mut free = Bindings {
        buttons: cfg.buttons.iter().copied().filter(|&(vk, _)| !cfg.flight.claims(vk)).collect(),
        focus_vks: cfg.focus_vks.iter().copied().filter(|&vk| !cfg.flight.claims(vk)).collect(),
        ..cfg.clone()
    };
    // A mouse button bound to flying does not also press its stand-in pad button.
    let mut mb_free = mb;
    for (vk, bit) in [(0x04, MB_MIDDLE), (0x05, MB_X1), (0x06, MB_X2)] {
        if cfg.flight.claims(vk) {
            mb_free &= !bit;
        }
    }
    free.walk_vks.clear();
    eval_buttons(&free, keys, mb_free, false, false, direct_active)
}

/// The pilot's-seat keys on the pad the game's aircraft read (RT / LT throttle
/// or climb / descend, X / B yaw, the left stick pitch and roll, RB fire, L3
/// the landing gear). Move keys that are not flight
/// keys still move the left stick; LMB / RMB stay RT / LT unless claimed by
/// a flight binding.
#[allow(clippy::too_many_arguments)]
fn apply_flight_overrides(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    buttons: &mut u32,
    left_trigger: &mut f32,
    right_trigger: &mut f32,
    left_x: &mut f32,
    left_y: &mut f32,
) {
    let f = &cfg.flight;
    let held = |vks: &[u8]| -> f32 { if any_bound_vk_held(keys, mb, vks) { 1.0 } else { 0.0 } };
    let free = |vks: &[u8]| -> f32 {
        if vks.iter().any(|&vk| !f.claims(vk) && bound_vk_held(keys, mb, vk)) { 1.0 } else { 0.0 }
    };
    *left_x = (held(&f.roll_right) - held(&f.roll_left) + free(&cfg.move_right) - free(&cfg.move_left)).clamp(-1.0, 1.0);
    *left_y = (held(&f.pitch_down) - held(&f.pitch_up) + free(&cfg.move_up) - free(&cfg.move_down)).clamp(-1.0, 1.0);
    *right_trigger = right_trigger.max(held(&f.throttle_up));
    *left_trigger = left_trigger.max(held(&f.throttle_down));
    // the game's aircraft scheme (as documented in upstream PRs #482 and #794):
    // yaw left / right are X / B, fire is RB, the landing gear is L3.
    if held(&f.yaw_left) > 0.0 {
        *buttons |= X;
    }
    if held(&f.yaw_right) > 0.0 {
        *buttons |= B;
    }
    if held(&f.fire) > 0.0 {
        *buttons |= RIGHT_SHOULDER;
    }
    if held(&f.gear) > 0.0 {
        *buttons |= LEFT_STICK;
    }
}

/// Of a key axis and a mouse axis, the one pushed further.
fn stronger(key: f32, mouse: f32) -> f32 {
    if mouse.abs() > key.abs() { mouse } else { key }
}

/// Evaluates a trigger (`LT` or `RT`) from its configured bind and its hard
/// mouse-button fallback (`MB_RIGHT` / `MB_LEFT`). Rebinding the trigger to a
/// mouse button frees the hard mouse button; in the pilot's seat, any key or
/// mouse button claimed by `flight` (e.g. `flight_fire = Mouse1`) is suppressed
/// here so it does not bleed into throttle/brake.
fn trigger_for_seat(
    keys: &[KeyState],
    mb: u32,
    vk: u8,
    hard_bit: u32,
    hard_vk: u8,
    flying: bool,
    flight: &FlightBinds,
) -> f32 {
    if !(flying && flight.claims(vk)) && bound_vk_held(keys, mb, vk) {
        1.0
    } else if !is_mouse_vk(vk) && !(flying && flight.claims(hard_vk)) && mb & hard_bit != 0 {
        1.0
    } else {
        0.0
    }
}

/// Both triggers as their keys and the two clicks hold them.
fn triggers_held(cfg: &Bindings, keys: &[KeyState], mb: u32, driving: bool, flying: bool) -> (f32, f32) {
    let by_itself = |bit: u32, vk: u8| if cfg.click_is_free(vk, driving) { bit } else { 0 };
    (
        trigger_for_seat(keys, mb, cfg.left_trigger_vk, by_itself(MB_RIGHT, 0x02), 0x02, flying, &cfg.flight),
        trigger_for_seat(keys, mb, cfg.right_trigger_vk, by_itself(MB_LEFT, 0x01), 0x01, flying, &cfg.flight),
    )
}

/// Keyboard arrow-style fallback for the right stick ([`Bindings::look`]: `I/J/K/L` by
/// their places), normalized to the unit circle. While flying, any of them claimed by a pilot-seat
/// flight bind (e.g. `flight_pitch_down = I`) is excluded so aircraft controls
/// do not spin the camera.
fn ijkl_right_stick(keys: &[KeyState], flying: bool, cfg: &Bindings) -> (f32, f32) {
    let axis = |vk: u8| -> f32 {
        if !(flying && cfg.flight.claims(vk)) && key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };
    let [up, left, down, right] = cfg.look.map(axis);
    normalize_unit_circle(right - left, up - down)
}

/// Builds a `PadState` from PC Mouse & Keyboard when `LEONIDA_CONTROLS=mnk` or mouse is captured.
pub(super) fn mnk_pad(keys: &[KeyState]) -> PadState {
    let cfg = load_config();

    let direct_active = crate::mousehook::active();
    let captured = CAPTURED.load(Ordering::Relaxed);
    let map_open = crate::mapmouse::is_map_active();
    MAP_OPEN_HINT.store(map_open, Ordering::Relaxed);
    let now_us = super::now();
    LAST_MAP_POLL_US.store(now_us, Ordering::Release);
    #[cfg(windows)]
    if captured {
        keep_raw_mouse(now_us);
    }
    let wheel_open = crate::mousehook::refresh_radial_wheel_cache();

    let mb = if captured {
        MOUSE_BUTTONS.load(Ordering::Relaxed)
    } else {
        0
    };
    let on_any = |vks: &[u8]| -> f32 {
        if any_bound_vk_held(keys, mb, vks) {
            1.0
        } else {
            0.0
        }
    };

    // Where the player sits, read only when a seat feature is on.
    let force_on_foot = FORCE_ON_FOOT_MODE.load(Ordering::Relaxed);
    let seat = if !force_on_foot && (crate::vehicle::keyboard_driving() || cfg.flight.any()) {
        crate::vehicle::seat()
    } else {
        crate::vehicle::Seat::None
    };
    let driving = driving_controls(
        crate::vehicle::keyboard_driving(),
        seat,
        crate::mousehook::is_shop_menu_active,
    );
    let flying = cfg.flight.any() && seat == crate::vehicle::Seat::AircraftPilot;
    let flight_mouse = flying && captured && !map_open && FLIGHT_MOUSE.load(Ordering::Relaxed);

    // Right-Stick mouse hold (default Alt) for carjacking / lockpicking / fishing
    // under `LEONIDA_MOUSE_CAMERA=direct`: temporarily pauses direct camera look and
    // steers the 360-degree analog right stick directly with the mouse.
    let rs_mouse_held = direct_active
        && captured
        && cfg.right_stick_mouse_vk != 0
        && bound_vk_held(keys, mb, cfg.right_stick_mouse_vk)
        && !key_held(keys, 0x0D) // don't collide with Alt+Enter
        && !key_held(keys, 0x09); // don't collide with Alt+Tab
    // Puzzle drag (`left_stick_drag` / `right_stick_drag`): while held the
    // mouse places that stick, and it stays where the mouse leaves it.
    let drag_ok = captured && !map_open;
    let left_drag_held = drag_ok && any_bound_vk_held(keys, mb, &cfg.left_drag_vks);
    let right_drag_held = drag_ok && any_bound_vk_held(keys, mb, &cfg.right_drag_vks);
    // The mouse is on a stick now, not the direct camera.
    let mouse_on_pad = rs_mouse_held || left_drag_held || right_drag_held || flight_mouse;
    let was_on_pad = RIGHT_STICK_MOUSE_ACTIVE.swap(mouse_on_pad, Ordering::Relaxed);
    if mouse_on_pad && !was_on_pad {
        crate::mousehook::clear_motion();
    }

    let cinematic = driving && crate::vehicle::is_cinematic_camera_active();
    // The title's captions name the wheel's keys while they count.
    let at = match () {
        () if !driving || wheel_open || map_open || crate::mousehook::is_phone_open() => Wheel::Elsewhere,
        () if cinematic => Wheel::Cinematic,
        () => Wheel::Road,
    };
    wheel_captions(&cfg, at).show();
    let mut buttons = if flying {
        eval_flight_buttons(&cfg, keys, mb, direct_active)
    } else {
        eval_buttons(&cfg, keys, mb, driving, cinematic, direct_active)
    };

    let wheel = WHEEL_ACCUM.swap(0, Ordering::Relaxed);
    if wheel > 0 {
        buttons |= LEFT;
    } else if wheel < 0 {
        buttons |= RIGHT;
    }

    // Triggers: a mouse-button bind (e.g. `rt = Mouse4`) is read from the
    // mouse buttons; the hard LMB/RMB claims only stand while that trigger
    // is not itself bound to a mouse button and, in the pilot's seat, while no
    // flight binding (e.g. `flight_fire = Mouse1`) claims that key or button.
    let (mut left_trigger, mut right_trigger) = triggers_held(&cfg, keys, mb, driving, flying);
    let mut left_y = on_any(&cfg.move_up) - on_any(&cfg.move_down);
    let mut left_x = on_any(&cfg.move_right) - on_any(&cfg.move_left);
    if driving {
        apply_driving_overrides(
            &cfg,
            keys,
            mb,
            wheel_open,
            cinematic,
            &mut buttons,
            &mut left_trigger,
            &mut right_trigger,
            &mut left_y,
        );
        if wheel_open {
            wheel_overrides(&cfg, keys, &mut buttons, &mut left_y);
        }
        if crate::mousehook::is_phone_open() {
            phone_overrides(&cfg, keys, &mut buttons, &mut left_y);
        }
    } else if flying {
        apply_flight_overrides(
            &cfg,
            keys,
            mb,
            &mut buttons,
            &mut left_trigger,
            &mut right_trigger,
            &mut left_x,
            &mut left_y,
        );
    }

    let gas_rise = GAS_RISE_MS.load(Ordering::Relaxed) as u16;
    let ramped = gas_rise != 0
        && routes_gas(driving, cinematic, wheel_open, map_open || crate::mousehook::is_title_menu_open());
    if ramped {
        let gas_fall = GAS_FALL_MS.load(Ordering::Relaxed) as u16;
        let mut gas = GAS.lock().unwrap_or_else(|e| e.into_inner());
        right_trigger = gas.drive(&cfg, keys, mb, Instant::now(), gas_rise, gas_fall);
    }
    if GAS_RAMPED.swap(ramped, Ordering::Relaxed) && !ramped {
        GAS.lock().unwrap_or_else(|e| e.into_inner()).reset();
    }

    // The world map's clicks (`crate::mapmouse`): short presses of A, B, X,
    // LB, RB and the triggers.
    let map = crate::mapmouse::pad();
    for (pressed, bit) in [
        (map.a, A),
        (map.b, B),
        (map.x, X),
        (map.left_shoulder, LEFT_SHOULDER),
        (map.right_shoulder, RIGHT_SHOULDER),
    ] {
        if pressed {
            buttons |= bit;
        }
    }
    if map.left_trigger {
        left_trigger = 1.0;
    }
    if map.right_trigger {
        right_trigger = 1.0;
    }

    // Weapon-aware extras (off unless asked): unarmed LMB melee, and the
    // aiming sensitivity. The weapon is read only when one of them is on.
    let weapon_extras = LMB_MELEE.load(Ordering::Relaxed) || ads_multiplier() != 1.0;
    let on_foot = weapon_extras && crate::vehicle::seat() == crate::vehicle::Seat::None;
    let unarmed = if weapon_extras && on_foot { crate::vehicle::is_unarmed() } else { None };
    let shoot = if cfg.shoot_click(mb, false) { MB_LEFT } else { 0 };
    apply_lmb_melee(on_foot, wheel_open, shoot, LMB_MELEE.load(Ordering::Relaxed), unarmed, &mut buttons);
    ARMED_AIMING.store(
        on_foot && !wheel_open && unarmed == Some(false) && left_trigger > 0.5,
        Ordering::Relaxed,
    );

    let dx = RAW_DX.swap(0, Ordering::Relaxed) as f32;
    let dy = RAW_DY.swap(0, Ordering::Relaxed) as f32;
    let sens = camera_look_sensitivity();
    let invert_y = INVERT_Y.load(Ordering::Relaxed);
    let (left_drag, right_drag) = {
        let mut d = DRAG.lock().unwrap_or_else(|e| e.into_inner());
        let range = drag_range();
        (
            advance_drag(&mut d.left, left_drag_held, dx, dy, range, invert_y),
            advance_drag(&mut d.right, right_drag_held, dx, dy, range, invert_y),
        )
    };
    // With the direct camera (LEONIDA_MOUSE_CAMERA=direct) live, the mouse turns the camera
    // itself (`mousehook`), not the stick; in menus, the map, the weapon wheel, and while
    // holding `right_stick_mouse` (Alt) for minigames it stays here.
    let (mut rx, mut ry) = if let Some(r) = right_drag {
        r
    } else if left_drag.is_some() {
        (0.0, 0.0)
    } else if flight_mouse {
        let (mx, my) = smooth_mouse_stick(dx, dy, sens, invert_y);
        left_x = stronger(left_x, mx);
        left_y = stronger(left_y, my);
        (0.0, 0.0)
    } else if !rs_mouse_held && crate::mousehook::camera_live() {
        (0.0, 0.0)
    } else if crate::mapmouse::wheel_only() && MAP_OPEN_HINT.load(Ordering::Relaxed) {
        // On the map with `LEONIDA_MAP_MOUSE=wheel` the mouse moves nothing.
        (0.0, 0.0)
    } else {
        smooth_mouse_stick(dx, dy, sens, invert_y)
    };

    // Keyboard arrow-style fallback for right stick (I/J/K/L) normalized to unit circle
    // so diagonal minigame sweeps stay circular instead of sqrt(2) corners.
    if rx == 0.0 && ry == 0.0 {
        (rx, ry) = ijkl_right_stick(keys, flying, &cfg);
    }

    if !driving && !flying && cfg.walk_vks.iter().any(|&vk| bound_vk_held(keys, mb, vk)) {
        let scale = match WALK_SCALE_BITS.load(Ordering::Relaxed) {
            0 => DEFAULT_WALK_SCALE,
            bits => f32::from_bits(bits),
        };
        (left_x, left_y) = walk_stick(left_x, left_y, scale);
    }
    if let Some(l) = left_drag {
        (left_x, left_y) = l;
    }

    PadState {
        buttons,
        left_trigger,
        right_trigger,
        left_x,
        left_y,
        right_x: rx,
        right_y: ry,
    }
}

#[cfg(test)]
mod at_the_wheel;
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Also held by the tests elsewhere that set the settings menu open.
    pub(crate) static MOUSE_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// A hand moves the mouse this far before the next poll.
    pub(crate) fn push(dx: i32, dy: i32) {
        RAW_DX.store(dx, Ordering::Relaxed);
        RAW_DY.store(dy, Ordering::Relaxed);
    }

    /// The hand left the mouse a while ago: nothing of how fast it went is left.
    pub(crate) fn rest() {
        push(0, 0);
        let mut filter = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
        *filter = LookFilter { vx: 0.0, vy: 0.0, last: None, last_motion: None };
    }

    #[test]
    fn a_wheel_turn_is_whole_notches_and_never_lost() {
        assert_eq!(wheel_notches(0), 0);
        assert_eq!(wheel_notches(120), 1);
        assert_eq!(wheel_notches(-240), -2);
        assert_eq!(wheel_notches(30), 1, "a fine wheel's step");
        assert_eq!(wheel_notches(-1), -1);
        assert_eq!(wheel_notches(250), 2);
    }

    #[test]
    #[cfg(windows)]
    fn cursor_hides_only_over_foreground_client_area_and_is_never_left_to_the_title() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let client = wm::HTCLIENT as isize;
        // (The hit test is the low word; the high word is the mouse message.)
        let client_move = client | ((wm::WM_MOUSEMOVE as isize) << 16);
        let set =
            |lparam, foreground, shown| client_cursor(wm::WM_SETCURSOR, lparam, foreground, shown);
        assert_eq!(set(client, true, false), Some(ClientCursor::Hidden));
        assert_eq!(set(client_move, true, false), Some(ClientCursor::Hidden));
        assert_eq!(set(client, true, true), Some(ClientCursor::Arrow));
        assert_eq!(set(client, false, false), Some(ClientCursor::Arrow));
        assert_eq!(set(wm::HTCAPTION as isize, true, false), None);
        assert_eq!(set(wm::HTLEFT as isize, true, false), None);
        assert_eq!(client_cursor(wm::WM_MOUSEMOVE, client, true, false), None);
    }

    fn ks(vk: u8) -> KeyState {
        KeyState {
            virtual_key: vk,
            ..Default::default()
        }
    }

    #[test]
    fn ini_parses_with_utf8_bom_comments_and_sections() {
        let raw = "\u{FEFF}sensitivity = 2.5 ; fast\r\n[Controls]\r\njump = E # remap jump\r\nsprint = LSHIFT\r\n";
        let map = parse_ini_text(raw);
        assert_eq!(map.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(map.get("jump").map(String::as_str), Some("E"));
        assert_eq!(map.get("sprint").map(String::as_str), Some("LSHIFT"));
    }

    /// A controls.ini in UTF-16 (PowerShell 5's `>` and `Out-File`, Notepad's
    /// "Unicode") or in a code page (an accented comment saved as ANSI) is
    /// read, not skipped as if there were none.
    #[test]
    fn a_controls_ini_that_is_not_utf8_is_read() {
        let dir = std::env::temp_dir().join(format!("leonida-controls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let text = "jump = E\r\nsensitivity = 2\r\n";
        let mut le = vec![0xFF, 0xFE];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let ansi = b"; touche \xE9\r\njump = E\r\nsensitivity = 2\r\n".to_vec();
        for (name, bytes) in [("le.ini", le), ("be.ini", be), ("ansi.ini", ansi)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("the file written");
            let map = parse_ini_text(&read_controls(&path).unwrap_or_default());
            let value = |key: &str| map.get(key).cloned();
            assert_eq!(value("jump").as_deref(), Some("E"), "{name}");
            assert_eq!(value("sensitivity").as_deref(), Some("2"), "{name}");
        }
        assert_eq!(read_controls(&dir.join("missing.ini")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What `leonida_core::pad::letters_in_layout` gives on other keyboards.
    pub(super) const AZERTY_LETTERS: Letters = *b"QBCDEFGHIJKLMNOPARSTUVZXYW";
    const QWERTZ_LETTERS: Letters = *b"ABCDEFGHIJKLMNOPQRSTUVWXZY";
    const DVORAK_LETTERS: Letters = *b"AXJE\xBEUIDCHTNMBRL\xDEPOYGK\xBCQF\xBA";
    const KEYBOARDS: [(&str, Letters); 4] =
        [("US", US_LETTERS), ("AZERTY", AZERTY_LETTERS), ("QWERTZ", QWERTZ_LETTERS), ("Dvorak", DVORAK_LETTERS)];

    /// A Classic PC file as F1 writes it: every line of the layout, by the names of a US keyboard.
    const CLASSIC_FILE: &str = "# Mouse & Keyboard controls for leonida (editable live via F1 -> Keys)\n\
        move_up = W\nmove_down = S\nmove_left = A\nmove_right = D\nwalk = G\nsprint = SPACE\njump = B\ncrouch = SHIFT\n\
        reload = CTRL\nenter_vehicle = F, E\ninteract = none\nweapon_wheel = TAB\ncover = Q, MOUSE3\nlook_behind = C\n\
        focus = CAPSLOCK\nconfirm = ENTER\ncancel = BACKSPACE\nview = V, M\nmenu = ESC\npause = P\nmap = none\n\
        dpad_up = UP, T\ndpad_down = DOWN\ndpad_left = LEFT\ndpad_right = RIGHT\naim_key = Z\nshoot_key = X\n\
        handbrake = SPACE\nright_stick_mouse = ALT\nhorn = G\nradio_wheel = Q\nheadlights = H\n\
        left_stick_drag = MOUSE4\nright_stick_drag = R, MOUSE5\nflight_throttle_up = MOUSE1, NUMADD\n\
        flight_throttle_down = MOUSE2, NUMSUBTRACT\nflight_yaw_left = Q, NUM7\nflight_yaw_right = E, NUM9\n\
        flight_pitch_down = W, NUM8\nflight_pitch_up = S, NUM5\nflight_roll_left = A, NUM4\nflight_roll_right = D, NUM6\n\
        flight_fire = SPACE, NUM0\nflight_gear = G\nprofile = classic\nkeyboard_driving = 1\nvehicle_auto_center = 1\n";

    /// The store as the start makes it of a file with this text, for a keyboard with these letters.
    pub(super) fn store_of(text: &str, letters: Letters) -> LiveStore {
        let (mut raw_text, mut entries) = (text.to_owned(), parse_ini_text(text));
        let profile = load_profile(&mut raw_text, &mut entries);
        let mut s = LiveStore {
            path: PathBuf::new(),
            disk: Some(text.to_owned()),
            bindings: Arc::new(build_bindings(&entries)),
            raw_text,
            entries,
            letters,
            defaults: US_LETTERS,
            sens: 1.0,
            invert_y: false,
            wheel_invert: false,
            vehicle_auto_center: AutoCenterMode::default(),
            keyboard_driving: true,
            enabled: true,
            profile,
        };
        s.rebuild();
        s
    }

    fn control(key: &str) -> &'static ControlMeta {
        CONTROLS.iter().find(|m| m.key == key).expect("a control")
    }

    /// Up, left, down, right.
    pub(super) fn ways(s: &LiveStore) -> String {
        let b = &s.bindings;
        let one = |keys: &Vec<u8>| keys.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>().join("+");
        [&b.move_up, &b.move_left, &b.move_down, &b.move_right].map(one).join(" ")
    }

    /// The keys of each control of a layout, `none` without one.
    fn all_keys(s: &LiveStore) -> Vec<(&'static str, String)> {
        let keys = |key: &str| clean_binding(&keys_text(s, key).replace("(unbound)", "none")).expect("keys by their names");
        CONTROLS.iter().filter(|m| !is_function_key(m.key)).map(|m| (m.key, keys(m.key))).collect()
    }

    /// The keys that press a button of the pad on foot.
    fn pressing(s: &LiveStore, bit: u32) -> Vec<u8> {
        s.bindings.buttons.iter().filter(|(_, b)| *b == bit).map(|(vk, _)| *vk).collect()
    }

    #[test]
    fn the_classic_layout_is_under_the_same_fingers_on_every_keyboard() {
        let us = store_of(CLASSIC_FILE, US_LETTERS);
        assert_eq!((us.profile, ways(&us).as_str()), (Profile::Classic, "W A S D"));
        let french = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        assert_eq!((french.profile, ways(&french).as_str()), (Profile::Classic, "Z Q S D"));
        let b = &french.bindings;
        assert_eq!((b.left_trigger_vk, b.right_trigger_vk), (b'W', b'X'));
        assert_eq!(pressing(&french, RIGHT_SHOULDER), [b'A', 0x04]);
        assert_eq!(pressing(&french, VIEW), [b'V', b'M'], "M is the map's by its name");
        assert_eq!((b.flight.pitch_down[0], b.flight.yaw_left[0], b.radio_vks[0]), (b'Z', b'A', b'A'));
        // What F1 shows, and the file, which has the names of a US keyboard on every one.
        for (key, text) in [("move_up", "Z"), ("cover", "A, Mouse3"), ("aim_key", "W"), ("flight_roll_left", "Q, Num4"), ("jump", "B")] {
            assert_eq!(keys_text(&french, key), text, "{key}");
        }
        assert_eq!(french.raw_text, CLASSIC_FILE);
        assert_eq!(ways(&store_of(CLASSIC_FILE, DVORAK_LETTERS)), "Comma A O E");
    }

    #[test]
    fn the_layout_without_lines_is_too() {
        for text in ["", "profile = modern\n"] {
            let s = store_of(text, AZERTY_LETTERS);
            assert_eq!(ways(&s), "Z Q S D", "{text}");
            assert_eq!((s.bindings.left_trigger_vk, keys_text(&s, "aim_key").as_str()), (b'W', "W"), "{text}");
            assert_eq!((pressing(&s, RIGHT_SHOULDER)[0], s.bindings.flight.yaw_left[0]), (b'A', b'A'), "{text}");
        }
        let s = store_of("profile = modern\n", QWERTZ_LETTERS);
        assert_eq!((s.profile, s.bindings.left_trigger_vk, keys_text(&s, "move_left").as_str()), (Profile::Modern, b'Y', "A"));
        assert_eq!(s.bindings.chat_vks, [b'Z'], "the chat has the place of Y");
        assert_eq!(keys_text(&s, "online_chat"), "Z");
        // I, J, K, L turn the camera, by their places too.
        let s = store_of("profile = modern\n", DVORAK_LETTERS);
        let turned = |vk: u8| ijkl_right_stick(&[ks(vk)], false, &s.bindings);
        assert_eq!([b'C', b'H', b'T', b'N'].map(turned), [(0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)]);
        assert_eq!([b'I', b'J', b'K', b'L'].map(turned), [(0.0, 0.0); 4]);
    }

    #[test]
    fn a_players_own_lines_are_the_keys_they_name() {
        let text = "move_up = W\nmove_left = A\nmove_down = S\nmove_right = D\ncover = Q\naim_key = Z\nprofile = custom\n";
        for (name, letters) in KEYBOARDS {
            let s = store_of(text, letters);
            assert_eq!((s.profile, ways(&s).as_str()), (Profile::Custom, "W A S D"), "{name}");
            assert_eq!((s.bindings.left_trigger_vk, pressing(&s, RIGHT_SHOULDER)[0]), (b'Z', b'Q'), "{name}");
            assert_eq!(keys_text(&s, "move_up"), "W", "{name}");
        }
    }

    #[test]
    fn a_control_without_a_line_is_at_its_place_unless_another_line_has_the_key() {
        // Written by hand for a French keyboard, only the two ways that are elsewhere.
        let s = store_of("move_up = Z\nmove_left = Q\n", AZERTY_LETTERS);
        assert_eq!(ways(&s), "Z Q S D");
        assert_eq!((keys_text(&s, "cover").as_str(), keys_text(&s, "aim_key").as_str()), ("A", "W"));
        assert_eq!((pressing(&s, RIGHT_SHOULDER)[0], s.bindings.left_trigger_vk), (b'A', b'W'));
        // Z is another control's: forward keeps its letter, and what would have had that one keeps its own.
        let s = store_of("interact = Z\n", AZERTY_LETTERS);
        assert_eq!((ways(&s).as_str(), s.bindings.left_trigger_vk), ("W Q S D", b'Z'));
        assert_eq!((keys_text(&s, "move_up").as_str(), keys_text(&s, "cover").as_str()), ("W", "A"));
        // A key that does something in a seat only is in nobody's way on foot.
        let s = store_of("horn = Z\nflight_gear = Q\n", AZERTY_LETTERS);
        assert_eq!(ways(&s), "Z Q S D");
    }

    #[test]
    fn another_key_for_one_control_leaves_the_others_under_the_fingers() {
        for (name, letters) in KEYBOARDS {
            for text in [CLASSIC_FILE, "profile = modern\n"] {
                let mut s = store_of(text, letters);
                let before = all_keys(&s);
                // (A key that another control has too, as a player may: forward's.)
                let forward = keys_text(&s, "move_up");
                give_keys(&mut s, control("interact"), &forward);
                s.rebuild();
                // As it is played on, and as the file is read at the next start.
                for s in [&s, &store_of(&s.raw_text, letters)] {
                    assert_eq!(s.profile, Profile::Custom, "{name}");
                    for (had, has) in before.iter().zip(all_keys(s)) {
                        let had = if had.0 == "interact" { (had.0, forward.clone()) } else { had.clone() };
                        assert_eq!(had, has, "{name} {text}");
                    }
                }
            }
        }
        // The file says what the player has under their fingers, in the letters of their keyboard.
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        give_keys(&mut s, control("jump"), "J");
        for line in ["move_up = Z", "move_left = Q", "cover = A, MOUSE3", "aim_key = W", "jump = J", "profile = custom"] {
            assert!(s.raw_text.lines().any(|l| l == line), "{line}: {}", s.raw_text);
        }
    }

    /// A file of the player's own with a few lines: what it does not name is under their fingers, and stays there when a
    /// control takes a letter of theirs.
    #[test]
    fn another_key_in_a_file_of_few_lines_moves_no_other_control() {
        for (name, letters) in KEYBOARDS {
            for key in ["A", "Q", "W", "Z", "Y", "M"] {
                let mut s = store_of("profile = custom\njump = J\n", letters);
                let before = all_keys(&s);
                give_keys(&mut s, control("reload"), key);
                s.rebuild();
                for s in [&s, &store_of(&s.raw_text, letters)] {
                    // (The keys of a session give way to a control that has them, as on a US keyboard.)
                    for (had, has) in before.iter().zip(all_keys(s)).filter(|(had, _)| !had.0.starts_with("online")) {
                        let had = if had.0 == "reload" { (had.0, key.to_owned()) } else { had.clone() };
                        assert_eq!(had, has, "{name}, reload = {key}");
                    }
                }
            }
        }
        let mut s = store_of("profile = custom\njump = J\n", US_LETTERS);
        give_keys(&mut s, control("reload"), "W");
        assert_eq!(s.raw_text, "profile = custom\njump = J\nreload = W\n");
    }

    /// The example file has the keys of a session as lines too.
    #[test]
    fn the_keys_of_a_session_named_in_the_file_stay_too() {
        let text = CLASSIC_FILE.replace("profile = classic", "online_chat = Y\nonline_accept = U\nprofile = classic");
        for (name, letters) in KEYBOARDS {
            let mut s = store_of(&text, letters);
            let before = all_keys(&s);
            assert_eq!(s.profile, Profile::Classic, "{name}");
            give_keys(&mut s, control("interact"), "K");
            s.rebuild();
            for s in [&s, &store_of(&s.raw_text, letters)] {
                for (had, has) in before.iter().zip(all_keys(s)) {
                    let had = if had.0 == "interact" { (had.0, "K".to_owned()) } else { had.clone() };
                    assert_eq!(had, has, "{name}");
                }
            }
        }
    }

    /// A file that is the Modern layout, its lines written out or some of them.
    #[test]
    fn the_modern_layout_with_lines_is_under_the_same_fingers_too() {
        let rows = CONTROLS.iter().filter(|m| !is_function_key(m.key) && !m.key.starts_with("online")).map(|m| (m.key, m.default_text));
        let whole: String = rows.chain(ROWLESS).map(|(key, keys)| format!("{key} = {keys}\n")).collect();
        assert!(whole.contains("move_up = W\n") && whole.contains("map = M\n"));
        for text in ["move_up = W\n".to_owned(), "profile = modern\nmove_up = W\naim_key = Z\n".to_owned(), whole + "profile = modern\n"] {
            let mut s = store_of(&text, AZERTY_LETTERS);
            assert_eq!((s.profile, ways(&s).as_str()), (Profile::Modern, "Z Q S D"), "{text}");
            assert_eq!((keys_text(&s, "move_up").as_str(), s.bindings.left_trigger_vk), ("Z", b'W'), "{text}");
            let before = all_keys(&s);
            give_keys(&mut s, control("jump"), "J");
            s.rebuild();
            for (had, has) in before.iter().zip(all_keys(&s)).filter(|(had, _)| had.0 != "jump") {
                assert_eq!(*had, has, "{text}");
            }
        }
    }

    /// One line of the aircraft's in a file and it is the whole of them: what flies is as it was, by the keys that are played and not only by those F1 shows.
    #[test]
    fn what_flies_stays_when_another_key_changes() {
        for (name, letters) in KEYBOARDS {
            for text in [CLASSIC_FILE, "profile = modern\n", "profile = custom\njump = J\n"] {
                let mut s = store_of(text, letters);
                let before = s.bindings.flight.clone();
                assert!(!before.throttle_up.is_empty() && !before.gear.is_empty(), "{name}");
                give_keys(&mut s, control("reload"), "K");
                s.rebuild();
                assert!(s.bindings.flight == before, "{name}: {}", s.raw_text);
                assert!(store_of(&s.raw_text, letters).bindings.flight == before, "{name}, at the next start: {}", s.raw_text);
            }
        }
    }

    /// One aircraft key changed, in F1 or by a settings file, leaves the nine others: a file that has one of them has them all.
    #[test]
    fn one_aircraft_key_changed_leaves_the_others() {
        for (name, letters) in KEYBOARDS {
            for text in [CLASSIC_FILE, "", "profile = modern\n", "profile = custom\njump = J\n", "profile = modern\nflight_mouse = 1\n"] {
                for (key, vks) in [("J", vec![b'J']), ("none", vec![])] {
                    let want = FlightBinds { gear: vks, ..store_of(text, letters).bindings.flight.clone() };
                    let mut changed = store_of(text, letters);
                    give_keys(&mut changed, control("flight_gear"), key);
                    let mut taken = store_of(text, letters);
                    import_into(&mut taken, &ControlsImport { binds: vec![("flight_gear", key.to_owned())], ..Default::default() });
                    for (how, mut s) in [("in F1", changed), ("by a settings file", taken)] {
                        s.rebuild();
                        assert_eq!(s.bindings.flight, want, "{how}, {name}, gear = {key}:\n{}", s.raw_text);
                        assert_eq!(store_of(&s.raw_text, letters).bindings.flight, want, "{how}, {name}, at the next start:\n{}", s.raw_text);
                    }
                }
            }
        }
    }

    /// A file with some of the aircraft's lines only, as F1 left them before: it says that the others have no key, and each can be put back.
    #[test]
    fn an_aircraft_key_that_is_not_played_is_shown_as_none() {
        for (name, letters) in KEYBOARDS {
            let mut s = store_of("flight_throttle_up = B\nflight_fire = ?\nprofile = custom\n", letters);
            for key in ["flight_gear", "flight_fire", "flight_yaw_left"] {
                assert_eq!(keys_text(&s, key), "(unbound)", "{name}, {key}");
                give_usual_keys(&mut s, control(key));
                s.rebuild();
            }
            assert_eq!(["flight_throttle_up", "flight_gear", "flight_fire", "flight_roll_left"].map(|key| keys_text(&s, key)), ["B", placed("G", &letters).as_str(), "Space, Num0", "(unbound)"], "{name}");
            assert_eq!((&s.bindings.flight.gear[..], &s.bindings.flight.fire[..]), (&[letters[usize::from(b'G' - b'A')]][..], &[0x20, 0x60][..]), "{name}");
            assert_eq!(s.bindings.flight.yaw_left, store_of("", letters).bindings.flight.yaw_left, "{name}");
        }
    }

    /// The lines of a layout by their other names: those go when the keys are said, or they would count before the new ones.
    #[test]
    fn lines_by_their_other_names_are_said_too() {
        let names = [("move_up", "moveup"), ("move_left", "moveleft"), ("cover", "rb"), ("aim_key", "lt")];
        let text = names.iter().fold(CLASSIC_FILE.to_owned(), |text, (key, other)| text.replace(&format!("\n{key} ="), &format!("\n{other} =")));
        for (name, letters) in KEYBOARDS {
            let mut s = store_of(&text, letters);
            assert_eq!(s.profile, Profile::Classic, "{name}");
            let (before, played) = (all_keys(&s), ways(&s));
            give_keys(&mut s, control("jump"), "J");
            s.rebuild();
            for s in [&s, &store_of(&s.raw_text, letters)] {
                assert_eq!(ways(s), played, "{name}");
                for (had, has) in before.iter().zip(all_keys(s)).filter(|(had, _)| had.0 != "jump") {
                    assert_eq!(*had, has, "{name}");
                }
            }
        }
    }

    /// A line of which no key is known is as good as none: its control is at its place, and stays there.
    #[test]
    fn a_line_without_a_known_key_moves_nothing() {
        for (name, letters) in KEYBOARDS {
            for key in ["A", "Q", "W", "Z"] {
                let mut s = store_of("move_up = nothing\ncover = ?\nprofile = custom\n", letters);
                let before = all_keys(&s);
                give_keys(&mut s, control("reload"), key);
                s.rebuild();
                for s in [&s, &store_of(&s.raw_text, letters)] {
                    for (had, has) in before.iter().zip(all_keys(s)).filter(|(had, _)| had.0 != "reload" && !had.0.starts_with("online")) {
                        assert_eq!(*had, has, "{name}, reload = {key}");
                    }
                }
            }
        }
    }

    /// The same files on four keyboards, and the keys they have: the native engine's menu reads this table in its tests too, so both give these files the same
    /// ones. (Not every file: with some of the aircraft's lines, those of a session, or `profile = classic` over a few lines, the two still differ.)
    /// One key given to a control moves none of the others, now or at the next start.
    #[test]
    fn a_file_has_the_same_keys_in_both_engines() {
        let mut rows = include_str!("mouse/same_keys.tsv").lines().map(|row| row.split('\t').collect::<Vec<_>>());
        let controls = rows.next().expect("the controls").split_off(2);
        let keys = |s: &LiveStore| -> Vec<String> {
            let of = |control: &&str| match *control {
                "camera" => s.bindings.look.to_vec(),
                control => keys_text(s, control).split(',').filter_map(|name| parse_vk(name.trim())).collect(),
            };
            let names = |vks: Vec<u8>| if vks.is_empty() { "none".to_owned() } else { vks.into_iter().map(vk_name).collect::<Vec<_>>().join("+") };
            controls.iter().map(of).map(names).collect()
        };
        // What F1 says is what is played. (Of a line that shoots or aims, this engine plays the first key.)
        let played = |s: &LiveStore, text: &str| {
            for control in controls.iter().filter(|control| **control != "camera") {
                let said: Vec<u8> = keys_text(s, control).split(',').filter_map(|name| parse_vk(name.trim())).collect();
                let first = said.first().copied().unwrap_or(0);
                let b = &s.bindings;
                let right = match *control {
                    "move_up" => b.move_up == said,
                    "move_left" => b.move_left == said,
                    "move_down" => b.move_down == said,
                    "move_right" => b.move_right == said,
                    "aim_key" => b.left_trigger_vk == first,
                    "shoot_key" => b.right_trigger_vk == first,
                    _ => {
                        let buttons = [("cover", RIGHT_SHOULDER), ("jump", X), ("reload", B), ("view", VIEW), ("look_behind", RIGHT_STICK), ("enter_vehicle", Y), ("interact", RIGHT)];
                        let bit = buttons.iter().find(|(of, _)| of == control).expect("its button").1;
                        said.iter().all(|vk| pressing(s, bit).contains(vk))
                    }
                };
                assert!(right, "{control} is not played as F1 says it, {said:?}:\n{text}");
            }
        };
        let mut seen = 0;
        for row in rows {
            let (text, name) = (row[0].replace('|', "\n"), row[1]);
            let letters = KEYBOARDS.iter().find(|(of, _)| *of == name).expect("a keyboard").1;
            assert_eq!(keys(&store_of(&text, letters)), row[2..], "{name}:\n{text}");
            played(&store_of(&text, letters), &text);
            for key in ["A", "Q", "W", "Z", "Y"] {
                let mut s = store_of(&text, letters);
                give_keys(&mut s, control("reload"), key);
                s.rebuild();
                for s in [&s, &store_of(&s.raw_text, letters)] {
                    played(s, &s.raw_text);
                    // (The camera's keys have no line, and give way to one that has theirs.)
                    for ((control, had), has) in controls.iter().zip(&row[2..]).zip(keys(s)).filter(|((control, _), _)| **control != "camera") {
                        assert_eq!(if *control == "reload" { key } else { had }, has, "{control}, reload = {key}, {name}:\n{text}");
                    }
                }
            }
            seen += 1;
        }
        assert_eq!(seen, 160, "the rows of the table");
    }

    /// The pad of the pilot's seat with these keys down, by their names: `Mouse1+S`. As [`mnk_pad`] makes it.
    fn piloted(b: &Bindings, names: &str) -> String {
        let vks: Vec<u8> = names.split('+').map(|name| parse_vk(name).expect("a key")).collect();
        let mb = [(0x01, MB_LEFT), (0x02, MB_RIGHT)].into_iter().filter(|(vk, _)| vks.contains(vk)).fold(0, |all, (_, bit)| all | bit);
        let keys: Vec<KeyState> = vks.into_iter().filter(|&vk| !is_mouse_vk(vk)).map(ks).collect();
        let flying = b.flight.any();
        let mut buttons = if flying { eval_flight_buttons(b, &keys, mb, true) } else { eval_buttons(b, &keys, mb, false, false, true) };
        let (mut lt, mut rt) = triggers_held(b, &keys, mb, false, flying);
        let on = |vks: &[u8]| f32::from(u8::from(any_bound_vk_held(&keys, mb, vks)));
        let (mut lx, mut ly) = (on(&b.move_right) - on(&b.move_left), on(&b.move_up) - on(&b.move_down));
        if flying {
            apply_flight_overrides(b, &keys, mb, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
        }
        let (rx, ry) = ijkl_right_stick(&keys, flying, b);
        let bits = [(A, "A"), (B, "B"), (X, "X"), (Y, "Y"), (LEFT_SHOULDER, "LB"), (RIGHT_SHOULDER, "RB"), (LEFT_STICK, "L3"), (RIGHT_STICK, "R3"), (UP, "up"), (DOWN, "down"), (LEFT, "left"), (RIGHT, "right"), (MENU, "menu"), (VIEW, "view")];
        let pressed = bits.into_iter().filter(|(bit, _)| buttons & bit != 0).map(|(_, name)| name);
        let ways = [(rt, "RT"), (lt, "LT"), (ly, "L^"), (-ly, "Lv"), (-lx, "L<"), (lx, "L>"), (ry, "R^"), (-ry, "Rv"), (-rx, "R<"), (rx, "R>")];
        let all: Vec<&str> = ways.into_iter().filter(|(far, _)| *far == 1.0).map(|(_, name)| name).chain(pressed).collect();
        if all.is_empty() { "-".to_owned() } else { all.join("+") }
    }

    /// What each key does in the pilot's seat, by the player's file and keyboard: `L^` is the left stick pushed forward (the nose goes down), `RT` the
    /// throttle. The native engine flies on the same keys: its menu's tests read this table for the lines it hands over (`told`), its input's for what
    /// they press. (Not every file: where one has some of the aircraft's lines only, the others have no key here and the usual ones there.)
    #[test]
    fn a_key_flies_the_same_in_both_engines() {
        let mut rows = include_str!("mouse/pilot_keys.tsv").lines().map(|row| row.split('\t').collect::<Vec<_>>());
        let keys = rows.next().expect("the keys").split_off(3);
        let mut seen = 0;
        for row in rows {
            let letters = KEYBOARDS.iter().find(|(of, _)| *of == row[1]).expect("a keyboard").1;
            // As the player has it, and with every line said, which is a file as good as any.
            for s in [store_of(&row[0].replace('|', "\n"), letters), store_of(&format!("profile = custom\n{}", row[2].replace('|', "\n")), US_LETTERS)] {
                let pads: Vec<String> = keys.iter().map(|key| piloted(&s.bindings, key)).collect();
                assert_eq!(pads, row[3..], "{}, {}", row[0], row[1]);
            }
            seen += 1;
        }
        assert_eq!(seen, 23, "the rows of the table");
    }

    #[test]
    fn on_a_us_keyboard_a_change_writes_that_line_alone() {
        let mut s = store_of(CLASSIC_FILE, US_LETTERS);
        give_keys(&mut s, control("jump"), "J");
        assert_eq!(s.raw_text, CLASSIC_FILE.replace("jump = B", "jump = J").replace("profile = classic", "profile = custom"));
        let mut s = store_of("profile = modern\n", US_LETTERS);
        give_keys(&mut s, control("jump"), "J");
        assert_eq!(s.raw_text, "profile = custom\njump = J\n");
    }

    #[test]
    fn the_key_back_as_usual_is_the_one_at_its_place() {
        let mut s = store_of("move_up = K\nprofile = custom\n", AZERTY_LETTERS);
        give_usual_keys(&mut s, control("move_up"));
        s.rebuild();
        assert_eq!(ways(&s), "Z Q S D");
        assert!(s.raw_text.contains("move_up = Z\n"), "{}", s.raw_text);
        // It has that one already: nothing changes, the layout least of all.
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        give_usual_keys(&mut s, control("move_up"));
        s.rebuild();
        assert_eq!((s.profile, s.raw_text.as_str(), ways(&s).as_str()), (Profile::Classic, CLASSIC_FILE, "Z Q S D"));
    }

    #[test]
    fn the_layout_called_ones_own_keeps_the_keys_there_are() {
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        let before = all_keys(&s);
        take_profile(&mut s, Profile::Custom);
        s.rebuild();
        assert_eq!((s.profile, all_keys(&s)), (Profile::Custom, before.clone()));
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        import_into(&mut s, &ControlsImport { profile: Some(Profile::Custom), ..ControlsImport::default() });
        s.rebuild();
        assert_eq!((s.profile, all_keys(&s)), (Profile::Custom, before));
        // The other way: a ready-made one is by place, whatever was there.
        let mut s = store_of("move_up = K\nprofile = custom\n", AZERTY_LETTERS);
        take_profile(&mut s, Profile::Classic);
        s.rebuild();
        assert_eq!((s.profile, ways(&s).as_str()), (Profile::Classic, "Z Q S D"));
    }

    /// Two controls have a key in common on another keyboard only where they have one on a US one.
    #[test]
    fn no_two_controls_come_to_share_a_key() {
        let shared = |s: &LiveStore| -> Vec<(&str, &str)> {
            let keys = all_keys(s);
            let one = |text: &str| text.split(", ").map(str::to_owned).collect::<Vec<_>>();
            let both = |a: &str, b: &str| a != "none" && one(a).iter().any(|key| one(b).contains(key));
            keys.iter()
                .enumerate()
                .flat_map(|(i, a)| keys[i + 1..].iter().filter(move |b| both(&a.1, &b.1)).map(move |b| (a.0, b.0)))
                .collect()
        };
        for text in [CLASSIC_FILE, "profile = modern\n", "move_up = K\ncover = X\n"] {
            let us = shared(&store_of(text, US_LETTERS));
            for (name, letters) in KEYBOARDS {
                let s = store_of(text, letters);
                let here = shared(&s);
                assert!(here.iter().all(|two| us.contains(two)), "{name} {text}: {here:?}");
                assert!(s.profile == Profile::Custom || here == us, "{name} {text}: {here:?}");
            }
        }
    }

    #[test]
    fn another_keyboard_while_playing_gives_its_keys_and_leaves_the_file() {
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        assert!(!s.has_keyboard(AZERTY_LETTERS), "the one it has");
        assert!(s.has_keyboard(US_LETTERS));
        assert_eq!((ways(&s).as_str(), keys_text(&s, "cover").as_str()), ("W A S D", "Q, Mouse3"));
        assert!(s.has_keyboard(AZERTY_LETTERS));
        assert_eq!((ways(&s).as_str(), s.raw_text.as_str(), s.profile), ("Z Q S D", CLASSIC_FILE, Profile::Classic));
    }

    fn bound(text: &str) -> Bindings {
        build_bindings(&parse_ini_text(text))
    }

    /// What the two clicks do to the triggers (aim, shoot): the left one, then the right one.
    fn clicks(b: &Bindings, driving: bool, flying: bool) -> [(f32, f32); 2] {
        [MB_LEFT, MB_RIGHT].map(|mb| triggers_held(b, &[], mb, driving, flying))
    }
    const AIMS: (f32, f32) = (1.0, 0.0);
    const SHOOTS: (f32, f32) = (0.0, 1.0);
    const NOTHING: (f32, f32) = (0.0, 0.0);

    #[test]
    fn a_click_that_another_control_has_neither_shoots_nor_aims() {
        // By themselves: as ever, and with either trigger on a key.
        for text in ["", "shoot_key = K\naim_key = none\n"] {
            assert_eq!(clicks(&bound(text), false, false), [SHOOTS, AIMS], "{text}");
        }
        for text in ["jump = Mouse1\n", "x = B, Mouse1\n", "melee = Mouse1\n", "walk = Mouse1\n", "focus = Mouse1\n"] {
            assert_eq!(clicks(&bound(text), false, false), [NOTHING, AIMS], "{text}");
            assert_eq!(clicks(&bound(text), true, false), [NOTHING, AIMS], "{text}");
        }
        assert_eq!(clicks(&bound("cover = Mouse2\n"), false, false), [SHOOTS, NOTHING]);
        assert_eq!(triggers_held(&bound("jump = Mouse1\n"), &[ks(b'X')], 0, false, false), SHOOTS, "its key still shoots");
        // A click in the menus' own lines takes nothing away, nor one that does something in a puzzle or the pilot's
        // seat only.
        for text in ["confirm = Enter, Mouse1\n", "cancel = Mouse2\n", "right_stick_drag = Mouse2\n", "flight_fire = Mouse1\n"] {
            assert_eq!(clicks(&bound(text), false, false), [SHOOTS, AIMS], "{text}");
        }
        // One of the wheel's is taken at the wheel.
        for text in ["horn = Mouse1\n", "radio_wheel = Mouse1\n", "headlights = Mouse1\n", "handbrake = Mouse1\n"] {
            assert_eq!(clicks(&bound(text), false, false), [SHOOTS, AIMS], "{text}");
            assert_eq!(clicks(&bound(text), true, false), [NOTHING, AIMS], "{text}");
        }
    }

    #[test]
    fn the_two_clicks_change_places() {
        let swapped = bound("shoot_key = Mouse2\naim_key = Mouse1\nflight_throttle_up = NumAdd\n");
        for (driving, flying) in [(false, false), (true, false), (false, true)] {
            assert_eq!(clicks(&swapped, driving, flying), [AIMS, SHOOTS], "driving {driving}, flying {flying}");
        }
        // At the wheel the one that shoots fires from the car, and the other one does nothing.
        let at_the_wheel = |b: &Bindings, mb: u32| {
            let (mut buttons, mut lt, mut rt, mut ly) = (0u32, 0.0, 0.0, 0.0);
            apply_driving_overrides(b, &[], mb, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
            (buttons, lt, rt)
        };
        assert_eq!(at_the_wheel(&swapped, MB_RIGHT), (RIGHT_SHOULDER, 0.0, 0.0));
        assert_eq!(at_the_wheel(&swapped, MB_LEFT), (0, 0.0, 0.0));
        assert_eq!(at_the_wheel(&bound("jump = Mouse1\n"), MB_LEFT).0, 0, "a click that melees");
        assert_eq!(at_the_wheel(&bound(""), MB_LEFT).0, RIGHT_SHOULDER);
        // In the pilot's seat the lines of the aircraft go first, as ever: there the left click is its throttle.
        let b = bound("shoot_key = Mouse2\naim_key = Mouse1\n");
        assert_eq!(clicks(&b, false, true), [NOTHING, NOTHING]);
        assert_eq!(fly(&b, &[], MB_LEFT), (0, 0.0, 1.0, 0.0, 0.0));
        // One of the two alone: the right click shoots, and no longer aims.
        assert_eq!(clicks(&bound("shoot_key = Mouse2\n"), false, false)[1], SHOOTS);
    }

    /// A click that a control of the wheel has does that there, and does not fire from the car too.
    #[test]
    fn a_click_of_the_wheels_does_not_fire_from_the_car() {
        for control in ["horn", "radio_wheel", "headlights", "handbrake"] {
            for (text, mb) in [(format!("{control} = Mouse1\n"), MB_LEFT), (format!("{control} = Mouse2\nshoot_key = X\n"), MB_LEFT)] {
                let (mut buttons, mut lt, mut rt, mut ly) = (0u32, 0.0, 0.0, 0.0);
                apply_driving_overrides(&bound(&text), &[], mb, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
                assert_eq!(buttons, if text.contains("Mouse1") { 0 } else { RIGHT_SHOULDER }, "{text}");
            }
        }
    }

    #[test]
    fn unarmed_the_click_that_shoots_melees() {
        let swapped = bound("shoot_key = Mouse2\naim_key = Mouse1\n");
        assert_eq!([MB_LEFT, MB_RIGHT].map(|mb| swapped.shoot_click(mb, false)), [false, true]);
        assert_eq!([MB_LEFT, MB_RIGHT].map(|mb| bound("").shoot_click(mb, false)), [true, false]);
        assert_eq!([MB_LEFT, MB_RIGHT].map(|mb| bound("jump = Mouse1\n").shoot_click(mb, false)), [false, false]);
    }

    #[test]
    fn the_key_caps_show_the_click_that_does_it() {
        use leonida_core::pad::PadControl as C;
        let caps = |text: &str| {
            let all = bound_keys_of(&bound(text));
            [C::LeftTrigger, C::RightTrigger].map(|c| all.iter().find(|(of, _)| *of == c).expect("a trigger").1.clone())
        };
        assert_eq!(caps(""), [vec![0x02, b'Z'], vec![0x01, b'X']]);
        assert_eq!(caps("shoot_key = Mouse2\naim_key = Mouse1\n"), [vec![0x01], vec![0x02]]);
        assert_eq!(caps("jump = Mouse1\n"), [vec![0x02, b'Z'], vec![b'X']]);
    }

    #[test]
    fn f1_shows_the_clicks_with_the_keys_that_shoot_and_aim() {
        let shown = |text: &str| {
            let s = store_of(text, US_LETTERS);
            ["shoot_key", "aim_key"].map(|key| shown_keys(&s, key).expect("a control"))
        };
        assert_eq!(shown(CLASSIC_FILE), ["Mouse1, X", "Mouse2, Z"]);
        assert_eq!(shown("shoot_key = none\n"), ["Mouse1", "Mouse2, Z"]);
        assert_eq!(shown("shoot_key = Mouse2\naim_key = Mouse1\n"), ["Mouse2", "Mouse1"]);
        assert_eq!(shown("jump = Mouse1\nshoot_key = none\n"), ["none", "Mouse2, Z"]);
        // The other rows, and what a settings file is given, are the keys alone.
        let s = store_of(CLASSIC_FILE, US_LETTERS);
        assert_eq!((shown_keys(&s, "jump").as_deref(), keys_text(&s, "shoot_key").as_str()), (Some("B"), "X"));
        assert_eq!(shown_keys(&s, "interact").as_deref(), Some("none"));
    }

    /// While F1 waits for a key either click is one; not before, and the menu does not get it as a click too.
    #[cfg(windows)]
    #[test]
    fn a_click_is_a_key_while_one_is_waited_for() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        let hwnd = 0x1003 as windows_sys::Win32::Foundation::HWND;
        crate::settings::set_menu_open_for_test(true);
        for (message, vk) in [(wm::WM_LBUTTONDOWN, 0x01), (wm::WM_RBUTTONDOWN, 0x02), (wm::WM_MBUTTONDOWN, 0x04)] {
            set_capturing_rebind(false);
            handle_window_message(hwnd, message, 0, 0);
            assert_eq!(take_rebind_mouse_vk(), None, "{message:#x}: nothing waits");
            set_capturing_rebind(true);
            assert!(handle_window_message(hwnd, message, 0, 0), "{message:#x}: taken");
            assert_eq!(take_rebind_mouse_vk(), Some(vk), "{message:#x}");
        }
        set_capturing_rebind(false);
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed), 0, "nothing for the title");
    }

    /// Windows tells the window: another layout for its keyboard (Win+Space), or the focus back after it changed
    /// elsewhere. Every layout this PC has is tried.
    #[cfg(windows)]
    #[test]
    fn the_window_is_told_of_another_keyboard() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList;
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        let mut layouts = [std::ptr::null_mut(); 16];
        // SAFETY: room for as many as is said.
        let n = unsafe { GetKeyboardLayoutList(layouts.len() as i32, layouts.as_mut_ptr()) };
        let letters = || store().lock().unwrap_or_else(|e| e.into_inner()).letters;
        // (Letters of no keyboard first, the alphabet from its end, so that each one is a change, whatever this PC has.)
        let mut none = US_LETTERS;
        none.reverse();
        let other = || store().lock().unwrap_or_else(|e| e.into_inner()).has_keyboard(none);
        for &layout in &layouts[..n.max(0) as usize] {
            other();
            let rev = CONFIG_REV.load(Ordering::Acquire);
            let ours = handle_window_message(std::ptr::null_mut(), wm::WM_INPUTLANGCHANGE, 0, layout as isize);
            assert!(!ours, "Windows' own answer goes on");
            assert_eq!(letters(), letters_of(layout as isize));
            assert!(CONFIG_REV.load(Ordering::Acquire) > rev, "the threads that play have the new keys");
        }
        other();
        handle_window_message(std::ptr::null_mut(), wm::WM_SETFOCUS, 0, 0);
        assert_eq!(letters(), letters_of(layout_here()));
    }

    #[test]
    fn keys_from_a_file_come_to_those_under_the_fingers() {
        // A settings file with one key, and the rest as it is.
        let mut s = store_of(CLASSIC_FILE, AZERTY_LETTERS);
        import_into(&mut s, &ControlsImport { binds: vec![("jump", "J".to_owned())], ..ControlsImport::default() });
        s.rebuild();
        assert_eq!((ways(&s).as_str(), keys_text(&s, "cover").as_str()), ("Z Q S D", "A, Mouse3"));
        // One of a whole layout by its name: that layout, here.
        let mut s = store_of("move_up = K\nprofile = custom\n", AZERTY_LETTERS);
        import_into(&mut s, &ControlsImport { profile: Some(Profile::Classic), ..ControlsImport::default() });
        s.rebuild();
        assert_eq!((s.profile, ways(&s).as_str()), (Profile::Classic, "Z Q S D"));
    }

    /// A line written in the file with the game open stays when F1 changes another, and a change made here is not
    /// lost to the file either.
    #[test]
    fn a_change_here_keeps_what_was_written_in_the_file_meanwhile() {
        let dir = std::env::temp_dir().join(format!("leonida-controls-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let path = dir.join("controls.ini");
        let start = "sprint = SHIFT\njump = SPACE\nkeyboard_driving = 0\nprofile = custom\n";
        std::fs::write(&path, start).unwrap();
        let entries = parse_ini_text(start);
        let store = Mutex::new(LiveStore {
            path: path.clone(),
            raw_text: start.to_owned(),
            disk: Some(start.to_owned()),
            bindings: Arc::new(build_bindings(&entries)),
            entries,
            letters: US_LETTERS,
            defaults: US_LETTERS,
            sens: 1.0,
            invert_y: false,
            wheel_invert: false,
            vehicle_auto_center: AutoCenterMode::default(),
            keyboard_driving: false,
            enabled: true,
            profile: Profile::Custom,
        });
        let unread = AtomicBool::new(false);
        let bind = |key: &'static str, value: &'static str| {
            edit_and_save(
                &store,
                &unread,
                |s| {
                    s.entries.insert(key.to_owned(), value.to_owned());
                    s.raw_text = upsert_ini_key(&s.raw_text, key, &[], value);
                },
                |_| {},
            )
        };
        let file = || parse_ini_text(&std::fs::read_to_string(&path).unwrap());
        let value = |key: &str| file().get(key).cloned().unwrap_or_default();

        // The file as it was read: the change alone.
        bind("sprint", "C").unwrap();
        assert_eq!((value("sprint").as_str(), value("jump").as_str()), ("C", "SPACE"));
        // The player writes `jump = E` and a comment in an editor, then changes another key in F1.
        let theirs = std::fs::read_to_string(&path).unwrap().replace("SPACE", "E") + "# mine\nsensitivity = 2.50\n";
        std::fs::write(&path, theirs).unwrap();
        bind("crouch", "X").unwrap();
        assert_eq!((value("sprint").as_str(), value("jump").as_str(), value("crouch").as_str()), ("C", "E", "X"));
        assert_eq!(value("sensitivity"), "2.50");
        assert!(std::fs::read_to_string(&path).unwrap().contains("# mine"));
        // And their key is the one that counts from then on.
        assert_eq!(store.lock().unwrap().entries["jump"], "E");
        // Without the line, whether W and S drive stays what it was at the start.
        std::fs::write(&path, "jump = F\nprofile = custom\n").unwrap();
        bind("crouch", "V").unwrap();
        assert_eq!((value("jump").as_str(), value("keyboard_driving").as_str()), ("F", "0"));
        // Emptied by an editor that has not written it yet: what is known here is written again.
        std::fs::write(&path, "").unwrap();
        bind("sprint", "B").unwrap();
        assert_eq!((value("sprint").as_str(), value("jump").as_str()), ("B", "F"));
        // A write that fails keeps the change here, and the next one writes both.
        let new = path.with_extension("ini.new");
        std::fs::create_dir(&new).unwrap();
        assert!(bind("sprint", "N").is_err());
        std::fs::remove_dir(&new).unwrap();
        bind("crouch", "M").unwrap();
        assert_eq!((value("sprint").as_str(), value("crouch").as_str()), ("N", "M"));
        // There at the start but not readable: not written over, until it can be read.
        std::fs::remove_file(&path).unwrap();
        unread.store(true, Ordering::Relaxed);
        assert!(bind("sprint", "G").is_err());
        std::fs::write(&path, "jump = H\n").unwrap();
        bind("sprint", "G").unwrap();
        assert_eq!((value("sprint").as_str(), value("jump").as_str()), ("G", "H"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn directional_controls_accept_comma_separated_alternatives() {
        use leonida_core::pad::PadControl as C;
        let custom = parse_ini_text(
            "move_up = W, Up, W\nmove_down = S, Down\nmove_left = A, Left\nmove_right = D, Right\n",
        );
        let cfg = build_bindings(&custom);
        assert_eq!(cfg.move_up, vec![b'W', 0x26]);
        assert_eq!(cfg.move_down, vec![b'S', 0x28]);
        assert_eq!(cfg.move_left, vec![b'A', 0x25]);
        assert_eq!(cfg.move_right, vec![b'D', 0x27]);

        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W', 0x26]);
        assert_eq!(keys_of(&bound, C::LeftStickDown), vec![b'S', 0x28]);
        assert_eq!(keys_of(&bound, C::LeftStickLeft), vec![b'A', 0x25]);
        assert_eq!(keys_of(&bound, C::LeftStickRight), vec![b'D', 0x27]);
        assert!(any_bound_vk_held(&[ks(0x26)], 0, &cfg.move_up));
        assert!(any_bound_vk_held(&[ks(b'W')], 0, &cfg.move_up));
        assert!(!any_bound_vk_held(&[ks(b'X')], 0, &cfg.move_up));

        let unbound = build_bindings(&parse_ini_text("move_up = none\n"));
        assert!(unbound.move_up.is_empty());
    }

    #[test]
    fn reset_controls_text_preserves_keyboard_driving_on_and_off() {
        for (enabled, expected) in [(false, "0"), (true, "1")] {
            let parsed = parse_ini_text(&default_controls_ini_text(enabled));
            assert_eq!(
                parsed.get("keyboard_driving").map(String::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn walk_key_is_unbound_by_default_and_read_from_controls_ini() {
        let none = build_bindings(&parse_ini_text("sprint = SHIFT\n"));
        if std::env::var("LEONIDA_WALK_KEY").is_err() {
            assert!(none.walk_vks.is_empty());
        }
        let cfg = build_bindings(&parse_ini_text("walk = G, Mouse4\n"));
        assert_eq!(cfg.walk_vks, vec![b'G', 0x05]);
        let off = build_bindings(&parse_ini_text("walk = none\n"));
        assert!(off.walk_vks.is_empty());
    }

    #[test]
    fn profile_of_a_file_without_the_key_keeps_existing_files_working() {
        let mut text = "sensitivity = 2.0\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
        assert_eq!(entries.get("sensitivity").map(String::as_str), Some("2.0"));
        assert_eq!(parse_ini_text(&text), entries);
        assert!(matches_preset(&entries, Profile::Classic));
        // Bindings from before profiles: Custom, nothing is rewritten.
        assert_eq!(infer_profile(&parse_ini_text("sprint = Ctrl\n")), Profile::Custom);
        // A file that holds exactly the Classic PC layout is recognised as it.
        assert_eq!(infer_profile(&preset_entries(Profile::Classic)), Profile::Classic);
        let modern = parse_ini_text("profile = modern\n");
        assert_eq!(infer_profile(&modern), Profile::Modern);
    }

    #[test]
    fn profile_key_is_believed_only_while_bindings_match() {
        let mut classic = preset_entries(Profile::Classic);
        classic.insert("profile".to_owned(), "classic".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Classic);
        classic.insert("jump".to_owned(), "J".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Custom, "one edited binding");
        let mut modern = HashMap::new();
        modern.insert("profile".to_owned(), "modern".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Modern);
        modern.insert("sprint".to_owned(), "Ctrl".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Custom);
        // Custom stays Custom even if the bindings equal a preset.
        let mut custom = preset_entries(Profile::Classic);
        custom.insert("profile".to_owned(), "custom".to_owned());
        assert_eq!(infer_profile(&custom), Profile::Custom);
    }

    #[test]
    fn older_classic_files_take_the_mouse_shortcut_without_overwriting_edits() {
        for (name, jump, melee) in [("classic", "MOUSE3, B", None), ("an-older-name", "none", Some("MOUSE3, B"))] {
            let mut text = "sensitivity = 2.0\n".to_owned();
            let mut entries = preset_entries(Profile::Classic);
            entries.insert("profile".into(), name.into());
            entries.insert("jump".into(), jump.into());
            entries.insert("cover".into(), "Q".into());
            entries.insert("right_stick_drag".into(), "MOUSE5".into());
            if let Some(melee) = melee {
                entries.insert("melee".into(), melee.into());
            }
            for (key, value) in &entries {
                text = upsert_ini_key(&text, key, &[], value);
            }
            entries = parse_ini_text(&text);
            assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
            assert_eq!(entries.get("cover").map(String::as_str), Some("Q, MOUSE3"));
            assert_eq!(entries.get("jump").map(String::as_str), Some("B"));
            assert_eq!(entries.get("right_stick_drag").map(String::as_str), Some("R, MOUSE5"));
            assert_eq!(entries.get("sensitivity").map(String::as_str), Some("2.0"));
            assert_eq!(parse_ini_text(&text), entries);
        }

        let mut text = "profile = classic\ncover = E\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Custom);
        assert_eq!(text, "profile = classic\ncover = E\n");
    }

    #[test]
    fn an_unknown_profile_name_on_the_classic_layout_loads_as_classic_unchanged() {
        // A file written with an older name for the Classic PC profile, layout untouched.
        let mut text = "sensitivity = 1.5\n".to_owned();
        let mut entries = preset_entries(Profile::Classic);
        entries.insert("profile".into(), "an-older-name".into());
        for (key, value) in &entries {
            text = upsert_ini_key(&text, key, &[], value);
        }
        entries = parse_ini_text(&text);
        let before = entries.clone();
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Classic);
        for (key, value) in &before {
            assert_eq!(entries.get(key), Some(value), "{key} kept");
        }
        assert_eq!(parse_ini_text(&text), entries);

        // The same name on a layout that is neither preset stays the user's own.
        let mut text = "profile = an-older-name\ncover = E\n".to_owned();
        let mut entries = parse_ini_text(&text);
        assert_eq!(load_profile(&mut text, &mut entries), Profile::Custom);
        assert_eq!(text, "profile = an-older-name\ncover = E\n");
    }

    #[test]
    fn switching_profile_replaces_bindings_and_keeps_options() {
        let mut text = "# my file\nsensitivity = 2.5\nsprint = Ctrl\nA = Shift\nlb = Q\nprofile = custom\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Classic);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed, entries, "text and entries agree");
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("SPACE"));
        assert_eq!(parsed.get("crouch").map(String::as_str), Some("SHIFT"));
        assert!(!parsed.contains_key("a") && !parsed.contains_key("lb"));
        assert_eq!(parsed.get("profile").map(String::as_str), Some("classic"));
        assert!(text.contains("# my file"));
        assert_eq!(infer_profile(&parsed), Profile::Classic);

        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed.get("profile").map(String::as_str), Some("modern"));
        assert!(!parsed.contains_key("jump") && !parsed.contains_key("horn"));
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(infer_profile(&parsed), Profile::Modern);
        // Modern PC is exactly the default bindings.
        assert_eq!(build_bindings(&parsed), build_bindings(&HashMap::new()));

        // Custom keeps the bindings, only names them.
        let mut text = "jump = J\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Custom);
        assert_eq!(parse_ini_text(&text).get("jump").map(String::as_str), Some("J"));
        assert_eq!(infer_profile(&parse_ini_text(&text)), Profile::Custom);
    }

    #[test]
    fn classic_preset_only_uses_known_binding_keys_and_valid_keys() {
        let names = binding_key_names();
        for &(k, v) in CLASSIC_PRESET {
            assert!(names.contains(&k), "{k} is not a binding key");
            if !v.eq_ignore_ascii_case("none") {
                for part in v.split(',') {
                    assert!(parse_vk(part.trim()).is_some(), "{k} = {v}: bad key {part}");
                }
            }
        }
        assert_ne!(build_bindings(&preset_entries(Profile::Classic)), build_bindings(&HashMap::new()));
    }

    #[test]
    fn horn_and_radio_keys_act_only_in_a_vehicle() {
        let mut b = default_bindings();
        b.horn_vks = vec![b'G'];
        b.radio_vks = vec![b'Q'];
        // On foot: Q is cover (RB), G does nothing.
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, false, false, false), RIGHT_SHOULDER);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, false, false, false), 0);
        // Driving: G is the horn (LS), Q is D-pad Left (radio / vehicle menu), not cover (RB).
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false), LEFT);
        b.headlights_vks = vec![b'H'];
        // On foot H does nothing; driving, H is headlights (X).
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, false, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false), X);
    }

    #[test]
    fn classic_preset_keys_emit_the_games_default_pad_actions() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        let press = |vk: u8| eval_buttons(&b, &[ks(vk)], 0, false, false, false);
        // Shift runs (L3), it does not jump (A).
        assert_eq!(press(0x10), LEFT_STICK);
        // Space jumps (A), it does not melee (X).
        assert_eq!(press(0x20), A);
        // Ctrl crouches (B).
        assert_eq!(press(0x11), B);
        // F / E interact or enter (Y), not D-pad Right.
        assert_eq!(press(b'F'), Y);
        assert_eq!(press(b'E'), Y);
        // R moves the puzzle stick without pressing a pad button.
        assert_eq!(press(b'R'), 0);
        assert!(any_bound_vk_held(&[ks(b'R')], 0, &b.right_drag_vks));
        assert!(any_bound_vk_held(&[], MB_X2, &b.right_drag_vks));
        assert_eq!(press(b'Q'), RIGHT_SHOULDER);
        assert_eq!(press(b'C'), RIGHT_STICK);
        // Tab is the loadout / holster (LB); CapsLock is focus (LS+RS).
        assert_eq!(press(0x09), LEFT_SHOULDER);
        assert_eq!(press(0x14), LEFT_STICK | RIGHT_STICK);
        // Tab can stay held while the mouse switches panels (LB + RB).
        assert_eq!(
            eval_buttons(&b, &[ks(0x09)], MB_MIDDLE, false, false, false),
            LEFT_SHOULDER | RIGHT_SHOULDER,
        );
        assert_eq!(eval_buttons(&b, &[], MB_MIDDLE, false, false, false), RIGHT_SHOULDER);
        // Keyboard B still sends melee (X).
        assert_eq!(press(b'B'), X);
        // In a vehicle: Space handbrake is A (same button), G horn, Q D-pad Left, H headlights (X).
        assert_eq!(eval_buttons(&b, &[ks(0x20)], 0, true, false, false), A);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false), LEFT);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false), X);
        // On foot G walks (no pad button) and H is only headlights in a vehicle.
        assert_eq!(press(b'G'), 0);
        assert_eq!(press(b'H'), 0);
    }

    #[test]
    fn walk_stick_keeps_direction_and_shortens() {
        let (x, y) = walk_stick(1.0, 1.0, 0.4);
        assert!((x.hypot(y) - 0.4).abs() < 1e-5);
        assert!((x - y).abs() < 1e-6);
        let (x, y) = walk_stick(0.0, -1.0, 0.4);
        assert!(x.abs() < 1e-6 && (y + 0.4).abs() < 1e-6);
        assert_eq!(walk_stick(0.0, 0.0, 0.4), (0.0, 0.0));
    }

    #[test]
    fn ads_sensitivity_scales_only_while_aiming_armed() {
        assert!((effective_look_sensitivity(0.8, 0.5, false) - 0.8).abs() < 1e-6);
        assert!((effective_look_sensitivity(0.8, 0.5, true) - 0.4).abs() < 1e-6);
    }

    #[cfg(windows)]
    #[test]
    fn on_the_map_the_wheel_mode_keeps_the_mouse_and_gives_the_map_the_wheel_alone() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        let buttons = [
            wm::WM_LBUTTONDOWN,
            wm::WM_LBUTTONUP,
            wm::WM_RBUTTONDOWN,
            wm::WM_RBUTTONUP,
            wm::WM_MBUTTONDOWN,
            wm::WM_MBUTTONUP,
            wm::WM_XBUTTONDOWN,
            wm::WM_XBUTTONUP,
        ];
        // `LEONIDA_MAP_MOUSE=wheel`: the wheel goes to the map and only there
        // (the play handling, which makes D-pad presses of it, never sees it).
        assert_eq!(map_route(true, wm::WM_MOUSEWHEEL), MapRoute { let_go: false, to_map: true });
        // Moves, raw input, the buttons and the focus stay on the captured
        // path, as in play. The mouse is never let go, so nothing is taken
        // back when the map closes.
        for m in [wm::WM_MOUSEMOVE, wm::WM_INPUT, wm::WM_KILLFOCUS, wm::WM_SETFOCUS, wm::WM_ACTIVATE]
            .into_iter()
            .chain(buttons)
        {
            assert_eq!(map_route(true, m), MapRoute { let_go: false, to_map: false }, "message {m:#x}");
        }
        // The full map mouse, as before: let go, and the map takes the moves,
        // the buttons (not an X button's up) and the wheel.
        for m in [wm::WM_MOUSEMOVE, wm::WM_MOUSEWHEEL].into_iter().chain(buttons) {
            let to_map = m != wm::WM_XBUTTONUP;
            assert_eq!(map_route(false, m), MapRoute { let_go: true, to_map }, "message {m:#x}");
        }
        assert_eq!(map_route(false, wm::WM_INPUT), MapRoute { let_go: true, to_map: false });
    }

    #[test]
    fn discard_motion_clears_armed_aiming_so_look_sensitivity_stays_at_the_base() {
        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ARMED_AIMING.store(true, Ordering::Relaxed);
        discard_motion();
        assert!(!ARMED_AIMING.load(Ordering::Relaxed));
    }


    #[test]
    fn lmb_melee_only_on_foot_unarmed_and_when_on() {
        let run = |on_foot, wheel, mb, enabled, unarmed| {
            let mut b = 0;
            apply_lmb_melee(on_foot, wheel, mb, enabled, unarmed, &mut b);
            b & X != 0
        };
        assert!(run(true, false, MB_LEFT, true, Some(true)));
        assert!(!run(true, false, MB_LEFT, false, Some(true)));
        assert!(!run(true, false, MB_LEFT, true, Some(false)));
        assert!(!run(true, false, MB_LEFT, true, None));
        assert!(!run(false, false, MB_LEFT, true, Some(true)));
        assert!(!run(true, true, MB_LEFT, true, Some(true)));
        assert!(!run(true, false, MB_RIGHT, true, Some(true)));
    }

    #[test]
    fn reset_text_leaves_walk_to_the_environment() {
        assert!(!parse_ini_text(&default_controls_ini_text(false)).contains_key("walk"));
    }

    #[test]
    fn modifier_vks_match_left_and_right_host_keys() {
        // Host reports VK_LSHIFT (0xA0), VK_RCONTROL (0xA3), VK_LMENU (0xA4)
        let keys = [ks(0xA0), ks(0xA3), ks(0xA4)];
        assert!(key_held(&keys, 0x10), "generic SHIFT must match VK_LSHIFT");
        assert!(key_held(&keys, 0xA0), "explicit LSHIFT must match VK_LSHIFT");
        assert!(!key_held(&keys, 0xA1), "explicit RSHIFT must not match VK_LSHIFT");
        assert!(key_held(&keys, 0x11), "generic CTRL must match VK_RCONTROL");
        assert!(key_held(&keys, 0x12), "generic ALT must match VK_LMENU");
    }

    fn default_bindings() -> Bindings {
        Bindings {
            buttons: vec![
                (0x1B, MENU),
                (b'V', VIEW),
                (0x10, A),
                (0x0D, A),
                (0x20, X),
                (b'R', B),
                (0x08, B),
                (b'F', Y),
                (b'E', RIGHT),
                (0x27, RIGHT),
                (0x09, LEFT_SHOULDER),
                (b'Q', RIGHT_SHOULDER),
                (0x11, LEFT_STICK),
                (b'C', RIGHT_STICK),
            ],
            focus_vks: vec![0x14],
            left_trigger_vk: b'Z',
            right_trigger_vk: b'X',
            move_up: vec![b'W'],
            move_down: vec![b'S'],
            move_left: vec![b'A'],
            move_right: vec![b'D'],
            handbrake_vk: 0x20,
            right_stick_mouse_vk: 0x12,
            walk_vks: Vec::new(),
            horn_vks: Vec::new(),
            radio_vks: Vec::new(),
            headlights_vks: Vec::new(),
            left_drag_vks: Vec::new(),
            right_drag_vks: Vec::new(),
            flight: FlightBinds::default(),
            chat_vks: vec![b'Y'],
            accept_vks: vec![b'U'],
            look: *b"IJKL",
            clicks: Vec::new(),
        }
    }

    #[test]
    fn the_chat_key_is_free_in_the_ready_made_layouts_and_gives_way_to_a_players_own() {
        for p in [Profile::Classic, Profile::Modern] {
            let b = build_bindings(&preset_entries(p));
            assert!(!b.plays(b'Y'), "{p:?}");
            assert_eq!(b.chat_vks, [b'Y'], "{p:?}");
            assert_eq!((b.plays(b'U'), &b.accept_vks[..]), (false, &[b'U'][..]), "{p:?}");
        }
        let accept = |entries: &[(&str, &str)]| {
            build_bindings(&entries.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()).accept_vks
        };
        assert!(accept(&[("horn", "U")]).is_empty() && accept(&[("online_chat", "U")]).is_empty());
        assert_eq!(accept(&[("online_accept", "K")]), [b'K']);
        let with = |entries: &[(&str, &str)]| {
            build_bindings(&entries.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()).chat_vks
        };
        assert!(with(&[("horn", "Y")]).is_empty(), "the player's horn stays theirs");
        assert_eq!(with(&[("online_chat", "K")]), [b'K']);
        assert_eq!(with(&[("horn", "Y"), ("online_chat", "Y")]), [b'Y'], "asked for: as asked");
        assert!(with(&[("online_chat", "none")]).is_empty());
        // Files written before the key are still the layout they were.
        assert_eq!(infer_profile(&preset_entries(Profile::Classic)), Profile::Classic);
        assert_eq!((side_of(0xA0), side_of(0xA3), side_of(b'Y')), (Some(0x10), Some(0x11), None));
    }

    fn keys_of(
        bound: &[(leonida_core::pad::PadControl, Vec<u8>)],
        control: leonida_core::pad::PadControl,
    ) -> Vec<u8> {
        bound
            .iter()
            .find(|(c, _)| *c == control)
            .map(|(_, keys)| keys.clone())
            .unwrap_or_default()
    }

    #[test]
    fn prompts_get_the_keys_that_drive_each_control() {
        use leonida_core::pad::PadControl as C;
        let bound = bound_keys_of(&default_bindings());
        // Issue #62: the prompts named the stand-in pad's keys (Y, X, C, F, ...)
        // while mouse & keyboard reads these.
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::X), vec![0x20]);
        assert_eq!(keys_of(&bound, C::A), vec![0x10, 0x0D]);
        assert_eq!(keys_of(&bound, C::Right), vec![b'E', 0x27]);
        assert_eq!(keys_of(&bound, C::LeftStick), vec![0x11]);
        assert_eq!(keys_of(&bound, C::RightStick), vec![b'C', 0x04]);
        assert_eq!(keys_of(&bound, C::LeftShoulder), vec![0x09, 0x05]);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01, b'X']);
        assert_eq!(keys_of(&bound, C::LeftTrigger), vec![0x02, b'Z']);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W']);
        // The mouse is the right stick: no keys, so its prompts stay a stick.
        assert!(keys_of(&bound, C::RightStickUp).is_empty());
    }

    #[test]
    fn a_key_bound_twice_to_one_control_is_listed_once() {
        use leonida_core::pad::PadControl as C;
        let mut cfg = default_bindings();
        cfg.buttons.push((b'F', Y));
        cfg.right_trigger_vk = 0x01;
        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01]);
    }

    /// One line that cannot be read costs its own key and no other, nor the mouse.
    #[test]
    fn a_wrong_line_of_the_keys_file_leaves_the_others() {
        let wrong = "= \u{fffd}\nthis is no line\njump\n[broken\nsprint = Shfit\nreload = Q, Rr\ninteract = \nmove_up = I\n";
        let custom = parse_ini_text(wrong);
        let (b, usual) = (build_bindings(&custom), build_bindings(&HashMap::new()));
        let keys = |b: &Bindings, bit: u32| b.buttons.iter().filter(|k| k.1 == bit).map(|k| k.0).collect::<Vec<_>>();
        assert_eq!(b.move_up, [b'I'], "the line after them is taken");
        assert_eq!((&b.move_down, &b.move_left), (&usual.move_down, &usual.move_left));
        assert_eq!((b.left_trigger_vk, b.right_trigger_vk), (usual.left_trigger_vk, usual.right_trigger_vk));
        assert_eq!(b.buttons.len(), usual.buttons.len(), "no key is lost");
        for bit in [A, X, Y] {
            assert_eq!(keys(&b, bit), keys(&usual, bit), "{bit:#x}: its default");
        }
        assert_eq!(keys(&b, B), [b'Q', 0x08], "what can be read of a line is taken");
        assert_eq!(not_keys(&custom), [("sprint", "Shfit".to_owned()), ("reload", "Rr".to_owned())]);
        assert!(not_keys(&parse_ini_text("jump = none\nsprint = LSHIFT, 0x45\n")).is_empty());
    }

    #[test]
    fn parse_vk_supports_extended_keys() {
        assert_eq!(parse_vk("SHIFT"), Some(0x10));
        assert_eq!(parse_vk("LSHIFT"), Some(0xA0));
        assert_eq!(parse_vk("RCTRL"), Some(0xA3));
        assert_eq!(parse_vk("F5"), Some(0x74));
        assert_eq!(parse_vk("NUM0"), Some(0x60));
        assert_eq!(parse_vk("0x45"), Some(0x45));
    }

    /// What `MapVirtualKeyExW` answers for a French (AZERTY), a German and a Russian layout.
    fn on(layout: &'static [(u8, u32)]) -> impl Fn(u8) -> u32 {
        move |vk| layout.iter().find(|&&(key, _)| key == vk).map_or(0, |&(_, c)| c)
    }
    const AZERTY: &[(u8, u32)] = &[
        (0xBA, '$' as u32),
        (0xBB, '=' as u32),
        (0xBC, ',' as u32),
        (0xBE, ';' as u32),
        (0xBF, ':' as u32),
        (0xC0, '\u{f9}' as u32),
        (0xDB, ')' as u32),
        (0xDC, '*' as u32),
        (0xDD, 0x8000_0000 | '^' as u32),
        (0xDE, '\u{b2}' as u32),
        (0xDF, '!' as u32),
        (0xE2, '<' as u32),
    ];

    #[test]
    fn the_two_function_keys_are_the_players_and_of_no_layout() {
        let of = |lines: &str| {
            let [view, trainer, ..] = function_keys(&parse_ini_text(lines));
            [view, trainer]
        };
        assert_eq!(of(""), [0x76, 0x73], "F7 and F4");
        assert_eq!(of("first_person_key = F9\ntrainer_key = none"), [0x78, 0]);
        // F1 and F3 are the settings menu's and the counter's, and a letter is the title's: its own key instead.
        assert_eq!(of("first_person_key = F1\ntrainer_key = F3"), [0x76, 0x73]);
        assert_eq!(of("first_person_key = K\ntrainer_key = F2, F5"), [0x76, 0x73]);
        // On one key: the one that names it has it.
        assert_eq!(of("trainer_key = F7"), [0, 0x76]);
        assert_eq!(of("first_person_key = F4"), [0x73, 0]);
        assert_eq!(of("first_person_key = F9\ntrainer_key = F9"), [0, 0x78]);
        assert_eq!(of("first_person_key = none\ntrainer_key = none"), [0, 0]);
        // Classic PC stays Classic PC with them, and keeps them when a layout is chosen.
        let mut text = "trainer_key = F9\nsprint = K\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        assert!(text.contains("trainer_key = F9") && !text.contains("sprint"), "{text}");
        assert_eq!(infer_profile(&parse_ini_text("trainer_key = F9")), Profile::Classic);
        assert_eq!(infer_profile(&entries), Profile::Modern);
    }

    /// The settings menu and the counter: F1 and F3 without a line, the player's with one, and whatever the file says
    /// there is a key that opens the menu, which nothing else has.
    #[test]
    fn the_settings_menu_always_has_a_key_and_nothing_takes_it() {
        let of = |lines: &str| function_keys(&parse_ini_text(lines));
        assert_eq!(of(""), [0x76, 0x73, 0x70, 0x72], "F7, F4, F1 and F3");
        assert_eq!(of("menu_key = F10\npanel_key = F9"), [0x76, 0x73, 0x79, 0x78]);
        // The keys they left are free for the others.
        assert_eq!(of("menu_key = F10\npanel_key = F9\nfirst_person_key = F1\ntrainer_key = F3"), [0x70, 0x72, 0x79, 0x78]);
        assert_eq!(of("menu_key = F3\npanel_key = F1"), [0x76, 0x73, 0x72, 0x70], "one for the other");
        // None, a key it cannot be, nothing readable: F1.
        for text in ["none", "unbound", "", "K", "F13", "F2, F3", "Mouse4", "?"] {
            assert_eq!(of(&format!("menu_key = {text}"))[SETTINGS], 0x70, "{text:?}");
        }
        assert_eq!(of("panel_key = none"), [0x76, 0x73, 0x70, 0], "the counter may have none");
        // Named on the menu's: the others give way, each to its own key, or to none where that is the one.
        assert_eq!(of("menu_key = F9\npanel_key = F9\ntrainer_key = F9\nfirst_person_key = F9"), [0x76, 0x73, 0x78, 0x72]);
        assert_eq!(of("menu_key = F4"), [0x76, 0, 0x73, 0x72]);
        assert_eq!(of("menu_key = F3"), [0x76, 0x73, 0x72, 0]);
        assert_eq!(of("panel_key = F7"), [0, 0x73, 0x70, 0x76]);
        // Every mix of a few keys and lines: one key opens the menu, and it does that alone.
        let texts = ["", "none", "F1", "F3", "F4", "F7", "F9"];
        for i in 0..texts.len().pow(4) {
            let text = |n: u32| texts[i / texts.len().pow(n) % texts.len()];
            let mut lines = String::new();
            for (n, (key, _)) in FUNCTION_KEYS.iter().enumerate() {
                if !text(n as u32).is_empty() {
                    lines.push_str(&format!("{key} = {}\n", text(n as u32)));
                }
            }
            let vks = of(&lines);
            assert!(of_function_keys(vks[SETTINGS]), "{lines}");
            for (n, vk) in vks.iter().enumerate().filter(|(_, vk)| **vk != 0) {
                assert_eq!(vks.iter().position(|other| other == vk), Some(n), "{lines}: {vks:x?}");
            }
        }
        // Delete leaves it with none everywhere but there.
        assert!(always_has_a_key("menu_key") && !always_has_a_key("panel_key") && !always_has_a_key("sprint"));
        assert!(clear_control("menu_key").is_err());
        // The keys that are held are the ones of before the option.
        assert_eq!([first_person_key(), menu_key(), panel_key()], [0x76, 0x70, 0x72]);
    }

    #[test]
    fn a_function_key_that_does_something_else_is_refused() {
        let taken = Some("look.key.taken");
        assert_eq!(refused("trainer_key", 0x72), taken, "F3, the panel");
        assert_eq!(refused("trainer_key", 0x76), taken, "F7, the first-person view");
        assert_eq!(refused("first_person_key", 0x73), taken, "F4, the trainer");
        assert_eq!(refused("trainer_key", 0x73), None, "its own");
        assert_eq!(refused("trainer_key", 0x70), taken, "F1, the settings menu");
        assert_eq!(refused("menu_key", 0x72), taken, "F3, the counter");
        assert_eq!([refused("menu_key", 0x70), refused("panel_key", 0x72)], [None; 2], "their own");
        assert_eq!([refused("menu_key", 0x79), refused("panel_key", 0x78)], [None; 2], "F10 and F9");
        for vk in [0x71, 0x78, 0x79, 0x7A, 0x7B] {
            assert_eq!(refused("trainer_key", vk), None, "{vk:#x}");
        }
        for vk in [b'K', 0x05, 0x7C, 0x6F] {
            assert_eq!(refused("trainer_key", vk), Some("look.key.function_only"), "{vk:#x}");
            assert_eq!(refused("menu_key", vk), Some("look.key.function_only"), "{vk:#x}");
        }
        assert_eq!(refused("sprint", b'K'), None, "the title's controls take any key");
    }

    #[test]
    fn a_sign_is_shown_as_the_players_keyboard_has_it() {
        let shown = |text: &str| as_printed(text, on(AZERTY));
        assert_eq!(shown("Semicolon"), "$");
        assert_eq!(shown("0xDF"), "!");
        assert_eq!(shown("0xE2"), "<");
        assert_eq!(shown("Grave"), "\u{d9}", "a letter as the others are written");
        assert_eq!(shown("RBracket"), "^", "an accent that waits for a letter");
        // The layout has no such key: its name.
        assert_eq!(shown("Minus"), "Minus");
        // Keys with no sign of the layout's, and those that are not keys.
        for text in ["W", "5", "Space", "Num5", "NumAdd", "F6", "Mouse4", "LShift", "none"] {
            assert_eq!(shown(text), text);
        }
        assert_eq!(shown("W, Up"), "W, Up");
        assert_eq!(shown("C, Comma"), "C \u{b7} ,");
        // Other layouts; one that answers nothing leaves the names.
        assert_eq!(as_printed("Semicolon", on(&[(0xBA, 0xFC)])), "\u{dc}");
        assert_eq!(as_printed("LBracket", on(&[(0xDB, 0xDF)])), "\u{df}", "its capital is two letters");
        assert_eq!(as_printed("Semicolon", on(&[(0xBA, 0x416)])), "\u{416}");
        assert_eq!(as_printed("Semicolon, 0xDF", |_| 0), "Semicolon, 0xDF");
        assert_eq!(as_printed("Slash", |_| 0x20), "Slash");
    }

    #[test]
    #[ignore = "prints what this PC's own keyboard layout answers"]
    fn the_signs_of_this_keyboard() {
        for (vk, sign) in printed_signs() {
            println!("{:<10} {vk:#04x} {sign}", vk_name(vk));
        }
    }

    /// What is shown is not what is written: the file's names are read on every keyboard.
    #[test]
    fn the_file_keeps_the_names_it_is_read_by() {
        for (vk, _) in AZERTY {
            assert_eq!(parse_vk(&vk_name(*vk)), Some(*vk));
            assert_eq!(clean_binding(&vk_name(*vk)), Some(vk_name(*vk)));
        }
    }

    #[test]
    fn vk_name_round_trips_with_parse_vk() {
        for vk in [
            b'W', b'E', b'0', b'9', 0x20, 0x10, 0x11, 0x12, 0x09, 0x0D, 0x1B, 0x08, 0x25, 0x26,
            0x27, 0x28, 0x14, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x70, 0x7B, 0x60, 0x69, 0x6A, 0x6B, 0x6D, 0x6E, 0x6F, 0xBD,
            0xBB, 0xBC, 0xBE, 0xBF, 0xBA, 0xDB, 0xDD, 0xDC, 0xC0, 0xDE,
        ] {
            let name = vk_name(vk);
            assert_eq!(parse_vk(&name), Some(vk), "round-trip failed for {vk:#x} ({name})");
        }
    }

    #[test]
    fn upsert_ini_key_preserves_comments_and_deduplicates_aliases() {
        let raw = "# User comment\n[Controls]\na = Shift\nsensitivity = 1.5\njump = Space\n";
        let updated = upsert_ini_key(raw, "sprint", &["a"], "Ctrl");
        assert!(updated.contains("# User comment"));
        assert!(updated.contains("[Controls]"));
        assert!(updated.contains("sprint = Ctrl"));
        assert!(!updated.contains("a = Shift"));
        assert!(updated.contains("sensitivity = 1.5"));
        let parsed = parse_ini_text(&updated);
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("Ctrl"));
        assert!(!parsed.contains_key("a"));
    }

    #[test]
    fn unbound_value_clears_control_binding() {
        let map = parse_ini_text("jump = none\nsprint = unbound\nshoot_key = none\n");
        let b = build_bindings(&map);
        assert!(!b.buttons.iter().any(|&(_, bit)| bit == X));
        assert!(!b.buttons.iter().any(|&(vk, bit)| bit == A && vk == 0x10));
        assert_eq!(b.right_trigger_vk, 0);
    }

    #[test]
    fn focus_presses_ls_and_rs_and_mouse4_override_suppresses_default_lb() {
        // Default: CapsLock presses LS + RS, while Mouse4 keeps default LB.
        let def = build_bindings(&HashMap::new());
        assert_eq!(eval_buttons(&def, &[ks(0x14)], 0, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&def, &[], MB_X1, false, false, false), LEFT_SHOULDER);

        // Rebound to Mouse4: Mouse4 presses LS + RS only (does not also trigger LB).
        let map = parse_ini_text("focus = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&b, &[], MB_X2, false, false, false), RIGHT_SHOULDER);
        assert_eq!(parse_vk("Mouse4"), Some(0x05));
        assert_eq!(parse_vk("Mouse5"), Some(0x06));
        assert_eq!(vk_name(0x05), "Mouse4");
        assert_eq!(vk_name(0x06), "Mouse5");
    }

    #[test]
    fn melee_alias_and_mouse_button_trigger_binds() {
        assert_eq!(parse_vk("Mouse1"), Some(0x01));
        assert_eq!(parse_vk("LMB"), Some(0x01));
        assert_eq!(parse_vk("Mouse2"), Some(0x02));
        assert_eq!(vk_name(0x01), "Mouse1");
        assert_eq!(vk_name(0x02), "Mouse2");
        // `melee = Mouse4`: Mouse4 presses X (melee), not the LB fallback.
        let map = parse_ini_text("melee = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), X);
        // `rt = Mouse4`: Mouse4 is claimed by the trigger, no LB fallback.
        let map = parse_ini_text("rt = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(b.right_trigger_vk, 0x05);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), 0);
    }

    #[test]
    fn melee_adds_a_key_for_x_beside_jump() {
        let mouse4 = |b: &Bindings| eval_buttons(b, &[], MB_X1, false, false, false);
        let space = |b: &Bindings| eval_buttons(b, &[ks(0x20)], 0, false, false, false);
        // An explicit X binding and a separate melee binding both emit X.
        let b = build_bindings(&parse_ini_text("jump = SPACE\nmelee = Mouse4\n"));
        assert_eq!(mouse4(&b), X, "Mouse4 presses X, not LB");
        assert_eq!(space(&b), X, "Space still jumps");
        // Melee alone keeps jump's default key.
        let b = build_bindings(&parse_ini_text("melee = Mouse4\n"));
        assert_eq!(space(&b), X, "Space still jumps");
        // Each is cleared on its own.
        let b = build_bindings(&parse_ini_text("jump = none\nmelee = Mouse4\n"));
        assert_eq!(mouse4(&b), X);
        assert_eq!(space(&b), 0);
        let b = build_bindings(&parse_ini_text("jump = SPACE\nmelee = none\n"));
        assert_eq!(space(&b), X);
    }

    #[test]
    fn driving_space_maps_to_a_handbrake_without_on_foot_binding() {
        let cfg = default_bindings();
        let buttons = eval_buttons(&cfg, &[ks(0x20)], 0, true, false, false);
        assert_ne!(buttons & A, 0, "Space should press A handbrake while driving");
        assert_eq!(buttons & X, 0, "Space must not also trigger on-foot X binding");
    }

    #[test]
    fn driving_rmb_does_not_strobe_lb_while_lmb_fires_rb() {
        let cfg = default_bindings();
        let (mut buttons, mut lt, mut rt, mut ly) = (0u32, 1.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_RIGHT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(buttons & LEFT_SHOULDER, 0, "RMB must not press LB while driving");
        assert_eq!(lt, 0.0, "RMB must not apply brake trigger in keyboard driving");

        apply_driving_overrides(&cfg, &[], MB_LEFT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_ne!(buttons & RIGHT_SHOULDER, 0, "LMB should press RB while driving");

        let mut wheel_buttons = 0u32;
        apply_driving_overrides(&cfg, &[], MB_LEFT, true, false, &mut wheel_buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(
            wheel_buttons & RIGHT_SHOULDER,
            0,
            "LMB must not press RB while the radial wheel is open"
        );
        // It stays RT there, and RMB LT, beside W / S.
        for (held, mb, triggers) in [
            (&[][..], 0, (0.0, 0.0)),
            (&[][..], MB_LEFT, (0.0, 1.0)),
            (&[][..], MB_RIGHT, (1.0, 0.0)),
            (&[ks(b'S')][..], MB_LEFT, (1.0, 1.0)),
            (&[ks(b'W')][..], MB_RIGHT, (1.0, 1.0)),
        ] {
            let trigger = |hard: u32| f32::from(u8::from(mb & hard != 0));
            let (mut buttons, mut lt, mut rt, mut ly) = (0u32, trigger(MB_RIGHT), trigger(MB_LEFT), 0.0);
            apply_driving_overrides(&cfg, held, mb, true, false, &mut buttons, &mut lt, &mut rt, &mut ly);
            assert_eq!((buttons, (lt, rt)), (0, triggers), "{mb:#x}");
        }

        // In Cinematic Camera, RMB / LMB stay LT / RT for Auto Drive speed controls.
        let (mut cin_buttons, mut cin_lt, mut cin_rt, mut cin_ly) = (0u32, 1.0, 1.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_LEFT | MB_RIGHT, false, true, &mut cin_buttons, &mut cin_lt, &mut cin_rt, &mut cin_ly);
        assert_eq!((cin_buttons, cin_lt, cin_rt), (0, 1.0, 1.0));
    }

    /// [`store_of`], and whether the keys drive, as the start has it.
    pub(super) fn started(text: &str) -> LiveStore {
        let mut s = store_of(text, US_LETTERS);
        s.keyboard_driving = keyboard_driving_of(s.profile, &mut s.raw_text, &mut s.entries);
        s
    }

    /// The Native engine of 2.2.2 to 2.2.4 made a Classic file the player's own without saying whether the keys drive, and here they no longer did. Such a
    /// file says every line of Classic. One that says less never had the keys drive here, and is left at that.
    #[test]
    fn a_classic_file_the_native_engine_changed_goes_on_driving() {
        let drives = |text: &str| started(text).keyboard_driving;
        let native = CLASSIC_FILE.replace("look_behind = C", "look_behind = N").replace("keyboard_driving = 1\n", "").replace("profile = classic", "profile = custom");
        assert!(!native.contains("keyboard_driving"));
        assert!(drives(&native));
        assert!(started(&native).raw_text.contains("keyboard_driving = 1"), "and the file says so from then on");
        // As the player's keyboard has them, and with a control that has no key any more.
        assert!(drives(&native.replace("move_up = W", "move_up = Z").replace("walk = G", "walk = none")));
        assert!(drives("") && drives("profile = classic\n"));
        for own in ["profile = modern\n", "profile = custom\n", "profile = custom\njump = J\n", "move_up = Z\nmove_left = Q\n"] {
            assert!(!drives(own), "{own}");
        }
        assert!(!drives(&native.replace("horn = G\n", "")), "somebody took a line out: that is the player's file");
        assert!(!drives(&format!("{native}keyboard_driving = 0\n")), "what the file says is so");
    }

    /// Whoever turned it off has it off after an import of settings too, which may write every line of a layout.
    #[test]
    fn an_import_of_settings_leaves_whether_the_keys_drive() {
        let binds: Vec<_> = CLASSIC_PRESET.iter().filter(|(key, _)| CONTROLS.iter().any(|m| m.key == *key)).map(|(key, keys)| (*key, (*keys).to_owned())).collect();
        for (before, said, after) in [
            ("profile = classic\nkeyboard_driving = 0\n", None, false),
            ("profile = classic\n", None, true),
            ("profile = modern\n", None, false),
            ("profile = classic\n", Some(false), false),
            ("profile = modern\n", Some(true), true),
        ] {
            let mut s = started(before);
            import_into(&mut s, &ControlsImport { profile: Some(Profile::Custom), keyboard_driving: said, binds: binds.clone(), ..Default::default() });
            assert_eq!(started(&s.raw_text).keyboard_driving, after, "{before} {said:?}:\n{}", s.raw_text);
        }
    }

    /// A key changed in F1 is one of the pictures' keys at once, on foot and at the wheel: they are told with nobody's help. In a process of its own
    /// ([`a_changed_key_reaches_the_pictures`]), for the file and the pictures' keys are of the whole process.
    #[test]
    #[ignore = "run by the test below, alone in its process"]
    fn alone_a_changed_key_reaches_the_pictures() {
        use leonida_game::prompts::{change_keys, use_bound_keys, use_driving_keys};
        let start = (bound_keys(), driving_keys());
        assert!(use_bound_keys(start.0.clone()));
        use_driving_keys(start.1.clone());
        assert!(!change_keys(start.0.clone(), start.1.clone()), "those of the start");
        for (control, vk) in [("reload", b'K'), ("horn", b'N')] {
            let before = (bound_keys(), driving_keys());
            rebind_control(control, vk).unwrap();
            let now = (bound_keys(), driving_keys());
            assert!(now != before && now.0 != now.1, "{control}");
            assert!(!change_keys(now.0, now.1), "{control}: the pictures have other keys than the game");
        }
        assert!(change_keys(start.0, start.1), "and those of the start are others by now");
    }

    #[test]
    fn a_changed_key_reaches_the_pictures() {
        let ini = std::env::temp_dir().join(format!("leonida-pictures-{}.ini", std::process::id()));
        std::fs::write(&ini, "profile = classic\n").unwrap();
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--ignored", "modules::gameinput::mouse::tests::alone_a_changed_key_reaches_the_pictures"])
            .env("LEONIDA_CONTROLS_INI", &ini)
            .output()
            .unwrap();
        let _ = std::fs::remove_file(&ini);
        let (said, why) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        assert!(run.status.success() && said.contains("1 passed"), "{said}{why}");
    }

    /// What a caption of the title's says at the wheel is what the key does there: a caption's key, pressed by itself, presses the control it stands for.
    #[test]
    fn the_captions_at_the_wheel_name_the_keys_that_work_there() {
        use leonida_core::pad::PadControl as C;
        // In the order the title numbers its pad's controls.
        const CONTROLS: [(u8, C, u32); 8] = [
            (4, C::Y, Y), (5, C::B, B), (6, C::A, A), (7, C::X, X), (10, C::LeftStick, LEFT_STICK), (11, C::RightShoulder, RIGHT_SHOULDER), (9, C::LeftTrigger, 0), (12, C::RightTrigger, 0),
        ];
        let first = |keys: &[(C, Vec<u8>)], control: C| keys.iter().find(|(of, _)| *of == control).and_then(|(_, vks)| vks.first().copied());
        // The key a caption shows, none where it is the pad's own picture, and what it presses: the buttons, and either trigger.
        let caption = |cfg: &Bindings, at: Wheel, source: u8, control: C| {
            let caps = wheel_captions(cfg, at);
            // (The way out has the picture it has on foot: the movie shares that one.)
            let own = caps.driving_label(source).filter(|of| *of != 4).map(|of| if of == 6 && source == 6 && caps.is_literal(6) { leonida_game::prompts::LITERAL_A_SLOT } else { control });
            // (A picture for driving that no key is drawn into is the pad's own, but for the A of its own slot: there it is the one on foot.)
            match own {
                Some(leonida_game::prompts::LITERAL_A_SLOT) => first(&driving_keys_of(cfg), leonida_game::prompts::LITERAL_A_SLOT).or_else(|| first(&bound_keys_of(cfg), control)),
                Some(control) => first(&driving_keys_of(cfg), control),
                None => first(&bound_keys_of(cfg), control),
            }
        };
        let does = |cfg: &Bindings, at: Wheel, vk: u8| {
            let (keys, mb) = match vk {
                1 => (vec![], MB_LEFT), 2 => (vec![], MB_RIGHT), 4 => (vec![], MB_MIDDLE), 5 => (vec![], MB_X1), 6 => (vec![], MB_X2),
                0x10 => (vec![ks(0xA0)], 0), 0x11 => (vec![ks(0xA2)], 0), vk => (vec![ks(vk)], 0),
            };
            let cinematic = at == Wheel::Cinematic;
            let mut buttons = eval_buttons(cfg, &keys, mb, true, cinematic, false);
            let (mut lt, mut rt) = triggers_held(cfg, &keys, mb, true, false);
            let mut ly = 0.0;
            apply_driving_overrides(cfg, &keys, mb, false, cinematic, &mut buttons, &mut lt, &mut rt, &mut ly);
            (buttons, lt > 0.0, rt > 0.0)
        };
        let of = |text: &str| build_bindings(&parse_ini_text(text));
        let custom = "horn = N\nheadlights = J\nhandbrake = Mouse4\naim_key = Mouse1\nshoot_key = Mouse2\ncover = Shift, U\n";
        let layouts = [("classic", build_bindings(&preset_entries(Profile::Classic))), ("modern", of("")), ("custom", of(custom)), ("no handbrake", of("handbrake = none\nhorn = G\n"))];
        for (name, cfg) in &layouts {
            for at in [Wheel::Road, Wheel::Cinematic] {
                for (source, control, bit) in CONTROLS {
                    // Q is the radio at the wheel; the cinematic camera's clicks are its speeds. Without a key for the horn L3 has the picture on foot
                    // in that camera, whose key leans.
                    let known = at == Wheel::Cinematic && (control == C::RightShoulder || control == C::LeftStick && cfg.horn_vks.is_empty());
                    let Some(key) = caption(cfg, at, source, control) else {
                        // The horn and the lights, where they have no key: none is that button at the wheel, and none is named.
                        assert!(matches!(control, C::LeftStick | C::X), "{name}, {at:?}: {control:?} has no key");
                        assert!(first(&driving_keys_of(cfg), control).is_none());
                        continue;
                    };
                    let (buttons, lt, rt) = does(cfg, at, key);
                    let right = match control { C::LeftTrigger => lt, C::RightTrigger => rt, _ => buttons & bit != 0 };
                    assert!(right || known, "{name}, {at:?}: the caption of {control:?} says {}, which presses {buttons:#x}, {lt}, {rt}", vk_name(key));
                }
            }
        }
        // Classic, by its keys: the brake, the gas, the shot, the horn, the handbrake, back, the lights.
        let classic = &layouts[0].1;
        let says = |source, control| caption(classic, Wheel::Road, source, control).map(vk_name).unwrap_or_default();
        assert_eq!([says(9, C::LeftTrigger), says(12, C::RightTrigger), says(11, C::RightShoulder)], ["S", "W", "Mouse1"]);
        assert_eq!([says(10, C::LeftStick), says(6, C::A), says(5, C::B), says(7, C::X), says(4, C::Y)], ["G", "Space", "Backspace", "H", "F"]);
        // Modern has no key for the horn nor for the lights: the pad's own pictures, and not Ctrl, which leans, nor Space, the handbrake.
        let modern = &layouts[1].1;
        assert_eq!([(10, C::LeftStick), (7, C::X)].map(|(source, control)| caption(modern, Wheel::Road, source, control)), [None; 2]);
        assert_eq!([C::LeftStick, C::X].map(|control| first(&bound_keys_of(modern), control).map(vk_name)), [Some("Ctrl".into()), Some("Space".into())]);
        // Everywhere else they are those on foot.
        assert_eq!(wheel_captions(classic, Wheel::Elsewhere), leonida_game::prompts::KeyCapLayout::default());
    }

    #[test]
    fn driving_preserves_gas_brake_and_motorcycle_lean() {
        let cfg = default_bindings();
        let keys = [ks(b'W'), ks(0xA0)];
        let mut buttons = eval_buttons(&cfg, &keys, 0, true, false, false);
        let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &keys, 0, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!((lt, rt, ly), (0.0, 1.0, 1.0));
        assert_eq!(buttons & A, 0, "Shift lean should suppress on-foot A binding");
    }

    #[test]
    fn ctrl_goes_back_in_a_shop_menu_at_the_wheel_and_leans_on_the_road() {
        use crate::vehicle::Seat;
        let cfg = build_bindings(&preset_entries(Profile::Classic));
        let press = |shop: bool| {
            let driving = driving_controls(true, Seat::Driver, || shop);
            eval_buttons(&cfg, &[ks(0xA2)], 0, driving, false, false)
        };
        assert_eq!(press(true), B, "Ctrl is Back in the mod shop");
        assert_eq!(press(false), 0, "Ctrl only leans on the road");
        assert!(!driving_controls(false, Seat::Driver, || false));
        assert!(!driving_controls(true, Seat::Passenger, || false));
        assert!(!driving_controls(true, Seat::None, || false));
    }

    /// The phone at the wheel (#3849): Ctrl goes back and does not lean, W, S and the handbrake still drive, and
    /// Shift still leans. A Ctrl that is not Back leans on.
    #[test]
    fn ctrl_goes_back_in_the_phone_at_the_wheel() {
        let hold = |profile: Profile, keys: &[KeyState], phone: bool| {
            let cfg = build_bindings(&preset_entries(profile));
            let mut buttons = eval_buttons(&cfg, keys, 0, true, false, false);
            let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
            apply_driving_overrides(&cfg, keys, 0, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
            if phone {
                phone_overrides(&cfg, keys, &mut buttons, &mut ly);
            }
            (buttons, rt, ly)
        };
        let classic = |keys: &[KeyState], phone: bool| hold(Profile::Classic, keys, phone);
        assert_eq!(classic(&[ks(0xA2)], false), (0, 0.0, -1.0), "on the road Ctrl leans");
        assert_eq!(classic(&[ks(0xA2)], true), (B, 0.0, 0.0), "in the phone it goes back");
        assert_eq!(classic(&[ks(b'W'), ks(0xA2)], true), (B, 1.0, 0.0), "the gas stays");
        assert_eq!(classic(&[ks(0x20)], true), classic(&[ks(0x20)], false), "the handbrake stays");
        assert_eq!(classic(&[ks(0xA0)], true), (0, 0.0, 1.0), "Shift leans, and is no horn");
        assert_eq!(hold(Profile::Modern, &[ks(0xA2)], true), hold(Profile::Modern, &[ks(0xA2)], false));
    }

    /// The weapon or radio wheel at the wheel names its buttons by their keys on foot: Ctrl is B there and Shift L3, and nobody leans. The gas, the handbrake
    /// and the horn go on.
    #[test]
    fn under_an_open_wheel_shift_and_ctrl_press_their_buttons() {
        let hold = |profile: Profile, keys: &[KeyState], wheel: bool| {
            let cfg = build_bindings(&preset_entries(profile));
            let mut buttons = eval_buttons(&cfg, keys, 0, true, false, false);
            let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
            apply_driving_overrides(&cfg, keys, 0, wheel, false, &mut buttons, &mut lt, &mut rt, &mut ly);
            if wheel {
                wheel_overrides(&cfg, keys, &mut buttons, &mut ly);
            }
            (buttons, rt, ly)
        };
        let classic = |keys: &[KeyState], wheel: bool| hold(Profile::Classic, keys, wheel);
        assert_eq!([0xA2, 0xA3, 0xA0, 0xA1].map(|vk| classic(&[ks(vk)], true)), [(B, 0.0, 0.0), (B, 0.0, 0.0), (LEFT_STICK, 0.0, 0.0), (LEFT_STICK, 0.0, 0.0)]);
        assert_eq!([0xA2, 0xA0].map(|vk| classic(&[ks(vk)], false)), [(0, 0.0, -1.0), (0, 0.0, 1.0)], "on the road they lean");
        assert_eq!(classic(&[ks(b'W'), ks(0xA2)], true), (B, 1.0, 0.0), "the gas stays");
        assert_eq!([0x20, b'G', b'Q'].map(|vk| classic(&[ks(vk)], true)), [0x20, b'G', b'Q'].map(|vk| classic(&[ks(vk)], false)));
        // A key of the wheel's own stays that, whatever it is on foot.
        let mut cfg = build_bindings(&preset_entries(Profile::Classic));
        cfg.horn_vks = vec![0x10];
        let (mut buttons, mut ly) = (eval_buttons(&cfg, &[ks(0xA0)], 0, true, false, false), 1.0);
        wheel_overrides(&cfg, &[ks(0xA0)], &mut buttons, &mut ly);
        assert_eq!((buttons, ly), (LEFT_STICK, 0.0));
        assert_eq!([0xA0, 0xA2].map(|vk| hold(Profile::Modern, &[ks(vk)], true).0), [A, LEFT_STICK]);
    }

    #[test]
    fn ctrl_is_a_button_in_cinematic_camera_and_leans_otherwise() {
        let hold_with = |profile: Profile, keys: &[KeyState], cinematic: bool| {
            let cfg = build_bindings(&preset_entries(profile));
            let mut buttons = eval_buttons(&cfg, keys, 0, true, cinematic, false);
            let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
            apply_driving_overrides(&cfg, keys, 0, false, cinematic, &mut buttons, &mut lt, &mut rt, &mut ly);
            (buttons, ly)
        };
        let hold = |keys: &[KeyState], cinematic: bool| hold_with(Profile::Classic, keys, cinematic);
        assert_eq!(hold(&[ks(0xA2)], true), (B, 0.0), "held for Auto Drive, no lean");
        assert_eq!(hold(&[ks(0xA2)], false), (0, -1.0), "leans on the road");
        assert_eq!(hold(&[ks(0xA0)], true), (0, 1.0), "Shift still leans");
        // Modern: Ctrl is not B, so it is not what the title asks to hold.
        assert_eq!(hold_with(Profile::Modern, &[ks(0xA2)], true), (0, -1.0), "leans there too");
    }

    #[test]
    fn driving_handbrake_sends_a_normally_and_yields_to_x_in_cinematic_mode() {
        let mut cfg = default_bindings();
        cfg.buttons.push((b'G', X));
        let space = [ks(0x20)];
        // On foot: Space remains X.
        assert_eq!(eval_buttons(&cfg, &space, 0, false, false, false), X);
        // Normal driving: Space becomes A (Handbrake) and suppresses X.
        assert_eq!(eval_buttons(&cfg, &space, 0, true, false, false), A);
        // Normal driving with secondary X key held simultaneously: keeps both A and X.
        let space_and_g = [ks(0x20), ks(b'G')];
        assert_eq!(eval_buttons(&cfg, &space_and_g, 0, true, false, false), A | X);
        // Cinematic camera in vehicle: Space yields back to X (Enable Auto Drive).
        assert_eq!(eval_buttons(&cfg, &space, 0, true, true, false), X);
        // Mouse4 bound to handbrake: stays LB on foot, pulls pure handbrake (A) while driving.
        let mut mb_cfg = default_bindings();
        mb_cfg.handbrake_vk = 0x05;
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, false, false, false), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, true, false, false), A);
    }

    #[test]
    fn auto_center_mode_parses_all_aliases_and_normalizes_right_stick() {
        assert_eq!(AutoCenterMode::parse("auto"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("pc"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("0"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("off"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("1"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::parse("true"), Some(AutoCenterMode::On));
        // A saved 0 from before 2.1.1 moves to auto; off saved since stays.
        assert_eq!(AutoCenterMode::parse_saved("0"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse_saved("off"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse_saved(AutoCenterMode::Off.ini_value()), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse_saved("1"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::default(), AutoCenterMode::Auto);
        assert_eq!(AutoCenterMode::parse("invalid"), None);

        assert_eq!(normalize_unit_circle(1.0, 0.0), (1.0, 0.0));
        let (dx, dy) = normalize_unit_circle(1.0, 1.0);
        assert!((dx.hypot(dy) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn modern_default_flies_on_wasd_and_binds_no_drag_keys() {
        let b = build_bindings(&HashMap::new());
        assert_eq!(b.flight, build_bindings(&preset_entries(Profile::Classic)).flight);
        assert!(b.left_drag_vks.is_empty() && b.right_drag_vks.is_empty());
        // An explicitly selected Modern PC profile can omit its bindings.
        assert_eq!(infer_profile(&parse_ini_text("profile = modern\n")), Profile::Modern);
        let mut modern = HashMap::new();
        modern.insert("profile".to_owned(), "modern".to_owned());
        assert_eq!(with_preset_additions(&modern, Profile::Modern), modern);
    }

    #[test]
    fn classic_preset_flies_with_letter_keys_and_the_numpad() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        let f = &b.flight;
        // As the game's prompt says: the mouse buttons are the throttle, WASD the stick.
        assert_eq!(f.throttle_up, vec![0x01, 0x6B]);
        assert_eq!(f.throttle_down, vec![0x02, 0x6D]);
        assert_eq!(f.yaw_left, vec![b'Q', 0x67]);
        assert_eq!(f.yaw_right, vec![b'E', 0x69]);
        assert_eq!(f.pitch_down, vec![b'W', 0x68]);
        assert_eq!(f.pitch_up, vec![b'S', 0x65]);
        assert_eq!(f.roll_left, vec![b'A', 0x64]);
        assert_eq!(f.roll_right, vec![b'D', 0x66]);
        assert_eq!(f.fire, vec![0x20, 0x60]);
        assert_eq!(f.gear, vec![b'G']);
        // No key does two flight actions.
        let all: Vec<u8> = f.all().collect();
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(all.len(), unique.len(), "a key is bound to two flight actions: {all:?}");
        assert_eq!(b.left_drag_vks, vec![0x05]);
        assert_eq!(b.right_drag_vks, vec![b'R', 0x06]);
        for k in PRESET_ADDITIONS {
            assert!(CLASSIC_PRESET.iter().any(|&(n, _)| n == *k), "{k} is not in the preset");
            let meta = CONTROLS.iter().find(|m| m.key == *k).expect("a control");
            let preset = CLASSIC_PRESET.iter().find(|&&(n, _)| n == *k).map(|&(_, v)| v);
            if k.starts_with("flight_") {
                assert_eq!(Some(meta.default_text), preset, "{k}: flies on the Classic keys by default");
            } else {
                assert_eq!(meta.default_text, "none", "{k}: unbound by default");
            }
        }
    }

    #[test]
    fn a_classic_file_from_before_the_flight_keys_stays_classic_and_takes_them() {
        // The user's file: profile = classic with the layout as it shipped.
        let mut old = preset_entries(Profile::Classic);
        for k in PRESET_ADDITIONS {
            old.remove(*k);
        }
        old.insert("profile".to_owned(), "classic".to_owned());
        assert_eq!(infer_profile(&old), Profile::Classic);
        let filled = with_preset_additions(&old, Profile::Classic);
        assert_eq!(filled.get("flight_pitch_down").map(String::as_str), Some("W, NUM8"));
        assert_eq!(filled.get("left_stick_drag").map(String::as_str), Some("MOUSE4"));
        // Without the profile line, the old exact layout is Classic PC too.
        old.remove("profile");
        assert_eq!(infer_profile(&old), Profile::Classic);
        // An edited old binding is still Custom; additions are not forced on Custom.
        old.insert("jump".to_owned(), "J".to_owned());
        assert_eq!(infer_profile(&old), Profile::Custom);
        let custom = build_bindings(&with_preset_additions(&old, Profile::Custom));
        assert!(custom.left_drag_vks.is_empty() && custom.right_drag_vks.is_empty());
        // Its flight keys are the default ones (it names none).
        assert_eq!(custom.flight, build_bindings(&preset_entries(Profile::Classic)).flight);
        // A flight key the user cleared is respected (not refilled): Custom.
        let mut cleared = preset_entries(Profile::Classic);
        cleared.insert("profile".to_owned(), "classic".to_owned());
        cleared.insert("flight_pitch_down".to_owned(), "none".to_owned());
        assert_eq!(infer_profile(&cleared), Profile::Custom);
    }

    #[test]
    fn a_classic_file_from_2_1_0_moves_to_the_mouse_throttle_and_wasd_stick() {
        let mut old = preset_entries(Profile::Classic);
        for &(key, value) in CLASSIC_FLIGHT_210 {
            old.insert(key.into(), value.into());
        }
        old.insert("profile".into(), "classic".into());
        assert_eq!(infer_profile(&old), Profile::Classic);
        let mut text = old.iter().map(|(key, value)| format!("{key} = {value}\n")).collect::<String>();
        assert_eq!(load_profile(&mut text, &mut old), Profile::Classic);
        let f = build_bindings(&old).flight;
        assert_eq!(f.throttle_up, vec![0x01, 0x6B]);
        assert_eq!(f.pitch_down, vec![b'W', 0x68]);
        assert!(text.contains("flight_throttle_up = MOUSE1, NUMADD"), "{text}");
        // A 2.1.0 file with one flight key changed stays Custom, as written.
        let mut edited = preset_entries(Profile::Classic);
        for &(key, value) in CLASSIC_FLIGHT_210 {
            edited.insert(key.into(), value.into());
        }
        edited.insert("flight_gear".into(), "H".into());
        assert_eq!(infer_profile(&edited), Profile::Custom);
    }

    #[test]
    fn stock_classic_flight_bindings_upgrade_and_custom_bindings_stay() {
        let mut stock = preset_entries(Profile::Classic);
        for &(key, value) in PREVIOUS_CLASSIC_FLIGHT {
            stock.insert(key.into(), value.into());
        }
        stock.insert("profile".into(), "classic".into());

        let load = |entries: &mut HashMap<String, String>| {
            let mut text = entries.iter().map(|(key, value)| format!("{key} = {value}\n")).collect();
            load_profile(&mut text, entries)
        };
        let mut custom = stock.clone();
        custom.insert("flight_pitch_up".into(), "T".into());
        assert_eq!(load(&mut custom), Profile::Custom);
        assert_eq!(build_bindings(&custom).flight.pitch_up, vec![b'T']);

        let mut compact = stock.clone();
        compact.remove("flight_pitch_up");
        compact.insert("flightpitchup".into(), "T".into());
        assert_eq!(load(&mut compact), Profile::Custom);
        assert_eq!(build_bindings(&compact).flight.pitch_up, vec![b'T']);

        let mut older = stock.clone();
        older.insert("right_stick_drag".into(), "MOUSE5".into());
        assert_eq!(load(&mut older), Profile::Classic);
        assert_eq!(build_bindings(&older), build_bindings(&preset_entries(Profile::Classic)));

        assert_eq!(load(&mut stock), Profile::Classic);
        assert_eq!(build_bindings(&stock), build_bindings(&preset_entries(Profile::Classic)));
    }

    #[test]
    fn switching_to_modern_removes_flight_and_drag_keys() {
        let mut text = "sensitivity = 2.0\nflight_pitch_down = NUM8\nleft_stick_drag = MOUSE4\nprofile = classic\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        let parsed = parse_ini_text(&text);
        assert!(!parsed.contains_key("flight_pitch_down"));
        assert!(!parsed.contains_key("left_stick_drag"));
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.0"));
        apply_profile_to(&mut text, &mut entries, Profile::Classic);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed.get("flight_roll_right").map(String::as_str), Some("D, NUM6"));
        assert_eq!(infer_profile(&parsed), Profile::Classic);
    }

    fn fly(b: &Bindings, keys: &[KeyState], mb: u32) -> (u32, f32, f32, f32, f32) {
        let mut buttons = eval_flight_buttons(b, keys, mb, true);
        let (mut lt, mut rt) = (0.0, 0.0);
        let mut lx = 0.0;
        let mut ly = 0.0;
        apply_flight_overrides(b, keys, mb, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
        (buttons, lt, rt, lx, ly)
    }

    #[test]
    fn pilot_seat_keys_map_to_console_pad_flight_controls() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        // Pitch and roll stay independent of throttle.
        for vk in [b'W', 0x68] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 0.0, 1.0));
        }
        for vk in [b'S', 0x65] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 0.0, -1.0));
        }
        for vk in [b'A', 0x64] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, -1.0, 0.0));
        }
        for vk in [b'D', 0x66] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (0, 0.0, 0.0, 1.0, 0.0));
        }
        // Yaw sends the game's rudder buttons with the left stick centered.
        for vk in [b'Q', 0x67] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (X, 0.0, 0.0, 0.0, 0.0));
        }
        for vk in [b'E', 0x69] {
            assert_eq!(fly(&b, &[ks(vk)], 0), (B, 0.0, 0.0, 0.0, 0.0));
        }
        // Throttle: the left mouse button (as the game's prompt says) or Num+.
        assert_eq!(fly(&b, &[], MB_LEFT), (0, 0.0, 1.0, 0.0, 0.0));
        assert_eq!(fly(&b, &[ks(0x6B)], 0), (0, 0.0, 1.0, 0.0, 0.0));
        assert_eq!(fly(&b, &[], MB_RIGHT), (0, 1.0, 0.0, 0.0, 0.0));
        assert_eq!(fly(&b, &[ks(0x6D)], 0), (0, 1.0, 0.0, 0.0, 0.0));
        // Takeoff: hold the left button and pull up with S.
        assert_eq!(fly(&b, &[ks(b'S')], MB_LEFT), (0, 0.0, 1.0, 0.0, -1.0));
        assert_eq!(ijkl_right_stick(&[ks(b'S')], true, &b), (0.0, 0.0));
        // Helicopter: climb and pitch forward together.
        assert_eq!(fly(&b, &[ks(b'W')], MB_LEFT), (0, 0.0, 1.0, 0.0, 1.0));
        assert_eq!(fly(&b, &[ks(b'W')], MB_RIGHT), (0, 1.0, 0.0, 0.0, 1.0));
        // I / J / K / L are free for the camera while flying.
        assert_eq!(ijkl_right_stick(&[ks(b'I')], true, &b), (0.0, 1.0));
        // Space / Num0 fire (RB), it does not jump / handbrake (A).
        for vk in [0x20, 0x60] {
            assert_eq!(fly(&b, &[ks(vk)], 0).0, RIGHT_SHOULDER);
        }
        // G landing gear (L3), not walk.
        assert_eq!(fly(&b, &[ks(b'G')], 0).0, LEFT_STICK);
        // LMB / RMB keep RT / LT (the triggers mnk_pad sets are not cleared).
        let (mut buttons, mut lt, mut rt, mut lx, mut ly) = (0, 1.0, 1.0, 0.0, 0.0);
        apply_flight_overrides(&b, &[], MB_LEFT | MB_RIGHT, &mut buttons, &mut lt, &mut rt, &mut lx, &mut ly);
        assert_eq!((lt, rt), (1.0, 1.0));
        // Diagonals: nose up + roll right together.
        let (_, _, _, lx, ly) = fly(&b, &[ks(0x65), ks(0x66)], 0);
        assert_eq!((lx, ly), (1.0, -1.0));
        // The key and its numpad twin together do not double the stick.
        assert_eq!(fly(&b, &[ks(b'W'), ks(0x68)], 0).4, 1.0);
    }

    #[test]
    fn flight_keys_win_over_their_on_foot_button_and_free_move_keys_still_steer() {
        // Custom: Num8 also bound to D-pad Up, W left as a move key only.
        let b = build_bindings(&parse_ini_text(
            "dpad_up = NUM8\nflight_pitch_down = NUM8\nflight_yaw_left = Q\n",
        ));
        let (buttons, _, rt, _, ly) = fly(&b, &[ks(0x68)], 0);
        assert_eq!(buttons & UP, 0, "Num8 flies, it does not press D-pad Up");
        assert_eq!(ly, 1.0);
        assert_eq!(rt, 0.0);
        // Q is yaw (X), not cover (RB); W still pushes the left stick.
        assert_eq!(fly(&b, &[ks(b'Q')], 0).0, X);
        assert_eq!(fly(&b, &[ks(b'W')], 0).4, 1.0);
        // Off the pilot seat nothing changes: Num8 is D-pad Up, Q is cover.
        assert_eq!(eval_buttons(&b, &[ks(0x68)], 0, false, false, false), UP);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, false, false, false), RIGHT_SHOULDER);
    }

    #[test]
    fn flight_keys_accept_the_compact_spelling_of_upstream_pr_794() {
        let b = build_bindings(&parse_ini_text("FlightPitchDown = Num8\nflightyawleft = Q\nFlightFire = Mouse4, Space\nflightgear = G\n"));
        assert_eq!(b.flight.pitch_down, vec![0x68]);
        assert_eq!(b.flight.yaw_left, vec![b'Q']);
        assert_eq!(parse_vk("NumAdd"), Some(0x6B));
        assert_eq!(vk_name(0x6D), "NumSubtract");
        assert_eq!(b.flight.fire, vec![0x05, 0x20]);
        assert_eq!(b.flight.gear, vec![b'G']);
        // Flying with a fire key: Space does not also jump, and Mouse4 is not LB.
        assert_eq!(fly(&b, &[ks(0x20)], 0).0, RIGHT_SHOULDER);
        assert_eq!(fly(&b, &[], MB_X1).0, RIGHT_SHOULDER);
    }

    #[test]
    fn puzzle_drag_holds_its_place_and_turns_round_the_rim() {
        let range = 400.0;
        // 200 counts right: half a stick, held while the mouse rests.
        let p = drag_step((0.0, 0.0), 200.0, 0.0, range, false);
        assert!((p.0 - 0.5).abs() < 1e-6 && p.1 == 0.0);
        assert_eq!(drag_step(p, 0.0, 0.0, range, false), p);
        // Mouse up (negative counts) is stick up; invert_y flips it.
        assert!(drag_step((0.0, 0.0), 0.0, -400.0, range, false).1 > 0.99);
        assert!(drag_step((0.0, 0.0), 0.0, -400.0, range, true).1 < -0.99);
        // Pushed past the rim it stays on the unit circle and turns with the mouse.
        let rim = drag_step((0.0, 0.0), 4000.0, 0.0, range, false);
        assert!((rim.0 - 1.0).abs() < 1e-6);
        let turned = drag_step(rim, 0.0, -400.0, range, false);
        assert!((turned.0.hypot(turned.1) - 1.0).abs() < 1e-5);
        assert!(turned.1 > 0.5, "moving up at the right rim turns it upward");
        // Output: tiny drags rest, others clear the dead zone keeping the angle.
        assert_eq!(drag_output((0.01, 0.0)), (0.0, 0.0));
        let o = drag_output((0.1, 0.1));
        assert!((o.0 - o.1).abs() < 1e-6 && o.0.hypot(o.1) > DRAG_DEAD_ZONE);
        let full = drag_output((1.0, 0.0));
        assert!((full.0 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn puzzle_drag_recenters_on_release_and_starts_from_the_center() {
        let mut slot = None;
        assert!(advance_drag(&mut slot, true, 400.0, 0.0, 400.0, false).is_some());
        let held = advance_drag(&mut slot, true, 0.0, 0.0, 400.0, false).unwrap();
        assert!((held.0 - 1.0).abs() < 1e-5 && held.1 == 0.0, "held where the mouse left it");
        assert_eq!(advance_drag(&mut slot, false, 50.0, 0.0, 400.0, false), None);
        assert_eq!(slot, None);
        let again = advance_drag(&mut slot, true, 0.0, 0.0, 400.0, false);
        assert_eq!(again, Some((0.0, 0.0)), "a new hold starts centered");
    }

    #[test]
    fn side_buttons_bound_to_a_drag_do_not_press_lb_rb_or_show_in_prompts() {
        let b = build_bindings(&preset_entries(Profile::Classic));
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, true), 0);
        assert_eq!(eval_buttons(&b, &[], MB_X2, false, false, true), 0);
        use leonida_core::pad::PadControl as C;
        let bound = bound_keys_of(&b);
        assert!(!keys_of(&bound, C::LeftShoulder).contains(&0x05));
        assert!(!keys_of(&bound, C::RightShoulder).contains(&0x06));
        // Modern PC default: the side buttons are still LB / RB.
        let d = default_bindings();
        assert_eq!(eval_buttons(&d, &[], MB_X1, false, false, true), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&d, &[], MB_X2, false, false, true), RIGHT_SHOULDER);
    }

    #[test]
    fn raw_input_retarget_and_capture_ownership_policies() {
        // Null HWND never triggers registration; initial non-null HWND does.
        assert!(!needs_raw_input_registration(0, 0, false));
        assert!(!needs_raw_input_registration(0, 0, true));
        assert!(!needs_raw_input_registration(0x1000, 0, true));
        assert!(needs_raw_input_registration(0, 0x1000, false));
        assert!(needs_raw_input_registration(0, 0x1000, true));

        // Same HWND never re-registers even with `force_retarget = true`.
        assert!(!needs_raw_input_registration(0x1000, 0x1000, false));
        assert!(!needs_raw_input_registration(0x1000, 0x1000, true));

        // Distinct HWND only retargets when `force_retarget = true`.
        assert!(!needs_raw_input_registration(0x1000, 0x2000, false));
        assert!(needs_raw_input_registration(0x1000, 0x2000, true));

        // Active capture ownership requires `captured == true`, non-null HWND, and exact match.
        assert!(!active_capture_matches(false, 0, 0));
        assert!(!active_capture_matches(false, 0x2000, 0x2000));
        assert!(!active_capture_matches(true, 0, 0));
        assert!(!active_capture_matches(true, 0, 0x1000));
        assert!(!active_capture_matches(true, 0x2000, 0));
        assert!(active_capture_matches(true, 0x2000, 0x2000));
        assert!(!active_capture_matches(true, 0x2000, 0x1000));

        // Window focus ownership rejects null HWNDs and falls back to RAW_INPUT_HWND when released for F1/map.
        assert!(!owns_window_focus(0, 0, 0));
        assert!(!owns_window_focus(0x2000, 0x2000, 0));
        assert!(owns_window_focus(0x2000, 0x1000, 0x2000));
        assert!(!owns_window_focus(0x2000, 0x1000, 0x1000));
        assert!(owns_window_focus(0, 0, 0x1000));
        assert!(owns_window_focus(0, 0x2000, 0x2000));
        assert!(!owns_window_focus(0, 0x2000, 0x1000));
    }

    #[cfg(windows)]
    struct MockOsGuard;

    #[cfg(windows)]
    impl MockOsGuard {
        fn install() -> Self {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(MockOsState {
                register_result: true,
                raw_target: RawTarget::Unknown,
                register_hook: None,
                raw_mouse_delta: None,
                ops: Vec::new(),
                thread_cursor_counts: HashMap::new(),
                foreground: 0,
                pointer_over_client: true,
            });
            Self
        }

        fn set_register_result(ok: bool) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.register_result = ok;
            }
        }

        fn set_register_hook(hook: Option<RegisterHook>) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.register_hook = hook;
            }
        }

        fn set_raw_target(target: RawTarget) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.raw_target = target;
            }
        }

        fn set_foreground(hwnd: usize) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.foreground = hwnd;
            }
        }

        fn set_pointer_over_client(over: bool) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.pointer_over_client = over;
            }
        }

        fn set_raw_mouse_delta(delta: Option<(i32, i32)>) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(mock) = guard.as_mut() {
                mock.raw_mouse_delta = delta;
            }
        }

        fn take_ops() -> Vec<MockOsOp> {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_mut()
                .map(|mock| std::mem::take(&mut mock.ops))
                .unwrap_or_default()
        }

        fn thread_cursor_counts(tid: std::thread::ThreadId) -> (usize, usize) {
            let guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_ref()
                .and_then(|mock| mock.thread_cursor_counts.get(&tid).copied())
                .unwrap_or((0, 0))
        }
    }

    #[cfg(windows)]
    impl Drop for MockOsGuard {
        fn drop(&mut self) {
            let mut guard = MOCK_OS.lock().unwrap_or_else(|e| e.into_inner());
            *guard = None;
        }
    }

    #[cfg(windows)]
    struct CaptureStateReset {
        prev_presenter_handler: Option<leonida_gpu::WindowMessageHandler>,
        install_presenter: bool,
        captured: bool,
        raw_input_hwnd: usize,
        capture_hwnd: usize,
        thread_hidden_by_hwnd: usize,
        mnk_live_enabled: bool,
        rebind_capturing: bool,
        map_released: bool,
        menu_open: bool,
        menu_capture: u8,
        mouse_let_go: bool,
        mouse_buttons: u32,
        right_stick_mouse_active: bool,
        raw_dx: i32,
        raw_dy: i32,
        wheel_accum: i32,
    }

    /// F1's "What you play with" decides over the switch of `controls.ini` at each use: a gamepad alone keeps the mouse
    /// and the keyboard out, and they are back as they were with another choice.
    #[test]
    fn what_you_play_with_is_asked_at_each_use() {
        for (said, mode) in [
            (None, ControlsMode::Auto),
            (Some("auto"), ControlsMode::Auto),
            (Some(" MNK "), ControlsMode::Mnk),
            (Some("keyboard"), ControlsMode::Mnk),
            (Some("pad"), ControlsMode::Pad),
            (Some("Controller"), ControlsMode::Pad),
        ] {
            assert!(controls_mode_of(said) == mode, "{said:?}");
            for switch in [false, true] {
                assert_eq!(plays_with_mouse(mode, switch), switch && mode != ControlsMode::Pad, "{said:?} {switch}");
            }
        }
    }

    #[cfg(windows)]
    impl CaptureStateReset {
        fn save_and_reset(install_presenter: bool) -> Self {
            let _ = mnk_enabled();
            let prev_presenter_handler = if install_presenter {
                leonida_gpu::on_presenter_message(Some(handle_window_message))
            } else {
                None
            };
            let saved = Self {
                prev_presenter_handler,
                install_presenter,
                captured: CAPTURED.load(Ordering::Relaxed),
                raw_input_hwnd: raw_input_hwnd(),
                capture_hwnd: CAPTURE_HWND.load(Ordering::Relaxed),
                thread_hidden_by_hwnd: thread_hidden_by_hwnd(),
                mnk_live_enabled: MNK_LIVE_ENABLED.load(Ordering::Relaxed),
                rebind_capturing: REBIND_CAPTURING.load(Ordering::Relaxed),
                map_released: MAP_RELEASED.load(Ordering::Relaxed),
                menu_open: crate::settings::is_open(),
                menu_capture: MENU_CAPTURE.load(Ordering::Relaxed),
                mouse_let_go: MOUSE_LET_GO.load(Ordering::Relaxed),
                mouse_buttons: MOUSE_BUTTONS.load(Ordering::Relaxed),
                right_stick_mouse_active: RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed),
                raw_dx: RAW_DX.load(Ordering::Relaxed),
                raw_dy: RAW_DY.load(Ordering::Relaxed),
                wheel_accum: WHEEL_ACCUM.load(Ordering::Relaxed),
            };
            MNK_LIVE_ENABLED.store(true, Ordering::Relaxed);
            REBIND_CAPTURING.store(false, Ordering::Relaxed);
            MAP_RELEASED.store(false, Ordering::Relaxed);
            crate::settings::set_menu_open_for_test(false);
            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
            MOUSE_LET_GO.store(false, Ordering::Relaxed);
            CAPTURED.store(false, Ordering::Relaxed);
            *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner()) = 0;
            CAPTURE_HWND.store(0, Ordering::Relaxed);
            set_thread_hidden_by_hwnd_for_test(0);
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
            RAW_DX.store(0, Ordering::Relaxed);
            RAW_DY.store(0, Ordering::Relaxed);
            WHEEL_ACCUM.store(0, Ordering::Relaxed);
            saved
        }
    }

    #[cfg(windows)]
    impl Drop for CaptureStateReset {
        fn drop(&mut self) {
            if self.install_presenter {
                let _ = leonida_gpu::on_presenter_message(self.prev_presenter_handler);
            }
            CAPTURED.store(self.captured, Ordering::Relaxed);
            *RAW_INPUT_HWND.lock().unwrap_or_else(|e| e.into_inner()) = self.raw_input_hwnd;
            CAPTURE_HWND.store(self.capture_hwnd, Ordering::Relaxed);
            set_thread_hidden_by_hwnd_for_test(self.thread_hidden_by_hwnd);
            MNK_LIVE_ENABLED.store(self.mnk_live_enabled, Ordering::Relaxed);
            REBIND_CAPTURING.store(self.rebind_capturing, Ordering::Relaxed);
            MAP_RELEASED.store(self.map_released, Ordering::Relaxed);
            crate::settings::set_menu_open_for_test(self.menu_open);
            MENU_CAPTURE.store(self.menu_capture, Ordering::Relaxed);
            MOUSE_LET_GO.store(self.mouse_let_go, Ordering::Relaxed);
            MOUSE_BUTTONS.store(self.mouse_buttons, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(self.right_stick_mouse_active, Ordering::Relaxed);
            // (A focus message has the store follow this PC's own keyboard: the other tests are on a US one.)
            store().lock().unwrap_or_else(|e| e.into_inner()).has_keyboard(US_LETTERS);
            RAW_DX.store(self.raw_dx, Ordering::Relaxed);
            RAW_DY.store(self.raw_dy, Ordering::Relaxed);
            WHEEL_ACCUM.store(self.wheel_accum, Ordering::Relaxed);
        }
    }

    #[test]
    fn controls_candidates_add_the_data_folder_last_and_each_place_once() {
        let bin = PathBuf::from("/leonida/bin/controls.ini");
        let got = controls_candidates(
            vec![
                PathBuf::from("/leonida/controls.ini"),
                bin.clone(),
                bin.clone(),
            ],
            std::path::Path::new("/data/7952987A/settings.ini"),
        );
        assert_eq!(
            got,
            vec![
                PathBuf::from("/leonida/controls.ini"),
                bin,
                PathBuf::from("/data/7952987A/controls.ini"),
            ]
        );
    }

    #[test]
    fn controls_candidates_take_a_folder_once_whatever_its_case_or_slashes() {
        let got = controls_candidates(
            vec![
                PathBuf::from(r"C:\Games\Leonida\controls.ini"),
                PathBuf::from(r"c:\games\leonida\CONTROLS.INI"),
                PathBuf::from("c:/Games/Leonida/controls.ini"),
            ],
            std::path::Path::new(r"C:\GAMES\LEONIDA\settings.ini"),
        );
        // The first spelling met is the one kept.
        assert_eq!(got, vec![PathBuf::from(r"C:\Games\Leonida\controls.ini")]);
    }

    #[test]
    fn first_controls_takes_the_first_readable_file_even_when_empty() {
        let root = std::env::temp_dir().join(format!("leonida-controls-first-{}", std::process::id()));
        let (high, data) = (root.join("leonida"), root.join("data").join("7952987A"));
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        let missing = root.join("bin").join("controls.ini");
        std::fs::write(data.join("controls.ini"), "sensitivity=2.5\n").unwrap();

        // Only the title's data folder has one: it is loaded, its keys read.
        let order = [
            missing.clone(),
            high.join("controls.ini"),
            data.join("controls.ini"),
        ];
        let (found, tried) = first_controls(&order);
        let (path, text) = found.unwrap();
        assert_eq!(path, data.join("controls.ini"));
        assert_eq!(
            parse_ini_text(&text).get("sensitivity").map(String::as_str),
            Some("2.5")
        );
        assert_eq!(tried.len(), 3);

        // An empty file earlier in the order wins: loaded (no warning), no keys.
        std::fs::write(high.join("controls.ini"), "").unwrap();
        let (found, tried) = first_controls(&order);
        let (path, text) = found.unwrap();
        assert_eq!(path, high.join("controls.ini"));
        assert!(parse_ini_text(&text).is_empty());
        assert_eq!(tried.len(), 2);

        // None anywhere: nothing loaded, every place tried.
        let none = [missing.clone(), root.join("nowhere").join("controls.ini")];
        assert_eq!(
            first_controls(&none),
            (None, none.iter().map(|p| p.display().to_string()).collect())
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn controls_candidates_skip_a_settings_file_with_no_folder() {
        let got = controls_candidates(
            vec![PathBuf::from("controls.ini")],
            std::path::Path::new("settings.ini"),
        );
        assert_eq!(got, vec![PathBuf::from("controls.ini")]);
    }

    #[cfg(windows)]
    #[test]
    fn the_game_window_always_sets_its_cursor_with_mouse_and_keyboard_on() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        // The arrow over a menu goes by the device used last: no pad of the hub's tests meanwhile, nor one from before.
        let _alone = super::super::trainer_chord_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        super::super::note_input(super::super::LastInput::KeyboardMouse, "test");

        const TEST_RAW: usize = 0x1003;
        let hwnd = TEST_RAW as windows_sys::Win32::Foundation::HWND;
        let client = wm::HTCLIENT as isize;
        use ClientCursor::{Arrow, Hidden};
        // The shapes set, each answered (consumed) here.
        let set_cursor = |lparam: isize| -> Vec<ClientCursor> {
            let answered = handle_window_message(hwnd, wm::WM_SETCURSOR, TEST_RAW, lparam);
            let shapes: Vec<_> = MockOsGuard::take_ops()
                .into_iter()
                .filter_map(|op| match op {
                    MockOsOp::SetCursor(shape) => Some(shape),
                    _ => None,
                })
                .collect();
            assert_eq!(answered, !shapes.is_empty());
            shapes
        };
        MockOsGuard::set_foreground(TEST_RAW);
        assert!(mnk_enabled());

        // Never captured (a pad player, or before the first click): no cursor,
        // never the shape the title's class leaves (the busy one of the start).
        assert!(!mouse_captured());
        assert_eq!(set_cursor(client), [Hidden]);
        // The borders and title bar stay the title's.
        assert!(set_cursor(wm::HTCAPTION as isize).is_empty());

        // Captured for the camera: none either.
        assert!(set_capture(hwnd, true));
        let _ = MockOsGuard::take_ops();
        assert_eq!(set_cursor(client), [Hidden]);

        // F6 lets the mouse go: the arrow, until the capture is taken again.
        assert!(handle_window_message(hwnd, wm::WM_KEYDOWN, 0x75, 0));
        assert!(!mouse_captured());
        assert_eq!(set_cursor(client), [Arrow]);
        assert!(handle_window_message(hwnd, wm::WM_KEYDOWN, 0x75, 0));
        assert!(mouse_captured());
        assert_eq!(set_cursor(client), [Hidden]);
        // Let go otherwise (focus lost, map closed...): none again.
        assert!(!set_capture(hwnd, false));
        let _ = MockOsGuard::take_ops();
        assert_eq!(set_cursor(client), [Hidden]);

        // The settings menu takes the mouse: the arrow.
        crate::settings::set_menu_open_for_test(true);
        assert_eq!(set_cursor(client), [Arrow]);
        crate::settings::set_menu_open_for_test(false);

        // Another window in front: the arrow over ours.
        MockOsGuard::set_foreground(0x2222);
        assert_eq!(set_cursor(client), [Arrow]);

        // Pad only (mouse and keyboard off): none in front, the arrow for the menu.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        MockOsGuard::set_foreground(TEST_RAW);
        assert_eq!(set_cursor(client), [Hidden]);
        crate::settings::set_menu_open_for_test(true);
        assert_eq!(set_cursor(client), [Arrow]);
        crate::settings::set_menu_open_for_test(false);
    }

    #[cfg(windows)]
    #[test]
    fn f1_releases_mouse_capture_and_it_comes_back_on_close() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const TEST_RAW: usize = 0x1001;
        let hwnd = TEST_RAW as windows_sys::Win32::Foundation::HWND;
        assert!(set_capture(hwnd, true));
        // F3 (the panel's key) leaves it.
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x72, 0));
        assert!(mouse_captured());
        // F1 comes as a plain key down.
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x70, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F1_PENDING);
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);
    }

    #[cfg(windows)]
    #[test]
    fn f1_releases_mouse_capture_without_releasing_on_other_syskeys() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const TEST_RAW: usize = 0x1001;
        let hwnd = TEST_RAW as windows_sys::Win32::Foundation::HWND;
        assert!(set_capture(hwnd, true));

        // A system key (VK_MENU / Alt, F10) must leave capture intact.
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x12, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x79, 0));
        assert!(mouse_captured());

        // F1 releases capture and arms the handoff.
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x70, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F1_PENDING);

        // Mouse motion before the 8 ms poll thread opens the menu must not re-capture early.
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Once the menu opens, the handoff promotes to MENU_CAP_OPEN while staying released.
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        // Closing the menu by any route restores mouse capture on the next mouse event.
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        // If capture was already off before F1 (e.g. F6), opening/closing does not hijack it.
        assert!(!set_capture(hwnd, false));
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x70, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Losing focus while the menu is open cancels pending re-capture.
        assert!(set_capture(hwnd, true));
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x70, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd, wm::WM_KILLFOCUS, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
    }

    #[cfg(windows)]
    #[test]
    fn presenter_hwnd_captures_retargets_raw_input_and_handles_f1_focus_and_teardown() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(true);

        const TITLE_RAW: usize = 0x1001;
        const PRESENTER_RAW: usize = 0x2002;
        const NEXT_PRESENTER_RAW: usize = 0x3003;
        let title_hwnd = TITLE_RAW as windows_sys::Win32::Foundation::HWND;
        let presenter_hwnd = PRESENTER_RAW as windows_sys::Win32::Foundation::HWND;
        let next_presenter_hwnd = NEXT_PRESENTER_RAW as windows_sys::Win32::Foundation::HWND;

        // (a) Initial title HWND registration (plus failed registration does not latch).
        MockOsGuard::set_register_result(false);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert_eq!(raw_input_hwnd(), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(TITLE_RAW)]);

        MockOsGuard::set_register_result(true);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(TITLE_RAW)]);

        // Passive mouse move on presenter does not steal Raw Input before focus/click.
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        assert!(MockOsGuard::take_ops().is_empty());

        // (b) Clicking PRESENTER_HWND captures on PRESENTER_HWND and retargets Raw Input.
        assert!(leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![
                MockOsOp::RegisterRaw(PRESENTER_RAW),
                MockOsOp::ClipCenter(PRESENTER_RAW),
                MockOsOp::HideCursor,
            ]
        );

        // Subsequent click while captured on PRESENTER_HWND records MB_LEFT without re-capturing.
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert_ne!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONUP,
            0,
            0,
        ));
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert!(MockOsGuard::take_ops().is_empty());

        // (c) Background TITLE_HWND focus loss, deactivation, resize, or teardown must NOT
        // release PRESENTER_HWND's capture or wipe PRESENTER_HWND's Raw Input target.
        assert!(!handle_window_message(title_hwnd, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_ACTIVATE, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_SIZE, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_DESTROY, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_NCDESTROY, 0, 0));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert!(MockOsGuard::take_ops().is_empty());

        // (d) VK_F1 on PRESENTER_HWND releases and re-acquires after menu close.
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_KEYDOWN,
            0x70,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(raw_input_hwnd(), PRESENTER_RAW);
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F1_PENDING);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        crate::settings::set_menu_open_for_test(true);
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        // Background TITLE_HWND focus loss while the F1 menu is open on PRESENTER_HWND must
        // preserve MENU_CAPTURE, and a stray TITLE_HWND mouse move after close cannot
        // steal recapture from PRESENTER_HWND.
        assert!(!handle_window_message(title_hwnd, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(title_hwnd, wm::WM_ACTIVATE, 0, 0));
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(title_hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);
        assert!(MockOsGuard::take_ops().is_empty());

        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::ClipCenter(PRESENTER_RAW), MockOsOp::HideCursor]
        );

        // (e) WM_KILLFOCUS on PRESENTER_HWND releases capture.
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_KILLFOCUS,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        // (f) WM_DESTROY / WM_NCDESTROY on PRESENTER_HWND releases capture AND clears
        // RAW_INPUT_HWND to 0 so a new presenter HWND re-registers cleanly.
        assert!(leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), PRESENTER_RAW);
        let _ = MockOsGuard::take_ops();

        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_DESTROY,
            0,
            0,
        ));
        assert!(!leonida_gpu::dispatch_presenter_message(
            presenter_hwnd,
            wm::WM_NCDESTROY,
            0,
            0,
        ));
        assert!(!mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), 0);
        assert_eq!(raw_input_hwnd(), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );

        assert!(!leonida_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_MOUSEMOVE,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(NEXT_PRESENTER_RAW)]
        );

        // WM_SETFOCUS retargets Raw Input, and clicking a new foreground window on the
        // same thread hands off cursor hide ownership without double-hiding.
        assert!(handle_window_message(title_hwnd, wm::WM_LBUTTONDOWN, 1, 0));
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), TITLE_RAW);
        assert_eq!(raw_input_hwnd(), TITLE_RAW);
        let _ = MockOsGuard::take_ops();

        assert!(!leonida_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_SETFOCUS,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(NEXT_PRESENTER_RAW)]
        );

        assert!(leonida_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_LBUTTONDOWN,
            1,
            0,
        ));
        assert!(mouse_captured());
        assert_eq!(CAPTURE_HWND.load(Ordering::Acquire), NEXT_PRESENTER_RAW);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::ClipCenter(NEXT_PRESENTER_RAW)]
        );

        // WM_DESTROY clears RAW_INPUT_HWND even when MNK is temporarily disabled.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        assert!(!leonida_gpu::dispatch_presenter_message(
            next_presenter_hwnd,
            wm::WM_DESTROY,
            0,
            0,
        ));
        assert_eq!(raw_input_hwnd(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn per_thread_cursor_balances_across_thread_transfer_release_and_same_thread_retarget() {
        use std::sync::mpsc::sync_channel;
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x1101;
        const HWND_B: usize = 0x2202;

        enum Step {
            Capture(usize),
            Message(usize, u32),
            Release(usize),
            Quit,
        }

        std::thread::scope(|scope| {
            let (cmd_a_tx, cmd_a_rx) = sync_channel::<Step>(0);
            let (ack_a_tx, ack_a_rx) = sync_channel::<usize>(0);
            let (cmd_b_tx, cmd_b_rx) = sync_channel::<Step>(0);
            let (ack_b_tx, ack_b_rx) = sync_channel::<usize>(0);

            let handle_a = scope.spawn(move || {
                while let Ok(step) = cmd_a_rx.recv() {
                    match step {
                        Step::Capture(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(handle_window_message(h, wm::WM_LBUTTONDOWN, 1, 0));
                        }
                        Step::Message(raw, msg) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            let _ = handle_window_message(h, msg, 0, 0);
                        }
                        Step::Release(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(!set_capture(h, false));
                        }
                        Step::Quit => break,
                    }
                    ack_a_tx.send(thread_hidden_by_hwnd()).unwrap();
                }
            });

            let handle_b = scope.spawn(move || {
                while let Ok(step) = cmd_b_rx.recv() {
                    match step {
                        Step::Capture(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(handle_window_message(h, wm::WM_LBUTTONDOWN, 1, 0));
                        }
                        Step::Message(raw, msg) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            let _ = handle_window_message(h, msg, 0, 0);
                        }
                        Step::Release(raw) => {
                            let h = raw as windows_sys::Win32::Foundation::HWND;
                            assert!(!set_capture(h, false));
                        }
                        Step::Quit => break,
                    }
                    ack_b_tx.send(thread_hidden_by_hwnd()).unwrap();
                }
            });

            let tid_a = handle_a.thread().id();
            let tid_b = handle_b.thread().id();

            // 1. Thread A acquires capture for hwnd_a (hides cursor once on A).
            cmd_a_tx.send(Step::Capture(HWND_A)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), HWND_A);
            assert!(owns_capture(HWND_A));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 0));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (0, 0));
            let _ = MockOsGuard::take_ops();

            // 2. Thread B transfers capture to hwnd_b: hides cursor once on B and posts WM_NULL to hwnd_a.
            cmd_b_tx.send(Step::Capture(HWND_B)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), HWND_B);
            assert!(owns_capture(HWND_B));
            assert!(!owns_capture(HWND_A));
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![
                    MockOsOp::RegisterRaw(HWND_B),
                    MockOsOp::ClipCenter(HWND_B),
                    MockOsOp::HideCursor,
                    MockOsOp::PostCursorSync(HWND_A),
                ]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 0));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 0));

            // 3. Thread A processes WM_NULL and reconciles ShowCursor back to balanced (1 == 1).
            cmd_a_tx.send(Step::Message(HWND_A, wm::WM_NULL)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), 0);
            assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::ShowCursor]);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (1, 1));
            assert!(owns_capture(HWND_B));
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 0));

            // 4. Thread B releases capture on focus loss and balances ShowCursor back to (1 == 1).
            cmd_b_tx.send(Step::Message(HWND_B, wm::WM_KILLFOCUS)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), 0);
            assert!(!mouse_captured());
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 1));

            // 5. Cross-thread release: Thread A captures hwnd_a, Thread B releases hwnd_a,
            //    emitting PostCursorSync(HWND_A) without corrupting B's ShowCursor count.
            cmd_a_tx.send(Step::Capture(HWND_A)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), HWND_A);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (2, 1));
            let _ = MockOsGuard::take_ops();

            cmd_b_tx.send(Step::Release(HWND_A)).unwrap();
            assert_eq!(ack_b_rx.recv().unwrap(), 0);
            assert!(!mouse_captured());
            assert_eq!(
                MockOsGuard::take_ops(),
                vec![MockOsOp::Unclip, MockOsOp::PostCursorSync(HWND_A)]
            );
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_b), (1, 1));

            cmd_a_tx.send(Step::Message(HWND_A, wm::WM_NULL)).unwrap();
            assert_eq!(ack_a_rx.recv().unwrap(), 0);
            assert_eq!(MockOsGuard::thread_cursor_counts(tid_a), (2, 2));

            cmd_a_tx.send(Step::Quit).unwrap();
            cmd_b_tx.send(Step::Quit).unwrap();
        });

        // 6. Same-thread transfer hwnd_a -> hwnd_b does NOT double-hide and does NOT unhide
        //    on stray messages for hwnd_a while hwnd_b holds capture.
        let tid_main = std::thread::current().id();
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;
        let _ = MockOsGuard::take_ops();

        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        let _ = MockOsGuard::take_ops();

        assert!(handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(owns_capture(HWND_B));
        assert!(!owns_capture(HWND_A));
        assert_eq!(thread_hidden_by_hwnd(), HWND_B);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(HWND_B), MockOsOp::ClipCenter(HWND_B)]
        );

        // Stray messages on hwnd_a on the same thread must not unhide hwnd_b's cursor.
        assert!(!handle_window_message(hwnd_a, wm::WM_NULL, 0, 0));
        assert!(!handle_window_message(hwnd_a, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd_a, wm::WM_KILLFOCUS, 0, 0));
        assert!(owns_capture(HWND_B));
        assert_eq!(thread_hidden_by_hwnd(), HWND_B);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 0));
        assert!(MockOsGuard::take_ops().is_empty());

        assert!(!handle_window_message(hwnd_b, wm::WM_KILLFOCUS, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(MockOsGuard::thread_cursor_counts(tid_main), (1, 1));
    }

    #[cfg(windows)]
    #[test]
    fn raw_input_hwnd_serializes_concurrent_registrations_and_teardowns() {
        use std::sync::Barrier;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let overlap_violations = Arc::new(AtomicUsize::new(0));
        let call_seq = Arc::new(AtomicUsize::new(0));
        let os_registered = Arc::new(AtomicUsize::new(0));

        {
            let in_flight = Arc::clone(&in_flight);
            let max_in_flight = Arc::clone(&max_in_flight);
            let overlap_violations = Arc::clone(&overlap_violations);
            let call_seq = Arc::clone(&call_seq);
            let os_registered = Arc::clone(&os_registered);
            MockOsGuard::set_register_hook(Some(Arc::new(move |hwnd| {
                let active = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                max_in_flight.fetch_max(active, Ordering::SeqCst);
                if active != 1 {
                    overlap_violations.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::yield_now();
                let seq = call_seq.fetch_add(1, Ordering::SeqCst);
                let ok = (seq + hwnd) % 3 != 1;
                if ok {
                    os_registered.store(hwnd, Ordering::SeqCst);
                }
                in_flight.fetch_sub(1, Ordering::SeqCst);
                ok
            })));
        }

        // Null HWND never enters OS registration or mutates tracked state.
        assert!(!register_raw_mouse_for(0));
        assert!(!clear_raw_input_hwnd(0));
        assert_eq!(call_seq.load(Ordering::SeqCst), 0);

        const HWNDS: [usize; 4] = [0x4101, 0x4202, 0x4303, 0x4404];
        let barrier = Barrier::new(HWNDS.len());

        // Phase 1: concurrent register_raw_mouse_for + clear_raw_input_hwnd across 4 threads.
        std::thread::scope(|scope| {
            for (idx, &my_hwnd) in HWNDS.iter().enumerate() {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for step in 0..96usize {
                        let candidate = HWNDS[(idx + step) % HWNDS.len()];
                        if step % 3 == 2 {
                            let _ = clear_raw_input_hwnd(candidate);
                        } else {
                            let _ = register_raw_mouse_for(my_hwnd);
                        }
                    }
                });
            }
        });

        assert_eq!(overlap_violations.load(Ordering::SeqCst), 0);
        assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
        let tracked_after_mixed = raw_input_hwnd();
        assert!(
            tracked_after_mixed == 0
                || tracked_after_mixed == os_registered.load(Ordering::SeqCst)
        );

        // Phase 2: concurrent register_raw_mouse_for without clears must converge to the
        // exact last successful OS registration target.
        std::thread::scope(|scope| {
            for &my_hwnd in &HWNDS {
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    for _ in 0..64 {
                        let _ = register_raw_mouse_for(my_hwnd);
                    }
                });
            }
        });

        assert_eq!(overlap_violations.load(Ordering::SeqCst), 0);
        assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
        let final_os_target = os_registered.load(Ordering::SeqCst);
        assert_ne!(final_os_target, 0);
        assert_eq!(raw_input_hwnd(), final_os_target);

        // Phase 3: clearing a non-owning HWND preserves the tracked target; clearing the
        // active target resets it to 0.
        let non_owner = HWNDS
            .into_iter()
            .find(|&h| h != final_os_target)
            .unwrap();
        assert!(!clear_raw_input_hwnd(non_owner));
        assert_eq!(raw_input_hwnd(), final_os_target);
        assert!(clear_raw_input_hwnd(final_os_target));
        assert_eq!(raw_input_hwnd(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn failed_raw_input_retarget_preserves_prior_capture_and_wm_input_ignores_non_owner() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x5101;
        const HWND_B: usize = 0x5202;
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;

        // hwnd_a acquires capture cleanly.
        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert!(!owns_capture(HWND_B));
        assert_eq!(raw_input_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        let _ = MockOsGuard::take_ops();

        // Simulate RegisterRawInputDevices failing when attempting to transfer to hwnd_b.
        MockOsGuard::set_register_result(false);
        assert!(!set_capture(std::ptr::null_mut(), true));
        assert!(!set_capture(hwnd_b, true));
        // WM_LBUTTONDOWN on hwnd_b must NOT swallow the click or latch MB_LEFT on failure.
        assert!(!handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));

        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert!(!owns_capture(HWND_B));
        assert_eq!(capture_hwnd(), HWND_A);
        assert_eq!(raw_input_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert_eq!(MOUSE_BUTTONS.load(Ordering::Relaxed) & MB_LEFT, 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::RegisterRaw(HWND_B), MockOsOp::RegisterRaw(HWND_B)]
        );

        // WM_INPUT arriving on non-owner hwnd_b (or null HWND) is ignored while hwnd_a owns capture.
        MockOsGuard::set_raw_mouse_delta(Some((18, -11)));
        RAW_DX.store(0, Ordering::Relaxed);
        RAW_DY.store(0, Ordering::Relaxed);

        assert!(!handle_window_message(hwnd_b, wm::WM_INPUT, 0, 0xCAFE));
        assert!(!handle_window_message(
            std::ptr::null_mut(),
            wm::WM_INPUT,
            0,
            0xCAFE,
        ));
        assert_eq!(RAW_DX.load(Ordering::Relaxed), 0);
        assert_eq!(RAW_DY.load(Ordering::Relaxed), 0);

        // WM_INPUT arriving on owning hwnd_a accumulates relative motion normally.
        assert!(!handle_window_message(hwnd_a, wm::WM_INPUT, 0, 0xCAFE));
        assert_eq!(RAW_DX.load(Ordering::Relaxed), 18);
        assert_eq!(RAW_DY.load(Ordering::Relaxed), -11);

        // Also verify uncaptured click when RegisterRawInputDevices fails falls through unhandled.
        assert!(!set_capture(hwnd_a, false));
        let _ = MockOsGuard::take_ops();
        assert!(!handle_window_message(hwnd_b, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(!mouse_captured());
        assert_eq!(capture_hwnd(), 0);
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::RegisterRaw(HWND_B)]);
    }

    #[test]
    fn raw_motion_another_component_keeps_asking_for_is_left_with_it() {
        let watch = RawWatch::new();
        assert!(watch.due(RAW_LOOK_US));
        assert!(!watch.due(RAW_LOOK_US + 1), "one look a second");
        assert!(watch.due(2 * RAW_LOOK_US));

        // Ours: nothing to take.
        assert!(!watch.takes_back(true) && !watch.takes_back(true));
        // Lost now and then: taken back each time, two looks that find it ours forget the last.
        for _ in 0..5 {
            assert!(watch.takes_back(false));
            assert!(!watch.takes_back(true) && !watch.takes_back(true));
        }
        // Lost again at every look: the third take is the last, until the window comes to the front.
        for round in 0..2 {
            for _ in 0..RAW_TAKES {
                assert!(watch.takes_back(false), "round {round}");
            }
            assert!(!watch.takes_back(false) && !watch.takes_back(false));
            // One look that finds it ours is not enough to begin again.
            assert!(!watch.takes_back(true) && !watch.takes_back(false));
            watch.forget();
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_mouse_is_found_among_a_process_s_raw_registrations() {
        let pad = (0x01, 0x05, 0x900);
        assert_eq!(raw_target_in([].into_iter()), RawTarget::Nobody);
        assert_eq!(raw_target_in([pad].into_iter()), RawTarget::Nobody);
        assert_eq!(raw_target_in([pad, (0x01, 0x02, 0x700)].into_iter()), RawTarget::Window(0x700));
        assert_eq!(raw_target_in([(0x01, 0x02, 0)].into_iter()), RawTarget::Focused);
        assert!(RawTarget::Window(0x700).reaches(0x700) && !RawTarget::Window(0x700).reaches(0x800));
        assert!(RawTarget::Unknown.reaches(0x800) && RawTarget::Focused.reaches(0x800));
        assert!(!RawTarget::Nobody.reaches(0x800));
    }

    #[cfg(windows)]
    #[test]
    fn an_overlay_that_takes_the_raw_mouse_gives_the_look_back() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const GAME: usize = 0x7101;
        const OVERLAY: usize = 0x7202;
        let game = GAME as windows_sys::Win32::Foundation::HWND;
        let taken = |ops: Vec<MockOsOp>| ops.into_iter().filter(|op| matches!(op, MockOsOp::RegisterRaw(_))).count();
        // Looks far enough apart, after any another test made.
        let mut now = RAW_WATCH.last_us.load(Ordering::Relaxed);
        let mut look = || {
            now += RAW_LOOK_US;
            keep_raw_mouse(now);
            taken(MockOsGuard::take_ops())
        };

        assert!(handle_window_message(game, wm::WM_LBUTTONDOWN, 1, 0));
        MockOsGuard::set_raw_target(RawTarget::Window(GAME));
        let _ = MockOsGuard::take_ops();
        assert_eq!(look(), 0, "ours: nothing asked of Windows");

        // The overlay takes it, then lets it go: both times it is taken back while in play.
        for lost_to in [RawTarget::Window(OVERLAY), RawTarget::Nobody] {
            MockOsGuard::set_raw_target(lost_to);
            assert_eq!(look(), 1, "{lost_to:?}");
            MockOsGuard::set_raw_target(RawTarget::Window(GAME));
            assert_eq!((look(), look()), (0, 0));
        }

        // Lost while the window was behind: taken back as it comes to the front, not at the next start.
        assert!(!handle_window_message(game, wm::WM_KILLFOCUS, 0, 0));
        MockOsGuard::set_raw_target(RawTarget::Nobody);
        let _ = MockOsGuard::take_ops();
        assert_eq!(look(), 0, "the mouse is not captured: nothing to look at");
        assert!(!handle_window_message(game, wm::WM_SETFOCUS, 0, 0));
        assert_eq!(taken(MockOsGuard::take_ops()), 1);
    }

    /// A window of this thread that nobody sees, for the game's. While there is one, no test of the hub presses a pad:
    /// it would be the device in use here too.
    #[cfg(windows)]
    pub(crate) struct HiddenWindow(
        pub(crate) windows_sys::Win32::Foundation::HWND,
        #[expect(dead_code, reason = "held")] std::sync::MutexGuard<'static, ()>,
    );

    #[cfg(windows)]
    impl HiddenWindow {
        pub(crate) fn new() -> Self {
            use windows_sys::Win32::UI::WindowsAndMessaging as wm;
            let alone = super::super::trainer_chord_tests::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            // SAFETY: a system class, a message-only window of this thread.
            let hwnd = unsafe {
                wm::CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    wm::HWND_MESSAGE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            listener::heard();
            Self(hwnd, alone)
        }

        /// What a frame of the title does: its messages taken, all of them. How many were of the mouse's motion.
        fn frame(&self) -> usize {
            use windows_sys::Win32::UI::WindowsAndMessaging as wm;
            let mut moved = 0;
            // SAFETY: this thread's window and a message of its own.
            unsafe {
                let mut message: wm::MSG = std::mem::zeroed();
                while wm::PeekMessageW(&mut message, self.0, 0, 0, wm::PM_REMOVE) != 0 {
                    moved += usize::from(message.message == listener::MOVED);
                    handle_window_message(self.0, message.message, message.wParam, message.lParam);
                }
            }
            moved
        }
    }

    #[cfg(windows)]
    impl Drop for HiddenWindow {
        fn drop(&mut self) {
            // SAFETY: this thread's window.
            unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0) };
            // (What was posted to it goes with it.)
            listener::heard();
        }
    }

    /// `counts` of a mouse, reported to the thread that takes them; back once it did.
    #[cfg(windows)]
    fn mouse_reports(counts: (i32, i32)) {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;
        MockOsGuard::set_raw_mouse_delta(Some(counts));
        // SAFETY: a window of this process; sent and not posted, so it is taken on its own thread when this returns.
        unsafe { wm::SendMessageW(listener::window() as _, wm::WM_INPUT, 0, 0xCAFE) };
    }

    #[cfg(windows)]
    fn motion() -> (i32, i32) {
        (RAW_DX.load(Ordering::Relaxed), RAW_DY.load(Ordering::Relaxed))
    }

    #[cfg(windows)]
    #[test]
    fn the_mouse_is_heard_while_the_game_s_window_waits_for_its_frame() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        assert_ne!(listener::window(), 0);
        let game = HiddenWindow::new();
        assert!(handle_window_message(game.0, wm::WM_LBUTTONDOWN, 1, 0));
        MockOsGuard::set_foreground(game.0 as usize);
        game.frame();

        // Within one frame: two mice, one of them eight times a millisecond. All of it is there before the window is
        // emptied, which has one message of it and takes none of the motion again.
        for _ in 0..800 {
            mouse_reports((3, -1));
            mouse_reports((-1, 2));
        }
        assert_eq!(motion(), (1600, 800));
        assert_eq!((game.frame(), motion()), (1, (1600, 800)));
        // At rest nothing is posted; the next report tells the window again.
        assert_eq!(game.frame(), 0);
        mouse_reports((1, 0));
        assert_eq!((game.frame(), motion()), (1, (1601, 800)));

        // Another program in front: its mouse is none of ours, though Windows sends us its motion.
        MockOsGuard::set_foreground(0x9999);
        mouse_reports((50, 50));
        assert_eq!((game.frame(), motion()), (0, (1601, 800)));
        MockOsGuard::set_foreground(game.0 as usize);
        mouse_reports((1, 0));
        assert_eq!((game.frame(), motion()), (1, (1602, 800)));

        // The capture let go behind another window (Alt+Tab), and taken again by a click.
        handle_window_message(game.0, wm::WM_KILLFOCUS, 0, 0);
        assert!(!mouse_captured());
        let at_rest = motion();
        mouse_reports((9, 9));
        assert_eq!(motion(), at_rest);
        handle_window_message(game.0, wm::WM_SETFOCUS, 0, 0);
        assert!(handle_window_message(game.0, wm::WM_LBUTTONDOWN, 1, 0));
        mouse_reports((2, 0));
        assert_eq!(motion(), (at_rest.0 + 2, at_rest.1));
    }

    #[cfg(windows)]
    #[test]
    fn a_menu_used_with_a_gamepad_shows_no_pointer_and_leaves_none() {
        use super::super::{LastInput, note_input};
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        let game = HiddenWindow::new();
        assert!(handle_window_message(game.0, wm::WM_LBUTTONDOWN, 1, 0));
        MockOsGuard::set_foreground(game.0 as usize);
        let menu = |open| {
            crate::settings::set_menu_open_for_test(open);
            look_for_a_closed_menu();
        };
        let shape = || {
            MockOsGuard::take_ops();
            handle_window_message(game.0, wm::WM_SETCURSOR, 0, wm::HTCLIENT as isize);
            MockOsGuard::take_ops()
        };

        // Opened with a gamepad: let go, and nothing to see. A nudge of the table is no hand on the mouse.
        note_input(LastInput::Pad, "test");
        menu(true);
        MockOsGuard::take_ops();
        handle_window_message(game.0, wm::WM_NULL, 0, 0);
        assert_eq!(MockOsGuard::take_ops().last(), Some(&MockOsOp::SetCursor(ClientCursor::Hidden)));
        assert!(!mouse_captured());
        mouse_reports((1, 0));
        game.frame();
        assert_eq!(shape(), vec![MockOsOp::SetCursor(ClientCursor::Hidden)]);
        // The mouse moved on purpose: there it is.
        for _ in 0..200 {
            mouse_reports((9, 9));
        }
        game.frame();
        assert_eq!(shape(), vec![MockOsOp::SetCursor(ClientCursor::Arrow)]);

        // Closed, the mouse at rest: taken back at once, and only once.
        menu(false);
        assert_eq!((game.frame(), mouse_captured()), (1, true));
        menu(false);
        assert_eq!(game.frame(), 0);

        // The same for a mouse the game never had.
        set_capture(game.0, false);
        menu(true);
        menu(false);
        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
        MockOsGuard::take_ops();
        assert_eq!((game.frame(), mouse_captured()), (1, false));
        assert_eq!(MockOsGuard::take_ops(), vec![MockOsOp::SetCursor(ClientCursor::Hidden)]);
        note_input(LastInput::KeyboardMouse, "test");
    }

    /// The arrow over the map or the menu goes when the player takes up a gamepad, though the mouse stays where it is and
    /// Windows asks for no shape.
    #[cfg(windows)]
    #[test]
    fn a_gamepad_taken_up_over_a_menu_or_the_map_hides_the_pointer_with_the_mouse_at_rest() {
        use super::super::{LastInput, note_input};
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        let game = HiddenWindow::new();
        assert!(register_raw_mouse_if_unset(game.0 as usize));
        MockOsGuard::set_foreground(game.0 as usize);
        const HIDDEN: MockOsOp = MockOsOp::SetCursor(ClientCursor::Hidden);
        const ARROW: MockOsOp = MockOsOp::SetCursor(ClientCursor::Arrow);
        // From the mouse to `pad`: what the window was told, and what it did.
        let take_up = |pad| {
            note_input(LastInput::KeyboardMouse, "test");
            MockOsGuard::take_ops();
            note_input(pad, "test");
            (game.frame(), MockOsGuard::take_ops())
        };
        let nothing = || (0, vec![]);

        // The settings menu, with either kind of pad; once, not at each reading of it.
        crate::settings::set_menu_open_for_test(true);
        for pad in [LastInput::Pad, LastInput::PlayStationPad] {
            assert_eq!(take_up(pad), (1, vec![HIDDEN]), "{pad:?}");
            note_input(pad, "test");
            assert_eq!((game.frame(), MockOsGuard::take_ops()), nothing(), "{pad:?}");
        }
        // The mouse moved on purpose brings it back.
        for _ in 0..200 {
            mouse_reports((9, 9));
        }
        game.frame();
        MockOsGuard::take_ops();
        handle_window_message(game.0, wm::WM_SETCURSOR, 0, wm::HTCLIENT as isize);
        assert_eq!(MockOsGuard::take_ops(), vec![ARROW]);
        // Taken in hand again before the window hears of the pad: the arrow stays.
        note_input(LastInput::Pad, "test");
        note_input(LastInput::KeyboardMouse, "test");
        assert_eq!((game.frame(), MockOsGuard::take_ops()), (1, vec![ARROW]));

        // Not over the picture, or another program in front: the pointer is not ours.
        MockOsGuard::set_pointer_over_client(false);
        assert_eq!(take_up(LastInput::Pad), (1, vec![]));
        MockOsGuard::set_pointer_over_client(true);
        MockOsGuard::set_foreground(0x9999);
        assert_eq!(take_up(LastInput::Pad), nothing());
        MockOsGuard::set_foreground(game.0 as usize);
        // Let go with F6, it is there for any device.
        MOUSE_LET_GO.store(true, Ordering::Relaxed);
        assert_eq!(take_up(LastInput::Pad), (1, vec![ARROW]));
        MOUSE_LET_GO.store(false, Ordering::Relaxed);

        // In play there is none to hide; over the map, as the poll saw it, there is.
        crate::settings::set_menu_open_for_test(false);
        assert_eq!(take_up(LastInput::Pad), nothing());
        let hint = MAP_OPEN_HINT.swap(true, Ordering::Relaxed);
        let over_the_map = take_up(LastInput::PlayStationPad);
        MAP_OPEN_HINT.store(hint, Ordering::Relaxed);
        assert_eq!(over_the_map, (1, vec![HIDDEN]));
        note_input(LastInput::KeyboardMouse, "test");
    }

    #[cfg(windows)]
    #[test]
    fn a_menu_the_map_and_a_pad_alone_have_the_mouse_let_go_by_the_game_s_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);
        let game = HiddenWindow::new();
        assert!(handle_window_message(game.0, wm::WM_LBUTTONDOWN, 1, 0));
        MockOsGuard::set_foreground(game.0 as usize);

        // The settings menu, opened on another thread: none of the motion is the camera's from then on, and the pointer,
        // which the game's window holds still, is let go at the next frame though no pointer move ever reaches it.
        crate::settings::set_menu_open_for_test(true);
        mouse_reports((40, 0));
        assert_eq!((motion(), mouse_captured()), ((0, 0), true));
        assert_eq!((game.frame(), mouse_captured()), (1, false));
        mouse_reports((40, 0));
        assert_eq!((game.frame(), motion(), mouse_captured()), (1, (0, 0), false));
        // Closed: the first move takes it back.
        crate::settings::set_menu_open_for_test(false);
        mouse_reports((40, 0));
        assert_eq!((game.frame(), mouse_captured()), (1, true));
        mouse_reports((5, 0));
        assert_eq!(motion(), (5, 0));

        // The map, as the poll saw it.
        let hint = MAP_OPEN_HINT.swap(true, Ordering::Relaxed);
        mouse_reports((40, 0));
        assert_eq!(motion(), (5, 0));
        // Closed again while the mouse is not read for the pad: that is seen all the same.
        look_for_a_closed_menu();
        assert!(!MAP_OPEN_HINT.load(Ordering::Relaxed));
        MAP_OPEN_HINT.store(hint, Ordering::Relaxed);

        // A gamepad alone, asked for in F1.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        game.frame();
        mouse_reports((1, 0));
        assert_eq!((game.frame(), mouse_captured()), (1, false));
    }

    /// Without the stand-in for Windows: where it sends the motion once it is asked for.
    #[cfg(windows)]
    #[test]
    fn windows_sends_the_motion_to_the_thread_that_takes_it() {
        use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices};

        let _guard = MOUSE_TEST_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let game = HiddenWindow::new();
        assert!(os_register_raw_mouse(game.0));
        let target = os_raw_mouse_target();
        assert_eq!(target, RawTarget::Window(listener::window()));
        assert!(target.reaches(game.0 as usize), "it is the game's window's all the same");
        let none = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
        // SAFETY: one device, of the size given.
        assert_ne!(unsafe { RegisterRawInputDevices(&none, 1, size_of::<RAWINPUTDEVICE>() as u32) }, 0);
        assert_eq!(os_raw_mouse_target(), RawTarget::Nobody);
    }

    #[cfg(windows)]
    #[test]
    fn disabled_mnk_releases_capture_only_for_owning_hwnd() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = MOUSE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _mock = MockOsGuard::install();
        let _reset = CaptureStateReset::save_and_reset(false);

        const HWND_A: usize = 0x6101;
        const HWND_B: usize = 0x6202;
        let hwnd_a = HWND_A as windows_sys::Win32::Foundation::HWND;
        let hwnd_b = HWND_B as windows_sys::Win32::Foundation::HWND;

        assert!(handle_window_message(hwnd_a, wm::WM_LBUTTONDOWN, 1, 0));
        assert!(owns_capture(HWND_A));
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        let _ = MockOsGuard::take_ops();

        // Disable KB+M live: messages on non-owning hwnd_b must NOT drop hwnd_a's capture.
        MNK_LIVE_ENABLED.store(false, Ordering::Relaxed);
        assert!(!mnk_enabled());

        assert!(!handle_window_message(hwnd_b, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd_b, wm::WM_KILLFOCUS, 0, 0));
        assert!(!handle_window_message(hwnd_b, wm::WM_ACTIVATE, 0, 0));
        assert!(mouse_captured());
        assert!(owns_capture(HWND_A));
        assert_eq!(capture_hwnd(), HWND_A);
        assert_eq!(thread_hidden_by_hwnd(), HWND_A);
        assert!(MockOsGuard::take_ops().is_empty());

        // A message on owning hwnd_a releases capture cleanly.
        assert!(!handle_window_message(hwnd_a, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert!(!owns_capture(HWND_A));
        assert_eq!(capture_hwnd(), 0);
        assert_eq!(thread_hidden_by_hwnd(), 0);
        assert_eq!(
            MockOsGuard::take_ops(),
            vec![MockOsOp::Unclip, MockOsOp::ShowCursor]
        );
    }

    #[test]
    fn flight_keys_default_to_the_classic_ones_in_every_profile_and_none_unbinds_them() {
        // Modern (no binding keys) and a Custom file without flight keys both fly on WASD.
        for text in ["profile = modern\n", "profile = custom\njump = V\n"] {
            let cfg = build_bindings(&parse_ini_text(text));
            assert_eq!(cfg.flight.throttle_up, vec![0x01, 0x6B], "{text}");
            assert_eq!(cfg.flight.yaw_left, vec![b'Q', 0x67], "{text}");
            assert_eq!(cfg.flight.pitch_down, vec![b'W', 0x68], "{text}");
            assert_eq!(cfg.flight.gear, vec![b'G'], "{text}");
        }
        // `flight_mouse` is an option, not a flight key.
        let cfg = build_bindings(&parse_ini_text("flight_mouse = 1\n"));
        assert_eq!(cfg.flight.throttle_up, vec![0x01, 0x6B]);
        // A file that names a flight key is the whole flight layout, `none` included.
        let cfg = build_bindings(&parse_ini_text("flight_throttle_up = none\nflight_yaw_left = Q\n"));
        assert!(cfg.flight.throttle_up.is_empty());
        assert_eq!(cfg.flight.yaw_left, vec![b'Q']);
        assert!(cfg.flight.yaw_right.is_empty());
    }

    #[test]
    fn flight_claimed_mouse_trigger_and_ijkl_do_not_bleed_into_throttle_or_camera() {
        let map = parse_ini_text(
            "flight_throttle_up = W\n\
             flight_pitch_down = I\n\
             flight_pitch_up = K\n\
             flight_roll_left = A, J\n\
             flight_roll_right = D, L\n\
             flight_yaw_left = X\n\
             flight_fire = SPACE, MOUSE1\n",
        );
        let cfg = build_bindings(&map);

        // On foot: LMB still drives RT via the hard fallback, and shoot_key (X) drives RT.
        assert_eq!(trigger_for_seat(&[], MB_LEFT, cfg.right_trigger_vk, MB_LEFT, 0x01, false, &cfg.flight), 1.0);
        assert_eq!(trigger_for_seat(&[ks(b'X')], 0, cfg.right_trigger_vk, MB_LEFT, 0x01, false, &cfg.flight), 1.0);

        // Flying: LMB claimed by flight_fire and X claimed by flight_yaw_left do not bleed into RT,
        // while unclaimed RMB still drives LT.
        assert_eq!(trigger_for_seat(&[], MB_LEFT, cfg.right_trigger_vk, MB_LEFT, 0x01, true, &cfg.flight), 0.0);
        assert_eq!(trigger_for_seat(&[ks(b'X')], 0, cfg.right_trigger_vk, MB_LEFT, 0x01, true, &cfg.flight), 0.0);
        assert_eq!(trigger_for_seat(&[], MB_RIGHT, cfg.left_trigger_vk, MB_RIGHT, 0x02, true, &cfg.flight), 1.0);

        // I/J/K/L drive the right-stick fallback on foot, but not while claimed by flight keys.
        assert_eq!(ijkl_right_stick(&[ks(b'I')], false, &cfg), (0.0, 1.0));
        assert_eq!(ijkl_right_stick(&[ks(b'I')], true, &cfg), (0.0, 0.0));
        assert_eq!(ijkl_right_stick(&[ks(b'J')], true, &cfg), (0.0, 0.0));
        assert_eq!(ijkl_right_stick(&[ks(b'K')], true, &cfg), (0.0, 0.0));
        assert_eq!(ijkl_right_stick(&[ks(b'L')], true, &cfg), (0.0, 0.0));
    }

    #[test]
    fn gas_ramp_is_off_by_default_and_passes_the_key_through() {
        assert_eq!(gas_times(&HashMap::new()), (0, 250));
        let (mut ramp, start) = (GasRamp::default(), Instant::now());
        assert_eq!(ramp.step(start, 1.0, 0, 250), 1.0);
        assert_eq!(ramp.step(start + std::time::Duration::from_millis(16), 0.0, 0, 250), 0.0);
    }

    #[test]
    fn gas_ramp_settings_parse_and_a_wrong_one_is_the_default() {
        let times = |text| gas_times(&parse_ini_text(text));
        assert_eq!(times("gas_rise_ms = 700\ngas_fall_ms = 0\n"), (700, 0));
        assert_eq!(times("gas_rise_ms = fast\n"), (0, 250));
        assert_eq!(times("gas_rise_ms = -5\n"), (0, 250));
        assert_eq!(times("gas_fall_ms = 5001\n"), (0, 250));
    }

    #[test]
    fn gas_ramp_rises_over_the_configured_time_and_a_tap_stays_light() {
        use std::time::Duration;
        let (mut ramp, start) = (GasRamp::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        // 10 ms frames, key held: half throttle after half the 800 ms rise, full after all of it.
        let mut level = 0.0;
        for frame in 0..=40 {
            level = ramp.step(at(frame * 10), 1.0, 800, 250);
        }
        assert!((level - 0.5).abs() < 0.05, "half way: {level}");
        for frame in 41..=90 {
            level = ramp.step(at(frame * 10), 1.0, 800, 250);
        }
        assert_eq!(level, 1.0);

        // A 160 ms tap peaks well below full throttle, then falls back to zero.
        let mut tap = GasRamp::default();
        let mut peak = 0.0f32;
        for frame in 0..=16 {
            peak = peak.max(tap.step(at(frame * 10), 1.0, 800, 250));
        }
        assert!(peak > 0.1 && peak < 0.3, "light tap: {peak}");
        let mut released = peak;
        for frame in 17..=50 {
            released = tap.step(at(frame * 10), 0.0, 800, 250);
        }
        assert_eq!(released, 0.0);
    }

    #[test]
    fn gas_ramp_falls_at_once_when_fall_is_zero_and_limits_hitches() {
        use std::time::Duration;
        let (mut ramp, start) = (GasRamp::default(), Instant::now());
        ramp.step(start, 1.0, 500, 0);
        // A 2 s stall counts as one 100 ms frame, so it cannot jump to full gas.
        let level = ramp.step(start + Duration::from_secs(2), 1.0, 500, 0);
        assert!((level - 0.2).abs() < 0.01, "hitch limited: {level}");
        assert_eq!(ramp.step(start + Duration::from_millis(2010), 0.0, 500, 0), 0.0);
    }

    #[test]
    fn gas_ramp_routes_only_the_wheel_in_the_world() {
        assert!(routes_gas(true, false, false, false));
        assert!(!routes_gas(false, false, false, false), "on foot, a passenger or a pilot");
        assert!(!routes_gas(true, true, false, false), "cinematic camera");
        assert!(!routes_gas(true, false, true, false), "radial wheel");
        assert!(!routes_gas(true, false, false, true), "map or menu");
    }

    #[test]
    fn keyboard_gas_coasts_without_easing_mouse_bindings() {
        use std::time::Duration;
        let entries = parse_ini_text("move_up = W, Mouse4\nmove_down = S\nshoot_key = G\n");
        let cfg = build_bindings(&entries);
        assert_eq!(cfg.right_trigger_vk, b'G');
        let (mut ramp, start) = (GasRamp::default(), Instant::now());
        let mut drive = |ms, keys: &[KeyState], mb| ramp.drive(&cfg, keys, mb, start + Duration::from_millis(ms), 500, 250);
        drive(0, &[ks(b'W')], 0);
        assert!((drive(100, &[ks(b'W')], 0) - 0.2).abs() < 0.001);
        assert!((drive(200, &[ks(b'G')], 0) - 0.4).abs() < 0.001);
        assert!((drive(250, &[ks(b'S')], 0) - 0.2).abs() < 0.001);
        assert_eq!(drive(300, &[], 0), 0.0);
        assert_eq!(drive(310, &[], MB_X1), 1.0);
        assert_eq!(drive(320, &[], 0), 0.0);
        assert_eq!(drive(420, &[ks(b'W')], MB_X1), 1.0);
        assert!((drive(520, &[ks(b'W')], 0) - 0.4).abs() < 0.001);
    }
}
