//! What this engine does with each row of the menu: which of its own settings a value of the usual engine's is, or that it has nothing for it yet. The one
//! place where the two are brought together, for a change in the menu ([`crate::menu`]) as for a start ([`given`]).
//!
//! The defaults of the two engines' own settings differ, so an option left at its default is said here too: the same `settings.ini` gives the same picture
//! with both, but for what [`native::USUAL_DEFAULTS_HERE`] names.
use leonida_game::settings::{self as usual_settings, PS5_PRO_KEPT_BY_TITLE, SETTINGS, Setting, Target, of_ps5_pro};
use leonida_native_game::settings as native;

use crate::usual::{CONTROLS, IN_CONSOLE_ROW, STARTS, Store, in_mb};

/// How a value of a row is said to this engine.
#[derive(Clone, Copy, Debug)]
pub enum As {
    /// Its choice with the same text, else the one with the same number.
    Same,
    /// The row is on where this engine's is off.
    Not,
    /// One word for the other; what is not among them cannot be had here. ("" is this engine's own default.)
    Words(&'static [(&'static str, &'static str)]),
}

/// One of the pads' options ([`Engine::pad`](crate::Engine::pad)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pad {
    /// By this name, a number.
    Number(&'static str),
    /// By this name, a word.
    Word(&'static str),
    /// How strongly motors turn, a part of the whole.
    Vibration,
    Haptics,
    /// What an extra button presses, by its name in `bind_<name>`: 0 nothing, else 1 to 16.
    Extra(&'static str),
    /// What a button presses instead on foot, at a wheel, in a boat or in the air: 1 to 16, by its name in the menu's file (`pad_drive_l1`). Its own number
    /// is itself.
    Instead(&'static str),
}

/// What comes of a row here.
#[derive(Clone, Copy, Debug)]
pub enum Does {
    /// Settings of this engine, by their keys. Whether a change counts at once is for the first of them to say.
    Settings(&'static [(&'static str, As)]),
    /// The setting of the same key.
    SameKey,
    /// A row of `rows.rs`, with the same words.
    Row(&'static str),
    Pad(Pad),
    /// A variable the next start is given, with the same words ("": it is not set).
    Variable(&'static str, As),
    /// The keys and the mouse.
    Keys,
    /// The menu's own, or the console: kept in a file which the menu or the next start reads.
    Kept,
    /// Nothing yet.
    Nothing,
}

const fn one(pairs: &'static [(&'static str, As)]) -> Does {
    Does::Settings(pairs)
}

/// The options that are another setting here, or more than one, or not all of one.
const OPTIONS: &[(&str, Does)] = &[
    ("dlss_rr", one(&[("ray_reconstruction", As::Same)])),
    ("raw_reflections", one(&[("rr_raw", As::Same)])),
    // (The corners of the picture, its edges, and what comes while aiming.)
    ("no_vignette", one(&[("vignette", As::Not), ("dark_edges", As::Not), ("aim_vignette", As::Not)])),
    ("no_letterbox", one(&[("cutscene_bars", As::Not)])),
    // (As in the usual engine: "full" is what the game adds to its textures itself, and "off" leaves that out.)
    ("texture_sharpness", one(&[("mip_bias", As::Words(&[("off", "0"), ("soft", "auto-soft"), ("full", "off")]))])),
    ("sharp_at_speed", one(&[("sharper_textures", As::Words(&[("off", "off"), ("auto", "at speed, with room"), ("always", "at speed")]))])),
    ("language", Does::Kept),
    ("trainer", Does::Kept),
    (IN_CONSOLE_ROW, Does::Kept),
];

/// The options this engine has nothing for, and what is missing. (That none is forgotten is a test's.)
pub(crate) const NOTHING: &[(&str, &str)] = &[
    ("memory_warning", "it has no such box: the log says it, and the performance alerts where they are on"),
];

/// Words for the light of a pad.
const LIGHT: As = As::Words(&[("", "same"), ("1", "blue"), ("2", "red"), ("3", "amber"), ("4", "magenta"), ("5", "green"), ("6", "purple"), ("7", "white")]);
const ON: As = As::Words(&[("0", "off"), ("1", "on")]);

/// The start options, by their keys, and how their words are said.
const OF_STARTS: &[(&str, Does, As)] = &[
    ("dlss_preset", one(&[("dlss_preset", As::Words(&[("K", "k"), ("J", "j"), ("L", "l"), ("M", "m"), ("auto", "")]))]), As::Same),
    ("rr_preset", one(&[("rr_preset", As::Words(&[("E", "e"), ("D", "d"), ("F", "f")]))]), As::Same),
    ("display_mode", one(&[("display_mode", As::Same)]), As::Same),
    ("vsync", Does::Variable("LEONIDA_NATIVE_NO_TEARING", As::Words(&[("0", ""), ("1", "1")])), As::Same),
    ("stretch", one(&[("stretch", ON)]), As::Same),
    ("skip_intro", one(&[("skip_intro", ON)]), As::Same),
    ("ray_tracing", one(&[("ray_tracing", As::Words(&[("1", "hardware"), ("0", "off")]))]), As::Same),
    ("card_budget", Does::Row("card_budget"), As::Same),
    ("stream_budget", Does::Variable("LEONIDA_NATIVE_STREAM_BUDGET_MB", As::Same), As::Same),
    ("ds_triggers", Does::Variable("LEONIDA_NATIVE_DS_TRIGGERS", As::Words(&[("auto", ""), ("1", "1"), ("0", "0")])), As::Same),
    // (A few options at once, and back again.)
    ("graphics_preset", Does::Kept, As::Same),
    ("controls", Does::Row("controls"), As::Same),
    ("advisor", Does::Row("advisor"), As::Same),
    ("steadier_sound", Does::Row("steadier_sound"), As::Same),
    ("cores", Does::Row("cores"), As::Same),
    ("fog_filter", Does::Row("fog_filter"), As::Same),
    ("water_filter", Does::Row("water_filter"), As::Same),
    ("path_tracing", Does::Row("path_tracing"), As::Same),
    ("fg_backend", Does::Variable("LEONIDA_NATIVE_FG_BACKEND", As::Words(&[("auto", ""), ("own", "mandy"), ("streamline", "streamline")])), As::Same),
    // (By the name it has in the usual engine: the module that reads it is that one's, `crates/leonida-gpu/src/mfg.rs`.)
    ("mfg_unlocker", Does::Variable("LEONIDA_MFG_UNLOCKER", As::Words(&[("auto", ""), ("1", "1"), ("0", "0")])), As::Same),
    ("sensitivity", Does::Keys, As::Same),
    ("invert_y", Does::Keys, As::Same),
    ("wheel_invert", Does::Keys, As::Same),
    ("vehicle_auto_center", Does::Keys, As::Same),
    ("gas_rise_ms", Does::Keys, As::Same),
    ("prompts", Does::Keys, As::Same),
    ("ds_connection", Does::Pad(Pad::Word("ds_link")), As::Words(&[("", "auto"), ("1", "bluetooth"), ("2", "usb")])),
    ("ds_vibration", Does::Pad(Pad::Vibration), As::Same),
    ("ds_haptics", Does::Pad(Pad::Haptics), As::Same),
    ("ds_haptics_boost", Does::Pad(Pad::Number("ds_haptics_boost")), As::Same),
    (
        "ds_trigger_strength",
        Does::Pad(Pad::Word("ds_trigger_strength")),
        As::Words(&[("off", "off"), ("weak", "weak"), ("medium", "medium"), ("strong", "strong"), ("stronger", "15"), ("max", "20")]),
    ),
    ("ds_trigger_aim", Does::Pad(Pad::Number("ds_aim_trigger")), As::Same),
    ("ds_trigger_shoot", Does::Pad(Pad::Number("ds_shoot_trigger")), As::Same),
    ("ds_trigger_brake", Does::Pad(Pad::Number("ds_brake_trigger")), As::Same),
    ("ds_trigger_gas", Does::Pad(Pad::Number("ds_gas_trigger")), As::Same),
    ("ds_speed_limiter", Does::Pad(Pad::Number("ds_speed_limiter")), As::Same),
    ("ds_stiffness", Does::Pad(Pad::Number("ds_stiffness")), As::Same),
    // (Alone on the pad is another number there.)
    ("ds_speaker", Does::Pad(Pad::Number("ds_speaker")), As::Words(&[("2", "2"), ("3", "1"), ("0", "0")])),
    ("ds_speaker_volume", Does::Pad(Pad::Number("ds_speaker_volume")), As::Same),
    ("ds_phone", Does::Pad(Pad::Number("ds_phone")), As::Same),
    ("ds_police_radio", Does::Pad(Pad::Number("ds_police_radio")), As::Same),
    ("ds_mute_button", Does::Pad(Pad::Number("ds_mute_button")), As::Same),
    ("ds_lightbar", Does::Pad(Pad::Word("ds_lightbar")), As::Same),
    ("ds_light_jason", Does::Pad(Pad::Word("ds_lightbar_first")), LIGHT),
    ("ds_light_lucia", Does::Pad(Pad::Word("ds_lightbar_second")), LIGHT),
    ("ds_stars", Does::Pad(Pad::Number("ds_wanted_stars")), As::Same),
    ("ds_touchpad", Does::Pad(Pad::Number("ds_touchpad")), As::Same),
    ("ds_touch_speed", Does::Pad(Pad::Number("ds_touch_speed")), As::Same),
    ("ds_touch_invert", Does::Pad(Pad::Number("ds_touch_invert")), As::Same),
    ("ds_swipe_up", Does::Pad(Pad::Number("ds_swipe_up")), As::Same),
    ("ds_swipe_down", Does::Pad(Pad::Number("ds_swipe_down")), As::Same),
    ("ds_swipe_left", Does::Pad(Pad::Number("ds_swipe_left")), As::Same),
    ("ds_swipe_right", Does::Pad(Pad::Number("ds_swipe_right")), As::Same),
    ("ds_swipe_up_hold", Does::Pad(Pad::Number("ds_swipe_up_hold")), As::Same),
    ("ds_swipe_down_hold", Does::Pad(Pad::Number("ds_swipe_down_hold")), As::Same),
    ("ds_swipe_left_hold", Does::Pad(Pad::Number("ds_swipe_left_hold")), As::Same),
    ("ds_swipe_right_hold", Does::Pad(Pad::Number("ds_swipe_right_hold")), As::Same),
    ("sc_haptics", Does::Pad(Pad::Number("sc_haptics")), As::Same),
    ("sc_gyro", Does::Pad(Pad::Number("sc_gyro")), As::Same),
    // (An Edge's back buttons are its upper pair here, and its Fn buttons the lower one.)
    ("ds_edge_left_paddle", Does::Pad(Pad::Extra("paddle_l1")), As::Same),
    ("ds_edge_right_paddle", Does::Pad(Pad::Extra("paddle_r1")), As::Same),
    ("ds_edge_left_fn", Does::Pad(Pad::Extra("paddle_l2")), As::Same),
    ("ds_edge_right_fn", Does::Pad(Pad::Extra("paddle_r2")), As::Same),
];

/// What comes of an option (by its key).
pub fn of_option(key: &str) -> Does {
    match OPTIONS.iter().find(|(of, _)| *of == key) {
        Some((_, does)) => *does,
        None if NOTHING.iter().any(|(of, _)| *of == key) || setting(key).is_none() => Does::Nothing,
        None => Does::SameKey,
    }
}

/// What comes of a start option, and how its words are said to it.
pub fn of_start(key: &str) -> (Does, As) {
    if let Some(start) = STARTS.iter().find(|s| s.key == key && key.starts_with("pad_")) {
        return (Does::Pad(Pad::Instead(start.key)), As::Same);
    }
    OF_STARTS.iter().find(|(of, ..)| *of == key).map_or((Does::Nothing, As::Same), |&(_, does, r#as)| (does, r#as))
}

/// What comes of a control's key.
pub fn of_control(key: &str) -> Does {
    if CONTROLS.iter().any(|m| m.key == key) { Does::Keys } else { Does::Nothing }
}

/// A setting of this engine's, by its key.
pub(crate) fn setting(key: &str) -> Option<&'static native::Setting> {
    native::SETTINGS.iter().find(|s| s.key == key)
}

/// The settings a row is here.
pub(crate) fn settings_of(does: Does, key: &'static str) -> Vec<(&'static str, As)> {
    match does {
        Does::Settings(all) => all.to_vec(),
        Does::SameKey => vec![(key, As::Same)],
        _ => Vec::new(),
    }
}

/// `word` said another way; none: that cannot be had.
fn worded(words: &[(&'static str, &'static str)], word: &str) -> Option<&'static str> {
    words.iter().find(|(of, _)| *of == word).map(|(_, is)| *is)
}

/// The text of this engine's setting `key` for a word of ours and its number, if it has one. None: it has no such value.
pub(crate) fn said(key: &str, r#as: As, word: &str, number: Option<f64>) -> Option<&'static str> {
    let choices = setting(key)?.choices;
    let by_text = |text: &str| choices.iter().find(|c| c.text.eq_ignore_ascii_case(text)).map(|c| c.text);
    match r#as {
        As::Same if word.is_empty() => Some("default"),
        As::Same => by_text(word).or_else(|| choices.iter().find(|c| number.is_some_and(|n| (c.value - n).abs() < 1e-4)).map(|c| c.text)),
        As::Not => by_text(match word {
            "" => return Some("default"),
            "off" | "0" => "on",
            _ => "off",
        }),
        As::Words(words) => match worded(words, word)? {
            "" => Some("default"),
            text => by_text(text),
        },
    }
}

/// The word of a start option as a pad's option, a row or a variable has it.
pub(crate) fn word_of(r#as: As, word: &'static str) -> Option<&'static str> {
    match r#as {
        As::Words(words) => worded(words, word),
        _ => Some(word),
    }
}

/// The value an option has when nothing is chosen, by its text; "": whatever this engine has by itself.
pub(crate) fn usual_text(def: &Setting) -> &'static str {
    let usual = || def.target.layer_default().map_or("", |text| text.trim_end_matches(" EV"));
    let text = native::usual_default_here(def.key).unwrap_or_else(usual);
    def.choices.iter().find(|c| c.text == text).map_or("", |c| c.text)
}

/// What this engine is told for `pick` of an option (none: its default); none: it cannot have it. `instead`: what the console's row or the screen puts in
/// the place of the default.
pub(crate) fn told(def: &Setting, r#as: As, key: &str, pick: Option<usize>, instead: Option<&'static str>) -> Option<&'static str> {
    let chosen = pick.map(|i| def.choices[i].text);
    // (Left alone, how sharp textures are goes by DLSS' model too, which the renderer knows.)
    if chosen.or(instead).is_none() && key == "mip_bias" {
        return Some("default");
    }
    let word = chosen.or(instead).unwrap_or_else(|| usual_text(def));
    let number = def.choices.iter().find(|c| c.text == word).map(|c| c.value);
    let told = said(key, r#as, word, number);
    // (A default this engine cannot have is its own.)
    if pick.is_none() { told.or(Some("default")) } else { told }
}

/// The kind of card the game's programs are made for (`amd-64-rdna2`), as whoever starts the game says it.
pub const CARD: &str = "LEONIDA_NATIVE_CARD";
/// How many bytes of memory it has, by the same: known before the game's program has a card.
pub const CARD_BYTES: &str = "LEONIDA_NATIVE_CARD_BYTES";

/// (A Mac's programs are of a kind made from a Radeon's, `amd-32-later-mac`, and its card is none.)
fn is_radeon(card: &str) -> bool {
    card.starts_with("amd-") && !card.ends_with("-mac")
}

/// The sun's ray-traced shadows.
const SUN: &str = "rt_directional_shadows";
/// `0` lets through what was chosen of them on a card that keeps them low ([`keeps_the_sun_low`]).
pub const SUN_STAYS_LOW: &str = "LEONIDA_NATIVE_SUN_STAYS_LOW";

/// Whether the sun's ray-traced shadows stay low on this card, whoever asks for more. All nine logs of an RX 6000 (six models at least) that ran them above
/// low with 2.2.7 end with the card lost, eight of them within a minute, and none of 33 that name none of the three programs above low. That the card stood in
/// those is not shown: eleven programs were open, they among them. To go once it is mended. It goes by the kind of the card, so graphics inside AMD's
/// processors of the same kind are held too; no log of one is known. `of` reads a variable; `wine`: it is another driver's card.
pub fn keeps_the_sun_low(of: impl Fn(&str) -> Option<String>, wine: bool) -> bool {
    let let_through = of(SUN_STAYS_LOW).is_some_and(|said| matches!(said.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
    // (The word for a kind: who made it, the lanes, the generation, and what the card lacks.)
    let rdna2 = |card: String| card.starts_with("amd-") && card.split('-').nth(2) == Some("rdna2");
    !wine && !let_through && of(CARD).is_some_and(rdna2)
}

/// The most this engine's game gets of an option on such a card; none: as much as is asked.
pub fn most_where_the_sun_stays_low(key: &str) -> Option<f64> {
    setting(key).filter(|s| s.key == SUN)?.choices.iter().find(|c| c.text == "low").map(|c| c.value)
}

/// What the log says of it, where `asked` was wanted.
pub fn the_sun_stays_low(asked: &str) -> String {
    format!(
        "ray-traced sun shadows ({SUN}) stay low though {asked} was wanted, because every log of an RX 6000 that ran them higher with 2.2.7 ends with the \
         card lost, most within a minute; the choice stays in the player's file, and {SUN_STAYS_LOW}=0 lets it through"
    )
}

/// The picture of the PS5 Pro's row for an option left at its default, on the card this start has.
pub(crate) fn of_the_pro(key: &str) -> Option<&'static str> {
    static RADEON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    of_ps5_pro(key, *RADEON.get_or_init(|| std::env::var(CARD).is_ok_and(|card| is_radeon(&card))))
}

/// What the console has by itself for an option the game keeps in a file of its own, where the PS5 Pro's value may have stayed behind from a start before.
fn of_the_console(key: &str) -> Option<&'static str> {
    PS5_PRO_KEPT_BY_TITLE.iter().find(|(of, _)| *of == key).map(|(_, text)| *text)
}

/// The key of the menu's file that says a start had the PS5 Pro's picture; the usual engine reads and writes it too.
const PRO_RAN: &str = "picture_preset_ran";

/// What a start is told besides the player's files, and counts more than they do: nothing where nobody said it.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    /// The Mac it runs on has 16 or 18 GB.
    pub small_mac: bool,
    /// The console is the Series S. The launcher says which it is, whatever the game's own menu had last.
    pub small: Option<bool>,
    /// The PS5 Pro's picture (`LEONIDA_PICTURE_PRESET`, by its words).
    pub pro: Option<bool>,
    /// The card is a Radeon ([`CARD`]).
    pub radeon: bool,
    /// Options the usual engine's variables say, by their keys (`LEONIDA_TEXTURE_DETAIL` and its like, as players write them into the launcher's own line).
    picks: Vec<(&'static str, Option<usize>)>,
}

impl Asked {
    /// All that the variables say (`of` reads one). What no option can be is passed over.
    pub fn by(of: impl Fn(&str) -> Option<String>) -> Asked {
        let pick = |def: &'static Setting| Some((def.key, crate::files::choice(def, of(def.env?)?.trim())?));
        let picks = SETTINGS.iter().filter(|def| def.key != IN_CONSOLE_ROW).filter_map(pick).collect();
        let radeon = of(CARD).is_some_and(|card| is_radeon(&card));
        Asked { picks, radeon, ..Asked::of(of("LEONIDA_NATIVE_CONSOLE").as_deref(), of("LEONIDA_PICTURE_PRESET").as_deref()) }
    }

    /// The same on a Mac with 16 or 18 GB, or not.
    pub fn on_a_small_mac(self, small_mac: bool) -> Asked {
        Asked { small_mac, ..self }
    }

    /// The two as variables have them: the console, and the picture.
    pub fn of(console: Option<&str>, picture: Option<&str>) -> Asked {
        let small = console.map(|which| which.trim().eq_ignore_ascii_case("series-s"));
        let picture = picture.map(|text| text.trim().to_ascii_lowercase());
        let pro = picture.and_then(|text| match text.as_str() {
            "ps5-pro" | "1" => Some(true),
            "off" | "default" | "0" => Some(false),
            _ => None,
        });
        Asked { small, pro, ..Asked::default() }
    }

    /// Whether the console is the Series S.
    pub fn is_small(&self, menu_style_ini: &str) -> bool {
        self.small.unwrap_or_else(|| crate::files::pairs(menu_style_ini).get("console").is_some_and(|console| console == "series-s"))
    }

    /// Whether this start has the PS5 Pro's picture, which is one of the Series X's.
    pub fn has_pro(&self, settings_ini: &str, menu_style_ini: &str) -> bool {
        let file = crate::file::File::parse(settings_ini);
        let kept = |def: &Setting| picked(&file, def).is_some_and(|i| def.choices[i].value != 0.0);
        !self.is_small(menu_style_ini) && self.pro.unwrap_or_else(|| SETTINGS.iter().any(|def| def.key == IN_CONSOLE_ROW && kept(def)))
    }
}

/// What the file has for an option. (Of a key that stands there twice the last value counts.)
fn picked(file: &crate::file::File, def: &Setting) -> Option<usize> {
    file.entries().filter(|e| e.key == def.key).filter_map(|e| crate::files::choice(def, e.value)).last().flatten()
}

/// Notes in the menu's file in `data` that a start had the PS5 Pro's picture: the next one without it puts right what the game kept of it.
pub fn pro_runs(data: &std::path::Path) -> Result<(), String> {
    let mut style = crate::files::Style::open(data.join("menu_style.ini"));
    if style.get(PRO_RAN) == Some("1") { Ok(()) } else { style.set(PRO_RAN, Some("1")) }
}

/// The size of the picture on a screen so large, where none is chosen: on one that is clearly wider than 16:9 the largest of the list that fits, of the
/// screen's own shape if there is one; else the usual engine's, but on a Mac's own screen one that fills it. `small_mac`: one with 16 or 18 GB, where no size
/// larger than 1920x1080 is begun with: an M1 Pro stood still when the city came, over its limit with 2304x1440.
pub(crate) fn for_screen(def: &Setting, screen: Option<(u32, u32)>, mac: bool, small_mac: bool) -> Option<&'static str> {
    if !matches!(def.target, Target::OutputSize { .. }) {
        return None;
    }
    let screen = screen?;
    if let Some(wide) = for_wide_screen(def, screen).filter(|_| !small_mac) {
        return Some(wide);
    }
    let macs_own = mac.then(|| usual_settings::macs_own_size(screen, small_mac)).flatten();
    let most = small_mac.then_some(usual_settings::SERIES_S_AUTO_PIXELS);
    let (w, h) = macs_own.or_else(|| usual_settings::auto_output_size(screen, most))?;
    def.choices.iter().find(|c| c.value == usual_settings::size(w, h)).map(|c| c.text)
}

/// The place of the value a start option has where none is chosen: its first. But a Mac's game begins in a window, whose green button gives it a full screen of
/// its own; one that covers the screen by itself has no such button.
pub(crate) fn usual_start(start: &crate::usual::Start, mac: bool) -> usize {
    let windowed = || start.values.iter().position(|(word, _)| *word == "windowed");
    if mac && start.key == "display_mode" { windowed().unwrap_or(0) } else { 0 }
}

/// None: the screen is not wide, or none of the list fits. (The usual engine takes any size of such a screen, `leonida_ultrawide::automatic`; this one those
/// of its list.)
fn for_wide_screen(def: &Setting, (width, height): (u32, u32)) -> Option<&'static str> {
    let of = |a: u32, b: u32| u64::from(a) * u64::from(b);
    if height == 0 || of(width, 90) <= of(height, 176) {
        return None;
    }
    // (All of 21:9 is one shape: 2.33 to 2.4.)
    let alike = |w, h| of(w, height).max(of(width, h)) * 100 <= of(w, height).min(of(width, h)) * 103;
    let sizes = def.choices.iter().map(|c| (usual_settings::size_of(c.value), c.text));
    let fits = sizes.filter(|&((w, h), _)| w <= width && h <= height);
    fits.max_by_key(|&((w, h), _)| (alike(w, h), of(w, h))).map(|(_, text)| text)
}

/// Everything this engine is to be told at a start, by its own keys and words: what stands in the usual engine's `settings.ini` and in the file of the menu
/// beside it (`menu_style.ini`), and that engine's defaults for the rest. `screen`: how many pixels the screen has that the game is on; `mac`: it is one of a Mac.
/// `asked`: what counts more than the files.
pub fn given(settings_ini: &str, menu_style_ini: &str, screen: Option<(u32, u32)>, mac: bool, asked: Asked) -> Vec<(&'static str, &'static str)> {
    let file = crate::file::File::parse(settings_ini);
    let menu = crate::files::pairs(menu_style_ini);
    let pick = |def: &Setting| asked.picks.iter().find(|(key, _)| *key == def.key).map_or_else(|| picked(&file, def), |(_, pick)| *pick);
    let pro = asked.has_pro(settings_ini, menu_style_ini);
    let ran = menu.get(PRO_RAN).is_some_and(|ran| ran == "1");
    // (What the PS5 Pro's row has for the work of the rays is not for a game without them.)
    let rays = menu.get("ray_tracing").is_none_or(|on| on != "0");
    let of_rays = |key: &str| matches!(key, "global_illumination_quality" | "reflection_quality");
    let mut all = Vec::new();
    for def in SETTINGS {
        let instead = for_screen(def, screen, mac, asked.small_mac)
            .or_else(|| of_ps5_pro(def.key, asked.radeon).filter(|_| pro && (rays || !of_rays(def.key))))
            .or_else(|| of_the_console(def.key).filter(|_| pro || ran));
        for (key, r#as) in settings_of(of_option(def.key), def.key) {
            all.push((key, told(def, r#as, key, pick(def), instead).unwrap_or("default")));
        }
    }
    for start in STARTS.iter().filter(|s| s.store == Store::Menu) {
        let kept = menu.get(start.key).and_then(|kept| start.values.iter().find(|(v, _)| v == kept)).unwrap_or(&start.values[usual_start(start, mac)]).0;
        for (key, r#as) in settings_of(of_start(start.key).0, start.key) {
            all.push((key, said(key, r#as, kept, None).unwrap_or("default")));
        }
    }
    all
}

/// Puts this engine's option `key` out of use in the player's files in `data` (off, or at its default where it has no "off"), as the card was lost with it.
/// Whether they have it: false, it is none of theirs.
pub fn turn_off(data: &std::path::Path, key: &str) -> Result<bool, String> {
    let (options, _) = crate::files::Options::open(data.join("settings.ini"));
    let of = |def: &'static Setting| {
        let (_, r#as) = settings_of(of_option(def.key), def.key).into_iter().find(|(of, _)| *of == key)?;
        Some((def, (0..def.choices.len()).find(|&i| told(def, r#as, key, Some(i), None) == Some("off"))))
    };
    let these: Vec<_> = SETTINGS.iter().filter_map(of).collect();
    if !these.is_empty() {
        options.keep(&these)?;
        return Ok(true);
    }
    let of = |s: &'static crate::usual::Start| settings_of(of_start(s.key).0, s.key).into_iter().find(|(of, _)| *of == key).map(|(_, r#as)| (s, r#as));
    let Some((start, r#as)) = STARTS.iter().filter(|s| s.store == Store::Menu).find_map(of) else { return Ok(false) };
    let off = start.values.iter().map(|(word, _)| *word).find(|word| said(key, r#as, word, None) == Some("off"));
    crate::files::Style::open(data.join("menu_style.ini")).set(start.key, off)?;
    Ok(true)
}

/// What `settings.ini` has set that does nothing here, `key = value` each.
pub fn lacking(settings_ini: &str) -> Vec<String> {
    let file = crate::file::File::parse(settings_ini);
    let set = |def: &'static Setting| {
        let pick = file.entries().filter(|e| e.key == def.key).filter_map(|e| crate::files::choice(def, e.value)).last().flatten()?;
        let text = def.choices[pick].text;
        (!native::usual_does(def.key, text)).then(|| format!("{} = {text}", def.key))
    };
    SETTINGS.iter().filter_map(set).collect()
}

/// Whether the player has the trainer on, as `settings.ini` says.
pub fn has_trainer(settings_ini: &str) -> bool {
    let file = crate::file::File::parse(settings_ini);
    let Some(def) = SETTINGS.iter().find(|def| def.key == "trainer") else { return false };
    let kept = file.entries().filter(|e| e.key == def.key).filter_map(|e| crate::files::choice(def, e.value)).last().flatten();
    kept.is_some_and(|i| def.choices[i].value != 0.0)
}

/// The variables a start is given for what the file of the menu says and only a variable can: name and value.
pub fn variables(menu_style_ini: &str) -> Vec<(&'static str, String)> {
    let menu = crate::files::pairs(menu_style_ini);
    let of = |start: &crate::usual::Start| {
        let Does::Variable(name, r#as) = of_start(start.key).0 else { return None };
        let kept = menu.get(start.key)?;
        let value = match start.values.iter().find(|(v, _)| v == kept) {
            Some(&(word, _)) => word_of(r#as, word)?.to_owned(),
            // (Any number of MB may be written there by hand.)
            None if in_mb(start.key) && kept.parse::<u64>().is_ok() => kept.clone(),
            None => return None,
        };
        (!value.is_empty()).then_some((name, value))
    };
    STARTS.iter().filter_map(of).collect()
}

/// Where a value of a row goes in this engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goes {
    Setting(&'static str),
    Row(&'static str),
    Pad(Pad),
}

/// Every value a row can give this engine while the game runs, by where it goes: for whoever has to take them all.
pub fn every_word() -> Vec<(Goes, &'static str)> {
    let mut all = Vec::new();
    for def in SETTINGS {
        for (key, r#as) in settings_of(of_option(def.key), def.key) {
            let picks = std::iter::once(None).chain((0..def.choices.len()).map(Some));
            all.extend(picks.filter_map(|pick| told(def, r#as, key, pick, None)).map(|value| (Goes::Setting(key), value)));
        }
    }
    for start in STARTS {
        let (does, r#as) = of_start(start.key);
        for (word, _) in start.values {
            match does {
                Does::Row(key) => all.push((Goes::Row(key), *word)),
                Does::Pad(pad) => all.extend(word_of(r#as, word).map(|word| (Goes::Pad(pad), word))),
                _ => all.extend(settings_of(does, start.key).into_iter().filter_map(|(key, r#as)| Some((Goes::Setting(key), said(key, r#as, word, None)?)))),
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every row is said to do something or is on a list of those that do not, never both, and nothing is on a list that is no row.
    #[test]
    fn every_row_does_something_or_is_known_not_to() {
        for def in SETTINGS {
            let nothing = NOTHING.iter().any(|(key, _)| *key == def.key);
            let does = matches!(of_option(def.key), Does::Nothing);
            assert_eq!(nothing, does, "{}: has this engine something for it?", def.key);
            for (key, _) in settings_of(of_option(def.key), def.key) {
                assert!(setting(key).is_some(), "{}: this engine has no {key}", def.key);
            }
        }
        for start in STARTS {
            assert!(!matches!(of_start(start.key).0, Does::Nothing), "{}", start.key);
        }
        assert!(NOTHING.iter().all(|(key, why)| SETTINGS.iter().any(|d| d.key == *key) && !why.is_empty()));
        assert!(OPTIONS.iter().all(|(key, _)| SETTINGS.iter().any(|d| d.key == *key)));
        assert!(OF_STARTS.iter().all(|(key, ..)| STARTS.iter().any(|s| s.key == *key)));
    }

    /// What cannot be had here is a known few: a new value of the usual engine's is looked at before it is offered or hidden.
    #[test]
    fn the_values_that_cannot_be_had_are_these() {
        let mut lacking = Vec::new();
        for def in SETTINGS {
            for (key, r#as) in settings_of(of_option(def.key), def.key) {
                let of_it = (0..def.choices.len()).filter(|&i| told(def, r#as, key, Some(i), None).is_none());
                lacking.extend(of_it.map(|i| format!("{}={}", def.key, def.choices[i].text)));
            }
        }
        for start in STARTS {
            let (does, r#as) = of_start(start.key);
            let of = settings_of(does, start.key);
            let there = |word: &'static str| match does {
                Does::Nothing | Does::Keys => true,
                Does::Variable(_, r#as) => word_of(r#as, word).is_some(),
                _ if of.is_empty() => word_of(r#as, word).is_some(),
                _ => of.iter().all(|&(key, r#as)| said(key, r#as, word, None).is_some()),
            };
            lacking.extend(start.values.iter().filter(|(word, _)| !there(word)).map(|(word, _)| format!("+{}={word}", start.key)));
        }
        lacking.sort();
        assert_eq!(lacking, [""; 0]);
    }

    #[test]
    fn a_wide_screen_has_a_picture_of_its_shape_where_none_is_chosen() {
        let on = |screen| given("", "", Some(screen), false, Asked::default()).into_iter().find(|(k, _)| *k == "resolution").unwrap().1;
        for (screen, picture) in [
            ((3840, 1080), "3840x1080"),
            ((2560, 1080), "2560x1080"),
            ((3440, 1440), "3440x1440"),
            ((3840, 1600), "3840x1600"),
            ((5120, 1440), "5120x1440"),
            ((5120, 2160), "5120x2160"),
            // Of the same shape before a larger one of another; and the largest where none has it.
            ((7680, 2160), "5120x1440"),
            ((2880, 1200), "2560x1080"),
            ((3840, 1200), "3840x1080"),
            // As before.
            ((3840, 2160), "3840x2160"),
            ((2560, 1600), "2560x1440"),
            ((1920, 1080), "1920x1080"),
        ] {
            assert_eq!(on(screen), picture, "{screen:?}");
        }
        let on_a_mac = given("", "", Some((3840, 1080)), true, Asked::default());
        assert_eq!(on_a_mac.into_iter().find(|(k, _)| *k == "resolution").unwrap().1, "3840x1080", "a wide screen beside a Mac too");
        let chosen = given("resolution = 1920x1080\n", "", Some((3840, 1080)), false, Asked::default());
        assert_eq!(chosen.into_iter().find(|(k, _)| *k == "resolution").unwrap().1, "1920x1080", "what is chosen counts");
    }

    #[test]
    fn a_start_has_the_usual_engines_defaults() {
        let of = |ini: &str, menu: &str| {
            let all = given(ini, menu, Some((2560, 1440)), false, Asked::default());
            move |key: &str| all.iter().rev().find(|(k, _)| *k == key).unwrap_or_else(|| panic!("{key} is not said")).1
        };
        let by_itself = of("", "");
        let want = [
            ("upscaler", "default"), ("upscaler_mode", "quality"), ("dlss_preset", "default"), ("rr_preset", "e"), ("upscaler_sharpening", "0.2"), ("hud_placement", "default"),
            ("ray_tracing", "hardware"), ("mip_bias", "default"), ("vignette", "on"), ("cutscene_bars", "on"), ("resolution", "2560x1440"), ("water_quality", "default"),
            ("frame_generation", "off"), ("color_warmth", "0.0"), ("display_mode", "borderless"),
        ];
        for (key, value) in want {
            assert_eq!(by_itself(key), value, "{key}");
        }
        let mine = of(
            "\u{FEFF}[picture]\r\nupscaler_mode = quality ; mine\r\nno_vignette = on\r\nno_letterbox=on\r\ncolor_warmth = +0.4\r\nresolution = 1920x1080\r\nlod_scale = 1.5\r\nupscaler_mode = nonsense\r\n",
            "dlss_preset = M\nray_tracing = 0\n",
        );
        let want = [
            ("upscaler_mode", "quality"), ("vignette", "off"), ("dark_edges", "off"), ("aim_vignette", "off"), ("cutscene_bars", "off"), ("color_warmth", "+0.4"), ("resolution", "1920x1080"),
            ("object_detail_distance", "1.5"), ("dlss_preset", "m"), ("ray_tracing", "off"),
        ];
        for (key, value) in want {
            assert_eq!(mine(key), value, "{key}");
        }
    }

    #[test]
    fn how_sharp_textures_are_is_told_only_where_it_was_chosen() {
        let of = |ini: &str| given(ini, "", None, false, Asked::default()).into_iter().rev().find(|(k, _)| *k == "mip_bias").unwrap().1;
        let said = ["", "texture_sharpness = default\n", "texture_sharpness = off\n", "texture_sharpness = soft\n", "texture_sharpness = full\n"];
        assert_eq!(said.map(of), ["default", "default", "0", "auto-soft", "off"]);
    }

    #[test]
    fn the_consoles_row_gives_the_pros_picture_to_what_is_left_at_its_default() {
        let ini = "picture_preset = ps5-pro\nwater_quality = low\n";
        let of = |menu: &str, key: &str| given(ini, menu, None, false, Asked::default()).into_iter().find(|(k, _)| *k == key).unwrap().1;
        assert_eq!((of("", "mirror_quality"), of("", "water_quality")), ("high", "low"));
        assert_eq!(of("console = series-s\n", "mirror_quality"), "default", "the smaller console has none of it");
    }

    /// The launcher has the console in a file of its own and says it at every start; what the game's menu kept long ago must not take the picture away.
    #[test]
    fn the_console_the_launcher_says_counts_for_the_pros_picture() {
        let of = |ini: &str, menu: &str, asked: Asked, key: &str| given(ini, menu, None, false, asked).into_iter().find(|(k, _)| *k == key).unwrap().1;
        let (ini, old) = ("picture_preset = ps5-pro\n", "console = series-s\n");
        assert_eq!(of(ini, old, Asked::of(Some("series-x"), None), "mirror_quality"), "high");
        assert_eq!(of(ini, "console = series-x\n", Asked::of(Some(" Series-S "), None), "mirror_quality"), "default");
        assert_eq!(of("", "", Asked::of(None, Some("PS5-Pro")), "mirror_quality"), "high", "a variable says it");
        assert_eq!(of(ini, "", Asked::of(None, Some("0")), "mirror_quality"), "default");
        assert_eq!(of(ini, "", Asked::of(None, Some("ps6")), "mirror_quality"), "high", "no word of ours: the file counts");
    }

    /// What a player writes into the launcher's line of variables counts with this engine too, over the files.
    #[test]
    fn the_usual_engines_variables_are_options_here_too() {
        let asked = Asked::by(|name| match name {
            "LEONIDA_TEXTURE_DETAIL" => Some(" 2 levels down ".into()),
            "LEONIDA_CROWD_DENSITY" => Some("many".into()),
            "LEONIDA_NATIVE_CONSOLE" => Some("series-x".into()),
            _ => None,
        });
        assert_eq!((asked.small, asked.pro, asked.picks.len()), (Some(false), None, 1));
        let all = given("texture_detail = 1 level down\n", "", None, false, asked);
        assert_eq!(all.iter().find(|(k, _)| *k == "texture_detail").unwrap().1, "2 levels down");
    }

    /// Every option of it arrives with the usual engine's number, on whichever of this engine's settings it is.
    #[test]
    fn all_of_the_pros_picture_arrives() {
        let all = given("picture_preset = ps5-pro\n", "", None, false, Asked::default());
        for (key, text) in leonida_game::settings::PS5_PRO {
            let def = SETTINGS.iter().find(|d| d.key == *key).unwrap_or_else(|| panic!("{key} is no option"));
            let wanted = def.choices.iter().find(|c| c.text == *text).unwrap_or_else(|| panic!("{key} is never {text}")).value;
            let settings = settings_of(of_option(key), def.key);
            assert!(!settings.is_empty(), "{key} is nothing here");
            for (ours, _) in settings {
                let said = all.iter().find(|(k, _)| *k == ours).unwrap().1;
                let is = setting(ours).unwrap().choices.iter().find(|c| c.text == said).map(|c| c.value);
                assert_eq!(is, Some(wanted), "{key} = {text}: {ours} = {said}");
            }
        }
    }

    /// (Three Radeons were lost in the programs of these shadows.) What the player says counts there, too.
    #[test]
    fn a_radeon_has_the_suns_ray_traced_shadows_low_in_the_pros_picture() {
        let of = |ini: &str, card: &str| {
            let asked = Asked::by(|name| (name == CARD).then(|| card.to_owned()));
            given(ini, "", None, false, asked).into_iter().find(|(k, _)| *k == "rt_directional_shadows").unwrap().1
        };
        let pro = "picture_preset = ps5-pro\n";
        assert_eq!(["amd-64-rdna2", "amd-64-later", "nvidia-32", "intel-16", ""].map(|card| of(pro, card)), ["low", "low", "high", "high", "high"]);
        assert_eq!(of(pro, "amd-32-later-mac"), "high", "a Mac is no Radeon");
        assert_eq!(of("picture_preset = ps5-pro\nrt_directional_shadows = ultra\n", "amd-64-rdna3"), "ultra");
        assert_eq!(of("", "amd-64-rdna3"), "default", "only in that picture");
    }

    /// Every card of the RX 6000's generation, whatever else the word for its kind says, and no other: none that nobody names, and no word that only begins alike.
    /// (Every word the program makes is asked where it is made: `render/card.rs`.)
    #[test]
    fn an_rx_6000_alone_keeps_the_suns_ray_traced_shadows_low() {
        let keeps = |card: &str, switch: Option<&str>, wine: bool| {
            let of = |name: &str| match name {
                CARD => Some(card.to_owned()).filter(|card| !card.is_empty()),
                SUN_STAYS_LOW => switch.map(str::to_owned),
                _ => None,
            };
            keeps_the_sun_low(of, wine)
        };
        for more in ["", "-without-barycentrics", "-without-rays", "-without-barycentrics-without-rays"] {
            assert!(keeps(&format!("amd-64-rdna2{more}"), None, false) && keeps(&format!("amd-32-rdna2{more}"), None, false), "{more}");
        }
        for card in ["amd-64-rdna3", "amd-64-later", "amd-64-rdna20", "amd-64-rdna", "nvidia-32", "intel-32", "other-32-rdna2", "other-32", ""] {
            assert!(!keeps(card, None, false) && !keeps(card, Some("1"), false), "{card}");
        }
        assert!(!keeps("amd-64-rdna2", None, true), "under Linux another driver runs it");
        // The switch lets through what the player chose.
        assert_eq!([Some("0"), Some(" off "), Some("no"), Some("1"), Some("")].map(|switch| keeps("amd-64-rdna2", switch, false)), [false, false, false, true, true]);
    }

    /// One option alone, and its least: the same number the usual engine and this one know as "low".
    #[test]
    fn what_stays_low_is_the_suns_ray_traced_shadows_and_nothing_else() {
        for def in SETTINGS {
            let low = def.choices.iter().find(|c| c.text == "low").map(|c| c.value);
            assert_eq!(most_where_the_sun_stays_low(def.key), low.filter(|_| def.key == "rt_directional_shadows"), "{}", def.key);
        }
        let here = setting("rt_directional_shadows").unwrap().choices.iter().find(|c| c.text == "low").unwrap().value;
        assert_eq!(most_where_the_sun_stays_low("rt_directional_shadows"), Some(here));
    }

    /// What the player chose is what this engine is told, on that card too: his file keeps it, and it counts again once the cause is mended.
    #[test]
    fn the_players_own_choice_for_the_sun_is_handed_on_as_it_is() {
        let asked = Asked::by(|name| (name == CARD).then(|| "amd-64-rdna2".to_owned()));
        let all = given("rt_directional_shadows = high\n", "", None, false, asked);
        assert_eq!(all.into_iter().find(|(key, _)| *key == "rt_directional_shadows"), Some(("rt_directional_shadows", "high")));
    }

    #[test]
    fn the_log_says_what_was_asked_why_it_stays_low_and_how_to_have_it() {
        let line = the_sun_stays_low("high");
        for part in ["(rt_directional_shadows) stay low though high was wanted", "every log of an RX 6000 that ran them higher with 2.2.7 ends with the card lost", "stays in the player's file", "LEONIDA_NATIVE_SUN_STAYS_LOW=0 lets it through"] {
            assert!(line.contains(part), "{part}: {line}");
        }
        assert!(!line.contains('\n') && !line.contains(". "), "one sentence: {line}");
    }

    /// What the game keeps in its own file of the PS5 Pro's picture is put right by the start after it.
    #[test]
    fn the_start_after_the_pros_picture_has_the_consoles_own_again() {
        let of = |ini: &str, menu: &str, key: &str| given(ini, menu, None, false, Asked::default()).into_iter().find(|(k, _)| *k == key).unwrap().1;
        for (key, text) in PS5_PRO_KEPT_BY_TITLE {
            assert_eq!((of("", "picture_preset_ran = 1\n", key), of("", "", key)), (*text, "default"), "{key}");
        }
        assert_eq!(of("map_msaa = on\n", "picture_preset_ran = 1\n", "map_msaa"), "on", "the player's own stays");
        assert_eq!(of("", "picture_preset_ran = 1\n", "mirror_quality"), "default", "the game keeps nothing of that");
        let folder = crate::files::Folder::new("pro-runs");
        pro_runs(&folder.0).unwrap();
        assert!(std::fs::read_to_string(folder.0.join("menu_style.ini")).unwrap().contains("picture_preset_ran = 1"));
    }

    #[test]
    fn the_trainer_is_on_only_where_the_file_says_so() {
        let files = ["", "trainer = off\n", "; trainer = on\n", "[game]\ntrainer = on\n", "trainer = on\ntrainer = off\n"];
        assert_eq!(files.map(has_trainer), [false, false, false, true, false]);
    }

    /// The launcher's rows say what does nothing here by the list beside this engine's settings: it is the same as what the menu does.
    #[test]
    fn the_launcher_is_told_what_the_menu_does() {
        for def in SETTINGS {
            let does = of_option(def.key);
            assert_eq!(native::usual_does(def.key, "default"), !matches!(does, Does::Nothing), "{}", def.key);
            for (i, c) in def.choices.iter().enumerate() {
                let had = !matches!(does, Does::Nothing) && settings_of(does, def.key).iter().all(|&(key, r#as)| told(def, r#as, key, Some(i), None).is_some());
                assert_eq!(native::usual_does(def.key, c.text), had, "{} = {}", def.key, c.text);
            }
        }
        let there = |(key, values): &(&str, &[&str])| SETTINGS.iter().any(|d| d.key == *key && values.iter().all(|v| d.choices.iter().any(|c| c.text == *v)));
        assert!(native::USUAL_LACKS.iter().all(there));
        for (key, text) in native::USUAL_DEFAULTS_HERE {
            let def = SETTINGS.iter().find(|d| d.key == *key).unwrap_or_else(|| panic!("{key} is an option"));
            assert_eq!(usual_text(def), *text, "{key}: one of its values");
            // (One that goes by more than that stands there for its Auto, whatever the usual engine has.)
            assert!(native::USUAL_BY_ITSELF.contains(key) || def.target.layer_default() != Some(*text), "{key}: another than the usual engine's");
        }
        let set = "upscaler = xess\nupscaler_mode = quality\ncolor_cine = 0.5\nneural_rendering = default\ntrainer = on\nresolution = 3840x1080\nultimate_edition = on\nmemory_warning = off\n";
        assert_eq!(lacking(set), ["memory_warning = off"]);
    }

    #[test]
    fn what_is_turned_off_is_so_in_the_file_that_has_it() {
        let at = crate::files::Folder::new("turned-off");
        let read = |name: &str| std::fs::read_to_string(at.0.join(name)).unwrap_or_default();
        std::fs::write(at.0.join("settings.ini"), "dlss_rr = on\nrt_local_shadows = high ; mine\n").unwrap();
        assert_eq!(["ray_reconstruction", "rt_local_shadows", "ray_tracing", "pace"].map(|key| turn_off(&at.0, key)), [Ok(true), Ok(true), Ok(true), Ok(false)]);
        assert_eq!((read("settings.ini").as_str(), read("menu_style.ini").as_str()), ("dlss_rr = off\nrt_local_shadows = default ; mine\n", "ray_tracing = 0\n"));
    }

    #[test]
    fn variables_are_set_only_where_something_is_chosen() {
        assert!(variables("").is_empty() && variables("ds_triggers = auto\nstream_budget = lots\n").is_empty());
        let set = variables("stream_budget = 3500\nds_triggers = 0\n");
        assert_eq!(set, [("LEONIDA_NATIVE_DS_TRIGGERS", "0".to_owned()), ("LEONIDA_NATIVE_STREAM_BUDGET_MB", "3500".to_owned())]);
        // (VSync in the menu is, in both engines, presents that do not tear.)
        assert_eq!(variables("vsync = 1\n"), [("LEONIDA_NATIVE_NO_TEARING", "1".to_owned())]);
        assert!(variables("vsync = 0\n").is_empty());
    }
}
