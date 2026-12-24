//! What the settings menu shows: which tab and section each option is in,
//! the option the cursor is on, what is said of it and what a press does to
//! it. What a row can be set to is `super::choices`'s; how it all looks is the
//! cards' (`super::cards`).

use leonida_game::settings::{Color, Page, Target, When};
use leonida_menu::settings::{Detail, Tone};

use crate::modules::gameinput::mouse;

use super::State;
use super::choices::{self, Choices};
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
    /// The slider the mouse holds, until it lets go.
    pub(super) drag: Option<Drag>,
    /// The mouse holds the button that shows the picture before its style.
    pub(super) comparing: bool,
    /// The start options changed in this run, with what each was at the start
    /// (`super::extra::STARTS`): the ones that wait for the next start.
    pub(super) started_with: std::collections::BTreeMap<usize, String>,
    /// The Online tab's page (`super::online`).
    pub(super) online: super::online::Place,
}

/// A slider held by the mouse: its row, and the value the mouse is at.
#[derive(Clone)]
pub(super) struct Drag {
    pub(super) tab: usize,
    pub(super) row: usize,
    /// The picture it was caught on: the menu's size may change under it (its
    /// own slider does that).
    pub(super) on: std::sync::Arc<super::cards::Laid>,
    pub(super) slide: leonida_menu::settings::Slide,
    /// To be taken at the next poll.
    pub(super) to: Option<usize>,
}

/// A row of a tab: an option (an index into the state's) or one of the menu's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Opt(usize),
    /// The picture's ready-made look, which sets the rows under it
    /// (`super::looks`).
    Look,
    /// Held: the picture without its look and colours (`menu::COMPARE`).
    Compare,
    /// The look, the colours and the brightness back to their defaults (two
    /// presses).
    LookReset,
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
    /// A row of the Online tab (`super::online`).
    Online(super::online::Row),
}

pub(super) struct Section {
    /// Its heading; empty: none.
    pub(super) title: &'static str,
    pub(super) items: Vec<Item>,
}

pub(super) struct Tab {
    pub(super) name: &'static str,
    pub(super) sections: Vec<Section>,
}

/// The options' places: tab, then its sections and their keys. Every page but
/// the last holds what any player may want; what is technical, experimental or
/// for finding a fault is on the last one. A key that is not an option is
/// passed over; `*` marks the menu's own rows, `+` a start option, `=` a
/// control's key.
const LAYOUT: &[(&str, &[(&str, &[&str])])] = &[
    (
        "look.tab.picture",
        &[
            ("look.section.upscaler", &["upscaler", "upscaler_mode", "upscaler_sharpening"]),
            ("look.section.smooth", &["frame_generation", "reflex", "frame_rate", "frame_pacer"]),
            (
                "look.section.colors",
                &[
                    "*look", "*compare", "exposure", "color_cine", "color_two_strip", "color_saturation",
                    "color_contrast", "color_warmth", "color_tint", "color_tint_strength", "color_shadow_tint",
                    "color_light_tint", "color_split", "color_neutral_greys",
                ],
            ),
            ("look.section.finish", &["color_clarity", "color_sharpness", "color_grain", "color_vignette", "*look_reset"]),
            ("look.section.hdr", &["hdr", "hdr_brightness", "hdr_peak_brightness", "hdr_black_level", "hdr_paper_white"]),
        ],
    ),
    (
        "look.tab.quality",
        &[
            ("look.section.preset", &["*recommend", "*console", "+graphics_preset"]),
            (
                "look.section.detail",
                &["texture_detail", "texture_sharpness", "sharp_at_speed", "anisotropic_16", "object_detail_distance", "grass_lod", "tree_quality", "particle_quality"],
            ),
            (
                "look.section.light",
                &[
                    "directional_shadow_quality", "local_shadow_quality", "lighting_quality", "global_illumination_quality",
                    "reflection_quality", "full_reflections",
                ],
            ),
            ("look.section.water", &["water_quality", "volumetrics_quality"]),
            ("look.section.effects", &["motion_blur", "depth_of_field", "heat_haze", "no_vignette", "no_letterbox"]),
            ("look.section.streets", &["crowd_density", "traffic_density"]),
        ],
    ),
    (
        "look.tab.display",
        &[
            ("look.section.output", &["+display_mode", "resolution", "+stretch", "+skip_intro"]),
            ("look.section.sound", &["+steadier_sound"]),
            ("look.section.menu", &["language", "*menu_size", "*menu_opacity", "*see", "perf_alerts", "trainer"]),
            ("look.section.settings", &["*export", "*import", "*restart"]),
        ],
    ),
    (
        "look.tab.controls",
        &[
            ("look.section.mouse", &["+sensitivity", "+invert_y", "+wheel_invert"]),
            ("look.section.camera", &["first_person", "first_person_fov", "+vehicle_auto_center"]),
            ("look.section.vehicle", &["*keyboard_driving", "+gas_rise_ms"]),
            ("look.section.pad", &["+controls", "+prompts"]),
            (
                "look.section.dualsense",
                &[
                    "+ds_connection", "+ds_triggers", "+ds_trigger_strength",
                    "+ds_trigger_aim", "+ds_trigger_shoot", "+ds_trigger_brake", "+ds_trigger_gas",
                    "+ds_stiffness", "+ds_vibration", "+ds_haptics", "+ds_haptics_boost", "+ds_speaker", "+ds_phone",
                    "+ds_police_radio", "+ds_speaker_volume", "+ds_mute_button",
                    "+ds_lightbar", "+ds_light_jason",
                    "+ds_light_lucia", "+ds_stars",
                ],
            ),
            (
                "look.section.touchpad",
                &[
                    "+ds_touchpad", "+ds_touch_speed", "+ds_touch_invert",
                    "+ds_swipe_up", "+ds_swipe_down", "+ds_swipe_left", "+ds_swipe_right",
                    "+ds_swipe_up_hold", "+ds_swipe_down_hold", "+ds_swipe_left_hold", "+ds_swipe_right_hold",
                ],
            ),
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
            (
                "look.section.pad_foot",
                &[
                    "+pad_foot_cross", "+pad_foot_circle", "+pad_foot_square", "+pad_foot_triangle",
                    "+pad_foot_l1", "+pad_foot_r1", "+pad_foot_l2", "+pad_foot_r2",
                    "+pad_foot_l3", "+pad_foot_r3", "+pad_foot_up", "+pad_foot_down",
                    "+pad_foot_left", "+pad_foot_right", "+pad_foot_options", "+pad_foot_touchpad",
                ],
            ),
            (
                "look.section.pad_drive",
                &[
                    "+pad_drive_cross", "+pad_drive_circle", "+pad_drive_square", "+pad_drive_triangle",
                    "+pad_drive_l1", "+pad_drive_r1", "+pad_drive_l2", "+pad_drive_r2",
                    "+pad_drive_l3", "+pad_drive_r3", "+pad_drive_up", "+pad_drive_down",
                    "+pad_drive_left", "+pad_drive_right", "+pad_drive_options", "+pad_drive_touchpad",
                ],
            ),
            (
                "look.section.pad_boat",
                &[
                    "+pad_boat_cross", "+pad_boat_circle", "+pad_boat_square", "+pad_boat_triangle",
                    "+pad_boat_l1", "+pad_boat_r1", "+pad_boat_l2", "+pad_boat_r2",
                    "+pad_boat_l3", "+pad_boat_r3", "+pad_boat_up", "+pad_boat_down",
                    "+pad_boat_left", "+pad_boat_right", "+pad_boat_options", "+pad_boat_touchpad",
                ],
            ),
            (
                "look.section.pad_fly",
                &[
                    "+pad_fly_cross", "+pad_fly_circle", "+pad_fly_square", "+pad_fly_triangle",
                    "+pad_fly_l1", "+pad_fly_r1", "+pad_fly_l2", "+pad_fly_r2",
                    "+pad_fly_l3", "+pad_fly_r3", "+pad_fly_up", "+pad_fly_down",
                    "+pad_fly_left", "+pad_fly_right", "+pad_fly_options", "+pad_fly_touchpad",
                ],
            ),
            (
                "look.section.pad_edge",
                &["+ds_edge_left_paddle", "+ds_edge_right_paddle", "+ds_edge_left_fn", "+ds_edge_right_fn"],
            ),
            ("look.section.function_keys", &["=menu_key", "=panel_key", "=first_person_key", "=trainer_key"]),
            ("online.tab", &["=online_chat", "=online_accept"]),
        ],
    ),
    // The last tab: also where every option without a place of its own goes.
    (
        "look.tab.advanced",
        &[
            ("look.section.memory", &["+stream_budget", "+card_budget", "*heap", "nvapi_cvv"]),
            (
                "look.section.generation",
                &["frame_generator", "+fg_backend", "+mfg_unlocker", "frame_warp", "frame_warp_reach", "sync_interval"],
            ),
            (
                "look.section.engine",
                &["+dlss_preset", "dlss_rr", "+rr_preset", "scaling_mode", "taa", "gamma", "motion_blur_limit", "motion_blur_scale"],
            ),
            (
                "look.section.neural",
                &[
                    "neural_rendering", "neural_level", "neural_style", "neural_intensity", "neural_tone",
                    "neural_structure", "neural_skin", "neural_local_tone", "neural_auto_mask", "neural_scale",
                ],
            ),
            ("look.section.wide", &["hud_placement", "hud_scale"]),
            ("look.section.start", &["+advisor"]),
        ],
    ),
];

/// The option shown as a value of the console's row (PS5 Pro is the Series X
/// with it), as the launcher shows it.
pub(super) const IN_CONSOLE_ROW: &str = "picture_preset";

/// The sections of the options the title reads whose effect here is not
/// checked yet, by what they are of ([`untested_tab`]).
const UNTESTED: [&str; 4] =
    ["look.section.untested_other", "look.section.untested_shadows", "look.section.untested_textures", "look.section.untested_water"];

/// Whether the title does not look at option `o` as the others stand, so that it has no row: the screen refreshes a frame
/// lasts count only while the frame-rate cap is 0, which the menu itself does not offer. Nor has the one that is not for
/// this PC's card: finer textures at speed, on one of 8 GB or less.
fn without_row(s: &State, o: usize) -> bool {
    match s.opts[o].def.key {
        "sync_interval" => opt_of(s, "frame_rate").and_then(value_of) != Some(0.0),
        "sharp_at_speed" => !super::large_card(),
        _ => false,
    }
}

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
                            if k == "*look" {
                                return Some(Item::Look);
                            }
                            if k == "*compare" {
                                return Some(Item::Compare);
                            }
                            if k == "*look_reset" {
                                return Some(Item::LookReset);
                            }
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
                            let o = find(k)?;
                            placed[o] = true;
                            (!without_row(s, o)).then_some(Item::Opt(o))
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    // The options this layout does not name, in the last tab: the tested ones
    // under "Other", the others by what they are of.
    let mut other: Vec<Item> = Vec::new();
    let mut untested: Vec<Vec<Item>> = vec![Vec::new(); UNTESTED.len()];
    for (o, opt) in s.opts.iter().enumerate() {
        if placed[o] || opt.def.key == IN_CONSOLE_ROW {
            continue;
        }
        match opt.def.page {
            Page::Picture => other.push(Item::Opt(o)),
            Page::Untested => untested[untested_tab(opt.def.key)].push(Item::Opt(o)),
        }
    }
    if let Some(last) = tabs.last_mut() {
        last.sections.push(Section { title: "look.section.other", items: other });
        last.sections.extend(UNTESTED.iter().zip(untested).map(|(title, items)| Section { title, items }));
    }
    // Online play, before the last tab (none with `LEONIDA_ONLINE=0`).
    let online = super::online::shown_rows(s).into_iter().map(Item::Online).collect();
    let online = Tab { name: super::online::TAB, sections: vec![Section { title: "", items: online }] };
    tabs.insert(tabs.len().saturating_sub(1), online);
    for t in &mut tabs {
        t.sections.retain(|s| !s.items.is_empty());
    }
    tabs.retain(|t| !t.sections.is_empty());
    tabs
}

/// The sets of keys, in the order they are chosen from, and their names.
pub(super) const LAYOUTS: [(mouse::Profile, &str); 3] = [
    (mouse::Profile::Classic, "look.layout.classic"),
    (mouse::Profile::Modern, "look.layout.modern"),
    (mouse::Profile::Custom, "look.layout.custom"),
];

pub(super) fn layout_now() -> usize {
    let now = mouse::profile();
    LAYOUTS.iter().position(|l| l.0 == now).unwrap_or(0)
}

/// The name of a control of `mouse::CONTROLS`.
pub(super) fn key_label(control: usize) -> String {
    let key = mouse::CONTROLS[control].key;
    leonida_core::i18n::lookup(&format!("look.key.{key}")).unwrap_or(key).to_owned()
}

/// The keys bound to a control, as shown: the player's keyboard's signs.
pub(super) fn key_text(control: usize) -> String {
    match mouse::shown_binding(mouse::CONTROLS[control].key) {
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

/// How many values a row has and the index of the one it has, in the order
/// they are shown; none for a row whose value is not chosen here.
pub(super) fn values_of(s: &State, item: &Item) -> Option<(usize, usize)> {
    if fixed(s, *item) {
        return None;
    }
    choices::of(s, *item).map(|c| (c.list.len(), c.at))
}

/// The row given its value `to`, an index as [`values_of`] counts.
pub(super) fn set_to(s: &mut State, item: Item, to: usize) {
    let Some(c) = choices::of(s, item) else { return };
    let Some(raw) = c.list.get(to).map(|c| c.raw) else { return };
    if to == c.at && c.own.is_none() {
        return;
    }
    set_raw(s, item, raw);
}

/// The row given the value its own setter counts as `raw` ([`choices::Choice`]).
fn set_raw(s: &mut State, item: Item, raw: usize) {
    match item {
        Item::Opt(o) => {
            if menu::index(s.opts[o].wanted) != raw && menu::offered(s, o, menu::pick(raw)) {
                menu::player_picked(s, o);
                menu::change(s, o, menu::pick(raw));
                say_moment(s, o);
            }
        }
        Item::Layout => {
            if raw != layout_now()
                && let Err(e) = mouse::set_profile(LAYOUTS[raw].0)
            {
                s.menu.note = Some(leonida_core::i18n::format("look.key.failed", &[&t("look.layout.label"), &e]));
            }
        }
        Item::Heap => {
            // (Past the sizes: "Auto", what the driver has while nothing was asked.)
            if let Some(&mb) = super::extra::HEAPS.get(raw)
                && !super::extra::set_heap(mb)
            {
                s.menu.note = Some(t("look.heap.refused").to_owned());
            }
        }
        Item::Start(i) if super::extra::STARTS[i].key == "graphics_preset" => super::extra::toggle_performance_preset(s),
        Item::Start(i) => super::extra::set(s, i, raw),
        Item::Look => super::looks::take(s, raw),
        Item::See => menu::set_see(s, menu::SEES[raw]),
        Item::MenuSize => menu::set_menu_size(s, menu::SIZES[raw]),
        Item::MenuOpacity => menu::set_menu_opacity(s, menu::OPACITIES[raw]),
        Item::Console => set_console(s, raw),
        Item::KeyboardDriving => menu::set_keyboard_driving(s, raw != 0),
        Item::Online(row) if row.is_switch() => super::online::set_switch(s, row, raw != 0),
        Item::Online(row) if row.has_values() => super::online::set_value(s, row, raw),
        Item::Restart
        | Item::Export
        | Item::Import
        | Item::Recommend
        | Item::KeyReset
        | Item::Compare
        | Item::LookReset
        | Item::Bind(_)
        | Item::Online(_) => {}
    }
}

/// The option of the picture preset, PS5 Pro.
fn pro(s: &State) -> Option<usize> {
    s.opts.iter().position(|o| o.def.key == IN_CONSOLE_ROW)
}

/// Whether the console is (or will be) the Series S: the one of the command
/// line where that fixes it.
fn on_series_s(s: &State) -> bool {
    if menu::console_fixed() {
        crate::console::current() == crate::console::Console::SeriesS
    } else {
        menu::series_s(s)
    }
}

/// The console row's value: 0 the Series S, 1 the Series X, 2 the Series X with
/// the PS5 Pro picture preset.
pub(super) fn console_now(s: &State) -> usize {
    if on_series_s(s) {
        0
    } else {
        1 + usize::from(pro(s).is_some_and(|o| value_of(&s.opts[o]).is_some_and(|v| v != 0.0)))
    }
}

/// The console row given its value `to` ([`console_now`]).
fn set_console(s: &mut State, to: usize) {
    if on_series_s(s) != (to == 0) {
        if menu::console_fixed() {
            s.menu.note = Some(t("look.console.cli").to_owned());
            return;
        }
        menu::switch_console(s);
    }
    if let Some(o) = pro(s)
        && s.opts[o].env.is_none()
    {
        menu::change(s, o, (to == 2).then_some(0));
    }
}

/// Whether a row's value is fixed this run (by the environment or the command
/// line): only told.
pub(super) fn fixed(s: &State, item: Item) -> bool {
    match item {
        Item::Opt(o) => s.opts[o].env.is_some(),
        Item::Start(i) => super::extra::fixed(i),
        // (The Series X given there still has the PS5 Pro's picture to choose.)
        Item::Console => menu::console_fixed() && on_series_s(s),
        _ => false,
    }
}

/// The values of a row that cannot be chosen, by their place in it: neural
/// rendering's "on" where the run lacks what it needs (its status says what),
/// the other console where the command line fixes it, more generated frames
/// than there can be. Empty: all can.
pub(super) fn dimmed(s: &State, item: Item, c: &Choices) -> Vec<bool> {
    let out: Vec<bool> = match item {
        Item::Opt(o) => {
            let on = leonida_gpu::dlssnr::missing().and_then(|_| menu::neural_on(s.opts[o].def));
            c.list
                .iter()
                .map(|x| {
                    let pick = menu::pick(x.raw);
                    (on.is_some() && pick == on) || !menu::offered(s, o, pick)
                })
                .collect()
        }
        Item::Console if menu::console_fixed() => {
            let series_s = on_series_s(s);
            c.list.iter().map(|x| (x.raw == 0) != series_s).collect()
        }
        Item::Online(row) => super::online::dimmed(row),
        _ => Vec::new(),
    };
    if out.contains(&true) { out } else { Vec::new() }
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

/// Whether the Online tab is the one shown.
pub(super) fn on_online(s: &State) -> bool {
    tabs(s).get(s.menu.look.tab).is_some_and(|tab| tab.name == super::online::TAB)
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
    super::online::follow(s);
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

/// The row the cursor is on.
fn picked(s: &State) -> Option<Item> {
    let rows = rows(tabs(s).get(s.menu.look.tab)?);
    let row = s.menu.look.row.get(s.menu.look.tab).copied().unwrap_or(0);
    rows.get(row.min(rows.len().saturating_sub(1))).copied()
}

/// Whether the cursor is on a row that changes how the picture looks: the
/// menu then leaves the game around it as it is, without its tint, so that
/// what is chosen is seen.
pub(super) fn on_picture_look(s: &State) -> bool {
    match picked(s) {
        Some(Item::Look | Item::Compare | Item::LookReset) => true,
        Some(Item::Opt(o)) => matches!(s.opts[o].def.target, Target::Color(_) | Target::Exposure),
        _ => false,
    }
}

/// Whether what is held asks for the picture before its look: the key for it
/// on the tab that has the colours, or Enter (A) on its row.
pub(super) fn held_to_compare(s: &State, held: u32) -> bool {
    if held & (menu::COMPARE | CONFIRM) == 0 {
        return false;
    }
    let here = tabs(s).get(s.menu.look.tab).is_some_and(|tab| rows(tab).contains(&Item::Compare));
    here && (held & menu::COMPARE != 0 || picked(s) == Some(Item::Compare))
}

/// Keyboard driving's default, on but with the Modern PC keys (0 off, 1 on).
pub(super) fn keyboard_driving_default() -> usize {
    usize::from(mouse::profile() != mouse::Profile::Modern)
}

/// Every key and mouse setting back to its default.
fn reset_keys(s: &mut State) {
    s.menu.note = Some(match mouse::reset_defaults() {
        Ok(_) => t("look.key_reset.done").to_owned(),
        Err(e) => leonida_core::i18n::format("look.key.failed", &[&t("look.key_reset.label"), &e]),
    });
}

/// The row back to its default, where it has one and is not at it.
fn reset_row(s: &mut State, item: Item) {
    if fixed(s, item) {
        return;
    }
    match item {
        Item::Opt(o) => {
            let was = s.opts[o].wanted;
            menu::change(s, o, None);
            if s.opts[o].wanted != was {
                say_moment(s, o);
            }
        }
        Item::Start(i) if super::extra::STARTS[i].key == "graphics_preset" => {
            if super::extra::performance_backup_available(s) {
                super::extra::restore_performance_preset(s);
            }
        }
        _ => {
            if let Some(c) = choices::of(s, item)
                && let Some(d) = c.default
            {
                set_to(s, item, d);
            }
        }
    }
}

/// Why a fixed row does not change.
fn say_fixed(s: &mut State, item: Item) {
    s.menu.note = Some(match item {
        Item::Opt(o) => leonida_core::i18n::format("menu.note.fixed_by_env", &[&s.opts[o].def.env.unwrap_or("")]),
        Item::Console => t("look.console.cli").to_owned(),
        _ => t("look.start.fixed").to_owned(),
    });
}

/// The row's value before or after the one it has, `back` or on: no further
/// than either end of its values, past those that cannot be chosen; with two,
/// Enter takes the other one.
fn step_row(s: &mut State, item: Item, back: bool, enter: bool) {
    let Some(c) = choices::of(s, item) else { return };
    let n = c.list.len();
    let faded = dimmed(s, item, &c);
    let open = |to: &usize| !faded.get(*to).copied().unwrap_or(false);
    let to = if n == 2 && (enter || c.control == leonida_menu::settings::Control::Switch) {
        Some(1 - c.at.min(1))
    } else if back {
        (0..c.at).rev().find(open)
    } else {
        (c.at + 1..n).find(open)
    };
    if let Some(to) = to {
        set_to(s, item, to);
    }
}

/// The menu's share of a press: `act`, the actions pressed or repeating.
pub(super) fn act_on(s: &mut State, act: u32) {
    let online = on_online(s);
    // (The rows it was made on are gone, or not read yet.)
    if online && (super::online::follow(s) || (act & CONFIRM != 0 && super::online::just_turned(s))) {
        return;
    }
    let tabs = tabs(s);
    let n = tabs.len();
    s.menu.look.row.resize(n, 0);
    s.menu.look.tab = s.menu.look.tab.min(n - 1);
    let tab = s.menu.look.tab;
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row[tab].min(list.len().saturating_sub(1));
    let armed = s.menu.note.as_deref() == Some(t("look.restart.again"));
    let key_reset_armed = s.menu.note.as_deref() == Some(t("look.key_reset.again"));
    let look_reset_armed = s.menu.note.as_deref() == Some(t("look.style_reset.again"));
    s.menu.note = None;
    // Reset the tab? Yes or no, nothing else.
    if s.menu.look.ask_reset {
        if act & CONFIRM != 0 && online {
            s.menu.look.ask_reset = false;
            super::online::reset(s);
        } else if act & CONFIRM != 0 {
            for &item in &list {
                match item {
                    // A set of keys goes with every key, which that row resets.
                    Item::Layout => {}
                    Item::KeyReset => reset_keys(s),
                    _ => reset_row(s, item),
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
        // (Side by side on the Online tab, so by the arrows that way too.)
        let (up, down) = if online { (UP | LEFT, DOWN | RIGHT) } else { (UP, DOWN) };
        if act & up != 0 {
            s.menu.look.choosing = Some((k + n - 1) % n);
        } else if act & down != 0 {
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
        match list.get(at).copied() {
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
            // (Held: [`held_to_compare`].)
            Some(Item::Compare) => {}
            Some(Item::LookReset) => {
                if act & CONFIRM != 0 {
                    s.menu.note = Some(if look_reset_armed {
                        super::looks::reset(s);
                        t("look.style_reset.done").to_owned()
                    } else {
                        t("look.style_reset.again").to_owned()
                    });
                }
            }
            // An answer is lit first, yes unless the arrow asks for no; Enter takes it.
            Some(Item::Online(super::online::Row::Story)) => {
                if act & (LEFT | RIGHT | CONFIRM) != 0 {
                    s.menu.look.choosing = Some(usize::from(act & RIGHT != 0));
                }
            }
            Some(Item::Online(row @ (super::online::Row::More | super::online::Row::Friends)))
                if act & (LEFT | RIGHT) != 0 =>
            {
                super::online::unfold(s, row, !back)
            }
            Some(Item::Online(row)) if !row.has_values() => {
                if act & CONFIRM != 0 {
                    super::online::run(s, row);
                }
            }
            Some(Item::Bind(c)) => {
                if act & CONFIRM != 0 {
                    menu::start_rebind(s, c);
                } else if act & RESET != 0 {
                    let control = mouse::CONTROLS[c];
                    s.menu.note = Some(match mouse::refused_default(control.key) {
                        Some(why) => leonida_core::i18n::format(why, &[&control.default_text]),
                        None => menu::bound_note(c, mouse::default_control(control.key).map(|_| ())),
                    });
                }
            }
            Some(item) if fixed(s, item) => say_fixed(s, item),
            Some(item) if act & RESET != 0 => reset_row(s, item),
            Some(item) => step_row(s, item, back, act & CONFIRM != 0),
            None => {}
        }
    } else if act & BACK != 0 && !(online && super::online::back(s)) {
        menu::close(s);
    }
}

/// Whether a start option (`super::extra::STARTS`) takes effect at once
/// rather than at the next start.
pub(super) fn start_is_live(s: &State, key: &str) -> bool {
    // (The performance mode is as live as the options it sets.)
    if key == "graphics_preset" {
        return !super::extra::PERFORMANCE_SETTINGS
            .iter()
            .any(|(key, _)| opt_of(s, key).is_some_and(|o| matches!(o.when(s.live), When::Start(_))));
    }
    matches!(
        key,
        "display_mode" | "ds_trigger_strength" | "ds_lightbar" | "sensitivity" | "invert_y" | "wheel_invert" | "gas_rise_ms"
    )
        || super::extra::pad_option(key).is_some()
        || (key == "ds_haptics" && crate::modules::gameinput::dualsense_haptics_live())
        || (key == "vehicle_auto_center" && crate::vehicle::auto_center_hook_active())
}

/// A row's name.
pub(super) fn label(s: &State, item: Item) -> String {
    let key = match item {
        Item::Opt(o) => return menu::setting_label(s.opts[o].def),
        Item::Start(i) if super::extra::button_name(i).is_some() => {
            return super::extra::button_name(i).unwrap_or_default().to_owned();
        }
        Item::Start(i) => return t(&format!("look.start.{}.label", super::extra::STARTS[i].key)).to_owned(),
        Item::Bind(c) => return key_label(c),
        Item::Online(row) => return super::online::label(s, row),
        Item::Look => "look.style.label",
        Item::Compare => "look.compare.label",
        Item::LookReset => "look.style_reset.label",
        Item::Console => "look.console.label",
        Item::See => "look.see.label",
        Item::MenuSize => "look.menu_size.label",
        Item::MenuOpacity => "look.menu_opacity.label",
        Item::Heap => "look.heap.label",
        Item::Export => "look.share.export.label",
        Item::Import => "look.share.import.label",
        Item::Recommend => "recommend.row.label",
        Item::Restart => "look.restart.label",
        Item::KeyboardDriving => "controls.keyboard_driving.label",
        Item::Layout => "look.layout.label",
        Item::KeyReset => "look.key_reset.label",
    };
    t(key).to_owned()
}

/// What the button of a row that does something says, or the key bound.
pub(super) fn action(s: &State, item: Item) -> Option<String> {
    Some(match item {
        Item::Export => t("look.share.export.value").to_owned(),
        Item::Import => t("look.share.import.value").to_owned(),
        Item::Recommend => t("recommend.row.value").to_owned(),
        Item::Restart => t("look.restart.value").to_owned(),
        Item::KeyReset | Item::LookReset => t("look.key_reset.value").to_owned(),
        Item::Compare if leonida_gpu::color::before_shown() => t("look.compare.now").to_owned(),
        Item::Compare => {
            leonida_core::i18n::format("look.compare.value", &[&if s.menu.look.pad { "LT" } else { "C" }])
        }
        Item::Bind(c) if s.menu.rebind.is_some_and(|r| r.control == c) => t("look.key.waiting").to_owned(),
        Item::Bind(c) => key_text(c),
        Item::Online(row) => super::online::shown(s, row),
        _ => return None,
    })
}

/// What a row does, in a plain sentence or two.
fn about(s: &State, item: Item) -> String {
    let key = match item {
        Item::Opt(o) => return menu::setting_about(s.opts[o].def),
        Item::Start(i) if super::extra::button_name(i).is_some() => "look.start.pad_button.about",
        Item::Start(i) => return t(&format!("look.start.{}.about", super::extra::STARTS[i].key)).to_owned(),
        Item::Export => return leonida_core::i18n::format("look.share.export.about", &[&super::share::FILE_NAME]),
        Item::Online(row) => return super::online::about(s, row),
        Item::Console => ["look.console.about_s", "look.console.about_x", "look.console.about_pro"][console_now(s)],
        Item::Look => "look.style.about",
        Item::Compare => "look.compare.about",
        Item::LookReset => "look.style_reset.about",
        Item::See => "look.see.about",
        Item::MenuSize => return menu::naming_trainer(t("look.menu_size.about")),
        Item::MenuOpacity => "look.menu_opacity.about",
        Item::Heap => "look.heap.about",
        Item::Import => "look.share.import.about",
        Item::Recommend => "recommend.row.about",
        Item::Restart => "look.restart.about",
        Item::KeyboardDriving => "controls.about.keyboard_driving",
        Item::Layout => "look.layout.about",
        Item::KeyReset => "look.key_reset.about",
        Item::Bind(c) if mouse::always_has_a_key(mouse::CONTROLS[c].key) => "look.key.menu_key_about",
        Item::Bind(c) if mouse::is_function_key(mouse::CONTROLS[c].key) => "look.key.function_about",
        Item::Bind(_) => "look.key.about",
    };
    t(key).to_owned()
}

/// Whether a change of the row's value waits for the next start; none for a
/// row that has no value.
fn at_next_start(s: &State, item: Item) -> Option<bool> {
    Some(match item {
        Item::Opt(o) => matches!(s.opts[o].when(s.live), When::Start(_)) || given_and_waits(&s.opts[o]),
        Item::Start(i) => !start_is_live(s, super::extra::STARTS[i].key),
        Item::Console | Item::Heap | Item::KeyboardDriving => true,
        Item::Look | Item::See | Item::MenuSize | Item::MenuOpacity | Item::Layout | Item::Bind(_) => false,
        Item::Export | Item::Import | Item::Recommend | Item::Restart | Item::KeyReset | Item::Online(_) => return None,
        Item::Compare | Item::LookReset => return None,
    })
}

/// Whether the card has no room for what this row asks of the upscaler: it is
/// taken at the next start.
fn waits_for_room(target: Target) -> bool {
    match leonida_gpu::dlss::waits_for_room() {
        Some(upscaler) => target == if upscaler { Target::Upscaler } else { Target::UpscalerScale },
        None => false,
    }
}

/// Whether the value an option that takes effect at once was given is one this run cannot have, so that it waits for the
/// next start all the same: the card has no room for it, Intel's frame generation or another in its place (its swap chain
/// is made at the start), more frames than Streamline makes on this card, or traced lamp shadows on the other side of
/// what the title made their scene for (`super::LocalPool`).
fn given_and_waits(opt: &super::Opt) -> bool {
    match opt.def.target {
        Target::Upscaler | Target::UpscalerScale => waits_for_room(opt.def.target),
        Target::FrameGenerator => leonida_gpu::xefg::waits_for_start(),
        Target::FrameGeneration => leonida_gpu::dlssfg::count_waits_for_start(),
        _ => opt.def.key == "rt_local_shadows" && {
            let asked = opt.wanted.map(|i| opt.def.choices[i].value);
            super::within_local_pool(opt.def.key, asked, super::LocalPool::now()) != asked
        },
    }
}

/// When a change of a row applies: in the running game, or at the next start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Applies {
    Now,
    NextStart,
}

impl Applies {
    /// Its words, those of the card on the right too.
    pub(super) fn key(self) -> &'static str {
        match self {
            Applies::Now => "look.fact.now",
            Applies::NextStart => "look.fact.next_start",
        }
    }
}

/// When a change of the row applies in this run ([`at_next_start`]); none for a row without a value or with one that
/// cannot be changed here.
fn applies(s: &State, item: Item) -> Option<Applies> {
    let later = at_next_start(s, item).filter(|_| !fixed(s, item))?;
    Some(if later { Applies::NextStart } else { Applies::Now })
}

/// When a change applies, where that is one answer for every row of the section that has one.
pub(super) fn same_for_all(s: &State, section: &Section) -> Option<Applies> {
    let mut each = section.items.iter().filter_map(|&item| applies(s, item));
    let first = each.next()?;
    each.all(|a| a == first).then_some(first)
}

/// What stands under a row's name: that its value waits for the next start, with the one the game runs with now; else when
/// a change applies, unless the heading says it (`said`).
pub(super) fn under(s: &State, item: Item, said: Option<Applies>) -> Option<(String, Tone)> {
    if waits(s, item) {
        let words = match running_name(s, item) {
            Some(now) => leonida_core::i18n::format("look.under.waits", &[&now]),
            None => t(Applies::NextStart.key()).to_owned(),
        };
        return Some((words, Tone::Warn));
    }
    let when = applies(s, item).filter(|when| said != Some(*when))?;
    Some((t(when.key()).to_owned(), Tone::Info))
}

/// The name of the value this run has while the row's own waits ([`waits`]); none where it is not known.
fn running_name(s: &State, item: Item) -> Option<String> {
    match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            if let (Target::OutputSize { .. }, Some((w, h))) = (opt.def.target, super::FALLEN_BACK.get()) {
                return Some(format!("{w} \u{d7} {h}"));
            }
            // (Given and not taken: what runs is not the option's to say.)
            (!given_and_waits(opt)).then(|| choices::named(opt, opt.running))
        }
        Item::Start(i) => s.menu.look.started_with.get(&i).map(|was| super::extra::name_of_kept(i, was)),
        Item::Console => {
            let pro = pro(s).is_some_and(|o| s.opts[o].running.is_some());
            Some(match crate::console::current() {
                crate::console::Console::SeriesS => "Series S",
                _ if pro => "PS5 Pro",
                _ => "Series X",
            }
            .to_owned())
        }
        Item::Heap => super::extra::heap().flatten().map(|mb| format!("{mb} MB")),
        Item::KeyboardDriving => {
            Some(t(if crate::vehicle::keyboard_driving() { "menu.choice.on" } else { "menu.choice.off" }).to_owned())
        }
        _ => None,
    }
}

/// Said once at the foot, as a value is picked that the running game takes a moment for: the title makes its picture anew,
/// or goes over what it has loaded.
fn say_moment(s: &mut State, o: usize) {
    let opt = &s.opts[o];
    let key = match opt.when(s.live) {
        When::Start(_) => return,
        _ if unused(s, opt) || opt.env.is_some() => return,
        When::Reset => REMADE,
        When::Now if opt.def.target == Target::TextureDetail => "look.moment.textures",
        When::Now if opt.def.key == leonida_game::settings::OBJECT_DISTANCE => "look.moment.distance",
        When::Now => return,
    };
    if s.menu.note.is_none() {
        s.menu.note = Some(t(key).to_owned());
    }
}

/// What is said of a change that comes by the title's frame reset.
const REMADE: &str = "look.moment.remade";

/// Whether the row's value is not the one this run has: it waits for the next
/// start.
fn waits(s: &State, item: Item) -> bool {
    match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            opt.env.is_none()
                && (opt.wanted != opt.running && matches!(opt.when(s.live), When::Start(_)) || given_and_waits(opt))
        }
        Item::Start(i) => s.menu.look.started_with.get(&i).is_some_and(|was| *was != super::extra::kept(s, i)),
        Item::Console => {
            let running = crate::console::current() == crate::console::Console::SeriesS;
            on_series_s(s) != running || pro(s).is_some_and(|o| waits(s, Item::Opt(o)))
        }
        Item::Heap => super::extra::asked().is_some_and(|a| super::extra::heap() != Some(Some(a))),
        Item::KeyboardDriving => mouse::keyboard_driving_wanted() != crate::vehicle::keyboard_driving(),
        _ => false,
    }
}

/// How many settings wait for the next start, over every tab.
pub(super) fn waiting(s: &State) -> usize {
    tabs(s).iter().flat_map(rows).filter(|&i| waits(s, i)).count()
}

/// What is known of a row: when it applies, its default, the size it gives.
fn facts(s: &State, item: Item, c: Option<&Choices>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    // (Few words there: the pink dot and the button back to the default say it.)
    if matches!(item, Item::Online(_)) {
        return out;
    }
    let mut fact = |key: &str, value: String| out.push((t(key).to_owned(), value));
    if let Item::Opt(o) = item
        && let Some(size) = render_size(s, &s.opts[o])
    {
        fact("look.fact.size", format!("{} \u{d7} {}", size.0, size.1));
    }
    if !fixed(s, item)
        && let Some(later) = at_next_start(s, item)
    {
        fact("look.fact.applies", t(if later { "look.fact.next_start" } else { "look.fact.now" }).to_owned());
    }
    if let Some(name) = c.and_then(|c| c.list.get(c.default?)).map(|d| d.name.clone()) {
        fact("look.fact.default", name);
    }
    out
}

/// How a row stands: what waits, what does not work here, what it needs.
fn status(s: &State, item: Item) -> Vec<(String, Tone)> {
    let mut out: Vec<(String, Tone)> = Vec::new();
    let mut say = |text: String, tone: Tone| {
        if !text.trim().is_empty() {
            out.push((text, tone));
        }
    };
    if waits(s, item) {
        say(t("look.status.waits").to_owned(), Tone::Warn);
    }
    if let Item::Start(i) = item
        && super::extra::STARTS[i].key == "stream_budget"
    {
        let card = super::extra::stream_budget_by_itself();
        for text in budget_words(super::extra::asked_mb(s, i), card, leonida_gpu::pager::starving_budget().is_some()) {
            say(text, Tone::Warn);
        }
    }
    match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            if let (Some((text, _)), Some(var)) = (&opt.env, opt.def.env) {
                say(leonida_core::i18n::format("look.status.fixed", &[&format!("{var}={text}")]), Tone::Warn);
            }
            if unused(s, opt) {
                let key = if opt.def.key == "scaling_mode" { "look.res.unused_upscaler" } else { "look.res.needs_upscaler" };
                say(t(key).to_owned(), Tone::Warn);
            }
            if s.manager.is_none() && opt.def.target.in_block() && !cfg!(test) {
                say(t("menu.status.no_hooks").to_owned(), Tone::Warn);
            }
            if opt.def.target == Target::UpscalerScale && waits_for_room(opt.def.target) {
                say(t("status.upscaler_no_room").to_owned(), Tone::Warn);
            }
            if let Target::Color(part) = opt.def.target {
                if part == Color::Sharpness && sharpened_twice(s) {
                    say(t("status.sharpened_twice").to_owned(), Tone::Warn);
                }
                if value_of(opt).is_some_and(|v| v != 0.0) && is_finish(part) {
                    say(interface_filtered().to_owned(), Tone::Info);
                }
            }
            if says_how_it_runs(opt.def.target) {
                say(super::ours_status(opt.def.target), Tone::Info);
            }
            say(super::hdr_note(opt.def.key), Tone::Info);
            if opt.def.page == Page::Untested {
                say(t("menu.page_about.untested").to_owned(), Tone::Info);
            }
        }
        Item::Look => {
            let now = super::looks::place(s);
            say(super::looks::about(now).unwrap_or_default().to_owned(), Tone::Info);
            if now != 0 {
                say(interface_filtered().to_owned(), Tone::Info);
            }
        }
        Item::Start(i) if super::extra::fixed(i) => {
            say(leonida_core::i18n::format("look.status.fixed", &[&super::extra::STARTS[i].first.unwrap_or("")]), Tone::Warn);
        }
        Item::Console => {
            if menu::console_fixed() {
                say(t("look.console.cli").to_owned(), Tone::Info);
            }
            if console_now(s) == 2 && too_heavy(super::recommend::hardware().vram_mb) {
                say(t("look.ps5_pro.memory").to_owned(), Tone::Warn);
            }
        }
        Item::Heap => {
            if super::extra::heap().is_none() {
                say(t("look.heap.unknown").to_owned(), Tone::Info);
            }
            say(t("look.heap.admin").to_owned(), Tone::Info);
        }
        Item::Online(row) => {
            for (text, tone) in super::online::notes(s, row) {
                say(text, tone);
            }
        }
        _ => {}
    }
    out
}

/// The filters that change the picture's texture rather than its colours.
fn is_finish(part: Color) -> bool {
    matches!(part, Color::Clarity | Color::Sharpness | Color::Grain | Color::Vignette)
}

/// What is said of a streaming budget of `asked` MB on a card that has `card` MB of one by itself (0: not known): that it
/// is too low, and that the game was refused its loads for it in this run (`starving`).
fn budget_words(asked: Option<u64>, card: u64, starving: bool) -> Vec<String> {
    let low = asked.is_some_and(|mb| mb < super::extra::enough_of(card));
    let mut said = Vec::new();
    if low {
        said.push(leonida_core::i18n::format("look.budget.low", &[&card]));
    }
    if starving {
        said.push(t("look.budget.starving").to_owned());
    }
    said
}

/// Whether the picture is sharpened by the upscaler too: the final sharpening
/// adds to that.
fn sharpened_twice(s: &State) -> bool {
    let on = |key: &str| opt_of(s, key).and_then(value_of).is_some_and(|v| v != 0.0);
    on("color_sharpness") && on("upscaler_sharpening") && upscaler_on(s)
}

/// What becomes of the title's interface under the filters: left as it is
/// where the title gives it apart, else filtered with the picture it is in.
fn interface_filtered() -> &'static str {
    let apart = leonida_gpu::planes::interface_apart();
    leonida_core::i18n::text(if apart { "status.color_interface_apart" } else { "status.color_interface_in" })
}

/// The layer's options that can say how they run (which upscaler answers, what
/// a missing file is), as far as a player has use for it.
fn says_how_it_runs(target: Target) -> bool {
    matches!(
        target,
        Target::Upscaler
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::Reflex
            | Target::FrameWarp
            | Target::RayReconstruction
            | Target::NeuralRendering
            | Target::NeuralLevel
            | Target::TextureDetail
            | Target::NvapiCvv
            | Target::Hdr
    )
}

/// What stands on the right for the row picked: its name, what it does, what
/// is known of it and how it stands; its values while one is chosen.
#[derive(Clone)]
pub(super) struct View {
    pub(super) tab: usize,
    /// The row picked, among the tab's.
    pub(super) picked: usize,
    pub(super) detail: Option<Detail>,
    pub(super) foot_note: Option<String>,
    pub(super) pad: bool,
    pub(super) ask_reset: bool,
}

pub(super) fn view(s: &State) -> View {
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    let list = rows(&tabs[tab]);
    let picked = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    let detail = list.get(picked).map(|&item| {
        let c = choices::of(s, item);
        let choosing = s.menu.look.choosing.filter(|_| c.is_some());
        Detail {
            title: label(s, item),
            text: about(s, item),
            facts: facts(s, item, c.as_ref()),
            status: status(s, item),
            choices: match (&c, choosing) {
                (Some(c), Some(_)) => c.list.iter().map(|x| named_with_size(s, item, x)).collect(),
                _ => Vec::new(),
            },
            chosen: choosing,
            disabled: c.as_ref().map_or_else(Vec::new, |c| dimmed(s, item, c)),
            reset: !fixed(s, item) && c.as_ref().is_some_and(Choices::changed),
        }
    });
    // What waits for the next start is none of the Online tab's.
    let waits = if tabs[tab].name == super::online::TAB { 0 } else { waiting(s) };
    // (The card turned out to have no room for it: no picture is made anew, and the row says that it waits.)
    let note = s.menu.note.clone().filter(|n| n != t(REMADE) || leonida_gpu::dlss::waits_for_room().is_none());
    let foot_note = note.or_else(|| match waits {
        0 => None,
        1 => Some(t("look.waiting.one").to_owned()),
        n => Some(leonida_core::i18n::format("look.waiting.many", &[&n])),
    });
    View { tab, picked, detail, foot_note, pad: s.menu.look.pad, ask_reset: s.menu.look.ask_reset }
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

/// The size the game's picture is computed at with the value the option has
/// (none for an option that does not set it, or that does nothing now).
fn render_size(s: &State, opt: &super::Opt) -> Option<(u32, u32)> {
    if unused(s, opt) {
        return None;
    }
    size_with(s, opt, value_of(opt).or_else(|| choices::default_value(opt))?)
}

/// The size the picture is computed at with `value` of the render scale or of
/// the upscaler's mode.
fn size_with(s: &State, opt: &super::Opt, value: f64) -> Option<(u32, u32)> {
    let (w, h) = output_size(s);
    match opt.def.key {
        "scaling_mode" => {
            let c = opt.def.choices.iter().find(|c| (c.value - value).abs() < 1e-4)?;
            let (a, b) = c.text.split_once('/')?;
            let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
            Some(((w as f64 * a / b).round() as u32, (h as f64 * a / b).round() as u32))
        }
        "upscaler_mode" => {
            let side = |x: u32| (((x as f64 * value) / 16.0).round() as u32 * 16).max(16);
            Some((side(w), side(h)))
        }
        _ => None,
    }
}

/// A value's name in the list it is chosen from: with the size it gives, where
/// it sets one ("Quality · 1712 × 960").
fn named_with_size(s: &State, item: Item, c: &choices::Choice) -> String {
    let size = match item {
        Item::Opt(o) => {
            let opt = &s.opts[o];
            let value = match menu::pick(c.raw) {
                Some(i) => Some(opt.def.choices[i].value),
                None => choices::default_value(opt),
            };
            value.and_then(|v| size_with(s, opt, v))
        }
        _ => None,
    };
    match size {
        Some((w, h)) => format!("{} \u{b7} {w} \u{d7} {h}", c.name),
        None => c.name.clone(),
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

    /// What each tab of the menu held before its pages were put together (its
    /// tested rows; the untested options are read from the table), and the rows made since.
    const BEFORE: &[&str] = &[
        "*console", "+display_mode", "resolution", "frame_rate", "frame_pacer", "gamma", "exposure", "no_vignette", "no_letterbox", "texture_sharpness", "anisotropic_16",
        "color_cine", "color_saturation", "color_contrast", "color_warmth", "color_tint", "color_tint_strength",
        "color_two_strip", "color_shadow_tint", "color_light_tint", "color_split", "color_clarity", "color_sharpness",
        "color_grain", "color_vignette", "color_neutral_greys", "*look", "*compare", "*look_reset",
        "language", "+stretch", "*export", "*import", "*recommend", "picture_preset", "*restart", "+sensitivity",
        "+invert_y", "+wheel_invert", "first_person", "first_person_fov", "+vehicle_auto_center", "*keyboard_driving", "+gas_rise_ms", "+controls",
        "+prompts", "+ds_triggers", "+ds_trigger_strength", "+ds_lightbar", "+ds_haptics", "+ds_haptics_boost", "*layout", "+ds_speaker", "+ds_phone", "+ds_police_radio",
        "+ds_speaker_volume", "+ds_mute_button", "+ds_edge_left_paddle", "+ds_edge_right_paddle", "+ds_edge_left_fn",
        "+ds_edge_right_fn",
        "+ds_connection", "+ds_vibration", "+ds_trigger_aim", "+ds_trigger_shoot", "+ds_trigger_brake",
        "+ds_trigger_gas", "+ds_stiffness", "+ds_light_jason", "+ds_light_lucia", "+ds_stars",
        "+ds_touchpad", "+ds_touch_speed", "+ds_touch_invert", "+ds_swipe_up", "+ds_swipe_down",
        "+ds_swipe_left", "+ds_swipe_right", "+ds_swipe_up_hold", "+ds_swipe_down_hold", "+ds_swipe_left_hold",
        "+ds_swipe_right_hold",
        "*key_reset", "+advisor", "*menu_size", "*menu_opacity", "*see", "trainer", "+stream_budget", "+card_budget",
        "*heap", "nvapi_cvv", "upscaler", "scaling_mode", "upscaler_mode", "upscaler_sharpening", "dlss_rr",
        "neural_rendering", "neural_intensity", "neural_tone", "neural_structure", "neural_skin", "neural_style",
        "neural_level", "taa", "texture_detail", "+graphics_preset", "frame_generation", "frame_generator",
        "+fg_backend", "+mfg_unlocker", "reflex", "frame_warp", "motion_blur", "motion_blur_limit",
        "motion_blur_scale", "hud_placement", "hud_scale", "depth_of_field", "heat_haze", "crowd_density", "traffic_density", "perf_alerts", "+steadier_sound", "+skip_intro", "+dlss_preset", "+rr_preset",
        "hdr", "hdr_brightness", "hdr_peak_brightness", "hdr_black_level", "hdr_paper_white",
        "neural_scale", "neural_local_tone", "neural_auto_mask", "frame_warp_reach",
        "full_reflections",
    ];

    /// The key a row had in the layout's notation.
    fn notation(s: &State, item: Item) -> String {
        match item {
            Item::Opt(o) => s.opts[o].def.key.to_owned(),
            Item::Start(i) => format!("+{}", super::super::extra::STARTS[i].key),
            Item::Bind(c) => format!("={}", mouse::CONTROLS[c].key),
            Item::Look => "*look".to_owned(),
            Item::Compare => "*compare".to_owned(),
            Item::LookReset => "*look_reset".to_owned(),
            Item::Console => "*console".to_owned(),
            Item::See => "*see".to_owned(),
            Item::MenuSize => "*menu_size".to_owned(),
            Item::MenuOpacity => "*menu_opacity".to_owned(),
            Item::Heap => "*heap".to_owned(),
            Item::Export => "*export".to_owned(),
            Item::Import => "*import".to_owned(),
            Item::Recommend => "*recommend".to_owned(),
            Item::Restart => "*restart".to_owned(),
            Item::KeyboardDriving => "*keyboard_driving".to_owned(),
            Item::Layout => "*layout".to_owned(),
            Item::KeyReset => "*key_reset".to_owned(),
            Item::Online(row) => format!("*online_{row:?}"),
        }
    }

    /// Fewer tabs, and not one setting less: what the menu shows now is what
    /// it showed, each once (the picture preset is the console row's PS5 Pro).
    #[test]
    fn no_setting_is_lost_with_the_tabs() {
        let s = super::super::cards::tests::state(None);
        let tabs = tabs(&s);
        // Six tabs, and online play's (its rows are no settings the menu had) before the last.
        assert_eq!(tabs.len(), 7);
        assert_eq!(tabs[5].name, super::super::online::TAB);
        assert!(rows(&tabs[5]).iter().all(|i| matches!(i, Item::Online(_))));
        let mut now: Vec<String> =
            tabs.iter().flat_map(rows).filter(|i| !matches!(i, Item::Online(_))).map(|i| notation(&s, i)).collect();
        now.push("picture_preset".to_owned());
        assert!(!now.iter().any(|k| k == "sync_interval"), "it does nothing under a frame-rate cap");
        // (By the card of the PC the tests run on.)
        assert_eq!(now.iter().any(|k| k == "sharp_at_speed"), super::super::large_card());
        now.retain(|k| k != "sharp_at_speed");
        let untested = s.opts.iter().filter(|o| o.def.page == Page::Untested).map(|o| o.def.key.to_owned());
        let buttons = super::super::extra::STARTS.iter().filter(|s| s.key.starts_with("pad_")).map(|s| format!("+{}", s.key));
        let keys = mouse::CONTROLS.iter().map(|m| format!("={}", m.key)).chain(buttons);
        let mut before: Vec<String> = BEFORE.iter().map(|k| (*k).to_owned()).chain(untested).chain(keys).collect();
        now.sort_unstable();
        before.sort_unstable();
        assert_eq!(now, before);
        assert!(!tabs.iter().any(|t| t.sections.iter().any(|s| s.title == "look.section.other")), "every tested one has its place");
        // The console row does have the picture preset.
        let c = choices::of(&s, Item::Console).expect("its values");
        assert_eq!(c.list.last().map(|c| c.name.as_str()), Some("PS5 Pro"));
    }

    /// Every text of the menu's own is in the catalogs: none is shown as its key.
    #[test]
    fn every_row_and_section_has_its_words() {
        let s = super::super::cards::tests::state(None);
        for tab in tabs(&s) {
            assert!(leonida_core::i18n::lookup(tab.name).is_some(), "{}", tab.name);
            for section in &tab.sections {
                let named = section.title.is_empty() || leonida_core::i18n::lookup(section.title).is_some();
                assert!(named, "{}", section.title);
                for &item in &section.items {
                    for text in [label(&s, item), about(&s, item)] {
                        assert!(!text.is_empty() && !text.starts_with("look.") && !text.starts_with("setting."), "{text}");
                    }
                }
            }
        }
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

    /// The key on the tab of the colours, Enter on the row alone; the menu's tint goes on the rows of the picture's
    /// look and on no other.
    #[test]
    fn the_picture_before_is_held_on_its_tab() {
        let mut s = super::super::cards::tests::state(None);
        let all = rows(&tabs(&s)[0]);
        let place = |item: Item| all.iter().position(|&i| i == item).expect("its row");
        let option = |s: &State, key: &str| Item::Opt(s.opts.iter().position(|o| o.def.key == key).expect("the option"));
        let (upscaler, grain) = (option(&s, "upscaler"), option(&s, "color_grain"));
        select(&mut s, 0, place(upscaler));
        assert!(held_to_compare(&s, menu::COMPARE) && !held_to_compare(&s, CONFIRM) && !held_to_compare(&s, 0));
        assert!(!on_picture_look(&s));
        select(&mut s, 0, place(grain));
        assert!(on_picture_look(&s) && !held_to_compare(&s, CONFIRM));
        select(&mut s, 0, place(Item::Compare));
        assert!(on_picture_look(&s) && held_to_compare(&s, CONFIRM));
        // A press on it changes nothing.
        act_on(&mut s, CONFIRM);
        assert!(s.menu.look.choosing.is_none() && s.menu.note.is_none());
        select_tab(&mut s, 1);
        assert!(!held_to_compare(&s, menu::COMPARE | CONFIRM));
    }

    /// A 24 GB card with 2000 MB, what one player had: the row says what is wrong with it. None said of what fits, nor
    /// where the card's own is not known.
    #[test]
    fn a_streaming_budget_too_low_is_said() {
        assert_eq!(budget_words(Some(2000), 6236, false), [leonida_core::i18n::format("look.budget.low", &[&6236])]);
        assert_eq!(budget_words(Some(2000), 6236, true).len(), 2);
        for (asked, card) in [(None, 6236), (Some(5000), 6236), (Some(3000), 4000), (Some(2000), 2048), (Some(2000), 0)] {
            assert!(budget_words(asked, card, false).is_empty(), "{asked:?} {card}");
        }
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
