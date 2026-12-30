//! The menu's rows for what the layer reads at its start from
//! elsewhere than the settings file: the start options kept in the menu's
//! own file (read by `leonida run` before the title starts, the environment
//! and the command line going first), the mouse and camera lines of
//! `controls.ini` (read by `crate::modules::gameinput`), and NVIDIA's
//! shader heap (read at the start, set by `leonida nv-profile` as
//! Administrator).

use std::sync::{Arc, Mutex, MutexGuard};

use super::State;
use crate::modules::gameinput::mouse;
use crate::modules::gameinput::options::{self, ControllerOption};
use super::menu;

/// Where a start option is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Store {
    /// The menu's own file, by its key.
    Menu,
    /// `controls.ini`, by its key.
    Controls,
}

/// A row the layer takes at its next start.
pub(super) struct Start {
    pub(super) key: &'static str,
    pub(super) store: Store,
    /// Its values as kept and the message key of each one's name (or the
    /// name itself when it has no key); the first is the default.
    pub(super) values: &'static [(&'static str, &'static str)],
    /// The variable or option of the command line that goes first.
    pub(super) first: Option<&'static str>,
}

const OFF_ON: &[(&str, &str)] = &[("0", "menu.choice.off"), ("1", "menu.choice.on")];
const ON_OFF: &[(&str, &str)] = &[("1", "menu.choice.on"), ("0", "menu.choice.off")];
/// A trigger's own strength: the levels of `gameinput::ps5_trigger::Intensity`, 10 as the title has them.
const TRIGGER: &[(&str, &str)] = &[
    ("", "look.trigger.same"),
    ("0", "menu.choice.off"),
    ("3", "look.intensity.weak"),
    ("7", "look.intensity.medium"),
    ("10", "look.intensity.strong"),
    ("15", "look.intensity.stronger"),
    ("20", "look.intensity.max"),
];
/// The light bar's colours (`gameinput::options::ControllerOption::LightBarColor`).
const COLOUR: &[(&str, &str)] = &[
    ("", "look.lightbar.same"),
    ("1", "look.lightbar.blue"),
    ("2", "look.lightbar.red"),
    ("3", "look.lightbar.amber"),
    ("4", "look.lightbar.magenta"),
    ("5", "look.lightbar.green"),
    ("6", "look.lightbar.purple"),
    ("7", "look.lightbar.white"),
];
/// The button a swipe holds, or a back button of a DualSense Edge presses: none, then the pad's in `gameinput::touchpad`'s order.
const HELD: &[(&str, &str)] = &[
    ("0", "look.pad.none"),
    ("1", "look.pad.cross"),
    ("2", "look.pad.circle"),
    ("3", "look.pad.square"),
    ("4", "look.pad.triangle"),
    ("5", "L1"),
    ("6", "R1"),
    ("7", "L2"),
    ("8", "R2"),
    ("9", "L3"),
    ("10", "R3"),
    ("11", "look.pad.up"),
    ("12", "look.pad.down"),
    ("13", "look.pad.left"),
    ("14", "look.pad.right"),
    ("15", "Options"),
    ("16", "look.pad.touchpad"),
];

/// What each button of the pad can press instead (`gameinput::remap`): itself, then the others.
const PRESSES: [&[(&str, &str)]; 16] = [
    &[
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("2", "look.button.circle"),
        ("1", "look.button.cross"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("3", "look.button.square"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("4", "look.button.triangle"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("5", "LB / L1"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("6", "RB / R1"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("7", "LT / L2"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("8", "RT / R2"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("9", "LS / L3"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("10", "RS / R3"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("11", "look.pad.up"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("12", "look.pad.down"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("13", "look.pad.left"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("14", "look.pad.right"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("15", "Menu / Options"),
        ("16", "View / Create"),
    ],
    &[
        ("15", "Menu / Options"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("16", "View / Create"),
    ],
    &[
        ("16", "View / Create"),
        ("1", "look.button.cross"),
        ("2", "look.button.circle"),
        ("3", "look.button.square"),
        ("4", "look.button.triangle"),
        ("5", "LB / L1"),
        ("6", "RB / R1"),
        ("7", "LT / L2"),
        ("8", "RT / R2"),
        ("9", "LS / L3"),
        ("10", "RS / R3"),
        ("11", "look.pad.up"),
        ("12", "look.pad.down"),
        ("13", "look.pad.left"),
        ("14", "look.pad.right"),
        ("15", "Menu / Options"),
    ],
];

/// Every start option, by its key in `LAYOUT` (`+key`).
pub(super) const STARTS: &[Start] = &[
    Start {
        key: "vehicle_auto_center",
        store: Store::Controls,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("off", "menu.choice.off")],
        first: Some("LEONIDA_VEHICLE_AUTO_CENTER"),
    },
    Start {
        key: "sensitivity",
        store: Store::Controls,
        values: &[
            ("1", "1"),
            ("0.25", "0.25"),
            ("0.35", "0.35"),
            ("0.5", "0.5"),
            ("0.75", "0.75"),
            ("1.25", "1.25"),
            ("1.5", "1.5"),
            ("2", "2"),
            ("2.5", "2.5"),
            ("3", "3"),
            ("4", "4"),
            ("5", "5"),
        ],
        first: Some("LEONIDA_MOUSE_SENS"),
    },
    Start { key: "invert_y", store: Store::Controls, values: OFF_ON, first: Some("LEONIDA_MOUSE_INVERT_Y") },
    Start { key: "wheel_invert", store: Store::Controls, values: OFF_ON, first: Some("LEONIDA_WHEEL_SCROLL_INVERT") },
    Start {
        key: "gas_rise_ms",
        store: Store::Controls,
        values: &[
            ("0", "menu.choice.off"),
            ("300", "0.3 s"),
            ("500", "0.5 s"),
            ("700", "0.7 s"),
            ("1000", "1 s"),
            ("1500", "1.5 s"),
        ],
        first: None,
    },
    Start {
        key: "controls",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("mnk", "look.controls.mnk"), ("pad", "look.controls.pad")],
        first: Some("LEONIDA_CONTROLS"),
    },
    Start {
        key: "prompts",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("xbox", "Xbox"), ("playstation", "PlayStation"), ("keys", "look.prompts.keys")],
        first: Some("LEONIDA_PROMPTS"),
    },
    Start {
        key: "ds_triggers",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("LEONIDA_DS_TRIGGERS"),
    },
    Start {
        key: "ds_trigger_strength",
        store: Store::Menu,
        values: &[
            ("strong", "look.intensity.strong"),
            ("medium", "look.intensity.medium"),
            ("weak", "look.intensity.weak"),
            ("off", "menu.choice.off"),
            ("stronger", "look.intensity.stronger"),
            ("max", "look.intensity.max"),
        ],
        first: Some("LEONIDA_DS_TRIGGER_STRENGTH"),
    },
    Start {
        key: "ds_connection",
        store: Store::Menu,
        values: &[
            ("", "menu.choice.auto"),
            ("1", "look.link.bluetooth"),
            ("2", "look.link.usb"),
        ],
        first: None,
    },
    Start {
        key: "ds_vibration",
        store: Store::Menu,
        values: &[
            ("1", "100 %"),
            ("0", "menu.choice.off"),
            ("0.25", "25 %"),
            ("0.5", "50 %"),
            ("0.75", "75 %"),
        ],
        first: None,
    },
    Start {
        key: "ds_trigger_aim",
        store: Store::Menu,
        values: TRIGGER,
        first: None,
    },
    Start {
        key: "ds_trigger_shoot",
        store: Store::Menu,
        values: TRIGGER,
        first: None,
    },
    Start {
        key: "ds_trigger_brake",
        store: Store::Menu,
        values: TRIGGER,
        first: None,
    },
    Start {
        key: "ds_trigger_gas",
        store: Store::Menu,
        values: TRIGGER,
        first: None,
    },
    Start {
        key: "ds_stiffness",
        store: Store::Menu,
        values: &[
            ("0", "menu.choice.off"),
            ("3", "look.intensity.weak"),
            ("6", "look.intensity.medium"),
            ("10", "look.intensity.strong"),
        ],
        first: None,
    },
    Start {
        key: "ds_light_jason",
        store: Store::Menu,
        values: COLOUR,
        first: None,
    },
    Start {
        key: "ds_light_lucia",
        store: Store::Menu,
        values: COLOUR,
        first: None,
    },
    Start {
        key: "ds_stars",
        store: Store::Menu,
        values: OFF_ON,
        first: None,
    },
    Start {
        key: "ds_touchpad",
        store: Store::Menu,
        values: &[
            ("", "look.touchpad.both"),
            ("0", "menu.choice.off"),
            ("1", "look.touchpad.map"),
            ("3", "look.touchpad.swipes"),
        ],
        first: None,
    },
    Start {
        key: "ds_touch_speed",
        store: Store::Menu,
        values: &[
            ("1", "100 %"),
            ("0.3", "30 %"),
            ("0.6", "60 %"),
            ("1.5", "150 %"),
            ("2", "200 %"),
            ("3", "300 %"),
        ],
        first: None,
    },
    Start {
        key: "ds_touch_invert",
        store: Store::Menu,
        values: OFF_ON,
        first: None,
    },
    Start {
        key: "ds_swipe_up",
        store: Store::Menu,
        values: &[
            ("11", "look.pad.up"),
            ("0", "look.pad.none"),
            ("1", "look.pad.cross"),
            ("2", "look.pad.circle"),
            ("3", "look.pad.square"),
            ("4", "look.pad.triangle"),
            ("5", "L1"),
            ("6", "R1"),
            ("7", "L2"),
            ("8", "R2"),
            ("9", "L3"),
            ("10", "R3"),
            ("12", "look.pad.down"),
            ("13", "look.pad.left"),
            ("14", "look.pad.right"),
            ("15", "Options"),
            ("16", "look.pad.touchpad"),
        ],
        first: None,
    },
    Start {
        key: "ds_swipe_down",
        store: Store::Menu,
        values: &[
            ("12", "look.pad.down"),
            ("0", "look.pad.none"),
            ("1", "look.pad.cross"),
            ("2", "look.pad.circle"),
            ("3", "look.pad.square"),
            ("4", "look.pad.triangle"),
            ("5", "L1"),
            ("6", "R1"),
            ("7", "L2"),
            ("8", "R2"),
            ("9", "L3"),
            ("10", "R3"),
            ("11", "look.pad.up"),
            ("13", "look.pad.left"),
            ("14", "look.pad.right"),
            ("15", "Options"),
            ("16", "look.pad.touchpad"),
        ],
        first: None,
    },
    Start {
        key: "ds_swipe_left",
        store: Store::Menu,
        values: &[
            ("13", "look.pad.left"),
            ("0", "look.pad.none"),
            ("1", "look.pad.cross"),
            ("2", "look.pad.circle"),
            ("3", "look.pad.square"),
            ("4", "look.pad.triangle"),
            ("5", "L1"),
            ("6", "R1"),
            ("7", "L2"),
            ("8", "R2"),
            ("9", "L3"),
            ("10", "R3"),
            ("11", "look.pad.up"),
            ("12", "look.pad.down"),
            ("14", "look.pad.right"),
            ("15", "Options"),
            ("16", "look.pad.touchpad"),
        ],
        first: None,
    },
    Start {
        key: "ds_swipe_right",
        store: Store::Menu,
        values: &[
            ("14", "look.pad.right"),
            ("0", "look.pad.none"),
            ("1", "look.pad.cross"),
            ("2", "look.pad.circle"),
            ("3", "look.pad.square"),
            ("4", "look.pad.triangle"),
            ("5", "L1"),
            ("6", "R1"),
            ("7", "L2"),
            ("8", "R2"),
            ("9", "L3"),
            ("10", "R3"),
            ("11", "look.pad.up"),
            ("12", "look.pad.down"),
            ("13", "look.pad.left"),
            ("15", "Options"),
            ("16", "look.pad.touchpad"),
        ],
        first: None,
    },
    Start {
        key: "ds_swipe_up_hold",
        store: Store::Menu,
        values: HELD,
        first: None,
    },
    Start {
        key: "ds_swipe_down_hold",
        store: Store::Menu,
        values: HELD,
        first: None,
    },
    Start {
        key: "ds_swipe_left_hold",
        store: Store::Menu,
        values: HELD,
        first: None,
    },
    Start {
        key: "ds_swipe_right_hold",
        store: Store::Menu,
        values: HELD,
        first: None,
    },
    Start {
        key: "ds_lightbar",
        store: Store::Menu,
        values: &[
            ("dynamic", "look.lightbar.dynamic"),
            ("off", "menu.choice.off"),
            ("blue", "look.lightbar.blue"),
            ("red", "look.lightbar.red"),
            ("amber", "look.lightbar.amber"),
            ("magenta", "look.lightbar.magenta"),
            ("white", "look.lightbar.white"),
        ],
        first: Some("LEONIDA_DS_LIGHTBAR"),
    },
    Start {
        key: "ds_haptics",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("LEONIDA_DS_HAPTICS"),
    },
    Start {
        key: "ds_haptics_boost",
        store: Store::Menu,
        values: &[
            ("1", "menu.choice.off"),
            ("3.25", "look.intensity.weak"),
            ("5.5", "look.intensity.medium"),
            ("7.75", "look.intensity.strong"),
            ("10", "look.intensity.max"),
        ],
        first: None,
    },
    Start {
        key: "ds_speaker",
        store: Store::Menu,
        // Not 1: an earlier version kept it for "on", which is the first of these now.
        values: &[("2", "look.speaker.both"), ("3", "look.speaker.pad"), ("0", "menu.choice.off")],
        first: None,
    },
    Start { key: "ds_phone", store: Store::Menu, values: ON_OFF, first: None },
    Start { key: "ds_police_radio", store: Store::Menu, values: ON_OFF, first: None },
    Start {
        key: "ds_speaker_volume",
        store: Store::Menu,
        values: &[("100", "100 %"), ("64", "20 %"), ("73", "40 %"), ("82", "60 %"), ("91", "80 %")],
        first: None,
    },
    Start { key: "ds_mute_button", store: Store::Menu, values: OFF_ON, first: None },
    Start {
        key: "mfg_unlocker",
        store: Store::Menu,
        // "auto" (kept nowhere, as every default): one found in leonida's folders is used on an RTX 20/30, whose
        // player could not keep it out by an "off" that was the default and never written (`apps/leonida` `fgtools`).
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("LEONIDA_MFG_UNLOCKER"),
    },
    Start {
        key: "fg_backend",
        store: Store::Menu,
        // "auto" (kept nowhere, as every default) names no backend:
        // `leonida_gpu::slfg::pick` chooses. leonida's own path chosen here is
        // kept as "own": the "ngx" of a settings file shared by an older
        // version was its default, never touched (`share::plan`).
        values: &[("auto", "menu.choice.auto"), ("own", "look.fg_backend.leonida"), ("streamline", "Streamline")],
        first: Some("LEONIDA_FG_BACKEND"),
    },
    Start {
        key: "dlss_preset",
        store: Store::Menu,
        // What Super Resolution is made with; Ray Reconstruction has models of its own (`rr_preset`).
        values: &[("auto", "menu.choice.auto"), ("K", "K"), ("J", "J"), ("L", "L"), ("M", "M")],
        first: Some("LEONIDA_DLSS_PRESET"),
    },
    Start {
        key: "rr_preset",
        store: Store::Menu,
        values: &[("E", "E"), ("D", "D"), ("F", "F")],
        first: Some("LEONIDA_DLSS_RR_PRESET"),
    },
    // On unless the player says otherwise, whatever the card: a card of 4 GB is offered it off (`recommend`), and nothing
    // turns it off by itself.
    Start { key: "ray_tracing", store: Store::Menu, values: ON_OFF, first: Some("LEONIDA_RT") },
    Start { key: "advisor", store: Store::Menu, values: ON_OFF, first: Some("LEONIDA_NO_ADVISOR") },
    Start {
        key: "display_mode",
        store: Store::Menu,
        // Kept by name (the default, first, not written): a file's
        // `display_mode = borderless` keeps its meaning, and `windowed` is
        // written when chosen (`leonida run` passes it on).
        values: &[("borderless", "look.display.borderless"), ("windowed", "look.display.windowed")],
        first: Some("LEONIDA_DISPLAY_MODE"),
    },
    Start { key: "vsync", store: Store::Menu, values: OFF_ON, first: Some("LEONIDA_VSYNC") },
    Start { key: "stretch", store: Store::Menu, values: OFF_ON, first: Some("LEONIDA_STRETCH") },
    Start { key: "skip_intro", store: Store::Menu, values: OFF_ON, first: Some("LEONIDA_SKIP_INTRO") },
    Start { key: "steadier_sound", store: Store::Menu, values: OFF_ON, first: Some("LEONIDA_STEADIER_SOUND") },
    Start {
        key: "stream_budget",
        store: Store::Menu,
        values: &[("", "menu.choice.auto"), ("2000", "2000 MB"), ("3000", "3000 MB"), ("4000", "4000 MB"), ("5000", "5000 MB"), ("6000", "6000 MB")],
        first: Some("--stream-budget"),
    },
    Start {
        key: "card_budget",
        store: Store::Menu,
        values: &[("", "menu.choice.auto"), ("4096", "4096 MB"), ("6144", "6144 MB"), ("8192", "8192 MB"), ("10240", "10240 MB"), ("12288", "12288 MB")],
        first: Some("--card-budget"),
    },
    Start {
        key: "graphics_preset",
        store: Store::Menu,
        values: &[
            ("performance", "menu.choice.performance"),
            ("restore", "look.preset.performance.restore"),
        ],
        first: None,
    },
    Start { key: "pad_foot_cross", store: Store::Menu, values: PRESSES[0], first: None },
    Start { key: "pad_foot_circle", store: Store::Menu, values: PRESSES[1], first: None },
    Start { key: "pad_foot_square", store: Store::Menu, values: PRESSES[2], first: None },
    Start { key: "pad_foot_triangle", store: Store::Menu, values: PRESSES[3], first: None },
    Start { key: "pad_foot_l1", store: Store::Menu, values: PRESSES[4], first: None },
    Start { key: "pad_foot_r1", store: Store::Menu, values: PRESSES[5], first: None },
    Start { key: "pad_foot_l2", store: Store::Menu, values: PRESSES[6], first: None },
    Start { key: "pad_foot_r2", store: Store::Menu, values: PRESSES[7], first: None },
    Start { key: "pad_foot_l3", store: Store::Menu, values: PRESSES[8], first: None },
    Start { key: "pad_foot_r3", store: Store::Menu, values: PRESSES[9], first: None },
    Start { key: "pad_foot_up", store: Store::Menu, values: PRESSES[10], first: None },
    Start { key: "pad_foot_down", store: Store::Menu, values: PRESSES[11], first: None },
    Start { key: "pad_foot_left", store: Store::Menu, values: PRESSES[12], first: None },
    Start { key: "pad_foot_right", store: Store::Menu, values: PRESSES[13], first: None },
    Start { key: "pad_foot_options", store: Store::Menu, values: PRESSES[14], first: None },
    Start { key: "pad_foot_touchpad", store: Store::Menu, values: PRESSES[15], first: None },
    Start { key: "pad_drive_cross", store: Store::Menu, values: PRESSES[0], first: None },
    Start { key: "pad_drive_circle", store: Store::Menu, values: PRESSES[1], first: None },
    Start { key: "pad_drive_square", store: Store::Menu, values: PRESSES[2], first: None },
    Start { key: "pad_drive_triangle", store: Store::Menu, values: PRESSES[3], first: None },
    Start { key: "pad_drive_l1", store: Store::Menu, values: PRESSES[4], first: None },
    Start { key: "pad_drive_r1", store: Store::Menu, values: PRESSES[5], first: None },
    Start { key: "pad_drive_l2", store: Store::Menu, values: PRESSES[6], first: None },
    Start { key: "pad_drive_r2", store: Store::Menu, values: PRESSES[7], first: None },
    Start { key: "pad_drive_l3", store: Store::Menu, values: PRESSES[8], first: None },
    Start { key: "pad_drive_r3", store: Store::Menu, values: PRESSES[9], first: None },
    Start { key: "pad_drive_up", store: Store::Menu, values: PRESSES[10], first: None },
    Start { key: "pad_drive_down", store: Store::Menu, values: PRESSES[11], first: None },
    Start { key: "pad_drive_left", store: Store::Menu, values: PRESSES[12], first: None },
    Start { key: "pad_drive_right", store: Store::Menu, values: PRESSES[13], first: None },
    Start { key: "pad_drive_options", store: Store::Menu, values: PRESSES[14], first: None },
    Start { key: "pad_drive_touchpad", store: Store::Menu, values: PRESSES[15], first: None },
    Start { key: "pad_boat_cross", store: Store::Menu, values: PRESSES[0], first: None },
    Start { key: "pad_boat_circle", store: Store::Menu, values: PRESSES[1], first: None },
    Start { key: "pad_boat_square", store: Store::Menu, values: PRESSES[2], first: None },
    Start { key: "pad_boat_triangle", store: Store::Menu, values: PRESSES[3], first: None },
    Start { key: "pad_boat_l1", store: Store::Menu, values: PRESSES[4], first: None },
    Start { key: "pad_boat_r1", store: Store::Menu, values: PRESSES[5], first: None },
    Start { key: "pad_boat_l2", store: Store::Menu, values: PRESSES[6], first: None },
    Start { key: "pad_boat_r2", store: Store::Menu, values: PRESSES[7], first: None },
    Start { key: "pad_boat_l3", store: Store::Menu, values: PRESSES[8], first: None },
    Start { key: "pad_boat_r3", store: Store::Menu, values: PRESSES[9], first: None },
    Start { key: "pad_boat_up", store: Store::Menu, values: PRESSES[10], first: None },
    Start { key: "pad_boat_down", store: Store::Menu, values: PRESSES[11], first: None },
    Start { key: "pad_boat_left", store: Store::Menu, values: PRESSES[12], first: None },
    Start { key: "pad_boat_right", store: Store::Menu, values: PRESSES[13], first: None },
    Start { key: "pad_boat_options", store: Store::Menu, values: PRESSES[14], first: None },
    Start { key: "pad_boat_touchpad", store: Store::Menu, values: PRESSES[15], first: None },
    Start { key: "pad_fly_cross", store: Store::Menu, values: PRESSES[0], first: None },
    Start { key: "pad_fly_circle", store: Store::Menu, values: PRESSES[1], first: None },
    Start { key: "pad_fly_square", store: Store::Menu, values: PRESSES[2], first: None },
    Start { key: "pad_fly_triangle", store: Store::Menu, values: PRESSES[3], first: None },
    Start { key: "pad_fly_l1", store: Store::Menu, values: PRESSES[4], first: None },
    Start { key: "pad_fly_r1", store: Store::Menu, values: PRESSES[5], first: None },
    Start { key: "pad_fly_l2", store: Store::Menu, values: PRESSES[6], first: None },
    Start { key: "pad_fly_r2", store: Store::Menu, values: PRESSES[7], first: None },
    Start { key: "pad_fly_l3", store: Store::Menu, values: PRESSES[8], first: None },
    Start { key: "pad_fly_r3", store: Store::Menu, values: PRESSES[9], first: None },
    Start { key: "pad_fly_up", store: Store::Menu, values: PRESSES[10], first: None },
    Start { key: "pad_fly_down", store: Store::Menu, values: PRESSES[11], first: None },
    Start { key: "pad_fly_left", store: Store::Menu, values: PRESSES[12], first: None },
    Start { key: "pad_fly_right", store: Store::Menu, values: PRESSES[13], first: None },
    Start { key: "pad_fly_options", store: Store::Menu, values: PRESSES[14], first: None },
    Start { key: "pad_fly_touchpad", store: Store::Menu, values: PRESSES[15], first: None },
    Start { key: "ds_edge_left_paddle", store: Store::Menu, values: HELD, first: None },
    Start { key: "ds_edge_right_paddle", store: Store::Menu, values: HELD, first: None },
    Start { key: "ds_edge_left_fn", store: Store::Menu, values: HELD, first: None },
    Start { key: "ds_edge_right_fn", store: Store::Menu, values: HELD, first: None },
];

/// The name of the pad's button a row gives another press; none for the other rows.
pub(super) fn button_name(i: usize) -> Option<&'static str> {
    STARTS[i].key.starts_with("pad_").then(|| name(STARTS[i].values[0].1))
}

/// The pad's option a row sets (`gameinput::options`), at once; none for the other rows.
pub(super) fn pad_option(key: &str) -> Option<ControllerOption> {
    use ControllerOption::*;
    Some(match key {
        "pad_foot_cross" => RemapCross,
        "pad_foot_circle" => RemapCircle,
        "pad_foot_square" => RemapSquare,
        "pad_foot_triangle" => RemapTriangle,
        "pad_foot_l1" => RemapL1,
        "pad_foot_r1" => RemapR1,
        "pad_foot_l2" => RemapL2,
        "pad_foot_r2" => RemapR2,
        "pad_foot_l3" => RemapL3,
        "pad_foot_r3" => RemapR3,
        "pad_foot_up" => RemapUp,
        "pad_foot_down" => RemapDown,
        "pad_foot_left" => RemapLeft,
        "pad_foot_right" => RemapRight,
        "pad_foot_options" => RemapOptions,
        "pad_foot_touchpad" => RemapTouchpad,
        "pad_drive_cross" => RemapDriveCross,
        "pad_drive_circle" => RemapDriveCircle,
        "pad_drive_square" => RemapDriveSquare,
        "pad_drive_triangle" => RemapDriveTriangle,
        "pad_drive_l1" => RemapDriveL1,
        "pad_drive_r1" => RemapDriveR1,
        "pad_drive_l2" => RemapDriveL2,
        "pad_drive_r2" => RemapDriveR2,
        "pad_drive_l3" => RemapDriveL3,
        "pad_drive_r3" => RemapDriveR3,
        "pad_drive_up" => RemapDriveUp,
        "pad_drive_down" => RemapDriveDown,
        "pad_drive_left" => RemapDriveLeft,
        "pad_drive_right" => RemapDriveRight,
        "pad_drive_options" => RemapDriveOptions,
        "pad_drive_touchpad" => RemapDriveTouchpad,
        "pad_boat_cross" => RemapBoatCross,
        "pad_boat_circle" => RemapBoatCircle,
        "pad_boat_square" => RemapBoatSquare,
        "pad_boat_triangle" => RemapBoatTriangle,
        "pad_boat_l1" => RemapBoatL1,
        "pad_boat_r1" => RemapBoatR1,
        "pad_boat_l2" => RemapBoatL2,
        "pad_boat_r2" => RemapBoatR2,
        "pad_boat_l3" => RemapBoatL3,
        "pad_boat_r3" => RemapBoatR3,
        "pad_boat_up" => RemapBoatUp,
        "pad_boat_down" => RemapBoatDown,
        "pad_boat_left" => RemapBoatLeft,
        "pad_boat_right" => RemapBoatRight,
        "pad_boat_options" => RemapBoatOptions,
        "pad_boat_touchpad" => RemapBoatTouchpad,
        "pad_fly_cross" => RemapFlyCross,
        "pad_fly_circle" => RemapFlyCircle,
        "pad_fly_square" => RemapFlySquare,
        "pad_fly_triangle" => RemapFlyTriangle,
        "pad_fly_l1" => RemapFlyL1,
        "pad_fly_r1" => RemapFlyR1,
        "pad_fly_l2" => RemapFlyL2,
        "pad_fly_r2" => RemapFlyR2,
        "pad_fly_l3" => RemapFlyL3,
        "pad_fly_r3" => RemapFlyR3,
        "pad_fly_up" => RemapFlyUp,
        "pad_fly_down" => RemapFlyDown,
        "pad_fly_left" => RemapFlyLeft,
        "pad_fly_right" => RemapFlyRight,
        "pad_fly_options" => RemapFlyOptions,
        "pad_fly_touchpad" => RemapFlyTouchpad,
        "ds_edge_left_paddle" => LeftPaddle,
        "ds_edge_right_paddle" => RightPaddle,
        "ds_edge_left_fn" => LeftFn,
        "ds_edge_right_fn" => RightFn,
        "ds_connection" => Connection,
        "ds_vibration" => VibrationStrength,
        "ds_haptics_boost" => HapticsBoost,
        "ds_speaker" => Speaker,
        "ds_phone" => PhoneSpeaker,
        "ds_police_radio" => CopScanner,
        "ds_speaker_volume" => SpeakerVolume,
        "ds_mute_button" => MuteButton,
        "ds_trigger_aim" => AimTrigger,
        "ds_trigger_shoot" => ShootTrigger,
        "ds_trigger_brake" => BrakeTrigger,
        "ds_trigger_gas" => GasTrigger,
        "ds_stiffness" => AlwaysOnStiffness,
        "ds_light_jason" => JasonLightBar,
        "ds_light_lucia" => LuciaLightBar,
        "ds_stars" => WantedStars,
        "ds_touchpad" => Touchpad,
        "ds_touch_speed" => TouchSpeed,
        "ds_touch_invert" => TouchInvert,
        "ds_swipe_up" => SwipeUp,
        "ds_swipe_down" => SwipeDown,
        "ds_swipe_left" => SwipeLeft,
        "ds_swipe_right" => SwipeRight,
        "ds_swipe_up_hold" => SwipeHoldUp,
        "ds_swipe_down_hold" => SwipeHoldDown,
        "ds_swipe_left_hold" => SwipeHoldLeft,
        "ds_swipe_right_hold" => SwipeHoldRight,
        _ => return None,
    })
}

/// Gives the pads what the menu's file keeps of their options, as it is read.
pub(super) fn apply_pad_options(s: &State) {
    for (i, o) in STARTS.iter().enumerate() {
        if let Some(option) = pad_option(o.key) {
            options::set(option, o.values[current(s, i)].0.parse().ok().filter(|_| current(s, i) != 0));
        }
    }
    let kept = menu::value(s, "haptics_gain");
    if let Some(db) = kept.as_deref().and_then(old_haptics_gain) {
        tracing::info!(
            "settings: the haptics gain kept from an earlier version ({db} dB) is not used any more: the DualSense's haptics have the PS5's own level now; F1 > Controls has \"Vibration strength\" and \"Stronger than a PS5\" to change it"
        );
    }
}

/// The haptics' gain in dB that an earlier version's menu kept, if the player
/// had changed it from its default.
fn old_haptics_gain(kept: &str) -> Option<&str> {
    let kept = kept.trim();
    (kept.parse::<f32>().is_ok_and(|db| db != 8.0)).then_some(kept)
}

pub(super) fn start(key: &str) -> Option<usize> {
    STARTS.iter().position(|s| s.key == key)
}

/// A value's name as shown.
pub(super) fn name(text: &'static str) -> &'static str {
    leonida_core::i18n::lookup(text).unwrap_or(text)
}

/// The value the layer holds of a `controls.ini` option, as it is written there.
fn controls_value(key: &str) -> Option<String> {
    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    Some(match key {
        "sensitivity" => format!("{:.2}", mouse::look_sensitivity()),
        "invert_y" => flag(mouse::look_invert_y()),
        "wheel_invert" => flag(mouse::wheel_invert()),
        "vehicle_auto_center" => mouse::vehicle_auto_center_mode().ini_value().to_owned(),
        "gas_rise_ms" => mouse::gas_rise_ms().to_string(),
        _ => return None,
    })
}

/// A `controls.ini` option given to the layer at once and kept.
fn set_controls_value(key: &str, to: &str) -> Result<(), String> {
    match key {
        "sensitivity" => mouse::set_sensitivity(to.parse().map_err(|_| format!("sensitivity {to}"))?),
        "invert_y" => mouse::set_invert_y(to == "1"),
        "wheel_invert" => mouse::set_wheel_invert(to == "1"),
        "gas_rise_ms" => mouse::set_gas_rise_ms(to.parse().map_err(|_| format!("gas_rise_ms {to}"))?),
        "vehicle_auto_center" => {
            mouse::set_vehicle_auto_center_mode(mouse::AutoCenterMode::parse(to).unwrap_or_default())
        }
        _ => return Err(format!("no {key} in controls.ini")),
    }
    .map(|_| ())
}

/// Which of `values` the value `kept` is, or is nearest to when they are numbers.
fn index_of(values: &[(&str, &str)], kept: &str) -> usize {
    if let Some(i) = values.iter().position(|(v, _)| *v == kept) {
        return i;
    }
    let Ok(kept) = kept.parse::<f32>() else { return 0 };
    let far = |v: &str| v.parse::<f32>().map_or(f32::MAX, |v| (v - kept).abs());
    // (A value other than 0 is not "off", however small.)
    let off = kept != 0.0 && values.first().is_some_and(|v| v.1 == "menu.choice.off");
    (usize::from(off)..values.len()).min_by(|&a, &b| far(values[a].0).total_cmp(&far(values[b].0))).unwrap_or(0)
}

/// The start options in MB: `leonida run` takes any number of them, not only those listed.
fn in_mb(key: &str) -> bool {
    matches!(key, "stream_budget" | "card_budget")
}

/// The value a start option has that is none of its own: a sensitivity set by hand or with `[` and `]`, a budget
/// written by hand in the menu's file. The place of the nearest of its own, and the value as shown.
pub(super) fn by_hand(s: &State, i: usize) -> Option<(usize, String)> {
    let o = &STARTS[i];
    let (kept, shown) = if o.key == "sensitivity" {
        let kept = controls_value(o.key)?;
        (kept.clone(), kept)
    } else {
        // (What the start does not take either, `parse_budget_mb`, leaves the option at its default.)
        let mb = menu::value(s, o.key).filter(|_| in_mb(o.key))?.parse::<u64>().ok()?;
        if !(1..=1 << 20).contains(&mb) {
            return None;
        }
        (mb.to_string(), format!("{mb} MB"))
    };
    let now: f32 = kept.parse().ok()?;
    let listed = o.values.iter().any(|(v, _)| v.parse::<f32>().is_ok_and(|v| (v - now).abs() < 0.001));
    (!listed).then(|| (index_of(o.values, &kept), shown))
}

/// What a start option has, to be known again: its value as kept, or one of the player's own as shown.
pub(super) fn kept(s: &State, i: usize) -> String {
    by_hand(s, i).map_or_else(|| STARTS[i].values[current(s, i)].0.to_owned(), |own| own.1)
}

/// The name of what [`kept`] said.
pub(super) fn name_of_kept(i: usize, kept: &str) -> String {
    super::choices::figure(STARTS[i].values.iter().find(|(v, _)| *v == kept).map_or(kept, |v| name(v.1)).to_owned())
}

/// The memory budget a start option asks for, in MB, whoever set it; none where it asks for none.
pub(super) fn asked_mb(s: &State, i: usize) -> Option<u64> {
    let o = &STARTS[i];
    let first = o.first.filter(|_| fixed(i));
    let said = if in_mb(o.key) { first.map_or_else(|| menu::value(s, o.key), |f| given(f, std::env::args())) } else { None };
    said?.trim().parse().ok().filter(|mb| *mb != 0)
}

/// What the title streams with on this card when nothing is asked for, in MB; 0 before it runs.
pub(super) fn stream_budget_by_itself() -> u64 {
    #[cfg(test)]
    if let mb @ 1.. = A_CARDS.load(std::sync::atomic::Ordering::Relaxed) {
        return mb;
    }
    leonida_gpu::pager::budget_by_itself().unwrap_or(0)
}

/// [`stream_budget_by_itself`] for the pictures of the menu, where no title runs.
#[cfg(test)]
pub(super) static A_CARDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The least streaming budget that does for a card with `mb` MB of one by itself.
pub(super) fn enough_of(mb: u64) -> u64 {
    mb / 4 * 3
}

/// The least a memory budget is offered at on this PC, in MB (0: any): three quarters of what the title streams with on
/// this card when nothing is asked for, under which it is refused its loads and scenery stays missing; and half of the
/// card's memory for the budget of all of it.
pub(super) fn least_mb(key: &str) -> u64 {
    match key {
        "stream_budget" => enough_of(stream_budget_by_itself()),
        // (A card of 8 GB for the tests, whatever PC they run on.)
        "card_budget" if cfg!(test) => 8192 / 2,
        "card_budget" => super::recommend::hardware().vram_mb / 2,
        _ => 0,
    }
}

/// The places of the values a start option offers, `least` being [`least_mb`]'s: all but a budget too low for the card.
pub(super) fn offered(i: usize, least: u64) -> Vec<usize> {
    let enough = |v: &str| !in_mb(STARTS[i].key) || v.parse::<u64>().map_or(true, |mb| mb >= least);
    STARTS[i].values.iter().enumerate().filter(|(_, v)| enough(v.0)).map(|(at, _)| at).collect()
}

/// What the variable or the command line says of a start option it fixes ([`fixed`]), named as that value is, or as
/// it is written where it is none of those listed. None for `controls.ini`'s, whose value in use is known
/// ([`controls_value`]).
pub(super) fn fixed_text(i: usize) -> Option<String> {
    let o = &STARTS[i];
    let first = o.first.filter(|_| o.store == Store::Menu && fixed(i))?;
    let said = if first.starts_with("--") { given(first, std::env::args())? } else { std::env::var(first).ok()? };
    Some(super::choices::figure(text_of(o, said.trim())))
}

/// The value of `option` on a command line (`--option=value` or `--option value`).
fn given(option: &str, mut args: impl Iterator<Item = String>) -> Option<String> {
    while let Some(arg) = args.next() {
        match arg.strip_prefix(option) {
            Some("") => return args.next(),
            Some(rest) if rest.starts_with('=') => return Some(rest[1..].to_owned()),
            _ => {}
        }
    }
    None
}

/// The name of the value a variable or the command line gives a start option.
fn text_of(o: &Start, said: &str) -> String {
    // (`LEONIDA_NO_ADVISOR=1` turns its option off.)
    let value = match o.key {
        "advisor" if said == "1" => "0",
        "advisor" => "1",
        key => written_as(key, said),
    };
    match o.values.iter().find(|(v, _)| v.eq_ignore_ascii_case(value)) {
        Some(&(_, text)) => name(text).to_owned(),
        None if in_mb(o.key) => format!("{value} MB"),
        None => value.to_owned(),
    }
}

/// The index of a start option's value as kept (0, the default, when not kept).
pub(super) fn current(s: &State, i: usize) -> usize {
    if STARTS[i].key == "graphics_preset" {
        return usize::from(performance_backup_available(s));
    }
    let o = &STARTS[i];
    let kept = match o.store {
        Store::Menu => menu::value(s, o.key),
        Store::Controls => return controls_value(o.key).map_or(0, |k| index_of(o.values, &k)),
    };
    kept.and_then(|k| o.values.iter().position(|(v, _)| *v == written_as(o.key, &k))).unwrap_or(0)
}

/// The value `kept` of the menu's file stands for: one written there by hand
/// as `LEONIDA_FG_BACKEND` takes it, as the menu keeps it.
fn written_as<'a>(key: &str, kept: &'a str) -> &'a str {
    if key == "fg_backend" && kept == "ngx" { "own" } else { kept }
}

/// Whether what goes first (the environment, the command line) fixes the option.
pub(super) fn fixed(i: usize) -> bool {
    match STARTS[i].first {
        Some(first) if first.starts_with("--") => std::env::args().any(|a| a == first || a.starts_with(&format!("{first}="))),
        Some(var) => set_by_player(var),
        None => false,
    }
}

/// Whether the environment has `var` from elsewhere than the menu: it goes before the menu then.
pub(super) fn set_by_player(var: &str) -> bool {
    std::env::var_os(var).is_some_and(|v| !v.is_empty())
        && !SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|v| *v == var)
}

/// The variables `leonida run` set from the menu's file, or F1 since (not fixed by the user).
static SET_BY_MENU: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Notes that `var` is set from the menu: from its file at the start, or as its row changes.
pub fn set_by_menu(var: &'static str) {
    let mut set = SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner());
    if !set.contains(&var) {
        set.push(var);
    }
}

/// A start option set to its value `to` and kept. What it was at the start is noted where it waits for the next one
/// (`look::Place::started_with`), by whatever it is changed: its row, an import, the recommended settings.
pub(super) fn set(s: &mut State, i: usize, to: usize) {
    let o = &STARTS[i];
    if !super::look::start_is_live(s, o.key) {
        let was = kept(s, i);
        s.menu.look.started_with.entry(i).or_insert(was);
    }
    let value = o.values[to].0;
    match o.store {
        Store::Menu => menu::set_value(s, o.key, (to != 0 && !value.is_empty()).then_some(value)),
        Store::Controls => {
            let done = set_controls_value(o.key, value);
            println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
            if let Err(e) = done {
                println!("settings       menu: controls.ini not written ({e})");
                s.menu.note = Some(leonida_core::i18n::format(
                    "look.key.failed",
                    &[&leonida_core::i18n::text(&format!("look.start.{}.label", o.key)), &e],
                ));
            }
            return;
        }
    }
    let given = super::live::give(o.key, value);
    if o.key == "controls"
        && value != "pad"
        && !mouse::live_enabled()
        && mouse::controls_mode() != mouse::ControlsMode::Pad
        && let Err(e) = mouse::enable()
    {
        println!("settings       menu: controls.ini not written ({e})");
    }
    if given {
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "display_mode" {
        // Also at once, as Alt+Enter does.
        let now = leonida_gpu::set_borderless(value == "borderless");
        println!("settings       menu: display_mode -> {}{}", name(o.values[to].1), if now { "" } else { " at the next start" });
        return;
    }
    if o.key == "ds_trigger_strength" {
        crate::modules::gameinput::set_dualsense_trigger_intensity(value);
        println!("settings       menu: ds_trigger_strength -> {}", name(o.values[to].1));
        return;
    }
    if let Some(option) = pad_option(o.key) {
        options::set(option, value.parse().ok().filter(|_| to != 0));
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "ds_lightbar" {
        crate::modules::gameinput::set_dualsense_lightbar((value != "dynamic").then_some(value));
        println!("settings       menu: ds_lightbar -> {}", name(o.values[to].1));
        return;
    }
    if o.key == "ds_haptics" {
        let now = crate::modules::gameinput::set_dualsense_haptics(value);
        println!(
            "settings       menu: ds_haptics -> {}{}",
            name(o.values[to].1),
            if now { "" } else { " at the next start" }
        );
        return;
    }
    println!("settings       menu: {} at the next start -> {}", o.key, name(o.values[to].1));
}

/// Alt+Enter switched the window (`leonida_gpu::on_alt_enter`): the display
/// mode is kept as the menu's row keeps it, so the row shows what is on the
/// screen and the next start opens in it. Nothing is kept while the
/// environment or the command line fixes the option, as it goes first at the
/// next start anyway.
pub(super) fn alt_enter_switched(s: &mut State, borderless: bool) {
    let Some(i) = STARTS.iter().position(|o| o.key == "display_mode") else {
        return;
    };
    if fixed(i) {
        return;
    }
    let o = &STARTS[i];
    let wanted = if borderless { "borderless" } else { "windowed" };
    let to = o.values.iter().position(|(v, _)| *v == wanted).unwrap_or(0);
    if current(s, i) == to {
        return;
    }
    menu::set_value(s, o.key, (to != 0).then_some(o.values[to].0));
    println!("settings       Alt+Enter: display_mode -> {} (kept for the next start)", name(o.values[to].1));
}

pub(super) const PERFORMANCE_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "ultra performance"),
    ("texture_detail", "2 levels down"),
];
const PERFORMANCE_BACKUP_MARKER: &str = "performance_preset_backup";

fn performance_backup_key(key: &str) -> String {
    format!("{PERFORMANCE_BACKUP_MARKER}_{key}")
}

pub(super) fn performance_backup_available(s: &State) -> bool {
    menu::value(s, PERFORMANCE_BACKUP_MARKER).as_deref() == Some("1")
}

/// Apply only the two graphics options with a documented, direct performance
/// trade-off. Save their previous values in menu_style.ini for later restore.
pub(super) fn apply_performance_preset(s: &mut State) {
    let had_backup = performance_backup_available(s);
    let targets: Vec<(usize, &str, super::Pick)> = PERFORMANCE_SETTINGS
        .iter()
        .filter_map(|&(key, value)| {
            let index = s.opts.iter().position(|o| o.def.key == key)?;
            let opt = &s.opts[index];
            if opt.env.is_some() {
                return None;
            }
            Some((index, key, super::parse(opt.def, value)?))
        })
        .collect();

    if targets.is_empty() {
        s.menu.note = Some(leonida_core::i18n::text("look.preset.performance.fixed").to_owned());
        return;
    }

    if !had_backup {
        for &(index, key, _) in &targets {
            let opt = &s.opts[index];
            let previous = opt.wanted.map_or_else(
                || "default".to_owned(),
                |i| opt.def.choices[i].text.to_owned(),
            );
            menu::set_value(s, &performance_backup_key(key), Some(&previous));
        }
        menu::set_value(s, PERFORMANCE_BACKUP_MARKER, Some("1"));
    }

    for (index, _, value) in targets {
        menu::change(s, index, value);
    }
    s.menu.note = Some(leonida_core::i18n::text("look.preset.performance.applied").to_owned());
}

/// Restore the exact values captured before the first preset application.
pub(super) fn restore_performance_preset(s: &mut State) {
    if !performance_backup_available(s) {
        s.menu.note = Some(leonida_core::i18n::text("look.preset.performance.no_backup").to_owned());
        return;
    }

    let previous: Vec<(usize, super::Pick)> = PERFORMANCE_SETTINGS
        .iter()
        .filter_map(|&(key, _)| {
            let value = menu::value(s, &performance_backup_key(key))?;
            let index = s.opts.iter().position(|o| o.def.key == key)?;
            Some((index, super::parse(s.opts[index].def, &value)?))
        })
        .collect();

    for (index, value) in previous {
        menu::change(s, index, value);
    }
    for &(key, _) in PERFORMANCE_SETTINGS {
        menu::set_value(s, &performance_backup_key(key), None);
    }
    menu::set_value(s, PERFORMANCE_BACKUP_MARKER, None);
    s.menu.note = Some(leonida_core::i18n::text("look.preset.performance.restored").to_owned());
}

pub(super) fn toggle_performance_preset(s: &mut State) {
    if performance_backup_available(s) {
        restore_performance_preset(s);
    } else {
        apply_performance_preset(s);
    }
}

// ---------------------------------------------------------------- restart

/// Starts leonida again with the same command line and ends this run. The
/// variables `leonida run` set from the menu's file are left out, so the new
/// run reads that file again. False if the new run could not be started.
pub(super) fn restart() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1));
    for var in SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env_remove(var);
    }
    // A save under way is made before there is another game to read it (and one begun meanwhile, below).
    crate::modules::xgamesave::settle();
    match cmd.spawn() {
        Ok(_) => {
            println!("settings       menu: restarting");
            leonida_loader::last_steps::said(format_args!("the end: started again from the F1 menu"));
            // The others are told, as at any other end (`lifecycle::end`).
            crate::online::leave_within(std::time::Duration::from_millis(700));
            crate::modules::gameinput::shutdown();
            crate::modules::xgamesave::settle();
            std::process::exit(0);
        }
        Err(e) => {
            println!("settings       menu: restart not started ({e})");
            false
        }
    }
}

// ------------------------------------------------------------ shader heap

/// NVIDIA's shader heap for leonida.exe as read at the start: none if it
/// could not be read (no NVIDIA driver), else the profile's size in MiB
/// (none: the driver's default, 512).
static HEAP: Mutex<Option<Option<u32>>> = Mutex::new(None);

/// The shader heap as `leonida run` read it at the start; said in the log, as
/// device-removed reports need it (the driver's 512 MiB default is a known
/// cause of 0x887A0005, #2925).
pub fn shader_heap_is(read: Option<Option<u32>>) {
    if let Some(line) = heap_line(read) {
        println!("nvidia         {line}");
    }
    *HEAP.lock().unwrap_or_else(|e| e.into_inner()) = read;
}

/// The log's line for the heap read at the start (`None`: no NVIDIA driver,
/// nothing to say).
fn heap_line(read: Option<Option<u32>>) -> Option<String> {
    Some(match read? {
        None => "shader heap: 512 MiB, the driver's default (`leonida nv-profile` raises it)".to_owned(),
        Some(mb) => format!("shader heap: {mb} MiB, from the driver profile"),
    })
}

pub(super) fn heap() -> Option<Option<u32>> {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sizes `leonida nv-profile` sets.
pub(super) const HEAPS: [u32; 2] = [1024, 2048];

/// What became of a size asked of Windows for the shader heap ([`ask_heap`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Answer {
    /// The driver has it, for the next start.
    Set,
    /// The player said no to Windows.
    Refused,
    /// It could not be asked for, or the driver did not take it.
    Failed,
}

/// How the asking for the shader heap stands.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct HeapTold {
    /// The size the driver was given in this run, if any.
    pub(super) set: Option<u32>,
    /// The size Windows asks the player about right now.
    pub(super) waiting: Option<u32>,
    /// What became of the last one asked for.
    pub(super) last: Option<Answer>,
}

/// The menu's side of the asking: told by the thread that asks, which nothing waits for. The lock is never held while
/// Windows does.
#[derive(Default)]
pub(super) struct HeapAsk {
    told: Arc<Mutex<HeapTold>>,
    /// Who answers instead of Windows: no test asks for real.
    #[cfg(test)]
    pub(super) answers: Option<Arc<dyn Fn(u32) -> Answer + Send + Sync>>,
}

impl HeapAsk {
    fn lock(told: &Mutex<HeapTold>) -> MutexGuard<'_, HeapTold> {
        told.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn told(&self) -> HeapTold {
        *Self::lock(&self.told)
    }

    /// What became of the last one is said no longer: another is about to be asked for.
    pub(super) fn forget_last(&self) {
        Self::lock(&self.told).last = None;
    }

    #[cfg(test)]
    pub(super) fn tell(&self, told: HeapTold) {
        *Self::lock(&self.told) = told;
    }
}

/// Asks for a heap of `mb` MiB on a thread of its own, one at a time: Windows has the player consent to it first, which
/// takes as long as they like, and the menu, the game's keys and its window go on meanwhile. The thread holds nothing and
/// nobody waits for it, so the menu can be shut and the game ended before the player has answered.
pub(super) fn ask_heap(s: &State, mb: u32) {
    let ask = &s.menu.heap;
    {
        let mut told = HeapAsk::lock(&ask.told);
        if told.waiting.is_some() {
            return;
        }
        (told.waiting, told.last) = (Some(mb), None);
    }
    println!("settings       menu: shader heap {mb} MiB: asked for as Administrator");
    let told = Arc::clone(&ask.told);
    #[cfg(test)]
    let answers = ask.answers.clone();
    // (Of the window the key was pressed in, so that Windows asks in front of it.)
    #[cfg(not(test))]
    let owner = super::share::game_window();
    let begun = std::thread::Builder::new().name("leonida-heap-ask".into()).spawn(move || {
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            #[cfg(test)]
            return answers.map_or(Answer::Refused, |answer| answer(mb));
            #[cfg(not(test))]
            as_administrator(mb, owner)
        }))
        .unwrap_or(Answer::Failed);
        println!(
            "settings       menu: shader heap {mb} MiB {}",
            match answer {
                Answer::Set => "set for the next start",
                Answer::Refused => "not set (refused)",
                Answer::Failed => "not set (it failed)",
            }
        );
        let mut told = HeapAsk::lock(&told);
        (told.waiting, told.last) = (None, Some(answer));
        if answer == Answer::Set {
            told.set = Some(mb);
        }
    });
    if let Err(e) = begun {
        println!("settings       menu: shader heap {mb} MiB not asked for ({e})");
        let mut told = HeapAsk::lock(&ask.told);
        (told.waiting, told.last) = (None, Some(Answer::Failed));
    }
}

/// `leonida nv-profile`'s arguments for a heap of `mb` MiB, for leonida.exe and the title's executable.
#[cfg(all(windows, not(test)))]
fn heap_arguments(mb: u32) -> String {
    let mut params = format!("nv-profile --mb {mb}");
    // `leonida run <title exe> ...`: the title's executable by its name.
    if let Some(title) = std::env::args().nth(2).as_deref().and_then(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()))
        && title.to_ascii_lowercase().ends_with(".exe")
    {
        params.push_str(&format!(" --exe \"{title}\""));
    }
    params
}

/// Runs `leonida nv-profile --mb <mb>` as Administrator and waits for the player's answer to Windows, then for it to end.
/// On a thread of its own, with nothing locked.
///
/// `owner` is the game's window, 0 for none: Windows asks in front of it if it is in front, and else leaves the question
/// in the taskbar. The Shell sends that window a `WM_NOTIFY` as it begins and as it ends, and waits for its thread to take
/// them (measured with the verb "open": a window whose thread takes no message holds the call up). So this is only for a
/// thread that holds nothing the window's procedure wants, the menu's lock first.
#[cfg(all(windows, not(test)))]
fn as_administrator(mb: u32, owner: isize) -> Answer {
    use std::ffi::c_void;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

    /// `SHELLEXECUTEINFOW`.
    #[repr(C)]
    struct Execute {
        size: u32,
        mask: u32,
        hwnd: *mut c_void,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
        instance: *mut c_void,
        id_list: *mut c_void,
        class: *const u16,
        class_key: *mut c_void,
        hot_key: u32,
        icon: *mut c_void,
        process: *mut c_void,
    }
    const _: () = assert!(size_of::<Execute>() == 112);
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteExW(what: *mut Execute) -> i32;
    }
    /// The process is given back; the call is over when it returns; what fails is for the menu to say.
    const NO_CLOSE_PROCESS: u32 = 0x40;
    const NO_ASYNC: u32 = 0x100;
    const NO_UI: u32 = 0x400;
    /// Far longer than the driver takes for it.
    const ENDS_WITHIN_MS: u32 = 60_000;

    let Ok(exe) = std::env::current_exe() else { return Answer::Failed };
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&heap_arguments(mb)));
    let mut what = Execute {
        size: size_of::<Execute>() as u32,
        mask: NO_CLOSE_PROCESS | NO_ASYNC | NO_UI,
        hwnd: owner as *mut c_void,
        verb: verb.as_ptr(),
        file: file.as_ptr(),
        params: params.as_ptr(),
        dir: std::ptr::null(),
        // Hidden: it has nothing to show.
        show: 0,
        instance: std::ptr::null_mut(),
        id_list: std::ptr::null_mut(),
        class: std::ptr::null(),
        class_key: std::ptr::null_mut(),
        hot_key: 0,
        icon: std::ptr::null_mut(),
        process: std::ptr::null_mut(),
    };
    // SAFETY: the Shell wants COM on the thread, begun and ended here; zero-ended strings that live through the call; the
    // process's handle, if any, is this thread's to close.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let started = ShellExecuteExW(&mut what) != 0;
        let error = if started { 0 } else { GetLastError() };
        if com.is_ok() {
            CoUninitialize();
        }
        if !started {
            println!("settings       menu: shader heap: not started (error {error})");
            return if error == ERROR_CANCELLED { Answer::Refused } else { Answer::Failed };
        }
        if what.process.is_null() {
            return Answer::Set;
        }
        let mut code = 0;
        let ended = WaitForSingleObject(what.process, ENDS_WITHIN_MS) == WAIT_OBJECT_0
            && GetExitCodeProcess(what.process, &mut code) != 0;
        CloseHandle(what.process);
        // (Not over by then: it was started, and the next start reads what the driver has.)
        if ended && code != 0 {
            println!("settings       menu: shader heap: `leonida nv-profile` ended with {code}");
            return Answer::Failed;
        }
        Answer::Set
    }
}

#[cfg(all(not(windows), not(test)))]
fn as_administrator(_mb: u32, _owner: isize) -> Answer {
    Answer::Failed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heap's size reaches the log at the start (#2925), and nothing is
    /// said without an NVIDIA driver.
    #[test]
    fn heap_line_says_the_size_and_nothing_without_an_nvidia_driver() {
        assert_eq!(heap_line(None), None);
        assert_eq!(
            heap_line(Some(None)).as_deref(),
            Some("shader heap: 512 MiB, the driver's default (`leonida nv-profile` raises it)")
        );
        assert_eq!(heap_line(Some(Some(2048))).as_deref(), Some("shader heap: 2048 MiB, from the driver profile"));
    }

    /// A sensitivity as the layer writes it (two decimals) is found by its
    /// value, one between two of the list is the nearest.
    #[test]
    fn a_sensitivity_is_found_by_its_value() {
        let values = STARTS[start("sensitivity").expect("sensitivity")].values;
        for (kept, shown) in [("1.50", "1.5"), ("2.00", "2"), ("1.00", "1"), ("0.35", "0.35"), ("2.9", "3"), ("x", "1")] {
            assert_eq!(values[index_of(values, kept)].0, shown, "{kept}");
        }
    }

    #[test]
    fn performance_preset_only_uses_known_picture_settings() {
        for &(key, value) in PERFORMANCE_SETTINGS {
            let setting = leonida_game::settings::SETTINGS
                .iter()
                .find(|setting| setting.key == key)
                .unwrap();
            assert_eq!(
                setting.page,
                leonida_game::settings::Page::Picture,
                "{key} must remain a tested picture setting"
            );
            assert!(super::super::parse(setting, value).is_some(), "{key} must offer {value}");
        }
    }

    /// A state over an empty settings file in `dir`.
    fn scratch_state(dir: &std::path::Path) -> State {
        State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts: Vec::new(),
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    /// A budget written by hand is what the start takes: it is shown, not the first of the list, which it is not. The
    /// list opens at the nearest one, and one of the list can still be chosen, the first ("Auto") included.
    #[test]
    fn a_budget_written_by_hand_is_shown_as_it_is() {
        let i = start("card_budget").expect("card_budget");
        if fixed(i) {
            return;
        }
        let dir = std::env::temp_dir().join(format!("leonida-extra-budget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = scratch_state(&dir);
        let shown = |s: &State| {
            let c = super::super::choices::of(s, super::super::look::Item::Start(i)).expect("values");
            (c.shown().to_owned(), c.list[c.at].name.clone(), c.changed())
        };
        let auto = name("menu.choice.auto").to_owned();
        assert_eq!(shown(&s), (auto.clone(), auto.clone(), false));
        menu::set_value(&mut s, "card_budget", Some("7000"));
        assert_eq!(shown(&s), ("7000 MB".to_owned(), "6144 MB".to_owned(), true));
        super::super::look::set_to(&mut s, super::super::look::Item::Start(i), 2);
        assert_eq!(shown(&s), ("6144 MB".to_owned(), "6144 MB".to_owned(), true), "one of the list");
        menu::set_value(&mut s, "card_budget", Some("7000"));
        super::super::look::set_to(&mut s, super::super::look::Item::Start(i), 0);
        assert_eq!(menu::value(&s, "card_budget"), None, "Auto again");
        // What the start does not take either leaves the default.
        for no in ["a lot", "0", "-3", "1048577"] {
            menu::set_value(&mut s, "card_budget", Some(no));
            assert_eq!(shown(&s).0, auto, "{no}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Who had switched the speaker on in an earlier version has the calls on
    /// the usual output as well, and not on the pad alone.
    #[test]
    fn a_speaker_switched_on_in_an_earlier_version_keeps_the_usual_output() {
        let dir = std::env::temp_dir().join(format!("leonida-extra-speaker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = scratch_state(&dir);
        let i = start("ds_speaker").expect("the option");
        let shown = [None, Some("1"), Some("2"), Some("3"), Some("0")].map(|kept| {
            menu::set_value(&mut s, "ds_speaker", kept);
            STARTS[i].values[current(&s, i)].1
        });
        let _ = std::fs::remove_dir_all(&dir);
        let both = "look.speaker.both";
        assert_eq!(shown, [both, both, both, "look.speaker.pad", "menu.choice.off"]);
        assert!(STARTS[i].values.iter().all(|(value, _)| *value != "1"), "written by an earlier version for on");
    }

    #[test]
    fn only_a_gain_the_player_had_changed_is_told() {
        assert_eq!([" 12 ", "0", "8", "8.0", "", "loud"].map(old_haptics_gain), [Some("12"), Some("0"), None, None, None, None]);
    }

    /// An option the command line or a variable fixes says what that gives it, not what the menu's file has.
    #[test]
    fn a_fixed_option_says_what_fixes_it() {
        let line = |args: &[&str]| given("--card-budget", args.iter().map(|a| (*a).to_owned()));
        assert_eq!(line(&["leonida.exe", "run", "--card-budget", "7000"]).as_deref(), Some("7000"));
        assert_eq!(line(&["leonida.exe", "--card-budget=8192", "x"]).as_deref(), Some("8192"));
        assert_eq!(line(&["leonida.exe", "--card-budgets", "1"]), None);
        assert_eq!(line(&["leonida.exe"]), None);
        let text = |key: &str, said: &str| text_of(&STARTS[start(key).expect("the option")], said);
        assert_eq!(text("card_budget", "7000"), "7000 MB");
        assert_eq!(text("card_budget", "8192"), "8192 MB");
        assert_eq!(text("display_mode", "Windowed"), name("look.display.windowed"));
        assert_eq!(text("fg_backend", "ngx"), name("look.fg_backend.leonida"));
        assert_eq!(text("ds_lightbar", "#112233"), "#112233");
        assert_eq!(text("advisor", "1"), name("menu.choice.off"));
        assert_eq!(text("advisor", "0"), name("menu.choice.on"));
    }

    /// Alt+Enter keeps the mode it switched to in the menu's file, the way
    /// the menu's row does: windowed written, borderless (the default) taken
    /// out, and a switch to what is already kept writes nothing.
    #[test]
    fn alt_enter_keeps_the_display_mode_for_the_next_start() {
        if fixed(STARTS.iter().position(|o| o.key == "display_mode").expect("display_mode")) {
            return; // LEONIDA_DISPLAY_MODE set where the tests run: the option is fixed
        }
        let dir = std::env::temp_dir().join(format!("leonida-extra-alt-enter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = scratch_state(&dir);
        let kept = |s: &State| menu::value(s, "display_mode");
        alt_enter_switched(&mut s, true);
        let after_default = kept(&s);
        alt_enter_switched(&mut s, false);
        let after_off = kept(&s);
        let file_off = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        alt_enter_switched(&mut s, false);
        let after_again = kept(&s);
        alt_enter_switched(&mut s, true);
        let after_on = kept(&s);
        let file_on = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after_default, None);
        assert_eq!(after_off.as_deref(), Some("windowed"));
        assert!(file_off.contains("display_mode = windowed"), "{file_off:?}");
        assert_eq!(after_again.as_deref(), Some("windowed"));
        assert_eq!(after_on, None);
        assert!(!file_on.contains("display_mode"), "{file_on:?}");
    }

    /// With nothing kept the display mode is borderless; a kept `windowed`
    /// stays windowed and a kept `borderless` (written while windowed was
    /// the default) still means borderless.
    #[test]
    fn the_display_mode_is_borderless_unless_windowed_is_kept() {
        let i = start("display_mode").expect("display_mode");
        assert_eq!(STARTS[i].values[0].0, "borderless");
        let dir = std::env::temp_dir().join(format!("leonida-extra-display-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = scratch_state(&dir);
        let shown = |s: &State| STARTS[i].values[current(s, i)].0;
        let nothing = shown(&s);
        menu::set_value(&mut s, "display_mode", Some("windowed"));
        let windowed = shown(&s);
        let file = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        menu::set_value(&mut s, "display_mode", Some("borderless"));
        let borderless = shown(&s);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(nothing, "borderless");
        assert_eq!(windowed, "windowed");
        assert!(file.contains("display_mode = windowed"), "{file:?}");
        assert_eq!(borderless, "borderless");
    }

    /// VSync chosen in the menu is in `LEONIDA_VSYNC` at the next start; off, as it is by itself, it is written nowhere
    /// and nothing is given.
    #[test]
    fn vsync_is_off_by_itself_and_waits_for_the_next_start() {
        use super::super::{live, look};
        let i = start("vsync").expect("vsync");
        let &(_, var, given) = live::VARIABLES.iter().find(|v| v.0 == "vsync").expect("its variable");
        let mut s = super::super::cards::tests::state(None);
        let mut seen = vec![menu::value(&s, "vsync")];
        for to in ["menu.choice.on", "menu.choice.off"] {
            set(&mut s, i, STARTS[i].values.iter().position(|v| v.1 == to).expect(to));
            seen.push(menu::value(&s, "vsync"));
        }
        assert_eq!((var, seen.iter().map(|v| v.as_deref().and_then(given)).collect::<Vec<_>>()), ("LEONIDA_VSYNC", vec![None, Some("1"), None]));
        assert_eq!(look::at_next_start(&s, look::Item::Start(i)), Some(true));
    }

    /// The window starts borderless when `LEONIDA_DISPLAY_MODE` is unset or
    /// names a full-screen mode, and windowed only when it says so.
    #[test]
    fn the_window_starts_borderless_unless_windowed_is_asked() {
        for mode in ["", "  ", "borderless", "Borderless", "fullscreen", "exclusive", "borderless-fullscreen"] {
            assert!(leonida_gpu::starts_borderless(mode), "{mode:?}");
        }
        for mode in ["windowed", "WINDOWED", " windowed ", "window"] {
            assert!(!leonida_gpu::starts_borderless(mode), "{mode:?}");
        }
    }

    /// Off for the MFG Unlocker is written, as one found in leonida's folders may be used where nothing is said; and
    /// the default takes the line out again.
    #[test]
    fn the_mfg_unlockers_off_is_kept() {
        let i = start("mfg_unlocker").expect("mfg_unlocker");
        let dir = std::env::temp_dir().join(format!("leonida-extra-unlocker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = scratch_state(&dir);
        let kept = |s: &State| (menu::value(s, "mfg_unlocker"), STARTS[i].values[current(s, i)].1);
        let mut seen = vec![kept(&s)];
        for to in ["menu.choice.off", "menu.choice.on", "menu.choice.auto"] {
            let at = STARTS[i].values.iter().position(|v| v.1 == to).expect(to);
            set(&mut s, i, at);
            seen.push(kept(&s));
        }
        let _ = std::fs::remove_dir_all(&dir);
        let (auto, value) = ((None, "menu.choice.auto"), |v: &str| Some(v.to_owned()));
        assert_eq!(seen, [auto.clone(), (value("0"), "menu.choice.off"), (value("1"), "menu.choice.on"), auto]);
    }

    #[test]
    fn every_start_option_has_a_default_first_and_distinct_values() {
        for o in STARTS {
            let mut seen: Vec<&str> = Vec::new();
            for (v, _) in o.values {
                assert!(!seen.contains(v), "{}: {v} twice", o.key);
                seen.push(v);
            }
        }
    }
}
