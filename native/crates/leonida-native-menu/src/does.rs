//! What this engine does with each row of the menu: which of its own settings a value of the usual engine's is, or that it has nothing for it yet. The one
//! place where the two are brought together, for a change in the menu ([`crate::menu`]) as for a start ([`given`]).
//!
//! The defaults differ (the usual engine draws with DLSS at Performance and its model K, this one by itself at Quality with M), so an option left at its
//! default is said here too: the same `settings.ini` gives the same picture with both.
use leonida_game::settings::{self as usual_settings, PS5_PRO, SETTINGS, Setting, Target};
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
    ("color_warmth", one(&[("color_temperature", As::Same)])),
    // (The corners of the picture, its edges, and what comes while aiming.)
    ("no_vignette", one(&[("vignette", As::Not), ("dark_edges", As::Not), ("aim_vignette", As::Not)])),
    ("no_letterbox", one(&[("cutscene_bars", As::Not)])),
    ("texture_sharpness", one(&[("mip_bias", As::Words(&[("off", "off"), ("soft", "auto-soft"), ("full", "auto")]))])),
    // (There is no "while the card has room" here.)
    ("sharp_at_speed", one(&[("sharper_textures", As::Words(&[("off", "off"), ("always", "on")]))])),
    ("upscaler", one(&[("upscaler", As::Words(&[("", ""), ("off", "off"), ("dlss", "dlss"), ("fsr", "fsr")]))])),
    ("frame_generator", one(&[("frame_generator", As::Words(&[("", ""), ("dlss", "dlss"), ("fsr", "fsr")]))])),
    ("language", Does::Kept),
    ("trainer", Does::Kept),
    (IN_CONSOLE_ROW, Does::Kept),
];

/// The options this engine has nothing for, and what is missing. (That none is forgotten is a test's.)
pub(crate) const NOTHING: &[(&str, &str)] = &[
    ("color_cine", "filters of the finished picture"),
    ("color_saturation", "filters of the finished picture"),
    ("color_contrast", "filters of the finished picture"),
    ("color_tint", "filters of the finished picture"),
    ("color_tint_strength", "filters of the finished picture"),
    ("color_two_strip", "filters of the finished picture"),
    ("color_shadow_tint", "filters of the finished picture"),
    ("color_light_tint", "filters of the finished picture"),
    ("color_split", "filters of the finished picture"),
    ("color_neutral_greys", "filters of the finished picture"),
    ("color_clarity", "filters of the finished picture"),
    ("color_sharpness", "filters of the finished picture"),
    ("color_grain", "filters of the finished picture"),
    ("color_vignette", "filters of the finished picture"),
    ("neural_rendering", "its setting is there, and nothing hears of it"),
    ("neural_intensity", "neural rendering"),
    ("neural_level", "neural rendering"),
    ("neural_scale", "neural rendering"),
    ("neural_style", "neural rendering"),
    ("neural_tone", "neural rendering"),
    ("neural_local_tone", "neural rendering"),
    ("neural_structure", "neural rendering"),
    ("neural_skin", "neural rendering"),
    ("neural_auto_mask", "neural rendering"),
    ("hdr_brightness", "the game's three fields for HDR are not in its table"),
    ("hdr_peak_brightness", "the game's three fields for HDR are not in its table"),
    ("hdr_black_level", "the game's three fields for HDR are not in its table"),
    ("hdr_paper_white", "the interface's white is a fixed one"),
    ("frame_pacer", "its own pacing is by the screen's refreshes, which is another thing"),
    ("effect_vignettes", "the vignettes of the game's effects are not told apart"),
    ("full_reflections", "the change of the game's code for it"),
    ("reflection_sparkles", "the pass that bounds them"),
    ("anisotropic_16", "samplers are made as the game asks"),
    ("perf_alerts", "the advisor"),
    ("ultimate_edition", "the game is always told that there is no add-on"),
];

/// Words for the light of a pad.
const LIGHT: As = As::Words(&[("", "same"), ("1", "blue"), ("2", "red"), ("3", "amber"), ("4", "magenta"), ("5", "green"), ("6", "purple"), ("7", "white")]);
const ON: As = As::Words(&[("0", "off"), ("1", "on")]);

/// The start options, by their keys, and how their words are said.
const OF_STARTS: &[(&str, Does, As)] = &[
    ("dlss_preset", one(&[("dlss_preset", As::Words(&[("K", "k"), ("J", "j"), ("L", "l"), ("M", "m"), ("auto", "")]))]), As::Same),
    ("rr_preset", one(&[("rr_preset", As::Words(&[("E", "e"), ("D", "d")]))]), As::Same),
    ("display_mode", one(&[("display_mode", As::Same)]), As::Same),
    ("stretch", one(&[("stretch", ON)]), As::Same),
    ("skip_intro", one(&[("skip_intro", ON)]), As::Same),
    ("ray_tracing", one(&[("ray_tracing", As::Words(&[("1", "hardware"), ("0", "off")]))]), As::Same),
    ("card_budget", Does::Row("card_budget"), As::Same),
    ("stream_budget", Does::Variable("LEONIDA_NATIVE_STREAM_BUDGET_MB", As::Same), As::Same),
    ("ds_triggers", Does::Variable("LEONIDA_NATIVE_DS_TRIGGERS", As::Words(&[("auto", ""), ("1", "1"), ("0", "0")])), As::Same),
    ("sensitivity", Does::Keys, As::Same),
    ("invert_y", Does::Keys, As::Same),
    ("wheel_invert", Does::Keys, As::Same),
    ("vehicle_auto_center", Does::Keys, As::Same),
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
    // (An Edge's back buttons are its upper pair here, and its Fn buttons the lower one.)
    ("ds_edge_left_paddle", Does::Pad(Pad::Extra("paddle_l1")), As::Same),
    ("ds_edge_right_paddle", Does::Pad(Pad::Extra("paddle_r1")), As::Same),
    ("ds_edge_left_fn", Does::Pad(Pad::Extra("paddle_l2")), As::Same),
    ("ds_edge_right_fn", Does::Pad(Pad::Extra("paddle_r2")), As::Same),
];

/// The start options this engine has nothing for.
#[cfg(test)]
pub(crate) const NOTHING_AT_THE_START: &[&str] = &["controls", "gas_rise_ms", "steadier_sound", "fg_backend", "mfg_unlocker", "advisor", "graphics_preset"];

/// The controls whose keys nothing here listens to: an online session's.
pub(crate) const NO_KEYS: &[&str] = &["online_chat", "online_accept"];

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
    if CONTROLS.iter().any(|m| m.key == key) && !NO_KEYS.contains(&key) { Does::Keys } else { Does::Nothing }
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
    let text = def.target.layer_default().map_or("", |text| text.trim_end_matches(" EV"));
    def.choices.iter().find(|c| c.text == text).map_or("", |c| c.text)
}

/// What this engine is told for `pick` of an option (none: its default); none: it cannot have it. `instead`: what the console's row or the screen puts in
/// the place of the default.
pub(crate) fn told(def: &Setting, r#as: As, key: &str, pick: Option<usize>, instead: Option<&'static str>) -> Option<&'static str> {
    let chosen = pick.map(|i| def.choices[i].text);
    let word = chosen.or(instead).unwrap_or_else(|| usual_text(def));
    let number = def.choices.iter().find(|c| c.text == word).map(|c| c.value);
    let told = said(key, r#as, word, number);
    // (A default this engine cannot have is its own.)
    if pick.is_none() { told.or(Some("default")) } else { told }
}

/// The picture of the PS5 Pro's row for an option left at its default.
pub(crate) fn of_the_pro(key: &str) -> Option<&'static str> {
    PS5_PRO.iter().find(|(of, _)| *of == key).map(|(_, text)| *text)
}

/// The size of the picture on a screen so large, where none is chosen: the usual engine's.
pub(crate) fn for_screen(def: &Setting, screen: Option<(u32, u32)>) -> Option<&'static str> {
    if !matches!(def.target, Target::OutputSize { .. }) {
        return None;
    }
    let (w, h) = usual_settings::auto_output_size(screen?, None)?;
    def.choices.iter().find(|c| c.value == usual_settings::size(w, h)).map(|c| c.text)
}

/// Everything this engine is to be told at a start, by its own keys and words: what stands in the usual engine's `settings.ini` and in the file of the menu
/// beside it (`menu_style.ini`), and that engine's defaults for the rest. `screen`: how many pixels the screen has that the game is on.
pub fn given(settings_ini: &str, menu_style_ini: &str, screen: Option<(u32, u32)>) -> Vec<(&'static str, &'static str)> {
    let file = crate::file::File::parse(settings_ini);
    let menu = crate::files::pairs(menu_style_ini);
    // (Of a key that stands there twice the last value counts.)
    let pick = |def: &Setting| file.entries().filter(|e| e.key == def.key).filter_map(|e| crate::files::choice(def, e.value)).last().flatten();
    let pro = SETTINGS.iter().any(|def| def.key == IN_CONSOLE_ROW && pick(def).is_some_and(|i| def.choices[i].value != 0.0));
    let small = menu.get("console").is_some_and(|console| console == "series-s");
    let mut all = Vec::new();
    for def in SETTINGS {
        let instead = for_screen(def, screen).or_else(|| of_the_pro(def.key).filter(|_| pro && !small));
        for (key, r#as) in settings_of(of_option(def.key), def.key) {
            all.push((key, told(def, r#as, key, pick(def), instead).unwrap_or("default")));
        }
    }
    for start in STARTS.iter().filter(|s| s.store == Store::Menu) {
        let kept = menu.get(start.key).and_then(|kept| start.values.iter().find(|(v, _)| v == kept)).unwrap_or(&start.values[0]).0;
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
            let nothing = NOTHING_AT_THE_START.contains(&start.key);
            assert_eq!(nothing, matches!(of_start(start.key).0, Does::Nothing), "{}", start.key);
        }
        assert!(NOTHING.iter().all(|(key, why)| SETTINGS.iter().any(|d| d.key == *key) && !why.is_empty()));
        assert!(OPTIONS.iter().all(|(key, _)| SETTINGS.iter().any(|d| d.key == *key)));
        assert!(OF_STARTS.iter().all(|(key, ..)| STARTS.iter().any(|s| s.key == *key)));
        assert!(NOTHING_AT_THE_START.iter().all(|key| STARTS.iter().any(|s| s.key == *key)));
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
        let known = [
            "+rr_preset=F", "frame_generator=ditto", "frame_generator=mvfg", "frame_generator=xefg", "resolution=3840x1080", "resolution=5120x2160", "sharp_at_speed=auto",
            "upscaler=dittosr", "upscaler=xess", "upscaler_sharpening=0.05",
        ];
        assert_eq!(lacking, known);
    }

    #[test]
    fn a_start_has_the_usual_engines_defaults() {
        let of = |ini: &str, menu: &str| {
            let all = given(ini, menu, Some((2560, 1440)));
            move |key: &str| all.iter().rev().find(|(k, _)| *k == key).unwrap_or_else(|| panic!("{key} is not said")).1
        };
        let by_itself = of("", "");
        let want = [
            ("upscaler", "default"), ("upscaler_mode", "performance"), ("dlss_preset", "k"), ("rr_preset", "e"), ("upscaler_sharpening", "off"), ("hud_placement", "screen edges"),
            ("ray_tracing", "hardware"), ("mip_bias", "auto-soft"), ("vignette", "on"), ("cutscene_bars", "on"), ("resolution", "2560x1440"), ("water_quality", "default"),
            ("frame_generation", "off"), ("color_temperature", "0%"), ("display_mode", "borderless"),
        ];
        for (key, value) in want {
            assert_eq!(by_itself(key), value, "{key}");
        }
        let mine = of(
            "\u{FEFF}[picture]\r\nupscaler_mode = quality ; mine\r\nno_vignette = on\r\nno_letterbox=on\r\ncolor_warmth = +0.4\r\nresolution = 1920x1080\r\nlod_scale = 1.5\r\nupscaler_mode = nonsense\r\n",
            "dlss_preset = M\nray_tracing = 0\n",
        );
        let want = [
            ("upscaler_mode", "quality"), ("vignette", "off"), ("dark_edges", "off"), ("aim_vignette", "off"), ("cutscene_bars", "off"), ("color_temperature", "+40%"), ("resolution", "1920x1080"),
            ("object_detail_distance", "1.5"), ("dlss_preset", "m"), ("ray_tracing", "off"),
        ];
        for (key, value) in want {
            assert_eq!(mine(key), value, "{key}");
        }
    }

    #[test]
    fn the_consoles_row_gives_the_pros_picture_to_what_is_left_at_its_default() {
        let ini = "picture_preset = ps5-pro\nwater_quality = low\n";
        let of = |menu: &str, key: &str| given(ini, menu, None).into_iter().find(|(k, _)| *k == key).unwrap().1;
        assert_eq!((of("", "mirror_quality"), of("", "water_quality")), ("high", "low"));
        assert_eq!(of("console = series-s\n", "mirror_quality"), "default", "the smaller console has none of it");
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
        let set = "upscaler = xess\nupscaler_mode = quality\ncolor_cine = 0.5\nneural_rendering = default\ntrainer = on\n";
        let mut said = lacking(set);
        said.sort();
        assert_eq!(said, ["color_cine = 0.5", "upscaler = xess"]);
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
    }
}
