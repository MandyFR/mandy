//! What a row of the settings menu can be set to, as the player reads it: the names of its values in the order they are
//! shown (levels from the lowest up, numbers in order), which one it has, which one is its default, and the control
//! that suits them. The value left at its default is shown as what it is ("DLSS", "Performance"), not as "default";
//! where it is not known, or is none of the values, "Auto" stands before them.

use leonida_game::settings::{Neural, Target};
use leonida_menu::settings::Control;

use crate::modules::gameinput::mouse;

use super::look::{self, Item};
use super::{Free, Opt, State, extra, looks, menu};

/// A value offered.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    /// The value as its row's own setter counts it (an option: 0 its default, then its values).
    pub(super) raw: usize,
    pub(super) name: String,
}

/// A row's values.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choices {
    pub(super) list: Vec<Choice>,
    /// The one it has, or the nearest to one set by hand that is none of them (`own` says that one).
    pub(super) at: usize,
    pub(super) own: Option<String>,
    /// Its default; none where it has none.
    pub(super) default: Option<usize>,
    pub(super) control: Control,
}

impl Choices {
    /// The value it has, as shown.
    pub(super) fn shown(&self) -> &str {
        self.own.as_deref().unwrap_or_else(|| self.list.get(self.at).map_or("", |c| &c.name))
    }

    /// Whether it is not at its default.
    pub(super) fn changed(&self) -> bool {
        self.default.is_some_and(|d| d != self.at || self.own.is_some())
    }

    fn place(list: &[Choice], raw: usize) -> Option<usize> {
        list.iter().position(|c| c.raw == raw)
    }

    /// Values in the order given, each counted by its place there.
    fn plain(names: impl IntoIterator<Item = String>, at: usize, default: Option<usize>, control: Control) -> Choices {
        let list = names.into_iter().enumerate().map(|(raw, name)| Choice { raw, name }).collect();
        Choices { list, at, own: None, default, control }
    }
}

fn t(key: &str) -> &str {
    leonida_core::i18n::text(key)
}

/// `share` as percents, as the language writes them.
pub(super) fn percent(share: f64) -> String {
    let n = (share * 1000.0).round() / 10.0;
    let spaced = matches!(leonida_core::i18n::language(), "fr" | "de" | "es" | "ru");
    figure(format!("{n}{}%", if spaced { "\u{a0}" } else { "" }))
}

/// A value's name: a figure is written as the language writes it. (Another name may have a point of its own.)
pub(super) fn figure(name: String) -> String {
    if name.trim_start_matches(['+', '-']).starts_with(|c: char| c.is_ascii_digit()) {
        leonida_core::i18n::decimal(&name)
    } else {
        name
    }
}

/// Whether the option's numbers are parts of a whole, shown as percents.
fn in_percents(opt: &Opt) -> bool {
    match opt.def.target {
        Target::Sharpening
        | Target::NeuralStrength(Neural::Intensity | Neural::Tone | Neural::Structure | Neural::Skin)
        | Target::NeuralLocalTone => true,
        Target::Color(part) => !part.is_hue(),
        _ => {
            let key = opt.def.key;
            key.starts_with("texture_distance_") || matches!(key, "motion_blur_scale" | "grass_lod" | "object_detail_distance")
        }
    }
}

/// The options whose values go from the finest to the coarsest: shown from the lowest level up, as every other scale.
const FINEST_FIRST: [&str; 2] = ["upscaler_mode", "texture_detail"];

/// The number a value's name is, `off` being none at all.
fn number(text: &str) -> Option<f64> {
    if text == "off" { Some(0.0) } else { text.parse().ok() }
}

/// A size of the picture, with the word a player looks for beside one that is not 16:9: there is no other sign of it in the menu.
pub(super) fn size_name(text: &str, value: f64) -> String {
    let (width, height) = leonida_game::settings::size_of(value);
    let size = text.replacen('x', " \u{d7} ", 1);
    if u64::from(width) * 10 == u64::from(height) * 16 { format!("{size} \u{b7} 16:10") } else if u64::from(width) * 9 > u64::from(height) * 16 { format!("{size} \u{b7} {}", leonida_core::i18n::text("menu.choice.ultrawide")) } else { size }
}

/// The name of value `i` of an option.
pub(super) fn name_of(opt: &Opt, i: usize) -> String {
    let c = &opt.def.choices[i];
    match opt.def.target {
        Target::OutputSize { .. } => size_name(c.text, c.value),
        Target::Color(leonida_game::settings::Color::Warmth) if c.value > 0.0 => format!("+{}", percent(c.value)),
        Target::FirstPersonFov | Target::FrameWarpReach => figure(format!("{}\u{b0}", c.text)),
        _ if matches!(opt.def.key, "hdr_peak_brightness" | "hdr_paper_white") => format!("{} nits", c.text),
        // (Following another one is no amount.)
        _ if in_percents(opt) && c.text != "auto" => percent(c.value),
        target => figure(super::display_choice(target, c.text)),
    }
}

/// The value an option takes when it is left at its default, where it is known: the preset's, the automatic one, the
/// layer's own, or what the title had.
pub(super) fn default_value(opt: &Opt) -> Option<f64> {
    if let Some(v) = opt.preset.or(opt.auto) {
        return Some(v);
    }
    match opt.def.target {
        // (No card is there in a test.)
        Target::Upscaler => Some(if cfg!(test) { 1.0 } else { f64::from(leonida_gpu::dlss::by_default()) }),
        Target::ReflectionSparkles => Some(f64::from(u8::from(!cfg!(test) && leonida_gpu::reflection_sparkles_by_default()))),
        Target::FrameGenerator => Some(if cfg!(test) { 1.0 } else { f64::from(leonida_gpu::dlssfg::by_default()) }),
        target => match target.layer_default() {
            Some(text) => {
                let text = text.trim_end_matches(" EV");
                opt.def.choices.iter().find(|c| c.text == text).map(|c| c.value)
            }
            None => {
                let most = opt.most(Free::now()).unwrap_or(f64::INFINITY);
                opt.title.map(|v| v.min(most))
            }
        },
    }
}

/// The name of `pick` among an option's values, as its row shows it.
pub(super) fn named(opt: &Opt, pick: super::Pick) -> String {
    of_pick(opt, pick).shown().to_owned()
}

/// An option's values. The one that is its default is taken by leaving the option at its default, so that the settings
/// file says nothing of it.
fn of_option(opt: &Opt) -> Choices {
    of_pick(opt, opt.wanted)
}

/// [`of_option`], as it is with the option at `pick`.
fn of_pick(opt: &Opt, pick: super::Pick) -> Choices {
    let offered = opt.shown();
    let all = &opt.def.choices[..offered];
    let default = default_value(opt);
    let same = default.and_then(|v| all.iter().position(|c| (c.value - v).abs() < 1e-4));
    let numbers = all.iter().all(|c| number(c.text).is_some());
    // (raw, name, where it goes among the numbers)
    let mut list: Vec<(Choice, f64)> = Vec::with_capacity(offered + 1);
    if same.is_none() {
        let known = default.filter(|_| numbers);
        let name = match known {
            Some(v) if in_percents(opt) => percent(v),
            Some(v) => figure(opt.number(v)),
            None if opt.def.target == Target::PicturePreset => t("menu.choice.off").to_owned(),
            None => t("menu.choice.auto").to_owned(),
        };
        list.push((Choice { raw: 0, name }, known.unwrap_or(f64::NEG_INFINITY)));
    }
    for (i, c) in all.iter().enumerate() {
        let raw = if same == Some(i) { 0 } else { menu::index(Some(i)) };
        list.push((Choice { raw, name: name_of(opt, i) }, c.value));
    }
    if numbers {
        list.sort_by(|a, b| a.1.total_cmp(&b.1));
    } else if FINEST_FIRST.contains(&opt.def.key) {
        list.reverse();
    }
    let auto = usize::from(same.is_none() && !(numbers && default.is_some()));
    let list: Vec<Choice> = list.into_iter().map(|(c, _)| c).collect();
    let wanted = match pick {
        Some(i) if same == Some(i) => 0,
        pick => menu::index(pick),
    };
    let texts: Vec<&str> = all.iter().map(|c| c.text).collect();
    let control = if texts == ["off", "on"] && same.is_some() || opt.def.target == Target::PicturePreset {
        Control::Switch
    } else if numbers && list.len() >= 5 {
        Control::Slider
    } else if texts.first() == Some(&"low") || FINEST_FIRST.contains(&opt.def.key) {
        Control::Level { from: auto }
    } else {
        Control::Choice
    };
    Choices {
        at: Choices::place(&list, wanted).unwrap_or(0),
        default: Choices::place(&list, 0),
        list,
        own: None,
        control,
    }
}

/// Whether a start option's values are things to pick from, of which none is more than another: a button of the pad, where
/// a sound comes out.
fn names_things(key: &str) -> bool {
    key == "ds_speaker" || ["pad_", "ds_swipe_", "ds_edge_"].iter().any(|start| key.starts_with(start))
}

/// A start option's values, its first one its default.
fn of_start(s: &State, i: usize) -> Choices {
    of_start_from(s, i, extra::least_mb(extra::STARTS[i].key))
}

/// [`of_start`], with no budget offered under `least` MB: one that is set all the same is shown as it is.
pub(super) fn of_start_from(s: &State, i: usize, least: u64) -> Choices {
    let o = &extra::STARTS[i];
    let offered = extra::offered(i, least);
    let by_hand = extra::by_hand(s, i);
    let mut now = by_hand.as_ref().map_or_else(|| extra::current(s, i), |own| own.0);
    let mut own = by_hand.map(|own| figure(own.1));
    if !offered.contains(&now) {
        own = own.or_else(|| Some(figure(extra::name(o.values[now].1).to_owned())));
        // (The lowest offered: the way on from it is up, or back to the default.)
        now = offered.iter().copied().find(|&raw| raw > now).unwrap_or(0);
    }
    let mut list: Vec<Choice> =
        offered.into_iter().map(|raw| Choice { raw, name: figure(extra::name(o.values[raw].1).to_owned()) }).collect();
    let value = |c: &Choice| o.values[c.raw].0;
    let numbers = o.values.iter().all(|v| v.0.parse::<f64>().is_ok());
    let mut control = Control::Choice;
    if o.key == "graphics_preset" {
        // Applied or not: a switch.
        list[0].name = t("menu.choice.off").to_owned();
        list[1].name = t("menu.choice.on").to_owned();
        control = Control::Switch;
    } else if numbers {
        list.sort_by(|a, b| {
            let n = |c: &Choice| value(c).parse::<f64>().unwrap_or(0.0);
            n(a).total_cmp(&n(b))
        });
        control = match list.len() {
            2 => Control::Switch,
            // (Kept as numbers, and no amounts.)
            _ if names_things(o.key) => Control::Choice,
            _ => Control::Slider,
        };
    } else if o.key == "ds_trigger_strength" {
        list.reverse();
        control = Control::Level { from: 0 };
    }
    Choices {
        at: Choices::place(&list, now).unwrap_or(0),
        default: Choices::place(&list, 0),
        list,
        own,
        control,
    }
}

/// The values of a row that has some.
pub(super) fn of(s: &State, item: Item) -> Option<Choices> {
    let off_on = || [t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()];
    let steps = |values: &[u8], now: u8, default: u8| {
        let place = |v: u8| values.iter().position(|&x| x == v);
        let names = values.iter().map(|&v| percent(f64::from(v) / 100.0));
        Choices::plain(names, place(now).unwrap_or(0), place(default), Control::Slider)
    };
    Some(match item {
        Item::Opt(o) => of_option(&s.opts[o]),
        Item::Start(i) => of_start(s, i),
        Item::Look => Choices::plain(looks::names(s), looks::place(s), Some(0), Control::Choice),
        Item::Console => {
            Choices::plain(["Series S", "Series X", "PS5 Pro"].map(str::to_owned), look::console_now(s), None, Control::Choice)
        }
        Item::See => steps(&menu::SEES, menu::see(s), menu::SEE_DEFAULT),
        Item::MenuSize => steps(&menu::SIZES, menu::menu_size(s), menu::SIZE_DEFAULT),
        Item::MenuOpacity => steps(&menu::OPACITIES, menu::menu_opacity(s), menu::OPACITY_DEFAULT),
        Item::Heap => {
            // The driver's own size first while it is what it has: it cannot be asked for here.
            let now = s.menu.heap.told().set.or(extra::heap().flatten());
            let mut list: Vec<Choice> = Vec::new();
            if now.is_none() {
                list.push(Choice { raw: extra::HEAPS.len(), name: t("menu.choice.auto").to_owned() });
            }
            list.extend(extra::HEAPS.iter().enumerate().map(|(raw, mb)| Choice { raw, name: format!("{mb} MB") }));
            let at = now.and_then(|mb| extra::HEAPS.iter().position(|&h| h == mb));
            // (A size set elsewhere, 4096 say, is shown as it is.)
            let own = now.filter(|_| at.is_none()).map(|mb| format!("{mb} MB"));
            Choices { list, at: at.unwrap_or(0), own, default: None, control: Control::Choice }
        }
        Item::KeyboardDriving => Choices::plain(
            off_on(),
            usize::from(mouse::keyboard_driving_wanted()),
            Some(look::keyboard_driving_default()),
            Control::Switch,
        ),
        Item::Layout => Choices::plain(
            look::LAYOUTS.iter().map(|l| t(l.1).to_owned()),
            look::layout_now(),
            Some(0),
            Control::Choice,
        ),
        Item::Online(row) if row.is_switch() => Choices::plain(
            off_on(),
            usize::from(super::online::switch(s, row)),
            row.default_on().map(usize::from),
            Control::Switch,
        ),
        Item::Online(row) if row.has_values() => {
            let (names, at, default) = super::online::values(s, row);
            Choices::plain(names, at, default, super::online::control(s, row))
        }
        Item::Export
        | Item::Import
        | Item::Recommend
        | Item::Restart
        | Item::KeyReset
        | Item::OtherKeys
        | Item::Compare
        | Item::LookReset
        | Item::Bind(_)
        | Item::Fold(_)
        | Item::Online(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use leonida_game::settings::SETTINGS;

    fn opt(key: &str) -> Opt {
        Opt {
            def: SETTINGS.iter().find(|d| d.key == key).expect("the option"),
            wanted: None,
            running: None,
            queued: None,
            title: None,
            env: None,
            auto: None,
            preset: None,
            own: None,
        }
    }

    fn names(c: &Choices) -> Vec<&str> {
        c.list.iter().map(|c| c.name.as_str()).collect()
    }

    /// A slider is for amounts: the names on it are numbers, or levels from one end to the other; a button of the pad is
    /// picked from a list.
    #[test]
    fn a_button_is_no_amount() {
        let s = super::super::cards::tests::state(None);
        let mut listed = 0;
        for (i, start) in extra::STARTS.iter().enumerate() {
            let c = of_start(&s, i);
            let button = start.values.iter().any(|v| v.1 == "look.pad.left" || v.1 == "look.speaker.pad");
            listed += usize::from(button);
            assert_eq!(names_things(start.key), button, "{}", start.key);
            assert!(!button || c.control == Control::Choice, "{}: {:?}", start.key, c.control);
        }
        assert!(listed > 64, "{listed}");
    }

    /// Every value of every option can be chosen, whatever its default is.
    #[test]
    fn no_value_of_an_option_is_lost() {
        for def in SETTINGS {
            for title in [None, Some(def.choices[0].value), Some(-77.5)] {
                let mut o = opt(def.key);
                o.title = title;
                let c = of_option(&o);
                let mut raw: Vec<usize> = c.list.iter().map(|c| c.raw).collect();
                raw.sort_unstable();
                raw.dedup();
                assert_eq!(raw.len(), c.list.len(), "{}: a value twice", def.key);
                assert!(raw.contains(&0), "{}: no way back to the default", def.key);
                assert!(c.list.len() >= o.shown(), "{}: a value is missing", def.key);
                assert_eq!(c.default, Some(c.at), "{}: left at its default", def.key);
                assert!(!c.changed());
            }
        }
    }

    #[test]
    fn a_default_is_shown_as_what_it_is() {
        let c = of_option(&opt("upscaler"));
        assert_eq!(c.shown(), "DLSS");
        let c = of_option(&opt("upscaler_mode"));
        assert_eq!(c.shown(), t("menu.choice.quality"));
        // Taking the default's own value leaves the option at its default.
        assert_eq!(c.list[c.at].raw, 0);
        // A title's value nobody read yet is not made up.
        assert_eq!(of_option(&opt("water_quality")).shown(), t("menu.choice.auto"));
    }

    #[test]
    fn a_size_wider_than_16_9_says_so() {
        let o = opt("resolution");
        for (i, c) in o.def.choices.iter().enumerate() {
            let wide = matches!(c.text, "5120x2160" | "5120x1440" | "3840x1600" | "3440x1440" | "3840x1080" | "2560x1080");
            assert_eq!(name_of(&o, i).ends_with(t("menu.choice.ultrawide")), wide, "{}", c.text);
            let tall = matches!(c.text, "3840x2400" | "2560x1600" | "1920x1200" | "1680x1050" | "1280x800");
            assert_eq!(name_of(&o, i).ends_with(" \u{b7} 16:10"), tall, "{}", c.text);
        }
    }

    #[test]
    fn levels_go_up_and_the_gauge_starts_after_auto() {
        let mut o = opt("water_quality");
        o.title = Some(1.0);
        let c = of_option(&o);
        let words = ["low", "medium", "high", "ultra"].map(|w| t(&format!("menu.choice.{w}")).to_owned());
        assert_eq!(names(&c), words);
        assert_eq!((c.at, c.control), (1, Control::Level { from: 0 }));
        // The console's own level is above the four: "Auto" stands before them.
        o.title = Some(4.0);
        let c = of_option(&o);
        assert_eq!((c.list.len(), c.at, c.control), (5, 0, Control::Level { from: 1 }));
        // From the fastest to the finest.
        let c = of_option(&opt("upscaler_mode"));
        assert_eq!(names(&c).first(), Some(&t("menu.choice.ultra_performance")));
        assert_eq!(names(&c).last(), Some(&t("menu.choice.native")));
        let c = of_option(&opt("texture_detail"));
        assert_eq!((c.at, names(&c)[2]), (2, t("menu.choice.full")));
    }

    #[test]
    fn numbers_are_sliders_in_order_and_switches_know_their_state() {
        let mut o = opt("grass_lod");
        // The title's own number is none of those offered: it takes its place among them.
        o.title = Some(1.2);
        let c = of_option(&o);
        assert_eq!((c.list.len(), c.at, c.control), (8, 4, Control::Slider));
        assert_eq!(c.shown(), percent(1.2));
        let mut o = opt("motion_blur");
        o.title = Some(1.0);
        let c = of_option(&o);
        assert_eq!((c.at, c.control), (1, Control::Switch));
        o.wanted = Some(0);
        let c = of_option(&o);
        assert!(c.at == 0 && c.changed());
        // Not read yet: neither on nor off is claimed.
        o.title = None;
        o.wanted = None;
        assert_eq!(of_option(&o).control, Control::Choice);
    }
}
