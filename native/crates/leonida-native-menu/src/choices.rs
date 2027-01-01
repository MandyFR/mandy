//! What a row can be set to, as the player reads it: the usual engine's rules (`crates/leonida-hle`, `settings/choices.rs`). Numbers go in order, levels from
//! the lowest up, and a value left at its default is shown as what it is where that is known, else as "Auto".
use leonida_core::i18n::{self, text as t};
use leonida_game::settings::{Color, Neural, SETTINGS, Setting, Target, for_macs, on_a_mac, size_of, suits_a_macs_own_screen};
use leonida_menu::settings::Control;

use crate::usual::{self, FINEST_FIRST, Free, STARTS, display_choice, names_things, size_name};

/// A value offered: as its row's own setter counts it (an option: 0 its default, then its values), and its name.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choice {
    pub(crate) raw: usize,
    pub(crate) name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Choices {
    pub(crate) list: Vec<Choice>,
    /// The one it has, or the nearest to one of the player's own that is none of them (`own` says that one).
    pub(crate) at: usize,
    pub(crate) own: Option<String>,
    pub(crate) default: Option<usize>,
    pub(crate) control: Control,
}

impl Choices {
    pub(crate) fn shown(&self) -> &str {
        self.own.as_deref().unwrap_or_else(|| self.list.get(self.at).map_or("", |c| &c.name))
    }

    pub(crate) fn changed(&self) -> bool {
        self.default.is_some_and(|d| d != self.at || self.own.is_some())
    }

    /// Values in the order given, each counted by its place there.
    pub(crate) fn plain(names: impl IntoIterator<Item = String>, at: usize, default: Option<usize>, control: Control) -> Choices {
        let list = names.into_iter().enumerate().map(|(raw, name)| Choice { raw, name }).collect();
        Choices { list, at, own: None, default, control }
    }

    pub(crate) fn switch(on: bool, default: Option<bool>) -> Choices {
        let names = ["menu.choice.off", "menu.choice.on"].map(|key| t(key).to_owned());
        Choices::plain(names, usize::from(on), default.map(usize::from), Control::Switch)
    }

    /// Parts of a hundred on a slider.
    pub(crate) fn percents(values: &[u8], now: u8, default: u8) -> Choices {
        let place = |v: u8| values.iter().position(|&x| x == v);
        Choices::plain(values.iter().map(|&v| percent(f64::from(v) / 100.0)), place(now).unwrap_or(0), place(default), Control::Slider)
    }
}

fn percent(share: f64) -> String {
    let spaced = matches!(i18n::language(), "fr" | "de" | "es" | "ru");
    figure(format!("{}{}%", (share * 1000.0).round() / 10.0, if spaced { "\u{a0}" } else { "" }))
}

/// A value's name: a figure is written as the language writes it.
pub(crate) fn figure(name: String) -> String {
    if name.trim_start_matches(['+', '-']).starts_with(|c: char| c.is_ascii_digit()) { i18n::decimal(&name) } else { name }
}

fn in_percents(def: &Setting) -> bool {
    match def.target {
        Target::Sharpening | Target::NeuralStrength(Neural::Intensity | Neural::Tone | Neural::Structure | Neural::Skin) | Target::NeuralLocalTone => true,
        Target::Color(part) => !part.is_hue(),
        _ => def.key.starts_with("texture_distance_") || matches!(def.key, "motion_blur_scale" | "grass_lod" | "object_detail_distance"),
    }
}

fn number(text: &str) -> Option<f64> {
    if text == "off" { Some(0.0) } else { text.parse().ok() }
}

/// What DLSS is called: on a Mac it is Apple's MetalFX that answers for it (docs/macos.md).
pub fn dlss() -> &'static str {
    if i18n::is_for_a_mac() { "MetalFX" } else { "DLSS" }
}

/// The name of value `i` of an option.
pub(crate) fn name_of(def: &Setting, i: usize) -> String {
    let c = &def.choices[i];
    match def.target {
        Target::OutputSize { .. } => {
            let (width, height) = size_of(c.value);
            if for_macs(width, height) { format!("{} \u{b7} MacBook", c.text.replacen('x', " \u{d7} ", 1)) } else { size_name(c.text, c.value) }
        }
        Target::Color(Color::Warmth) if c.value > 0.0 => format!("+{}", percent(c.value)),
        Target::FirstPersonFov | Target::FrameWarpReach => figure(format!("{}\u{b0}", c.text)),
        _ if matches!(def.key, "hdr_peak_brightness" | "hdr_paper_white") => format!("{} nits", c.text),
        _ if in_percents(def) && c.text != "auto" => percent(c.value),
        _ if c.text == "dlss" => dlss().to_owned(),
        target => figure(display_choice(target, c.text)),
    }
}

/// A number no choice has, as it would be written.
fn plain_number(v: f64) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The most an option is let to have, as with the usual engine.
fn most(def: &Setting) -> Option<f64> {
    usual::held(def.key, None, Free::default()).map(|(most, ..)| most)
}

/// The screen of the Mac the game is on, where its size is known; none: it is on no Mac.
type Mac = Option<Option<(u32, u32)>>;

/// The values of an option which has `pick`, and `default` when nothing is chosen (none: not known). A size for MacBooks is offered on a Mac's own screen alone. What
/// fills that stands before the others, which leave black bars there, and what a Mac has not is left out; one that is chosen is shown everywhere.
pub(crate) fn of_option(def: &'static Setting, pick: Option<usize>, default: Option<f64>, mac: Mac) -> Choices {
    let offered = most(def).map_or(def.choices.len(), |most| def.choices.iter().take_while(|c| c.value <= most).count());
    let all = &def.choices[..offered];
    let default = default.map(|v| most(def).map_or(v, |most| v.min(most)));
    let same = default.and_then(|v| all.iter().position(|c| (c.value - v).abs() < 1e-4));
    let numbers = all.iter().all(|c| number(c.text).is_some());
    let mut list: Vec<(Choice, f64)> = Vec::with_capacity(offered + 1);
    if same.is_none() {
        let known = default.filter(|_| numbers);
        let name = match known {
            Some(v) if in_percents(def) => percent(v),
            Some(v) => figure(plain_number(v)),
            None => t("menu.choice.auto").to_owned(),
        };
        list.push((Choice { raw: 0, name }, known.unwrap_or(f64::NEG_INFINITY)));
    }
    let is_size = matches!(def.target, Target::OutputSize { .. });
    let fills = |i: usize| is_size && mac.flatten().is_some_and(|screen| suits_a_macs_own_screen(size_of(all[i].value), screen));
    let left_out = |i: usize| {
        let (width, height) = size_of(all[i].value);
        let of_another_mac = is_size && for_macs(width, height) && !fills(i);
        pick != Some(i) && (of_another_mac || mac.is_some() && !on_a_mac(def.key).has(all[i].text))
    };
    let mut kept: Vec<usize> = (0..offered).filter(|&i| !left_out(i)).collect();
    kept.sort_by_key(|&i| !fills(i));
    for (i, c) in kept.into_iter().map(|i| (i, &all[i])) {
        list.push((Choice { raw: if same == Some(i) { 0 } else { i + 1 }, name: name_of(def, i) }, c.value));
    }
    if numbers {
        list.sort_by(|a, b| a.1.total_cmp(&b.1));
    } else if FINEST_FIRST.contains(&def.key) {
        list.reverse();
    }
    let auto = usize::from(same.is_none() && !(numbers && default.is_some()));
    let list: Vec<Choice> = list.into_iter().map(|(c, _)| c).collect();
    let wanted = pick.filter(|i| same != Some(*i)).map_or(0, |i| i.min(offered.saturating_sub(1)) + 1);
    let texts: Vec<&str> = all.iter().map(|c| c.text).collect();
    let control = if texts == ["off", "on"] && same.is_some() {
        Control::Switch
    } else if numbers && list.len() >= 5 {
        Control::Slider
    } else if texts.first() == Some(&"low") || FINEST_FIRST.contains(&def.key) {
        Control::Level { from: auto }
    } else {
        Control::Choice
    };
    let place = |raw: usize| list.iter().position(|c| c.raw == raw);
    Choices { at: place(wanted).unwrap_or(0), default: place(0), own: None, control, list }
}

/// The name of a start option's value.
pub(crate) fn name_of_start(i: usize, value: usize) -> String {
    let text = STARTS[i].values[value].1;
    figure(i18n::lookup(text).unwrap_or(text).to_owned())
}

/// The values of a start option which has the one at `now`, and the one at `usual` when nothing is chosen; `own`: a value of the player's that is none of them.
pub(crate) fn of_start(i: usize, now: usize, own: Option<String>, usual: usize) -> Choices {
    let o = &STARTS[i];
    let mut list: Vec<Choice> = (0..o.values.len()).map(|raw| Choice { raw, name: name_of_start(i, raw) }).collect();
    let numbers = o.values.iter().all(|v| v.0.parse::<f64>().is_ok());
    let mut control = Control::Choice;
    if numbers {
        list.sort_by(|a, b| {
            let n = |c: &Choice| o.values[c.raw].0.parse::<f64>().unwrap_or(0.0);
            n(a).total_cmp(&n(b))
        });
        control = match list.len() {
            2 => Control::Switch,
            _ if names_things(o.key) => Control::Choice,
            _ => Control::Slider,
        };
    } else if o.key == "ds_trigger_strength" {
        list.reverse();
        control = Control::Level { from: 0 };
    }
    let place = |raw: usize| list.iter().position(|c| c.raw == raw);
    Choices { at: place(now).unwrap_or(0), default: place(usual), own: own.map(figure), control, list }
}

/// The value an option has at its default where the usual engine or the game says it.
pub(crate) fn default_of(o: usize, instead: Option<&str>, own: Option<f64>, dlss: bool) -> Option<f64> {
    let def = &SETTINGS[o];
    let named = |text: &str| def.choices.iter().find(|c| c.text == text).map(|c| c.value);
    if let Some(v) = instead.and_then(named) {
        return Some(v);
    }
    // (By itself it goes by DLSS' model: the row says Auto, and Full can be chosen with any model.)
    if leonida_native_game::settings::USUAL_BY_ITSELF.contains(&def.key) {
        return None;
    }
    match def.target {
        // (By itself this engine takes AMD's there, whose files the launcher fetches, and Mandy's own without them: `render/generate.rs`.)
        Target::FrameGenerator if i18n::is_for_a_mac() => named("fsr"),
        Target::Upscaler | Target::FrameGenerator => named(if dlss { "dlss" } else { "fsr" }),
        target if target.layer_default().is_some() => named(crate::does::usual_text(def)),
        _ => own,
    }
}
