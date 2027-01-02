//! The menu as it is to be painted: the usual engine's (`crates/leonida-hle`, `settings/look.rs` and `cards.rs`), with one thing more to say of a row: that
//! this engine has nothing for it yet. Such a row shows the value of the file and no control, in the quieter ink.
use leonida_core::i18n::{self, text as t};
use leonida_game::settings::{Page, SETTINGS, Setting as Def, size_of};
use leonida_menu::hud::Limit;
use leonida_menu::i18n::Lang;
use leonida_menu::settings::{ButtonKind, Control, Detail, Device, Entry, Live, MenuView, ResetKeys, Setting, Tone};

use crate::choices::{Choices, name_of};
use crate::does;
use crate::menu::{Menu, not_yet};
use crate::rows::{Item, Own, Section, Tab, kept_by};
use crate::usual::{CONTROLS, FOLDS, NEEDS, OF_DLSS, STARTS, WHY_LATER, function_place};

/// The row of a page an entry of the view is (its headings are entries too), and which.
pub(crate) fn row_at(tab: &Tab, entry: usize) -> Option<(usize, Item)> {
    let (mut at, mut row) = (0, 0);
    for section in &tab.sections {
        at += usize::from(!section.title.is_empty());
        for &item in &section.items {
            if at == entry {
                return Some((row, item));
            }
            (at, row) = (at + 1, row + 1);
        }
    }
    None
}

pub(crate) fn key_label(control: usize) -> String {
    let key = CONTROLS[control].key;
    i18n::lookup(&format!("look.key.{key}")).unwrap_or(key).to_owned()
}

/// Where a text names the keys of the trainer (`{0}`) and of this menu (`{1}`).
fn naming(menu: &Menu, text: &str) -> String {
    let keys = menu.functions();
    let name = |vk: u8| leonida_menu::input::function_name(vk);
    text.replace("{0}", &name(keys.trainer).unwrap_or_else(|| "LB + RB + Menu".to_owned())).replace("{1}", &name(keys.menu).unwrap_or_default())
}

/// The name of the pad's button a start option gives another press.
fn button_name(i: usize) -> Option<&'static str> {
    let text = STARTS[i].values[0].1;
    STARTS[i].key.starts_with("pad_").then(|| i18n::lookup(text).unwrap_or(text))
}

pub(crate) fn label(menu: &Menu, item: Item) -> String {
    match item {
        Item::Opt(o) => {
            let def = &SETTINGS[o];
            naming(menu, i18n::lookup(&format!("setting.{}.label", def.key)).unwrap_or(def.label))
        }
        Item::Start(i) => button_name(i).map_or_else(|| t(&format!("look.start.{}.label", STARTS[i].key)).to_owned(), str::to_owned),
        Item::Bind(control) => key_label(control),
        Item::Fold(fold) => t(FOLDS[fold].0).to_owned(),
        Item::Own(own) => t(own.texts().0).to_owned(),
    }
}

/// What a row does, in a plain sentence or two.
fn about(menu: &Menu, item: Item) -> String {
    match item {
        Item::Opt(o) => {
            let def = &SETTINGS[o];
            if let Some(key) = leonida_menu::input::function_name(menu.functions().first_person).filter(|_| def.key == "first_person") {
                return i18n::format("setting.first_person.about_key", &[&key]);
            }
            naming(menu, i18n::lookup(&format!("setting.{}.about", def.key)).unwrap_or(def.about))
        }
        Item::Start(i) if button_name(i).is_some() => t("look.start.pad_button.about").to_owned(),
        Item::Start(i) => t(&format!("look.start.{}.about", STARTS[i].key)).to_owned(),
        Item::Bind(control) if CONTROLS[control].key == "menu_key" => t("look.key.menu_key_about").to_owned(),
        Item::Bind(control) if function_place(CONTROLS[control].key).is_some() => t("look.key.function_about").to_owned(),
        Item::Bind(_) => i18n::format("look.key.about", &[&menu.confirm_key()]),
        Item::Fold(fold) => t(FOLDS[fold].1).to_owned(),
        Item::Own(Own::Console) => t(["look.console.about_s", "look.console.about_x", "look.console.about_pro"][menu.console()]).to_owned(),
        Item::Own(Own::MenuSize) => naming(menu, t("look.menu_size.about")),
        // (The names of the files they are about.)
        Item::Own(own @ (Own::Export | Own::OtherKeys)) => t(own.texts().1).replace("{0}", if own == Own::Export { crate::share::FILE_NAME } else { "bindings.ini" }),
        Item::Own(own) => t(own.texts().1).to_owned(),
    }
}

/// What the button of a row says, or the key bound.
fn action(menu: &Menu, item: Item) -> String {
    let key = match item {
        Item::Own(Own::Compare) if menu.place.before => "look.compare.now",
        Item::Own(Own::Compare) => return i18n::format("look.compare.value", &[&if menu.place.pad { "LT" } else { "C" }]),
        Item::Bind(control) if menu.place.rebind == Some(control) => "look.key.waiting",
        Item::Bind(control) => return menu.key_text(control),
        Item::Own(Own::KeyReset | Own::LookReset) => "look.key_reset.value",
        Item::Own(Own::Recommend) => "recommend.row.value",
        Item::Own(Own::Restart) => "look.restart.value",
        Item::Own(Own::Export) => "look.share.export.value",
        Item::Own(Own::Import) => "look.share.import.value",
        _ => return String::new(),
    };
    t(key).to_owned()
}

/// Whether a row is off; false where what it has is not known.
fn is_off(menu: &Menu, item: Item) -> bool {
    match item {
        Item::Opt(o) => menu.value(SETTINGS[o].key) == Some(0.0),
        Item::Start(i) => STARTS[i].values[menu.start_value(i).0].0 == "0",
        Item::Own(Own::KeyboardDriving) => !menu.controls.keyboard_driving(),
        _ => false,
    }
}

/// Whether the option does nothing for the upscaler there is, or is not.
fn unused(menu: &Menu, def: &Def) -> bool {
    let on = menu.value("upscaler") != Some(0.0);
    match def.key {
        "scaling_mode" => on,
        "upscaler_mode" | "upscaler_sharpening" => !on,
        _ => false,
    }
}

/// Why a row does nothing as the others stand, for one that can be set ahead all the same.
fn idle(menu: &Menu, item: Item) -> Option<String> {
    let key = match item {
        Item::Opt(o) if unused(menu, &SETTINGS[o]) => {
            return Some(t(if SETTINGS[o].key == "scaling_mode" { "look.res.unused_upscaler" } else { "look.res.needs_upscaler" }).to_owned());
        }
        Item::Opt(o) => SETTINGS[o].key.to_owned(),
        Item::Start(i) => format!("+{}", STARTS[i].key),
        _ => return None,
    };
    let needs = |name: &str| Some(i18n::format("look.idle.needs", &[&name]));
    if OF_DLSS.contains(&key.as_str()) {
        return if menu.value("upscaler") == Some(1.0) { None } else { needs(crate::choices::dlss()) };
    }
    // (AMD's own cards of one generation: on another nothing the player sets makes it run.)
    if key == "fsr_rr" {
        let rx_9000 = menu.engine.is_rx_9000();
        return if !rx_9000 { needs("AMD Radeon RX 9000") } else if menu.value("upscaler") == Some(2.0) { None } else { needs("FSR") };
    }
    // (It has nothing of its own against the grain.)
    if key == "+path_tracing" {
        let rr = Item::of("dlss_rr")?;
        return if menu.value("upscaler") != Some(1.0) { needs("DLSS") } else if is_off(menu, rr) { needs(&label(menu, rr)) } else { None };
    }
    let other = NEEDS.iter().find(|(row, _)| *row == key).and_then(|(_, other)| Item::of(other))?;
    if is_off(menu, other) { needs(&label(menu, other)) } else { None }
}

/// The name of the value an option does not go above on this card, if there is one; and whether more is chosen.
fn held(menu: &Menu, item: Item) -> Option<(String, bool)> {
    let Item::Opt(o) = item else { return None };
    let most = does::most_where_the_sun_stays_low(SETTINGS[o].key).filter(|_| menu.engine.keeps_the_sun_low())?;
    let at = SETTINGS[o].choices.iter().position(|c| c.value == most)?;
    Some((name_of(&SETTINGS[o], at), menu.value(SETTINGS[o].key).is_some_and(|v| v > most)))
}

/// The key of when a change of a row applies; none for one without a value or that takes none.
fn applies(menu: &Menu, item: Item) -> Option<&'static str> {
    let later = menu.waits_for_start(item).filter(|_| item.is_there() && menu.fixed(item).is_none() && menu.not_here(item).is_none())?;
    Some(if later { "look.fact.next_start" } else { "look.fact.now" })
}

/// The same where that is one answer for all rows of the section that have one, two of them at least.
fn same_for_all(menu: &Menu, section: &Section) -> Option<&'static str> {
    let mut each = section.items.iter().filter_map(|&item| applies(menu, item));
    let (first, second) = (each.next()?, each.next()?);
    (first == second && each.all(|a| a == first)).then_some(first)
}

/// What stands under a row's name.
fn under(menu: &Menu, item: Item, said: Option<&'static str>) -> Option<(String, Tone)> {
    if !item.is_there() {
        return Some((not_yet(), Tone::Info));
    }
    if let Some(was) = menu.waiting(item) {
        return Some((i18n::format("look.under.waits", &[&was]), Tone::Warn));
    }
    if let Some((most, true)) = held(menu, item) {
        return Some((i18n::format("look.under.stays", &[&most]), Tone::Warn));
    }
    if let Some(why) = idle(menu, item) {
        return Some((why, Tone::Info));
    }
    let when = applies(menu, item).filter(|when| said != Some(*when))?;
    Some((t(when).to_owned(), Tone::Info))
}

/// The values of a row this engine does not have, by their place in the list; empty: it has all of them.
fn dimmed(menu: &Menu, item: Item, c: &Choices) -> Vec<bool> {
    let out: Vec<bool> = c.list.iter().map(|x| !menu.has(item, x.raw)).collect();
    if out.contains(&true) { out } else { Vec::new() }
}

fn setting(menu: &Menu, item: Item, choosing: Option<usize>, said: Option<&'static str>) -> Setting {
    let (label, under) = (label(menu, item), under(menu, item, said));
    let c = menu.choices(item);
    if !item.is_there() && !matches!(item, Item::Fold(_)) {
        let shown = c.map_or_else(|| if matches!(item, Item::Bind(_)) { action(menu, item) } else { String::new() }, |c| c.shown().to_owned());
        return Setting { label, shown, under, idle: true, ..Default::default() };
    }
    let Some(c) = c else {
        let control = match item {
            Item::Bind(_) => Control::Key,
            Item::Fold(fold) => Control::Fold { open: menu.place.open.contains(&fold) },
            _ => Control::Button,
        };
        // (The dot of a value changed under a row that is shut.)
        let changed = |fold| kept_by(fold).into_iter().filter(|k| k.is_there()).any(|k| menu.choices(k).is_some_and(|c| c.changed()));
        let changed = matches!(item, Item::Fold(fold) if !menu.place.open.contains(&fold) && changed(fold));
        let shown = action(menu, item);
        return Setting { label, values: vec![shown.clone()], shown, control, under, changed, idle: !item.is_there(), ..Default::default() };
    };
    if let Some(why) = menu.not_here(item) {
        return Setting { label, shown: c.shown().to_owned(), under: Some((why, Tone::Info)), idle: true, ..Default::default() };
    }
    if let Some((shown, _)) = menu.fixed(item) {
        return Setting { label, shown, ..Default::default() };
    }
    Setting {
        label,
        shown: choosing.and_then(|k| c.list.get(k)).map_or_else(|| c.shown().to_owned(), |on| on.name.clone()),
        chosen: choosing.or(Some(c.at).filter(|_| c.own.is_none() || c.control != Control::Choice)),
        control: c.control,
        changed: c.changed(),
        disabled: dimmed(menu, item, &c),
        under,
        idle: idle(menu, item).is_some(),
        values: c.list.into_iter().map(|x| x.name).collect(),
    }
}

/// The size the scene is drawn at with `value` of the upscaler's mode or of the game's own scale.
fn drawn(menu: &Menu, def: &Def, value: f64) -> Option<(u32, u32)> {
    let (w, h) = menu.value("resolution").map_or((3840, 2160), size_of);
    let side = |n: u32, part: f64| (f64::from(n) * part).round() as u32;
    match def.key {
        "upscaler_mode" => Some((side(w, value), side(h, value))),
        "scaling_mode" => {
            let (a, b) = def.choices.iter().find(|c| (c.value - value).abs() < 1e-4)?.text.split_once('/')?;
            let part = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
            Some((side(w, part), side(h, part)))
        }
        _ => None,
    }
}

/// The card on the right: what the row picked is.
fn detail(menu: &Menu, item: Item) -> Detail {
    let c = menu.choices(item);
    let mut facts = Vec::new();
    let mut fact = |key: &str, value: String| facts.push((t(key).to_owned(), value));
    if let Item::Opt(o) = item
        && let Some((w, h)) = menu.value(SETTINGS[o].key).filter(|_| !unused(menu, &SETTINGS[o])).and_then(|v| drawn(menu, &SETTINGS[o], v))
    {
        fact("look.fact.size", format!("{w} \u{d7} {h}"));
    }
    if let Some(when) = applies(menu, item) {
        fact("look.fact.applies", t(when).to_owned());
    }
    if let Some(name) = c.as_ref().and_then(|c| c.list.get(c.default?)) {
        fact("look.fact.default", name.name.clone());
    }
    let mut status = Vec::new();
    if !item.is_there() {
        status.push((not_yet(), Tone::Warn));
    } else if let Some(why) = menu.not_here(item) {
        status.push((why, Tone::Warn));
    } else {
        if menu.waiting(item).is_some() {
            status.push((t("look.status.waits").to_owned(), Tone::Warn));
        }
        status.extend(held(menu, item).map(|(most, _)| (i18n::format("look.status.sun_low", &[&most]), Tone::Warn)));
        status.extend(idle(menu, item).map(|why| (why, Tone::Warn)));
        if let Some((said, variable)) = menu.fixed(item) {
            status.push((i18n::format("look.status.fixed", &[&format!("{variable}={said}")]), Tone::Warn));
        }
        let key = match item {
            Item::Opt(o) => SETTINGS[o].key,
            Item::Start(i) => STARTS[i].key,
            _ => "",
        };
        if matches!(item, Item::Opt(_)) || key == "path_tracing" {
            status.extend(menu.engine.runs(key).filter(|says| !says.is_empty()).map(|says| (says, Tone::Info)));
        }
        if item == Item::Own(Own::Look) {
            status.extend(menu.about_look().map(|about| (about.to_owned(), Tone::Info)));
        }
        if applies(menu, item) == Some("look.fact.next_start") {
            let why = if item == Item::Own(Own::Console) { Some("look.why.console") } else { WHY_LATER.iter().find(|(keys, _)| keys.contains(&key)).map(|(_, why)| *why) };
            status.extend(why.map(|why| (t(why).to_owned(), Tone::Info)));
        }
        if matches!(item, Item::Opt(o) if SETTINGS[o].page == Page::Untested) {
            status.push((t("menu.page_about.untested").to_owned(), Tone::Info));
        }
    }
    let choosing = menu.place.choosing.filter(|_| c.is_some());
    let named = |raw: usize, name: &str| match item {
        Item::Opt(o) => {
            let value = raw.checked_sub(1).map(|i| SETTINGS[o].choices[i].value).or_else(|| menu.default_of(o));
            value.and_then(|v| drawn(menu, &SETTINGS[o], v)).map_or_else(|| name.to_owned(), |(w, h)| format!("{name} \u{b7} {w} \u{d7} {h}"))
        }
        _ => name.to_owned(),
    };
    Detail {
        title: label(menu, item),
        text: about(menu, item),
        facts,
        status,
        choices: c.as_ref().filter(|_| choosing.is_some()).map_or_else(Vec::new, |c| c.list.iter().map(|x| named(x.raw, &x.name)).collect()),
        chosen: choosing,
        disabled: c.as_ref().map_or_else(Vec::new, |c| dimmed(menu, item, c)),
        reset: item.is_there() && menu.fixed(item).is_none() && menu.not_here(item).is_none() && c.as_ref().is_some_and(Choices::changed),
    }
}

/// The line over the page: what holds the frame rate, with what helps.
fn heading(menu: &Menu, limit: Limit) -> (String, String) {
    let generating = menu.value("frame_generation").is_some_and(|v| v != 0.0);
    let (title, advice) = match (limit, generating) {
        (Limit::Card, false) => ("look.limit.card", "look.limit.card.advice"),
        (Limit::Card, true) => ("look.limit.card", "look.limit.card.advice_fg"),
        (Limit::Processor, false) => ("look.limit.processor", "look.limit.processor.advice"),
        (Limit::Processor, true) => ("look.limit.processor", "look.limit.processor.advice_fg"),
        (Limit::Cap, _) => ("look.limit.cap", "look.limit.cap.advice"),
        (Limit::NotMeasured, _) => ("look.limit.not_measured", "look.limit.not_measured.advice"),
    };
    (t(title).to_owned(), t(advice).to_owned())
}

impl Menu {
    /// The menu to be painted, with what the game runs at now and what holds its frame rate.
    pub fn view(&self, live: Live, limit: Option<Limit>) -> MenuView {
        if let Some(view) = self.review_view() {
            return view;
        }
        let tabs = self.tabs();
        let tab = self.place.tab.min(tabs.len() - 1);
        let picked = self.picked();
        let mut entries = Vec::new();
        let mut selected = None;
        for section in &tabs[tab].sections {
            let said = same_for_all(self, section).filter(|_| !section.title.is_empty());
            if !section.title.is_empty() {
                entries.push(Entry::Group(t(section.title).to_owned(), said.map_or_else(String::new, |key| t(key).to_owned())));
            }
            for &item in &section.items {
                let on = picked == Some(item);
                if on {
                    selected = Some(entries.len());
                }
                entries.push(Entry::Setting(setting(self, item, self.place.choosing.filter(|_| on), said)));
            }
        }
        let note = self.place.note.clone().or_else(|| match self.all_waiting() {
            0 => None,
            1 => Some(t("look.waiting.one").to_owned()),
            n => Some(i18n::format("look.waiting.many", &[&n])),
        });
        let pad = self.place.pad;
        let mut view = MenuView {
            pages: tabs.iter().map(|tab| t(tab.name).to_owned()).collect(),
            page: tab,
            heading: limit.map(|limit| heading(self, limit)),
            note: note.map(|note| (note, false)),
            entries,
            selected,
            device: if pad { Device::Pad } else { Device::Keyboard },
            // (The menu's own words come from the catalogue.)
            lang: Lang::En,
            detail: picked.map(|item| detail(self, item)),
            hover: self.place.hover,
            first: Some(self.place.from).filter(|_| self.place.held),
            from: self.place.from,
            live: Some(live),
            opacity: Some(self.opacity()),
            reset_keys: Some(ResetKeys { default: if pad { "X".to_owned() } else { t("look.key.space").to_owned() }, page: if pad { "Y" } else { "F" }.to_owned() }),
            ..Default::default()
        };
        if self.place.ask_reset {
            view.heading = Some((t("look.reset.title").to_owned(), t("look.reset.text").to_owned()));
            (view.note, view.selected, view.detail) = (None, None, None);
            view.buttons = vec![(t("look.reset.yes").to_owned(), ButtonKind::Warn), (t("look.reset.no").to_owned(), ButtonKind::Ghost)];
            view.button = Some(0);
        }
        view
    }
}
