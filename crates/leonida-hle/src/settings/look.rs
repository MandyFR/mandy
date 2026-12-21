//! What the settings menu shows: which tab and section each option is in,
//! the option the cursor is on and what a press does to it. How it all
//! looks is the cards' (`super::cards`).


use leonida_game::settings::{Page, When};

use crate::modules::gameinput::mouse;

use super::State;
use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, UP};

/// Where the cursor is.
#[derive(Default)]
pub(super) struct Place {
    pub(super) tab: usize,
    /// Per tab: the row picked (an index into the tab's rows).
    pub(super) row: Vec<usize>,
    /// Asking whether to reset the tab's options to their defaults.
    pub(super) ask_reset: bool,
    /// Choosing a value of the row from its list (Enter opened it): the
    /// value the cursor is on.
    pub(super) choosing: Option<usize>,
    /// The last input came from a pad: its buttons are shown at the foot.
    pub(super) pad: bool,
    /// What the mouse is over (lit there).
    pub(super) hover: Option<leonida_menu::settings::Spot>,
}

/// A row of a tab: an option (an index into the state's) or one of the menu's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Opt(usize),
    Console,
    See,
    /// The menus' size (`menu::SIZES`).
    MenuSize,
    /// How solid the menu's panel is (`menu::OPACITIES`).
    MenuOpacity,
    /// NVIDIA's shader heap.
    Heap,
    /// One of `super::extra::STARTS`.
    Start(usize),
    /// Writes every F1 setting to a shareable `.ini` (`super::share`).
    Export,
    /// Reads such a file, chosen in a dialog, and applies it.
    Import,
    /// The recommended settings for this PC, reviewed before anything
    /// changes (`super::recommend`).
    Recommend,
    /// Starts the game again (two presses).
    Restart,
    /// Keyboard driving (takes effect after a restart).
    KeyboardDriving,
    /// The ready-made set of keys (`mouse::Profile`).
    Layout,
    /// Every key and mouse setting back to its default (two presses).
    KeyReset,
    /// The key of a control, an index of `mouse::CONTROLS`.
    Bind(usize),
}

pub(super) struct Section {
    pub(super) title: &'static str,
    items: Vec<Item>,
}

pub(super) struct Tab {
    pub(super) name: &'static str,
    pub(super) sections: Vec<Section>,
}

/// The tested options' places: tab, then its sections and their keys. A
/// key that is not an option is passed over; `*` marks the menu's own rows, `=` a
/// control's key.
const LAYOUT: &[(&str, &[(&str, &[&str])])] = &[
    (
        "look.tab.display",
        &[
            ("look.section.output", &["*console", "+display_mode", "resolution", "frame_rate", "sync_interval"]),
            ("look.section.image", &["gamma", "exposure", "no_vignette"]),
            (
                "look.section.colors",
                &["color_cine", "color_saturation", "color_contrast", "color_warmth", "color_tint", "color_tint_strength"],
            ),
            ("look.section.language", &["language"]),
            ("look.section.output", &["+stretch"]),
            ("look.section.menu", &["*export", "*import", "*recommend", "picture_preset", "*restart"]),
        ],
    ),
    (
        "look.tab.controls",
        &[
            ("look.section.mouse", &["+sensitivity", "+invert_y", "+wheel_invert"]),
            ("look.section.camera", &["first_person", "+vehicle_auto_center"]),
            ("look.section.vehicle", &["*keyboard_driving"]),
            ("look.section.pad", &["+controls", "+prompts", "+ds_triggers", "+ds_trigger_strength", "+ds_lightbar", "+ds_haptics", "+haptics_gain"]),
        ],
    ),
    (
        "look.tab.keys",
        &[
            ("look.section.layout", &["*layout", "*key_reset"]),
            (
                "look.section.on_foot",
                &[
                    "=move_up", "=move_down", "=move_left", "=move_right", "=crouch", "=walk", "=sprint", "=reload",
                    "=shoot_key", "=aim_key", "=jump", "=weapon_wheel", "=cover", "=focus", "=look_behind", "=interact",
                    "=enter_vehicle", "=right_stick_mouse",
                ],
            ),
            ("look.section.vehicle", &["=handbrake", "=horn", "=radio_wheel", "=headlights"]),
            (
                "look.section.aircraft",
                &[
                    "=flight_throttle_up", "=flight_throttle_down", "=flight_yaw_left", "=flight_yaw_right",
                    "=flight_pitch_down", "=flight_pitch_up", "=flight_roll_left", "=flight_roll_right", "=flight_fire",
                    "=flight_gear",
                ],
            ),
            ("look.section.dpad", &["=menu", "=view", "=dpad_up", "=dpad_down", "=dpad_left", "=dpad_right"]),
            ("look.section.puzzle", &["=left_stick_drag", "=right_stick_drag"]),
        ],
    ),
    (
        "look.tab.hud",
        &[
            ("look.section.indicators", &["+advisor"]),
            ("look.section.menu", &["*menu_size", "*menu_opacity", "*see", "trainer"]),
        ],
    ),
    (
        "look.tab.memory",
        &[("look.section.memory", &["+stream_budget", "+card_budget", "*heap", "nvapi_cvv"])],
    ),
    (
        "look.tab.upscaling",
        &[
            ("look.section.upscaler", &["upscaler", "scaling_mode", "upscaler_mode", "upscaler_sharpening", "dlss_rr"]),
            (
                "look.section.neural",
                &[
                    "neural_rendering", "neural_intensity", "neural_tone", "neural_structure", "neural_skin", "neural_style",
                    "neural_level",
                ],
            ),
            ("look.section.detail", &["taa", "texture_detail", "+graphics_preset"]),
        ],
    ),
    (
        "look.tab.frames",
        &[
            ("look.section.generation", &["frame_generation", "frame_generator", "+fg_backend"]),
            ("look.section.compat", &["+mfg_unlocker"]),
            ("look.section.latency", &["reflex", "frame_warp"]),
            ("look.section.blur", &["motion_blur", "motion_blur_limit", "motion_blur_scale"]),
        ],
    ),
];

/// The untested options' tabs, by their keys.
const UNTESTED_TABS: [&str; 4] = ["look.tab.quality", "look.tab.shadows", "look.tab.textures", "look.tab.water"];

fn untested_tab(key: &str) -> usize {
    if key.contains("shadow") || key.starts_with("rt_") {
        1
    } else if key.starts_with("water") || key.starts_with("volumetrics") {
        3
    } else if key.starts_with("tex_")
        || key.contains("lod")
        || key.contains("texture")
        || key.contains("mip")
        || key.contains("cull")
        || key.contains("decoration")
        || key == "object_detail_distance"
    {
        2
    } else {
        0
    }
}

/// The tabs with the options there are, every option in one of them.
pub(super) fn tabs(s: &State) -> Vec<Tab> {
    let find = |key: &str| s.opts.iter().position(|o| o.def.key == key);
    let mut placed = vec![false; s.opts.len()];
    let mut tabs: Vec<Tab> = LAYOUT
        .iter()
        .map(|(name, sections)| Tab {
            name,
            sections: sections
                .iter()
                .map(|(title, keys)| Section {
                    title,
                    items: keys
                        .iter()
                        .filter_map(|&k| {
                            if k == "*see" {
                                return Some(Item::See);
                            }
                            if k == "*menu_size" {
                                return Some(Item::MenuSize);
                            }
                            if k == "*menu_opacity" {
                                return Some(Item::MenuOpacity);
                            }
                            if k == "*layout" {
                                return Some(Item::Layout);
                            }
                            if k == "*key_reset" {
                                return Some(Item::KeyReset);
                            }
                            if let Some(key) = k.strip_prefix('=') {
                                return mouse::CONTROLS.iter().position(|m| m.key == key).map(Item::Bind);
                            }
                            if k == "*heap" {
                                return Some(Item::Heap);
                            }
                            if k == "*restart" {
                                return Some(Item::Restart);
                            }
                            if k == "*export" {
                                return Some(Item::Export);
                            }
                            if k == "*import" {
                                return Some(Item::Import);
                            }
                            if k == "*recommend" {
                                return Some(Item::Recommend);
                            }
                            if k == "*keyboard_driving" {
                                return Some(Item::KeyboardDriving);
                            }
                            if let Some(key) = k.strip_prefix('+') {
                                return super::extra::start(key).map(Item::Start);
                            }
                            if k == "*console" {
                                return Some(Item::Console);
                            }
                            let o = find(k).filter(|&o| s.opts[o].def.page == Page::Picture)?;
                            placed[o] = true;
                            Some(Item::Opt(o))
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    // Tested options this layout does not name: under "Other" in the first tab.
    let other: Vec<Item> = (0..s.opts.len())
        .filter(|&o| !placed[o] && s.opts[o].def.page == Page::Picture)
        .map(Item::Opt)
        .collect();
    tabs[0].sections.push(Section { title: "look.section.other", items: other });
    let mut untested: Vec<Vec<Item>> = vec![Vec::new(); UNTESTED_TABS.len()];
    for (o, opt) in s.opts.iter().enumerate() {
        if opt.def.page == Page::Untested {
            untested[untested_tab(opt.def.key)].push(Item::Opt(o));
        }
    }
    for (name, items) in UNTESTED_TABS.iter().zip(untested) {
        tabs.push(Tab { name, sections: vec![Section { title: "look.section.untested", items }] });
    }
    for t in &mut tabs {
        t.sections.retain(|s| !s.items.is_empty());
    }
    tabs.retain(|t| !t.sections.is_empty());
    tabs
}

/// The sets of keys, in the order they are chosen from, and their names.
const LAYOUTS: [(mouse::Profile, &str); 3] = [
    (mouse::Profile::Classic, "look.layout.classic"),
    (mouse::Profile::Modern, "look.layout.modern"),
    (mouse::Profile::Custom, "look.layout.custom"),
];

fn layout_now() -> usize {
    let now = mouse::profile();
    LAYOUTS.iter().position(|l| l.0 == now).unwrap_or(0)
}

/// The name of a control of `mouse::CONTROLS`.
pub(super) fn key_label(control: usize) -> String {
    let key = mouse::CONTROLS[control].key;
    leonida_core::i18n::lookup(&format!("look.key.{key}")).unwrap_or(key).to_owned()
}

/// The keys bound to a control, as shown.
pub(super) fn key_text(control: usize) -> String {
    match mouse::binding_text(mouse::CONTROLS[control].key) {
        Some(text) if text != "none" => text,
        _ => t("look.key.none").to_owned(),
    }
}

pub(super) fn rows(tab: &Tab) -> Vec<Item> {
    tab.sections.iter().flat_map(|s| s.items.iter().copied()).collect()
}

fn t(key: &str) -> &str {
    leonida_core::i18n::text(key)
}

/// The menu's share of a press: `act`, the actions pressed or repeating.
/// How many values a row has and the index of the one it has, in the order
/// the help lists them; none for a row whose value is not chosen here.
pub(super) fn values_of(s: &State, item: &Item) -> Option<(usize, usize)> {
    match *item {
        Item::Opt(o) if s.opts[o].env.is_none() => Some((s.opts[o].shown() + 1, menu::index(s.opts[o].wanted))),
        Item::Layout => Some((LAYOUTS.len(), layout_now())),
        Item::Heap => {
            let now = super::extra::asked().or(super::extra::heap().flatten());
            Some((super::extra::HEAPS.len(), super::extra::HEAPS.iter().position(|&mb| Some(mb) == now).unwrap_or(0)))
        }
        Item::Start(i) if !super::extra::fixed(i) => Some((super::extra::STARTS[i].values.len(), super::extra::current(s, i))),
        Item::See => Some((menu::SEES.len(), menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(0))),
        Item::MenuSize => Some((menu::SIZES.len(), position(&menu::SIZES, menu::menu_size(s)))),
        Item::MenuOpacity => Some((menu::OPACITIES.len(), position(&menu::OPACITIES, menu::menu_opacity(s)))),
        Item::Console if !menu::console_fixed() => Some((2, usize::from(menu::series_s(s)))),
        Item::KeyboardDriving => Some((2, usize::from(mouse::keyboard_driving_wanted()))),
        _ => None,
    }
}

/// The row given its value `to`, an index as [`values_of`] counts.
pub(super) fn set_to(s: &mut State, item: Item, to: usize) {
    match item {
        Item::Opt(o) => {
            if menu::index(s.opts[o].wanted) != to && menu::offered(s, o, menu::pick(to)) {
                menu::player_picked(s, o);
                menu::change(s, o, menu::pick(to));
            }
        }
        Item::Layout => {
            if to != layout_now()
                && let Err(e) = mouse::set_profile(LAYOUTS[to].0)
            {
                s.menu.note = Some(leonida_core::i18n::format("look.key.failed", &[&t("look.layout.label"), &e]));
            }
        }
        Item::Heap => {
            let mb = super::extra::HEAPS[to];
            let now = super::extra::asked().or(super::extra::heap().flatten());
            if Some(mb) != now && !super::extra::set_heap(mb) {
                s.menu.note = Some(t("look.heap.refused").to_owned());
            }
        }
        Item::Start(i) => {
            if super::extra::current(s, i) != to || super::extra::own_text(i).is_some() {
                super::extra::set(s, i, to);
            }
        }
        Item::See => menu::set_see(s, menu::SEES[to]),
        Item::MenuSize => menu::set_menu_size(s, menu::SIZES[to]),
        Item::MenuOpacity => menu::set_menu_opacity(s, menu::OPACITIES[to]),
        Item::Console => {
            if (to == 1) != menu::series_s(s) {
                menu::switch_console(s);
            }
        }
        Item::KeyboardDriving => menu::set_keyboard_driving(s, to != 0),
        Item::Restart | Item::Export | Item::Import | Item::Recommend | Item::KeyReset | Item::Bind(_) => {}
    }
}

/// The cursor put on row `row` of tab `tab` (a click on its card), out of a
/// list being chosen from.
pub(super) fn select(s: &mut State, tab: usize, row: usize) {
    let n = tabs(s).len();
    s.menu.look.row.resize(n, 0);
    if tab < n {
        s.menu.look.tab = tab;
        s.menu.look.row[tab] = row;
    }
    s.menu.note = None;
    s.menu.look.choosing = None;
}

/// Tab `tab` brought up (a click on its name), on the row it was left at.
pub(super) fn select_tab(s: &mut State, tab: usize) {
    let row = s.menu.look.row.get(tab).copied().unwrap_or(0);
    select(s, tab, row);
}

/// The wheel turned `notches` (up positive): the cursor moves a row a notch,
/// or a value of the list being chosen from, and stops at either end (where
/// the keys go round). Whether it moved.
pub(super) fn wheel(s: &mut State, notches: i32) -> bool {
    let tabs = tabs(s);
    let n = tabs.len();
    if n == 0 || s.menu.look.ask_reset {
        return false;
    }
    s.menu.look.row.resize(n, 0);
    let tab = s.menu.look.tab.min(n - 1);
    let list = rows(&tabs[tab]);
    if list.is_empty() {
        return false;
    }
    let at = s.menu.look.row[tab].min(list.len() - 1);
    let step = |from: usize, len: usize| {
        (from as i64 - i64::from(notches)).clamp(0, len as i64 - 1) as usize
    };
    let moved = if let Some(k) = s.menu.look.choosing {
        let len = values_of(s, &list[at]).map_or(1, |(len, _)| len);
        s.menu.look.choosing = Some(step(k, len));
        s.menu.look.choosing != Some(k)
    } else {
        s.menu.look.row[tab] = step(at, list.len());
        s.menu.look.row[tab] != at
    };
    if moved {
        s.menu.note = None;
    }
    moved
}

/// Where `now` is among `values` (the first where it is none of them).
fn position(values: &[u8], now: u8) -> usize {
    values.iter().position(|&v| v == now).unwrap_or(0)
}

/// The value of `values` a press goes to from `now`: the default on a reset, else the one before or after, going
/// round.
fn step_in(values: &[u8], now: u8, default: u8, reset: bool, back: bool) -> u8 {
    if reset {
        return default;
    }
    let n = values.len();
    let at = position(values, now);
    values[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

/// Keyboard driving's default, on but with the Modern PC keys (0 off, 1 on).
fn keyboard_driving_default() -> usize {
    usize::from(mouse::profile() != mouse::Profile::Modern)
}

/// Every key and mouse setting back to its default.
fn reset_keys(s: &mut State) {
    s.menu.note = Some(match mouse::reset_defaults() {
        Ok(_) => t("look.key_reset.done").to_owned(),
        Err(e) => leonida_core::i18n::format("look.key.failed", &[&t("look.key_reset.label"), &e]),
    });
}

/// The menu's share of a press: `act`, the actions pressed or repeating.
pub(super) fn act_on(s: &mut State, act: u32) {
    let tabs = tabs(s);
    let n = tabs.len();
    s.menu.look.row.resize(n, 0);
    s.menu.look.tab = s.menu.look.tab.min(n - 1);
    let tab = s.menu.look.tab;
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row[tab].min(list.len().saturating_sub(1));
    let armed = s.menu.note.as_deref() == Some(t("look.restart.again"));
    let key_reset_armed = s.menu.note.as_deref() == Some(t("look.key_reset.again"));
    s.menu.note = None;
    // Reset the tab? Yes or no, nothing else.
    if s.menu.look.ask_reset {
        if act & CONFIRM != 0 {
            for item in &list {
                match *item {
                    Item::Opt(o) if s.opts[o].env.is_none() => menu::change(s, o, None),
                    // The mouse's rows with the rest of their tab.
                    Item::Start(i) if super::extra::of_controls(i) && !super::extra::fixed(i) => super::extra::set(s, i, 0),
                    Item::KeyReset => reset_keys(s),
                    Item::KeyboardDriving if mouse::keyboard_driving_wanted() != (keyboard_driving_default() == 1) => {
                        menu::set_keyboard_driving(s, keyboard_driving_default() == 1)
                    }
                    _ => {}
                }
            }
            s.menu.look.ask_reset = false;
        } else if act & BACK != 0 {
            s.menu.look.ask_reset = false;
        }
        return;
    }
    // Choosing from the row's list: up and down move, Enter takes, back leaves.
    if let Some(k) = s.menu.look.choosing {
        let Some((n, _)) = list.get(at).and_then(|i| values_of(s, i)) else {
            s.menu.look.choosing = None;
            return;
        };
        if act & UP != 0 {
            s.menu.look.choosing = Some((k + n - 1) % n);
        } else if act & DOWN != 0 {
            s.menu.look.choosing = Some((k + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.look.choosing = None;
            set_to(s, list[at], k);
        } else if act & BACK != 0 {
            s.menu.look.choosing = None;
        }
        return;
    }
    if act & UP != 0 {
        s.menu.look.row[tab] = (at + list.len() - 1) % list.len();
    } else if act & DOWN != 0 {
        s.menu.look.row[tab] = (at + 1) % list.len();
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + n - 1) % n;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % n;
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & CONFIRM != 0
        && let Some((n, now)) = list.get(at).and_then(|i| values_of(s, i))
        && n > 2
    {
        s.menu.look.choosing = Some(now);
    } else if act & (LEFT | RIGHT | CONFIRM | RESET) != 0 {
        let back = act & LEFT != 0;
        match list.get(at) {
            Some(Item::Export) => {
                if act & CONFIRM != 0 {
                    s.menu.note = Some(super::share::export(s));
                }
            }
            Some(Item::Import) => {
                if act & CONFIRM != 0 {
                    s.menu.note = Some(super::share::start_import(s));
                }
            }
            Some(Item::Recommend) => {
                if act & CONFIRM != 0 {
                    super::recommend::open(s);
                }
            }
            Some(Item::Restart) => {
                if act & CONFIRM != 0 {
                    if !armed {
                        s.menu.note = Some(t("look.restart.again").to_owned());
                    } else if !super::extra::restart() {
                        s.menu.note = Some(t("look.restart.failed").to_owned());
                    }
                }
            }
            // A set of keys replaces every key: only Enter in the list takes it.
            Some(Item::Layout) => {
                let (now, n) = (layout_now(), LAYOUTS.len());
                s.menu.look.choosing = Some(if act & RESET != 0 {
                    0
                } else if back {
                    (now + n - 1) % n
                } else {
                    (now + 1) % n
                });
            }
            Some(Item::KeyReset) => {
                if act & CONFIRM != 0 {
                    if key_reset_armed {
                        reset_keys(s);
                    } else {
                        s.menu.note = Some(t("look.key_reset.again").to_owned());
                    }
                }
            }
            Some(&Item::Bind(c)) => {
                if act & CONFIRM != 0 {
                    menu::start_rebind(s, c);
                } else if act & RESET != 0 {
                    let done = mouse::default_control(mouse::CONTROLS[c].key).map(|_| ());
                    s.menu.note = Some(menu::bound_note(c, done));
                }
            }
            Some(Item::Heap) => {
                if act & RESET == 0 {
                    let now = super::extra::asked().or(super::extra::heap().flatten());
                    let to = match now {
                        Some(1024) if !back => 2048,
                        Some(2048) if back => 1024,
                        Some(mb @ (1024 | 2048)) => mb,
                        _ => if back { 2048 } else { 1024 },
                    };
                    if Some(to) != now && !super::extra::set_heap(to) {
                        s.menu.note = Some(t("look.heap.refused").to_owned());
                    }
                }
            }
            Some(&Item::Start(i)) if super::extra::STARTS[i].key == "graphics_preset" => {
                if act & CONFIRM != 0 {
                    super::extra::toggle_performance_preset(s);
                } else if act & RIGHT != 0 {
                    super::extra::apply_performance_preset(s);
                } else if act & (RESET | LEFT) != 0 {
                    super::extra::restore_performance_preset(s);
                }
            }
            Some(&Item::Start(i)) if super::extra::fixed(i) => {
                s.menu.note = Some(t("look.start.fixed").to_owned());
            }
            Some(&Item::Start(i)) => {
                let n = super::extra::STARTS[i].values.len();
                let now = super::extra::current(s, i);
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                super::extra::set(s, i, to);
            }
            Some(Item::See) => {
                let now = menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(2);
                let count = menu::SEES.len();
                let to = if act & RESET != 0 {
                    menu::SEE_DEFAULT
                } else {
                    menu::SEES[if back { (now + count - 1) % count } else { (now + 1) % count }]
                };
                menu::set_see(s, to);
            }
            Some(Item::MenuSize) => {
                let to = step_in(&menu::SIZES, menu::menu_size(s), menu::SIZE_DEFAULT, act & RESET != 0, back);
                menu::set_menu_size(s, to);
            }
            Some(Item::MenuOpacity) => {
                let to = step_in(&menu::OPACITIES, menu::menu_opacity(s), menu::OPACITY_DEFAULT, act & RESET != 0, back);
                menu::set_menu_opacity(s, to);
            }
            Some(Item::Console) if menu::console_fixed() => {
                s.menu.note = Some(t("look.console.cli").to_owned());
            }
            Some(Item::Console) => {
                if act & RESET == 0 || menu::series_s(s) {
                    menu::switch_console(s);
                }
            }
            Some(Item::KeyboardDriving) => {
                let now = usize::from(mouse::keyboard_driving_wanted());
                let to = if act & RESET != 0 { keyboard_driving_default() } else { 1 - now };
                if to != now {
                    menu::set_keyboard_driving(s, to != 0);
                }
            }
            Some(&Item::Opt(o)) => match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
                Some(var) => s.menu.note = Some(leonida_core::i18n::format("menu.note.fixed_by_env", &[&var])),
                None if act & RESET != 0 => menu::change(s, o, None),
                None => {
                    let count = s.opts[o].shown() + 1;
                    let now = menu::index(s.opts[o].wanted);
                    let step = |i: usize| if back { (i + count - 1) % count } else { (i + 1) % count };
                    // Past what the row does not offer (XeSS frame generation's
                    // 3x and up off Intel cards, `menu::offered`).
                    let mut next = step(now);
                    while next != now && !menu::offered(s, o, menu::pick(next)) {
                        next = step(next);
                    }
                    menu::player_picked(s, o);
                    menu::change(s, o, menu::pick(next));
                }
            },
            None => {}
        }
    } else if act & BACK != 0 {
        menu::close(s);
    }
}

/// A line of the list as it is laid out.
#[derive(Clone)]
pub(super) enum Line {
    Heading,
    Row { label: String, value: String, values: Vec<String>, pending: bool },
}

/// What the menu shows, read from the state under its lock.
#[derive(Clone)]
pub(super) struct View {
    pub(super) tab: usize,
    pub(super) lines: Vec<Line>,
    pub(super) picked: usize,
    pub(super) help_text: String,
    pub(super) options: Vec<(String, bool)>,
    /// The option the cursor is on while a value is chosen from the list.
    pub(super) choosing: Option<usize>,
    pub(super) notes: Vec<String>,
    pub(super) foot_note: Option<String>,
    pub(super) pad: bool,
    pub(super) ask_reset: bool,
    pub(super) words: Words,
}

/// The look's own words in the language shown.
#[derive(Clone)]
pub(super) struct Words {
    pub(super) reset_title: String,
    pub(super) reset_text: String,
    pub(super) yes: String,
    pub(super) no: String,
}

fn upper(text: &str, chinese: bool) -> String {
    if chinese { text.to_owned() } else { text.to_uppercase() }
}

fn heap_name(mb: Option<u32>) -> String {
    match mb {
        Some(mb) => format!("{mb} MiB"),
        None => format!("512 MiB ({})", t("look.heap.driver_default")),
    }
}

fn console_name(series_s: bool) -> &'static str {
    if series_s { "Xbox Series S" } else { "Xbox Series X" }
}

/// Whether a start option (`super::extra::STARTS`) takes effect at once
/// rather than at the next start.
pub(super) fn start_is_live(key: &str) -> bool {
    matches!(
        key,
        "display_mode" | "graphics_preset" | "ds_trigger_strength" | "ds_lightbar" | "haptics_gain" | "sensitivity" | "invert_y" | "wheel_invert"
    )
        || (key == "ds_haptics" && crate::modules::gameinput::dualsense_haptics_live())
        || (key == "vehicle_auto_center" && crate::vehicle::auto_center_hook_active())
}

pub(super) fn view(s: &State) -> View {
    let chinese = leonida_core::i18n::language().starts_with("zh");
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    let console_words = [console_name(false).to_owned(), console_name(true).to_owned()];
    let mut lines = Vec::new();
    let mut picked = 0;
    let mut n = 0;
    let mut pending_any = false;
    for section in &tabs[tab].sections {
        lines.push(Line::Heading);
        for item in &section.items {
            if n == at {
                picked = lines.len();
            }
            n += 1;
            lines.push(match *item {
                Item::Export => Line::Row {
                    label: t("look.share.export.label").to_owned(),
                    value: t("look.share.export.value").to_owned(),
                    values: vec![t("look.share.export.value").to_owned()],
                    pending: false,
                },
                Item::Import => Line::Row {
                    label: t("look.share.import.label").to_owned(),
                    value: t("look.share.import.value").to_owned(),
                    values: vec![t("look.share.import.value").to_owned()],
                    pending: false,
                },
                Item::Recommend => Line::Row {
                    label: t("recommend.row.label").to_owned(),
                    value: t("recommend.row.value").to_owned(),
                    values: vec![t("recommend.row.value").to_owned()],
                    pending: false,
                },
                Item::Restart => Line::Row {
                    label: t("look.restart.label").to_owned(),
                    value: t("look.restart.value").to_owned(),
                    values: vec![t("look.restart.value").to_owned()],
                    pending: false,
                },
                Item::KeyboardDriving => {
                    let on = mouse::keyboard_driving_wanted();
                    let pending = on != crate::vehicle::keyboard_driving();
                    pending_any |= pending;
                    Line::Row {
                        label: t("controls.keyboard_driving.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        pending,
                    }
                }
                Item::Layout => Line::Row {
                    label: t("look.layout.label").to_owned(),
                    value: t(LAYOUTS[layout_now()].1).to_owned(),
                    values: LAYOUTS.iter().map(|l| t(l.1).to_owned()).collect(),
                    pending: false,
                },
                Item::KeyReset => Line::Row {
                    label: t("look.key_reset.label").to_owned(),
                    value: String::new(),
                    values: Vec::new(),
                    pending: false,
                },
                Item::Bind(c) => {
                    let value = if s.menu.rebind.is_some_and(|r| r.control == c) {
                        t("look.key.waiting").to_owned()
                    } else {
                        key_text(c)
                    };
                    Line::Row { label: key_label(c), values: vec![value.clone()], value, pending: false }
                }
                Item::Heap => {
                    let read = super::extra::heap();
                    let pending = super::extra::asked().is_some_and(|a| Some(Some(a)) != read);
                    pending_any |= pending;
                    let shown = super::extra::asked().map(Some).or(read);
                    Line::Row {
                        label: t("look.heap.label").to_owned(),
                        value: shown.map_or_else(|| t("look.heap.unknown").to_owned(), heap_name),
                        values: super::extra::HEAPS.iter().map(|&mb| heap_name(Some(mb))).collect(),
                        pending,
                    }
                }
                Item::Start(i) => {
                    let o = &super::extra::STARTS[i];
                    let at = super::extra::current(s, i);
                    let values: Vec<String> = o.values.iter().map(|v| super::extra::name(v.1).to_owned()).collect();
                    Line::Row {
                        label: t(&format!("look.start.{}.label", o.key)).to_owned(),
                        value: super::extra::own_text(i).unwrap_or_else(|| values[at].clone()),
                        values,
                        pending: false,
                    }
                }
                Item::MenuSize => Line::Row {
                    label: t("look.menu_size.label").to_owned(),
                    value: format!("{} %", menu::menu_size(s)),
                    values: menu::SIZES.iter().map(|v| format!("{v} %")).collect(),
                    pending: false,
                },
                Item::MenuOpacity => Line::Row {
                    label: t("look.menu_opacity.label").to_owned(),
                    value: format!("{} %", menu::menu_opacity(s)),
                    values: menu::OPACITIES.iter().map(|v| format!("{v} %")).collect(),
                    pending: false,
                },
                Item::See => Line::Row {
                    label: t("look.see.label").to_owned(),
                    value: format!("{} %", menu::see(s)),
                    values: menu::SEES.iter().map(|v| format!("{v} %")).collect(),
                    pending: false,
                },
                Item::Console => {
                    let chosen = menu::series_s(s);
                    let running = crate::console::current() == crate::console::Console::SeriesS;
                    let pending = !menu::console_fixed() && chosen != running;
                    pending_any |= pending;
                    Line::Row {
                        label: t("look.console.label").to_owned(),
                        value: console_words[usize::from(chosen)].clone(),
                        values: console_words.to_vec(),
                        pending,
                    }
                }
                Item::Opt(o) => {
                    let opt = &s.opts[o];
                    let label = menu::setting_label(opt.def).to_owned();
                    match &opt.env {
                        Some((text, v)) => {
                            let text = with_most(opt, Some(*v), text.clone());
                            Line::Row { label, value: text.clone(), values: vec![text], pending: false }
                        }
                        None => {
                            let values: Vec<String> = std::iter::once(opt.display_text(None))
                                .chain((0..opt.shown()).map(|i| opt.display_text(Some(i))))
                                .collect();
                            let pending = opt.wanted != opt.running && matches!(opt.when(s.live), When::Start(_));
                            pending_any |= pending;
                            let values: Vec<String> = values.into_iter().enumerate().map(|(j, v)| with_size(s, opt, j.checked_sub(1), v)).collect();
                            let value = with_size(s, opt, opt.wanted, opt.display_text(opt.wanted));
                            Line::Row { label, value, values, pending }
                        }
                    }
                }
            });
        }
    }
    let (help_text, options, mut notes) = match list.get(at) {
        Some(Item::Export) => (
            leonida_core::i18n::format("look.share.export.about", &[&super::share::FILE_NAME]),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Import) => (
            t("look.share.import.about").to_owned(),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Recommend) => (
            t("recommend.row.about").to_owned(),
            Vec::new(),
            vec![t("recommend.row.effect").to_owned()],
        ),
        Some(Item::Restart) => (
            t("look.restart.about").to_owned(),
            Vec::new(),
            Vec::new(),
        ),
        Some(Item::KeyboardDriving) => (
            t("controls.about.keyboard_driving").to_owned(),
            vec![
                (t("menu.choice.off").to_owned(), !mouse::keyboard_driving_wanted()),
                (t("menu.choice.on").to_owned(), mouse::keyboard_driving_wanted()),
            ],
            Vec::new(),
        ),
        Some(Item::Layout) => (
            t("look.layout.about").to_owned(),
            LAYOUTS.iter().enumerate().map(|(i, l)| (t(l.1).to_owned(), i == layout_now())).collect(),
            Vec::new(),
        ),
        Some(Item::KeyReset) => (t("look.key_reset.about").to_owned(), Vec::new(), Vec::new()),
        Some(Item::Bind(_)) => (t("look.key.about").to_owned(), Vec::new(), Vec::new()),
        Some(Item::Heap) => {
            let read = super::extra::heap();
            let mut notes = vec![t("look.heap.admin").to_owned()];
            if read.is_none() {
                notes.push(t("look.heap.unknown").to_owned());
            }
            if let Some(a) = super::extra::asked() {
                notes.push(format!("\t{}", leonida_core::i18n::format("look.heap.asked", &[&heap_name(Some(a))])));
            }
            (
                t("look.heap.about").to_owned(),
                super::extra::HEAPS.iter().map(|&mb| (heap_name(Some(mb)), read == Some(Some(mb)))).collect(),
                notes,
            )
        }
        Some(&Item::Start(i)) => {
            let o = &super::extra::STARTS[i];
            let at = super::extra::current(s, i);
            let mut notes = if start_is_live(o.key) {
                Vec::new()
            } else {
                vec![t("look.console.next").to_owned()]
            };
            if super::extra::fixed(i) {
                notes.push(leonida_core::i18n::format("look.start.fixed_by", &[&o.first.unwrap_or("")]));
            }
            (
                t(&format!("look.start.{}.about", o.key)).to_owned(),
                o.values.iter().enumerate().map(|(j, v)| (super::extra::name(v.1).to_owned(), j == at)).collect(),
                notes,
            )
        }
        Some(Item::MenuSize) => (
            t("look.menu_size.about").to_owned(),
            menu::SIZES.iter().map(|&v| (format!("{v} %"), v == menu::menu_size(s))).collect(),
            Vec::new(),
        ),
        Some(Item::MenuOpacity) => (
            t("look.menu_opacity.about").to_owned(),
            menu::OPACITIES.iter().map(|&v| (format!("{v} %"), v == menu::menu_opacity(s))).collect(),
            Vec::new(),
        ),
        Some(Item::See) => (
            t("look.see.about").to_owned(),
            menu::SEES.iter().map(|&v| (format!("{v} %"), v == menu::see(s))).collect(),
            Vec::new(),
        ),
        Some(Item::Console) => {
            let chosen = menu::series_s(s);
            let running = crate::console::current() == crate::console::Console::SeriesS;
            let mut notes = vec![t("look.console.next").to_owned()];
            if menu::console_fixed() {
                notes.push(t("look.console.cli").to_owned());
            }
            notes.push(format!("\t{}", leonida_core::i18n::format("menu.status.this_run", &[&console_name(running)])));
            (
                t("look.console.about").to_owned(),
                vec![(console_words[0].clone(), !chosen), (console_words[1].clone(), chosen)],
                notes,
            )
        }
        Some(&Item::Opt(o)) => {
            let opt = &s.opts[o];
            // The default named for whose it is: the game's or the layer's.
            let layer = opt.def.target.layer_default().is_some();
            let short = leonida_core::i18n::text(if layer { "menu.value.default" } else { "menu.value.title" });
            let shown = opt.display_text(None);
            let whose = t(if layer { "look.default.layer_name" } else { "look.default.title_name" });
            // "Default (Leonida): DLSS ...", the value known after a colon.
            let detail = shown.strip_prefix(short).map(str::trim).and_then(|d| d.strip_prefix('(')).and_then(|d| d.strip_suffix(')'));
            let default_text = match detail {
                _ if opt.preset.is_some() => shown.clone(),
                Some(d) if !d.is_empty() => format!("{whose}: {d}"),
                _ => whose.to_owned(),
            };
            let mut options = vec![(with_size(s, opt, None, default_text), opt.wanted.is_none())];
            options.extend((0..opt.shown()).map(|i| (with_size(s, opt, Some(i), opt.display_text(Some(i))), opt.wanted == Some(i))));
            let mut notes = Vec::new();
            if matches!(opt.def.key, "scaling_mode" | "upscaler_mode") {
                let (w, h) = output_size(s);
                notes.push(leonida_core::i18n::format("look.res.output", &[&format!("{w} × {h}")]));
                if unused(s, opt) {
                    notes.push(t(if opt.def.key == "scaling_mode" { "look.res.unused_upscaler" } else { "look.res.needs_upscaler" }).to_owned());
                }
            }
            if opt.def.target == leonida_game::settings::Target::PicturePreset {
                if menu::series_s(s) {
                    notes.push(t("look.ps5_pro.series_x").to_owned());
                }
                if too_heavy(super::recommend::hardware().vram_mb) {
                    notes.push(t("look.ps5_pro.memory").to_owned());
                }
            }
            match (&opt.env, opt.def.env) {
                (Some((text, _)), Some(var)) => notes.push(leonida_core::i18n::format("menu.effect.env", &[&var, text])),
                _ => {
                    let when = opt.when(s.live);
                    let soon = matches!(when, When::Now | When::Reset);
                    let running = if opt.wanted != opt.running && !soon {
                        leonida_core::i18n::format("menu.status.this_run", &[&opt.display_text(opt.running)])
                    } else {
                        super::ours_status(opt.def.target)
                    };
                    // A line after a tab: plain help under the pink note, in white.
                    notes.push(format!("{}\t{running}", super::file::when_localized(when)));
                }
            }
            if opt.env.is_none() {
                // What the first value, the default, is.
                let key = if opt.def.target.layer_default().is_some() { "look.default.layer" } else { "look.default.title" };
                notes.push(format!("	{}", t(key)));
            }
            if s.manager.is_none() && opt.def.target.in_block() {
                notes.push(t("menu.status.no_hooks").to_owned());
            }
            (menu::setting_about(opt.def).to_owned(), options, notes)
        }
        None => (String::new(), Vec::new(), Vec::new()),
    };
    if tabs[tab].sections.iter().any(|s| s.title == "look.section.untested") {
        notes.push(format!("\t{}", t("menu.page_about.untested")));
    }
    let foot_note = match &s.menu.note {
        Some(note) => Some(note.clone()),
        None if pending_any => Some(t("look.pending_restart").to_owned()),
        None => None,
    };
    View {
        tab,
        lines,
        picked,
        help_text,
        options,
        choosing: s.menu.look.choosing,
        notes,
        foot_note,
        pad: s.menu.look.pad,
        ask_reset: s.menu.look.ask_reset,
        words: Words {
            reset_title: upper(t("look.reset.title"), chinese),
            reset_text: t("look.reset.text").to_owned(),
            yes: upper(t("look.reset.yes"), chinese),
            no: upper(t("look.reset.no"), chinese),
        },
    }
}

/// Whether the PS5 Pro preset may be too heavy for a card of `vram_mb` MiB:
/// one under 12 GB (a 12 GB card reports a little less). 0 is not known.
fn too_heavy(vram_mb: u64) -> bool {
    (1..11_500).contains(&vram_mb)
}

fn opt_of<'a>(s: &'a State, key: &str) -> Option<&'a super::Opt> {
    s.opts.iter().find(|o| o.def.key == key)
}

/// The value an option has in the file (the environment's first), if any.
fn value_of(opt: &super::Opt) -> Option<f64> {
    match &opt.env {
        Some((_, v)) => Some(*v),
        None => opt.wanted.map(|i| opt.def.choices[i].value),
    }
}

/// The output size chosen (at the next start), else the automatic one for
/// the monitor, else the console's default.
fn output_size(s: &State) -> (u32, u32) {
    let opt = opt_of(s, "resolution");
    match opt.and_then(value_of).or_else(|| opt.and_then(|o| o.auto)) {
        Some(v) => leonida_game::settings::size_of(v),
        None if crate::console::current() == crate::console::Console::SeriesS => (1920, 1080),
        None => (3840, 2160),
    }
}

/// Whether DLSS or FSR upscales (the default is the layer's DLSS or FSR).
fn upscaler_on(s: &State) -> bool {
    opt_of(s, "upscaler").and_then(value_of).is_none_or(|v| v != 0.0)
}

/// Whether the option does nothing as the others stand.
fn unused(s: &State, opt: &super::Opt) -> bool {
    match opt.def.key {
        "scaling_mode" => upscaler_on(s),
        "upscaler_mode" => !upscaler_on(s),
        _ => false,
    }
}

/// A frame generation choice of `value` (frames generated to each, 1 for 2x),
/// with what runs for it where Streamline takes less on this card: never 3x
/// where it makes 2x.
fn with_most(opt: &super::Opt, value: Option<f64>, text: String) -> String {
    let most = (opt.def.key == "frame_generation").then(leonida_gpu::slfg::most_times).flatten();
    match (value, most) {
        (Some(v), Some(most)) if !menu::within_most(v, Some(most)) => {
            leonida_core::i18n::format("look.fg.capped", &[&text, &most])
        }
        _ => text,
    }
}

/// The render size of a value of the render scale or of the upscaler's mode,
/// after its name: "2/3 · 1280 × 720".
fn with_size(s: &State, opt: &super::Opt, pick: Option<usize>, text: String) -> String {
    let text = with_most(opt, pick.map(|i| opt.def.choices[i].value), text);
    let (w, h) = output_size(s);
    let size = match opt.def.key {
        "scaling_mode" => {
            let i = match pick {
                Some(i) => Some(i),
                None => opt.title.map(|v| v as usize),
            };
            i.and_then(|i| opt.def.choices.get(i)).and_then(|c| {
                let (a, b) = c.text.split_once('/')?;
                let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
                Some(((w as f64 * a / b).round() as u32, (h as f64 * a / b).round() as u32))
            })
        }
        "upscaler_mode" => {
            let r = match &opt.env {
                Some((_, v)) => *v,
                None => pick.map_or(0.5, |i| opt.def.choices[i].value),
            };
            let side = |x: u32| (((x as f64 * r) / 16.0).round() as u32 * 16).max(16);
            Some((side(w), side(h)))
        }
        _ => None,
    };
    match size {
        Some((a, b)) => format!("{text} · {a} × {b}"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untested_tabs() {
        assert_eq!(untested_tab("shadow_soft_shadows"), 1);
        assert_eq!(untested_tab("rt_local_shadows"), 1);
        assert_eq!(untested_tab("water_quality"), 3);
        assert_eq!(untested_tab("texture_distance_hd_models"), 2);
        assert_eq!(untested_tab("object_detail_distance"), 2);
        assert_eq!(untested_tab("lighting_quality"), 0);
    }

    #[test]
    fn controls_tab_includes_keyboard_driving_toggle() {
        let controls = LAYOUT
            .iter()
            .find(|(tab, _)| *tab == "look.tab.controls")
            .expect("controls tab");
        assert!(
            controls
                .1
                .iter()
                .any(|(_, items)| items.contains(&"*keyboard_driving"))
        );
    }

    /// Every control has its row on the keys tab, once.
    #[test]
    fn the_keys_tab_has_every_control_once() {
        let (_, sections) = LAYOUT.iter().find(|(tab, _)| *tab == "look.tab.keys").expect("the keys tab");
        let mut there: Vec<&str> = sections.iter().flat_map(|(_, keys)| keys.iter()).filter_map(|k| k.strip_prefix('=')).collect();
        let mut wanted: Vec<&str> = mouse::CONTROLS.iter().map(|m| m.key).collect();
        there.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(there, wanted);
        for m in mouse::CONTROLS {
            let name = format!("look.key.{}", m.key);
            assert!(leonida_core::i18n::lookup(&name).is_some(), "{name} has no text");
        }
    }
}
