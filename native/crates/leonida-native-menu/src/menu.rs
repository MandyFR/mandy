//! The menu itself: where the cursor is, what a press or a click does, and where that goes: to this engine at once ([`Engine`]) and into the player's files.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use leonida_core::i18n::{self, text as t};
use leonida_game::settings::{SETTINGS, Target};
use leonida_menu::settings::{Control, Hit, Layout as Laid, Slide, Spot, hit, spot};
use leonida_native_game::settings::When;

use crate::choices::{self, Choices};
use crate::controls::{Controls, LAYOUTS};
use crate::does::{self, Does, Pad};
use crate::files::{Options, Style};
use crate::rows::{self, Item, Own, Tab};
use crate::usual::{CONTROLS, IN_CONSOLE_ROW, OPACITIES, OPACITY_DEFAULT, SEE_DEFAULT, SEES, SIZE_DEFAULT, SIZES, PERFORMANCE_BACKUP_MARKER, PERFORMANCE_SETTINGS, STARTS, Store, in_mb, parse_vk, performance_backup_key, vk_name};
use crate::{Engine, Functions};

/// What a key or a button asks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    PrevPage,
    NextPage,
    /// The row back to its default.
    Reset,
    /// All of the page, asked first.
    ResetPage,
}

/// What the mouse does over the picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouse {
    /// `true`: with its button down.
    Move(bool),
    Click,
    /// The wheel, up positive.
    Wheel(i32),
}

/// The place of the PS5 Pro in the console's row.
const PRO: usize = 2;
/// A second click this soon after one that opened a row is the second half of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(350);

/// Where the cursor is and what the player is about.
#[derive(Default)]
pub(crate) struct Place {
    pub(crate) tab: usize,
    /// The row picked on each page.
    pub(crate) row: Vec<usize>,
    /// The value the cursor is on while one is chosen from the row's list.
    pub(crate) choosing: Option<usize>,
    /// Asked whether to set the page back.
    pub(crate) ask_reset: bool,
    /// The last press came from a pad.
    pub(crate) pad: bool,
    pub(crate) hover: Option<Spot>,
    /// The rows that show those they keep.
    pub(crate) open: BTreeSet<usize>,
    /// The first entry in view as the list was last clicked, and whether it stays there.
    pub(crate) from: usize,
    pub(crate) held: bool,
    folded: Option<Instant>,
    drag: Option<(Item, Slide)>,
    /// The control a key is waited for.
    pub(crate) rebind: Option<usize>,
    pub(crate) note: Option<String>,
    /// What suits this PC is shown over the menu.
    pub(crate) review: Option<crate::recommend::Review>,
    /// The mouse holds the row for the picture without its look, and that picture is shown.
    pub(crate) comparing: bool,
    pub(crate) before: bool,
    /// All keys back to their defaults, or the picture: the next press does it.
    armed: bool,
}

pub struct Menu {
    folder: PathBuf,
    pub(crate) engine: Box<dyn Engine>,
    options: Options,
    pub(crate) style: Style,
    pub(crate) controls: Controls,
    /// What the file has for each option.
    pub(crate) picks: Vec<Option<usize>>,
    /// What a row that waits for the next start had as the game began, by its name then.
    started: BTreeMap<Item, String>,
    pub(crate) place: Place,
    is_open: bool,
    /// The console was chosen here since the game began: for the next start.
    console_chosen: bool,
}

impl Menu {
    /// The menu over the player's files in `folder`, with their keys in `controls`. This engine hears of everything in them that it was not given as it
    /// began: the pads, the keys, the menu's own. (Its settings it has from [`given`](crate::given).)
    pub fn new(folder: &Path, controls: PathBuf, engine: Box<dyn Engine>) -> Menu {
        let (options, picks) = Options::open(folder.join("settings.ini"));
        let style = Style::open(folder.join("menu_style.ini"));
        let mut menu = Menu { folder: folder.to_owned(), engine, options, style, controls: Controls::open(controls), picks, started: BTreeMap::new(), place: Place::default(), is_open: false, console_chosen: false };
        menu.speak();
        menu.engine.trainer(menu.on("trainer"));
        menu.engine.size(f32::from(menu.style_of("menu_size", &SIZES, SIZE_DEFAULT)) / 100.0);
        menu.engine.functions(menu.controls.functions());
        for (i, start) in STARTS.iter().enumerate() {
            // (What this engine does by itself needs no word.)
            if matches!(does::of_start(start.key).0, Does::Pad(_) | Does::Row(_)) && menu.style.get(start.key).is_some() {
                _ = menu.tell_start(i);
            }
        }
        if let Err(why) = menu.engine.controls(&menu.controls.whole()) {
            tracing::warn!("menu: the keys of controls.ini: {why}");
        }
        menu.place.note = None;
        menu
    }

    /// The window's keyboard has this layout of Windows' (`HKL`): the ready-made keys have their places on it. The engine hears of it where that is another
    /// one than before; the player's file does not change.
    pub fn has_keyboard(&mut self, layout: isize) {
        self.has_letters(crate::usual::letters_of(layout));
    }

    pub(crate) fn has_letters(&mut self, letters: leonida_core::pad::Letters) {
        if self.controls.has_keyboard(letters)
            && let Err(why) = self.keys_changed(Ok(()))
        {
            tracing::warn!("menu: the keys for another keyboard: {why}");
        }
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn open(&mut self) {
        self.is_open = true;
        self.place.hover = None;
        self.place.note = None;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.shows_before(false);
        let place = &mut self.place;
        place.review = None;
        (place.choosing, place.ask_reset, place.drag, place.rebind, place.note, place.armed) = (None, false, None, None, None, false);
    }

    /// The last press came from a pad, or from the keys.
    pub fn from_pad(&mut self, pad: bool) {
        self.place.pad = pad;
    }

    /// Whether the next key is one to bind, whatever it is.
    pub fn waits_for_key(&self) -> bool {
        self.place.rebind.is_some()
    }

    /// The program's own keys.
    pub fn functions(&self) -> Functions {
        self.controls.functions()
    }

    /// A value of the menu's own file that has no row (`fps_panel`: what the counter shows), and one kept there.
    pub fn kept(&self, key: &str) -> Option<&str> {
        self.style.get(key)
    }

    pub fn keep(&mut self, key: &str, value: Option<&str>) {
        self.console_chosen |= key == "console";
        if let Err(why) = self.style.set(key, value) {
            tracing::warn!("menu: menu_style.ini: {why}");
        }
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// How much of the game shows around the menu, as it is set.
    pub(crate) fn sees(&self) -> u8 {
        self.style_of("see", &SEES, SEE_DEFAULT)
    }

    /// How much of the game shows around the menu, in percent: all of it on the rows whose colours are chosen on it.
    pub fn seen_through(&self) -> u8 {
        let colours = matches!(self.picked(), Some(Item::Own(Own::Look | Own::Compare | Own::LookReset)));
        let colours = colours || matches!(self.picked(), Some(Item::Opt(o)) if matches!(SETTINGS[o].target, Target::Color(_) | Target::Exposure) || SETTINGS[o].key == "gamma");
        if colours { 100 } else { self.sees() }
    }

    pub(crate) fn opacity(&self) -> u8 {
        self.style_of("menu_opacity", &OPACITIES, OPACITY_DEFAULT)
    }

    fn style_of(&self, key: &str, values: &[u8], usual: u8) -> u8 {
        self.style.number(key).filter(|v| values.contains(v)).unwrap_or(usual)
    }

    /// The words are those of the language chosen.
    fn speak(&self) {
        match self.pick_of("language") {
            Some(tag) => i18n::set_language(Some(tag)),
            None => i18n::initialize(None),
        }
        i18n::for_a_mac(self.engine.on_mac());
        leonida_menu::i18n::set_host(i18n::lookup);
        leonida_menu::i18n::set_host_language(i18n::language);
    }

    // ---- What a row has -----------------------------------------------------------------------------------------------------------------------

    pub(crate) fn option(key: &str) -> Option<usize> {
        SETTINGS.iter().position(|def| def.key == key)
    }

    /// The text of what is chosen for an option.
    fn pick_of(&self, key: &str) -> Option<&'static str> {
        let o = Self::option(key)?;
        self.picks[o].map(|i| SETTINGS[o].choices[i].text)
    }

    /// The number an option has, at its default too where that is known.
    pub(crate) fn value(&self, key: &str) -> Option<f64> {
        let o = Self::option(key)?;
        self.picks[o].map(|i| SETTINGS[o].choices[i].value).or_else(|| self.default_of(o))
    }

    fn on(&self, key: &str) -> bool {
        self.value(key).is_some_and(|v| v != 0.0)
    }

    /// The console's row: 0 the smaller one, 1 the larger, 2 the larger with the PS5 Pro's picture.
    pub(crate) fn console(&self) -> usize {
        // (The launcher says the console at every start. What a menu kept before that is no choice of this session's.)
        let small = match self.style.get("console").filter(|_| self.console_chosen) {
            Some(console) => console == "series-s",
            None => self.engine.small_console(),
        };
        if small { 0 } else { 1 + usize::from(self.pick_of(IN_CONSOLE_ROW).is_some_and(|text| text != "off")) }
    }

    /// What stands in the place of an option's default: the screen's size, or the PS5 Pro's picture.
    pub(crate) fn instead(&self, o: usize) -> Option<&'static str> {
        let def = &SETTINGS[o];
        does::for_screen(def, self.engine.screen(), self.engine.on_mac(), self.engine.small_mac()).or_else(|| does::of_the_pro(def.key).filter(|_| self.console() == PRO))
    }

    pub(crate) fn default_of(&self, o: usize) -> Option<f64> {
        let own = matches!(does::of_option(SETTINGS[o].key), Does::SameKey).then(|| self.engine.own(SETTINGS[o].key)).flatten();
        choices::default_of(o, self.instead(o), own, self.engine.has_dlss())
    }

    /// The place of the value a start option has, and the value itself where it is the player's own.
    pub(crate) fn start_value(&self, i: usize) -> (usize, Option<String>) {
        let o = &STARTS[i];
        if o.key == "graphics_preset" {
            return (usize::from(self.is_fast()), None);
        }
        let place = |kept: &str| o.values.iter().position(|(v, _)| *v == kept);
        if o.store == Store::Controls {
            let kept = match o.key {
                "sensitivity" => return nearest(o.values, self.controls.sensitivity()),
                "vehicle_auto_center" => self.controls.auto_center().to_owned(),
                "gas_rise_ms" => return nearest(o.values, self.controls.number("gas_rise_ms").unwrap_or(0.0)),
                line => u8::from(self.controls.on(line, false)).to_string(),
            };
            return (place(&kept).unwrap_or(0), None);
        }
        let Some(kept) = self.style.get(o.key) else { return (self.usual_start(i), None) };
        match (place(kept), kept.parse::<f32>()) {
            (Some(at), _) => (at, None),
            (None, Ok(mb)) if in_mb(o.key) && mb >= 1.0 => (nearest(o.values, mb).0, Some(format!("{mb} MB"))),
            _ => (self.usual_start(i), None),
        }
    }

    fn usual_start(&self, i: usize) -> usize {
        does::usual_start(&STARTS[i], self.engine.on_mac())
    }

    /// The values of a row; none for one that has none.
    pub(crate) fn choices(&self, item: Item) -> Option<Choices> {
        let steps = |key, values: &[u8], usual| Choices::percents(values, self.style_of(key, values, usual), usual);
        Some(match item {
            Item::Opt(o) => {
                let mac = self.engine.on_mac().then(|| self.engine.screen());
                choices::of_option(&SETTINGS[o], self.picks[o], self.default_of(o), mac)
            }
            Item::Start(i) if STARTS[i].key == "graphics_preset" => Choices::switch(self.is_fast(), Some(false)),
            Item::Start(i) => {
                let (at, own) = self.start_value(i);
                choices::of_start(i, at, own, self.usual_start(i))
            }
            Item::Own(Own::Console) => Choices::plain(["Series S", "Series X", "PS5 Pro"].map(str::to_owned), self.console(), None, Control::Choice),
            Item::Own(Own::Look) => {
                let (names, at) = self.looks();
                Choices::plain(names, at, Some(0), Control::Choice)
            }
            Item::Own(Own::See) => steps("see", &SEES, SEE_DEFAULT),
            Item::Own(Own::MenuSize) => steps("menu_size", &SIZES, SIZE_DEFAULT),
            Item::Own(Own::MenuOpacity) => steps("menu_opacity", &OPACITIES, OPACITY_DEFAULT),
            Item::Own(Own::KeyboardDriving) => Choices::switch(self.controls.keyboard_driving(), Some(self.controls.keyboard_driving_by_default())),
            Item::Own(Own::Layout) => {
                let at = LAYOUTS.iter().position(|l| l.0 == self.controls.layout()).unwrap_or(0);
                Choices::plain(LAYOUTS.iter().map(|l| t(l.2).to_owned()), at, Some(0), Control::Choice)
            }
            _ => return None,
        })
    }

    /// Whether this engine has the value `raw` of a row.
    pub(crate) fn has(&self, item: Item, raw: usize) -> bool {
        match item {
            Item::Opt(o) => {
                let def = &SETTINGS[o];
                let all = does::settings_of(item.does(), def.key);
                raw == 0 || all.iter().all(|&(key, r#as)| does::told(def, r#as, key, Some(raw - 1), None).is_some())
            }
            Item::Start(i) => {
                let (does, r#as) = does::of_start(STARTS[i].key);
                let word = STARTS[i].values[raw].0;
                let all = does::settings_of(does, STARTS[i].key);
                match does {
                    Does::Variable(_, r#as) => does::word_of(r#as, word).is_some(),
                    _ if all.is_empty() => does::word_of(r#as, word).is_some(),
                    _ => all.iter().all(|&(key, r#as)| does::said(key, r#as, word, None).is_some()),
                }
            }
            _ => true,
        }
    }

    /// The settings of this engine a row is.
    fn settings_of(item: Item) -> Vec<&'static str> {
        let key = match item {
            Item::Opt(o) => SETTINGS[o].key,
            Item::Start(i) => STARTS[i].key,
            _ => return Vec::new(),
        };
        does::settings_of(item.does(), key).into_iter().map(|(key, _)| key).collect()
    }

    /// The variable that fixes a row, and what it says.
    pub(crate) fn fixed(&self, item: Item) -> Option<(String, &'static str)> {
        Self::settings_of(item).first().and_then(|key| self.engine.fixed(key))
    }

    /// Why this computer has nothing the row could change, in the player's language.
    pub(crate) fn not_here(&self, item: Item) -> Option<String> {
        let Does::Row(key) = item.does() else { return None };
        let why = self.engine.not_here(key)?;
        Some(i18n::lookup(&format!("look.native.not_here.{key}")).unwrap_or(why).to_owned())
    }

    /// Whether a change of the row waits for the next start; none for one without a value.
    pub(crate) fn waits_for_start(&self, item: Item) -> Option<bool> {
        let later = || Self::settings_of(item).first().and_then(|key| does::setting(key)).is_some_and(|s| matches!(s.when, When::Start(_)));
        Some(match item {
            Item::Opt(_) => later(),
            Item::Start(i) => later() || matches!(item.does(), Does::Variable(..)) || STARTS[i].key == "prompts",
            Item::Own(Own::Console) => true,
            Item::Own(Own::Look | Own::See | Own::MenuSize | Own::MenuOpacity | Own::KeyboardDriving | Own::Layout) | Item::Bind(_) => false,
            _ => return None,
        })
    }

    /// The value a row had as the game began, where it has another one now and that waits for the next start.
    pub(crate) fn waiting(&self, item: Item) -> Option<&str> {
        let was = self.started.get(&item)?;
        (self.choices(item)?.shown() != was).then_some(was)
    }

    /// How many rows wait for the next start.
    pub(crate) fn all_waiting(&self) -> usize {
        self.started.keys().filter(|&&item| self.waiting(item).is_some()).count()
    }

    pub(crate) fn tabs(&self) -> Vec<Tab> {
        let mac = self.engine.on_mac();
        rows::tabs(&self.place.open, |item| match item {
            _ if mac && !rows::on_a_mac(item) => true,
            // (The screen's refreshes a frame lasts count only while the frame rate has no limit of the game's.)
            Item::Opt(o) if SETTINGS[o].key == "sync_interval" => self.value("frame_rate") != Some(0.0),
            Item::Opt(o) if SETTINGS[o].key == "sharp_at_speed" => !self.engine.large_card(),
            _ => false,
        })
    }

    pub(crate) fn picked(&self) -> Option<Item> {
        let tabs = self.tabs();
        let tab = self.place.tab.min(tabs.len() - 1);
        let rows = tabs[tab].rows();
        rows.get(self.place.row.get(tab).copied().unwrap_or(0).min(rows.len().saturating_sub(1))).copied()
    }

    // ---- What a change does -------------------------------------------------------------------------------------------------------------------

    /// This engine has an option's value from now on, as far as it can while the game runs.
    fn tell_option(&self, o: usize) -> Result<(), String> {
        let def = &SETTINGS[o];
        for (key, r#as) in does::settings_of(does::of_option(def.key), def.key) {
            let value = does::told(def, r#as, key, self.picks[o], self.instead(o)).ok_or_else(not_yet)?;
            self.engine.give(key, value)?;
        }
        Ok(())
    }

    /// The same for a start option.
    fn tell_start(&mut self, i: usize) -> Result<(), String> {
        let start = &STARTS[i];
        let (does, r#as) = does::of_start(start.key);
        let (at, own) = self.start_value(i);
        let word = start.values[at].0;
        match does {
            Does::Settings(_) | Does::SameKey => {
                for (key, r#as) in does::settings_of(does, start.key) {
                    self.engine.give(key, does::said(key, r#as, word, None).ok_or_else(not_yet)?)?;
                }
            }
            Does::Row(key) => _ = self.engine.row(key, own.as_deref().map_or(word, |own| own.trim_end_matches(" MB"))),
            Does::Pad(pad) => {
                let done = self.engine.pad(pad, does::word_of(r#as, word).ok_or_else(not_yet)?);
                if !done && pad == Pad::Haptics {
                    self.place.note = Some(t("look.fact.next_start").to_owned());
                }
            }
            Does::Variable(name, r#as) => _ = does::word_of(r#as, word).map(|value| self.engine.next_start(name, value)),
            Does::Keys | Does::Kept | Does::Nothing => {}
        }
        Ok(())
    }

    /// Options get other values: they count at once where that can be, and the file keeps them.
    pub(crate) fn change(&mut self, these: &[(usize, Option<usize>)]) {
        let changed: Vec<_> = these.iter().copied().filter(|&(o, to)| self.picks[o] != to).collect();
        if changed.is_empty() {
            return;
        }
        for &(o, to) in &changed {
            self.remember(Item::Opt(o));
            self.picks[o] = to;
            if let Err(why) = self.tell_option(o) {
                tracing::warn!("menu: {}: {why}", SETTINGS[o].key);
                self.place.note = Some(why);
            }
            match SETTINGS[o].key {
                "language" => self.speak(),
                "trainer" => self.engine.trainer(self.on("trainer")),
                _ => {}
            }
        }
        let kept: Vec<_> = changed.iter().map(|&(o, to)| (&SETTINGS[o], to)).collect();
        let done = self.options.keep(&kept);
        self.kept_in("settings.ini", done);
    }

    fn kept_in(&mut self, file: &str, done: Result<(), String>) {
        if let Err(why) = done {
            tracing::warn!("menu: {file} is not written: {why}");
            self.place.note = Some(i18n::format("look.native.not_kept", &[&file, &why]));
        }
    }

    /// What a row that waits for the next start had until now.
    fn remember(&mut self, item: Item) {
        if self.waits_for_start(item) == Some(true)
            && let Some(now) = self.choices(item).map(|c| c.shown().to_owned())
        {
            self.started.entry(item).or_insert(now);
        }
    }

    fn set_style(&mut self, key: &str, to: Option<&str>) {
        self.console_chosen |= key == "console";
        let done = self.style.set(key, to);
        self.kept_in("menu_style.ini", done);
    }

    /// `controls.ini` was changed (`done`): the engine has the keys of it from now on.
    pub(crate) fn keys_changed(&mut self, done: Result<(), String>) -> Result<(), String> {
        self.engine.functions(self.controls.functions());
        self.engine.controls(&self.controls.whole()).and(done)
    }

    /// An option from outside the menu: a key switches the view.
    pub fn choose(&mut self, key: &str, value: &str) {
        if let Some(o) = Self::option(key)
            && let Some(pick) = crate::files::choice(&SETTINGS[o], value)
        {
            self.change(&[(o, pick)]);
        }
    }

    /// A line of the keys' file from outside the menu: a key of the input's sets the mouse's speed.
    pub fn choose_line(&mut self, line: &str, value: &str) {
        let done = self.controls.set(line, value);
        let done = self.keys_changed(done);
        self.kept_in("controls.ini", done);
    }

    /// The row given the value its own setter counts as `raw`.
    pub(crate) fn set_raw(&mut self, item: Item, raw: usize) {
        if !item.is_there() || self.fixed(item).is_some() || self.not_here(item).is_some() || !self.has(item, raw) {
            self.say_why_not(item);
            return;
        }
        self.take_raw(item, raw);
    }

    /// The same whether this engine has it or not: the files are the usual engine's as well.
    pub(crate) fn take_raw(&mut self, item: Item, raw: usize) {
        let percent = |v: u8, usual: u8| (v != usual).then(|| v.to_string());
        match item {
            Item::Opt(o) => self.change(&[(o, raw.checked_sub(1))]),
            Item::Start(i) if STARTS[i].key == "graphics_preset" => self.goes_fast(raw != 0),
            Item::Start(i) => {
                self.remember(item);
                let (key, value) = (STARTS[i].key, STARTS[i].values[raw].0);
                if STARTS[i].store == Store::Controls {
                    let done = self.controls.set(key, value);
                    let done = self.keys_changed(done);
                    return self.kept_in("controls.ini", done);
                }
                self.set_style(key, (raw != self.usual_start(i) && !value.is_empty()).then_some(value));
                let told = if key == "prompts" { self.engine.prompts(value) } else { self.tell_start(i) };
                if let Err(why) = told {
                    self.place.note = Some(why);
                }
            }
            Item::Own(Own::Console) => {
                self.remember(item);
                if (self.console() == 0) != (raw == 0) {
                    self.set_style("console", Some(if raw == 0 { "series-s" } else { "series-x" }));
                }
                if let Some(o) = Self::option(IN_CONSOLE_ROW) {
                    let pro = SETTINGS[o].choices.iter().position(|c| c.value != 0.0);
                    self.change(&[(o, pro.filter(|_| raw == PRO))]);
                }
            }
            Item::Own(Own::Look) => self.take_look(raw),
            Item::Own(Own::See) => self.set_style("see", Some(&SEES[raw].to_string())),
            Item::Own(Own::MenuSize) => {
                self.set_style("menu_size", percent(SIZES[raw], SIZE_DEFAULT).as_deref());
                self.engine.size(f32::from(SIZES[raw]) / 100.0);
            }
            Item::Own(Own::MenuOpacity) => self.set_style("menu_opacity", percent(OPACITIES[raw], OPACITY_DEFAULT).as_deref()),
            Item::Own(Own::KeyboardDriving) => {
                let done = self.controls.set("keyboard_driving", if raw != 0 { "1" } else { "0" });
                let done = self.keys_changed(done);
                self.kept_in("controls.ini", done);
            }
            Item::Own(Own::Layout) => {
                let done = self.controls.take(LAYOUTS[raw].0);
                let done = self.keys_changed(done);
                self.kept_in("controls.ini", done);
            }
            _ => {}
        }
    }

    /// Whether the performance mode is on: what it put aside is there.
    fn is_fast(&self) -> bool {
        self.style.get(PERFORMANCE_BACKUP_MARKER) == Some("1")
    }

    /// The performance mode sets a few options, and has those that were there come back.
    fn goes_fast(&mut self, on: bool) {
        if on == self.is_fast() {
            return;
        }
        let these = PERFORMANCE_SETTINGS.iter().filter_map(|&(key, value)| Some((Self::option(key)?, key, value)));
        if on {
            // Activation: only set options that are not pinned
            let these: Vec<_> = these.filter(|(o, ..)| self.fixed(Item::Opt(*o)).is_none()).collect();
            if these.is_empty() {
                self.place.note = Some(t("look.preset.performance.fixed").to_owned());
                return;
            }
            let mut picks = Vec::new();
            for (o, key, value) in these {
                let aside = performance_backup_key(key);
                let was = self.picks[o].map_or("default", |i| SETTINGS[o].choices[i].text);
                self.set_style(&aside, Some(was));
                picks.extend(crate::files::choice(&SETTINGS[o], value).map(|to| (o, to)));
            }
            self.set_style(PERFORMANCE_BACKUP_MARKER, Some("1"));
            self.change(&picks);
            self.place.note = Some(t("look.preset.performance.applied").to_owned());
        } else {
            // Deactivation: restore what is not pinned. A pinned one gets its old value in the file only: the pin says
            // what runs, and when it is gone the player finds their own choice there, not the performance one.
            let mut picks = Vec::new();
            let mut written = Vec::new();
            for (o, key, _value) in these {
                let aside = performance_backup_key(key);
                let was = self.style.get(&aside).and_then(|was| crate::files::choice(&SETTINGS[o], was));
                if self.fixed(Item::Opt(o)).is_none() {
                    if let Some(was) = was {
                        picks.push((o, was));
                    }
                } else if let Some(was) = was {
                    written.push((&SETTINGS[o], was));
                }
                // Always clean up the backup
                self.set_style(&aside, None);
            }
            self.set_style(PERFORMANCE_BACKUP_MARKER, None);
            self.change(&picks);
            if !written.is_empty() {
                let kept = self.options.keep(&written);
                self.kept_in("settings.ini", kept);
            }
            self.place.note = Some(t("look.preset.performance.restored").to_owned());
        }
    }

    /// The row given its value `to`, by its place in the list.
    pub(crate) fn set_to(&mut self, item: Item, to: usize) {
        let Some(c) = self.choices(item) else { return };
        if to == c.at && c.own.is_none() {
            // (Picked once more, what only the next start takes is told again: Streamline gets another try by that.)
            if let Item::Start(i) = item
                && matches!(item.does(), Does::Variable(..))
                && item.is_there()
                && self.fixed(item).is_none()
                && self.not_here(item).is_none()
            {
                self.place.note = Some(self.tell_start(i).err().unwrap_or_else(|| t("look.fact.next_start").to_owned()));
            }
            return;
        }
        if let Some(raw) = c.list.get(to).map(|c| c.raw) {
            self.set_raw(item, raw);
        }
    }

    /// Why a press on this row does nothing.
    fn say_why_not(&mut self, item: Item) {
        self.place.note = Some(match self.fixed(item) {
            Some((_, variable)) if item.is_there() => i18n::format("menu.note.fixed_by_env", &[&variable]),
            _ => self.not_here(item).unwrap_or_else(not_yet),
        });
    }

    pub(crate) fn reset_row(&mut self, item: Item) {
        if !item.is_there() || self.fixed(item).is_some() || self.not_here(item).is_some() {
            return;
        }
        match item {
            Item::Opt(o) => self.change(&[(o, None)]),
            _ => {
                // (What has its default already is not picked by that.)
                if let Some(c) = self.choices(item)
                    && let Some(default) = c.default
                    && (c.at != default || c.own.is_some())
                {
                    self.set_to(item, default);
                }
            }
        }
    }

    fn reset_page(&mut self, tab: &Tab) {
        let all = rows::every_row(tab);
        // (The file is written once.)
        let free = |item: &Item| item.is_there() && self.fixed(*item).is_none();
        let options: Vec<_> = all.iter().filter(|item| free(item)).filter_map(|item| if let Item::Opt(o) = item { Some((*o, None)) } else { None }).collect();
        self.change(&options);
        for item in all {
            match item {
                Item::Opt(_) | Item::Own(Own::Layout) => {}
                Item::Own(Own::KeyReset) => self.reset_keys(),
                _ => self.reset_row(item),
            }
        }
    }

    fn reset_keys(&mut self) {
        let done = self.controls.reset();
        self.place.note = Some(match self.keys_changed(done) {
            Ok(()) => t("look.key_reset.done").to_owned(),
            Err(why) => i18n::format("look.key.failed", &[&t("look.key_reset.label"), &why]),
        });
    }

    /// The value before or after the one it has, past those that cannot be had; of two, Enter takes the other.
    fn step(&mut self, item: Item, back: bool, enter: bool) {
        let Some(c) = self.choices(item) else { return };
        let n = c.list.len();
        let there = |to: &usize| self.has(item, c.list[*to].raw);
        let to = if n == 2 && (enter || c.control == Control::Switch) {
            Some(1 - c.at.min(1))
        } else if back {
            (0..c.at).rev().find(there)
        } else {
            (c.at + 1..n).find(there)
        };
        if let Some(to) = to {
            self.set_to(item, to);
        }
    }

    // ---- Presses ------------------------------------------------------------------------------------------------------------------------------

    pub fn act(&mut self, act: Act) {
        use Act::*;
        // (Windows asks for a file: the keys are that window's.)
        if crate::share::picking() {
            return;
        }
        if self.review_act(act) {
            return;
        }
        let tabs = self.tabs();
        let n = tabs.len();
        self.place.row.resize(n, 0);
        self.place.held = false;
        let tab = self.place.tab.min(n - 1);
        let rows = tabs[tab].rows();
        let at = self.place.row[tab].min(rows.len().saturating_sub(1));
        let armed = std::mem::take(&mut self.place.armed);
        self.place.note = None;
        if self.place.ask_reset {
            if act == Confirm {
                self.reset_page(&tabs[tab]);
            }
            self.place.ask_reset &= !matches!(act, Confirm | Back);
            return;
        }
        let item = rows.get(at).copied();
        if let Some(on) = self.place.choosing {
            let Some((item, c)) = item.and_then(|item| Some((item, self.choices(item)?))) else {
                self.place.choosing = None;
                return;
            };
            let n = c.list.len();
            match act {
                Up => self.place.choosing = Some((on + n - 1) % n),
                Down => self.place.choosing = Some((on + 1) % n),
                Confirm => {
                    self.place.choosing = None;
                    self.set_to(item, on);
                }
                Back => self.place.choosing = None,
                _ => {}
            }
            return;
        }
        match act {
            Up => self.place.row[tab] = (at + rows.len() - 1) % rows.len(),
            Down => self.place.row[tab] = (at + 1) % rows.len(),
            PrevPage => self.go_to((tab + n - 1) % n),
            NextPage => self.go_to((tab + 1) % n),
            ResetPage => self.place.ask_reset = true,
            Back => self.close(),
            Left | Right | Confirm | Reset => {
                if let Some(item) = item {
                    self.act_on(item, act, armed);
                }
            }
        }
    }

    fn act_on(&mut self, item: Item, act: Act, armed: bool) {
        let (back, enter) = (act == Act::Left, act == Act::Confirm);
        match item {
            // (A row that opens others opens all the same: what it keeps says for itself that it is not there yet.)
            Item::Fold(fold) => match act {
                Act::Confirm => self.fold(fold, !self.place.open.contains(&fold)),
                Act::Left | Act::Right => self.fold(fold, !back),
                _ => {}
            },
            _ if !item.is_there() || self.fixed(item).is_some() || self.not_here(item).is_some() => self.say_why_not(item),
            Item::Bind(control) if enter => {
                self.place.rebind = Some(control);
                self.place.note = Some(i18n::format("look.key.press", &[&self.back_key()]));
            }
            Item::Bind(control) if act == Act::Reset => {
                let key = CONTROLS[control].key;
                let usual = Controls::usual_of(key);
                let refused = parse_vk(usual.split(',').next().unwrap_or("")).and_then(|vk| self.controls.refused(key, vk));
                let note = match refused {
                    Some(why) => i18n::format(why, &[&usual]),
                    None => {
                        let done = self.controls.back_to_usual(key);
                        self.bound(control, done)
                    }
                };
                self.place.note = Some(note);
            }
            Item::Own(Own::Restart) if enter => {
                self.place.armed = !armed;
                if armed {
                    self.engine.restart(self.console() == 0);
                } else {
                    self.place.note = Some(t("look.restart.again").to_owned());
                }
            }
            Item::Own(Own::LookReset) if enter => {
                self.place.armed = !armed;
                self.place.note = Some(t(if armed { "look.style_reset.done" } else { "look.style_reset.again" }).to_owned());
                if armed {
                    self.reset_look();
                }
            }
            Item::Own(Own::Export) if enter => self.export(),
            Item::Own(Own::Import) if enter => self.ask_for_file(),
            Item::Own(Own::Recommend) if enter => self.recommend(),
            Item::Own(Own::KeyReset) if enter => {
                if armed {
                    self.reset_keys();
                } else {
                    self.place.armed = true;
                    self.place.note = Some(i18n::format("look.key_reset.again", &[&self.confirm_key()]));
                }
            }
            // (A set of keys replaces every key: only Enter in its list takes it.)
            Item::Own(Own::Layout) => {
                let (now, n) = (self.choices(item).map_or(0, |c| c.at), LAYOUTS.len());
                self.place.choosing = Some(match act {
                    Act::Reset => 0,
                    Act::Left => (now + n - 1) % n,
                    _ => (now + 1) % n,
                });
            }
            _ if act == Act::Reset => self.reset_row(item),
            _ => match self.choices(item) {
                Some(c) if enter && c.list.len() > 2 => self.place.choosing = Some(c.at),
                Some(_) => self.step(item, back, enter),
                None => {}
            },
        }
    }

    fn fold(&mut self, fold: usize, open: bool) {
        if open { self.place.open.insert(fold) } else { self.place.open.remove(&fold) };
    }

    fn go_to(&mut self, tab: usize) {
        if self.place.tab != tab {
            self.place.from = 0;
        }
        self.place.tab = tab;
    }

    pub(crate) fn confirm_key(&self) -> &'static str {
        if self.place.pad { "A" } else { t("look.key.enter") }
    }

    fn back_key(&self) -> &'static str {
        if self.place.pad { "B" } else { t("look.key.escape") }
    }

    /// A key while one is waited for: Escape leaves the control as it was, Delete leaves it with none.
    pub fn key(&mut self, vk: u8) {
        const ESCAPE: u8 = 0x1B;
        const DELETE: u8 = 0x2E;
        // (The Windows keys are the system's.)
        let Some(control) = self.place.rebind.filter(|_| !matches!(vk, 0x5B | 0x5C)) else { return };
        self.place.rebind = None;
        let key = CONTROLS[control].key;
        let refused = self.controls.refused(key, vk).filter(|_| vk != DELETE);
        let note = match (vk, refused) {
            (ESCAPE, _) => t("look.key.cancelled").to_owned(),
            // (Without a key for this menu nobody could give it one.)
            (DELETE, _) if key == "menu_key" => t("look.key.never_none").to_owned(),
            (_, Some(why)) => i18n::format(why, &[&vk_name(vk)]),
            _ => {
                let done = self.controls.bind(key, Some(vk).filter(|vk| *vk != DELETE));
                self.bound(control, done)
            }
        };
        self.place.note = Some(note);
    }

    /// The key is waited for no longer (a pad's button, which is none).
    pub fn no_key(&mut self) {
        if self.place.rebind.take().is_some() {
            self.place.note = Some(t("look.key.cancelled").to_owned());
        }
    }

    /// What is said of a control that was just given a key.
    fn bound(&mut self, control: usize, done: Result<(), String>) -> String {
        let label = crate::view::key_label(control);
        match self.keys_changed(done) {
            Ok(()) => i18n::format("look.key.bound", &[&label, &self.key_text(control)]),
            Err(why) => i18n::format("look.key.failed", &[&label, &why]),
        }
    }

    pub(crate) fn key_text(&self, control: usize) -> String {
        self.controls.shown(CONTROLS[control].key).unwrap_or_else(|| t("look.key.none").to_owned())
    }

    // ---- The mouse ----------------------------------------------------------------------------------------------------------------------------

    /// The mouse at a point of the menu as it was painted last, `laid`. Whether something is to be painted anew.
    pub fn mouse(&mut self, what: Mouse, laid: &Laid, x: f32, y: f32) -> bool {
        if crate::share::picking() {
            return false;
        }
        if let Some(anew) = self.review_mouse(what, hit(laid, x, y)) {
            return anew;
        }
        if let Mouse::Move(true) = what
            && let Some((item, slide)) = self.place.drag
        {
            let to = slide.value_at(x);
            let moves = self.choices(item).is_some_and(|c| c.list.len() == slide.steps && c.at != to);
            if moves {
                self.set_to(item, to);
            }
            return moves;
        }
        self.place.drag = None;
        match what {
            Mouse::Move(_) => {
                let on = spot(laid, x, y);
                std::mem::replace(&mut self.place.hover, on) != on
            }
            Mouse::Wheel(notches) => self.wheel(notches),
            Mouse::Click => {
                if let Some(hit) = hit(laid, x, y) {
                    self.click(hit, laid);
                }
                true
            }
        }
    }

    fn wheel(&mut self, notches: i32) -> bool {
        if self.place.ask_reset || self.place.rebind.is_some() {
            return false;
        }
        let tabs = self.tabs();
        self.place.row.resize(tabs.len(), 0);
        self.place.held = false;
        let tab = self.place.tab.min(tabs.len() - 1);
        let rows = tabs[tab].rows();
        let step = |from: usize, len: usize| (from as i64 - i64::from(notches)).clamp(0, len as i64 - 1) as usize;
        self.place.hover = None;
        self.place.note = None;
        if let Some(on) = self.place.choosing {
            let len = rows.get(self.place.row[tab]).and_then(|&item| self.choices(item)).map_or(1, |c| c.list.len());
            self.place.choosing = Some(step(on, len));
            return self.place.choosing != Some(on);
        }
        let at = self.place.row[tab].min(rows.len().saturating_sub(1));
        self.place.row[tab] = step(at, rows.len().max(1));
        self.place.row[tab] != at
    }

    fn click(&mut self, on: Hit, laid: &Laid) {
        // (Asked whether to set the page back, only an answer counts, and the way out, which is no.)
        if self.place.ask_reset {
            match on {
                Hit::Button(0) => self.act(Act::Confirm),
                Hit::Button(_) | Hit::Close => self.act(Act::Back),
                _ => {}
            }
            self.place.hover = None;
            return;
        }
        if self.place.rebind.is_some() {
            return;
        }
        let entry = match on {
            Hit::Close => return self.close(),
            Hit::Reset => return self.act(Act::Reset),
            Hit::ResetPage => {
                (self.place.choosing, self.place.hover) = (None, None);
                return self.act(Act::ResetPage);
            }
            Hit::Button(_) => return,
            Hit::Tab(tab) => {
                self.go_to(tab);
                (self.place.choosing, self.place.note, self.place.hover) = (None, None, None);
                return;
            }
            Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Slide { entry: e, .. } | Hit::Step { entry: e, .. } => e,
        };
        if self.place.folded.is_some_and(|at| at.elapsed() < DOUBLE_CLICK) {
            return;
        }
        let tabs = self.tabs();
        self.place.row.resize(tabs.len(), 0);
        let tab = self.place.tab.min(tabs.len() - 1);
        let Some((row, item)) = crate::view::row_at(&tabs[tab], entry) else { return };
        let (was_on, was_choosing) = (self.place.row[tab] == row, self.place.choosing.take());
        let armed = std::mem::take(&mut self.place.armed) && was_on;
        self.place.row[tab] = row;
        self.place.note = None;
        // (The list stays where it is: what the pointer is on does not go away under it.)
        (self.place.from, self.place.held) = (laid.first, true);
        match (item, on) {
            (Item::Fold(fold), _) => {
                self.place.held = false;
                self.place.folded = Some(Instant::now());
                self.fold(fold, !self.place.open.contains(&fold));
            }
            _ if !item.is_there() || self.fixed(item).is_some() || self.not_here(item).is_some() => self.say_why_not(item),
            (Item::Bind(_), _) => self.act_on(item, Act::Confirm, false),
            (Item::Own(Own::Export | Own::Import | Own::Recommend), Hit::Choice { .. }) => self.act_on(item, Act::Confirm, false),
            (Item::Own(Own::Compare), Hit::Choice { .. }) => self.place.comparing = true,
            (Item::Own(Own::KeyReset | Own::LookReset | Own::Restart), Hit::Choice { .. }) => self.act_on(item, Act::Confirm, armed),
            // (A set of keys replaces every key: a click lights it, the next one takes it.)
            (Item::Own(Own::Layout), Hit::Choice { value, .. }) => {
                if was_on && was_choosing == Some(value) {
                    self.set_to(item, value);
                } else {
                    self.place.choosing = Some(value);
                    self.place.note = Some(i18n::format("look.layout.again", &[&self.confirm_key()]));
                }
            }
            (_, Hit::Choice { value, .. }) => self.set_to(item, value),
            (_, Hit::Slide { value, .. }) => {
                self.place.drag = laid.sliders.iter().find(|s| s.entry == entry).map(|s| (item, *s));
                self.set_to(item, value);
            }
            (_, Hit::Step { step, .. }) => self.act_on(item, if step < 0 { Act::Left } else { Act::Right }, false),
            _ => {}
        }
    }
}

/// What a row says that this engine has nothing for.
pub(crate) fn not_yet() -> String {
    t("look.native.not_yet").to_owned()
}

/// Which of `values` is nearest to `now`, and `now` itself if it is none of them. (A value that is not nought is not "off", however small.)
fn nearest(values: &[(&str, &str)], now: f32) -> (usize, Option<String>) {
    let far = |i: usize| values[i].0.parse::<f32>().map_or(f32::MAX, |v| (v - now).abs());
    let off = now != 0.0 && values.first().is_some_and(|v| v.1 == "menu.choice.off");
    let at = (usize::from(off)..values.len()).min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap_or(0);
    (at, (far(at) > 0.001).then(|| format!("{now}")))
}
