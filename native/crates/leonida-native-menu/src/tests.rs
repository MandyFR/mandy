//! What a player does in the menu, and what comes of it: with this engine ([`Heard`] writes down what it is told) and in the player's files.
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use leonida_core::i18n;
use leonida_game::settings::SETTINGS;
use leonida_menu::settings::{Control, Entry, Live, Tone};

use crate::does::{Does, Pad};
use crate::files::Folder;
use crate::menu::not_yet;
use crate::rows::{Item, Own};
use crate::usual::{CONTROLS, FOLDS, STARTS};
use crate::{Act, Engine, Functions, Menu, Mouse, Painter};

/// The language is the program's: one test at a time has it.
static ONE: Mutex<()> = Mutex::new(());

pub(crate) fn one() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An engine that takes everything and writes it down.
#[derive(Clone, Default)]
pub(crate) struct Heard(Arc<Mutex<Vec<String>>>, Mac, /* a processor of one part */ bool, /* the sun's ray-traced shadows stay low */ bool);

/// The screen of the Mac it is on, if it is on one.
type Mac = Option<(u32, u32)>;

impl Heard {
    pub(crate) fn on_a_mac(screen: (u32, u32)) -> Heard {
        Heard(Arc::default(), Some(screen), false, false)
    }

    fn write(&self, what: String) {
        self.0.lock().unwrap().push(what);
    }

    pub(crate) fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl Engine for Heard {
    fn give(&self, key: &str, value: &str) -> Result<(), String> {
        self.write(format!("{key} = {value}"));
        Ok(())
    }

    fn own(&self, key: &str) -> Option<f64> {
        (key == "water_quality").then_some(1.0)
    }

    fn fixed(&self, key: &str) -> Option<(String, &'static str)> {
        (key == "reflex").then(|| ("boost".into(), "LEONIDA_NATIVE_REFLEX"))
    }

    fn row(&self, key: &str, value: &str) -> bool {
        self.write(format!("row {key} = {value}"));
        true
    }

    fn not_here(&self, key: &str) -> Option<&'static str> {
        (self.2 && key == "cores").then_some("one part")
    }

    fn keeps_the_sun_low(&self) -> bool {
        self.3
    }

    fn next_start(&self, variable: &str, value: &str) {
        self.write(format!("next start {variable} = {value}"));
    }

    fn pad(&self, what: Pad, value: &str) -> bool {
        self.write(format!("pad {what:?} = {value}"));
        true
    }

    fn controls(&self, whole: &str) -> Result<(), String> {
        self.write(format!("controls {whole}"));
        Ok(())
    }

    fn prompts(&self, value: &str) -> Result<(), String> {
        self.write(format!("prompts = {value}"));
        Ok(())
    }

    fn functions(&self, _keys: Functions) {}

    fn trainer(&self, on: bool) {
        self.write(format!("trainer {on}"));
    }

    fn restart(&self, small: bool) {
        self.write(format!("restart {small}"));
    }

    fn runs(&self, key: &str) -> Option<String> {
        (key == "upscaler").then(|| "it runs".to_owned())
    }

    fn before(&self, on: bool) {
        self.write(format!("before {on}"));
    }

    fn size(&self, of: f32) {
        self.write(format!("size {of}"));
    }

    fn large_card(&self) -> bool {
        true
    }

    fn screen(&self) -> Option<(u32, u32)> {
        self.1.or(Some((2560, 1440)))
    }

    fn has_dlss(&self) -> bool {
        true
    }

    fn small_console(&self) -> bool {
        false
    }

    fn on_mac(&self) -> bool {
        self.1.is_some()
    }

    fn small_mac(&self) -> bool {
        self.1 == Some(AIR)
    }
}

/// The screen of a MacBook Air, which has 16 GB here.
const AIR: (u32, u32) = (2560, 1664);

fn menu(at: &Folder, settings: &str) -> (Menu, Heard) {
    menu_on(at, settings, None)
}

fn menu_on(at: &Folder, settings: &str, mac: Mac) -> (Menu, Heard) {
    std::fs::write(at.0.join("settings.ini"), settings).unwrap();
    let heard = Heard(Arc::default(), mac, false, false);
    let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
    heard.take();
    menu.open();
    (menu, heard)
}

/// What the player's three files say, all of it.
fn files(at: &Folder) -> [String; 3] {
    ["settings.ini", "menu_style.ini", "controls.ini"].map(|name| std::fs::read_to_string(at.0.join(name)).unwrap_or_default())
}

/// What a key changed while playing (`[`, `]`, F8) is in the player's file, the engine is told it with the rest, and every other line stays.
#[test]
fn a_line_a_key_changed_is_kept_in_the_players_file() {
    let _one = one();
    let at = Folder::new("line");
    std::fs::write(at.0.join("controls.ini"), "; mine\nprofile = classic\nsensitivity = 1.00\njump = B ; hits\n").unwrap();
    let (mut menu, heard) = menu(&at, "");
    menu.close();
    menu.choose_line("sensitivity", "1.150");
    // (The player edits it meanwhile.)
    std::fs::write(at.0.join("controls.ini"), files(&at)[2].replace("; mine\n", "; mine\nlt_strength = 55\n")).unwrap();
    menu.choose_line("vehicle_auto_center", "off");
    assert_eq!(files(&at)[2], "; mine\nlt_strength = 55\nprofile = classic\nsensitivity = 1.150\njump = B ; hits\nvehicle_auto_center = off\n");
    let told = heard.take().into_iter().filter(|said| said.starts_with("controls ")).last().expect("the keys are told");
    assert!(told.contains("sensitivity = 1.15\n") && told.contains("vehicle_auto_center = off\n"), "{told}");
}

/// Every row there is, on whichever page.
fn every_row(menu: &mut Menu) -> Vec<Item> {
    menu.place.open = (0..FOLDS.len()).collect();
    menu.tabs().iter().flat_map(|tab| tab.rows()).collect()
}

/// The cursor on a row.
fn go(menu: &mut Menu, item: Item) {
    let tabs = menu.tabs();
    menu.place.row.resize(tabs.len(), 0);
    let (tab, row) = tabs.iter().enumerate().find_map(|(t, tab)| Some((t, tab.rows().iter().position(|r| *r == item)?))).unwrap();
    (menu.place.tab, menu.place.row[tab]) = (tab, row);
}

/// The entry of the view a row is.
fn entry(menu: &Menu) -> leonida_menu::settings::Setting {
    let view = menu.view(Live::default(), None);
    match &view.entries[view.selected.unwrap()] {
        Entry::Setting(setting) => setting.clone(),
        other => panic!("{other:?}"),
    }
}

/// Every value of a row that is not grey is heard of by this engine, or written where the next start reads it; and the player's files have it. What the
/// engine heard is what the next start begins with, whatever else its own file says: nothing changed in the menu is undone.
#[test]
fn no_live_row_is_without_effect() {
    let _one = one();
    let at = Folder::new("live");
    let (mut menu, heard) = menu(&at, "frame_rate = 60\n");
    let (mut rows, mut values, mut kept) = (0, 0, 0);
    for item in every_row(&mut menu) {
        if !item.is_there() || menu.fixed(item).is_some() || matches!(item, Item::Fold(_)) {
            continue;
        }
        rows += 1;
        let Some(c) = menu.choices(item) else { continue };
        for to in (0..c.list.len()).chain([0]) {
            let (raw, now) = (c.list[to].raw, menu.choices(item).unwrap().at);
            if !menu.has(item, raw) || now == to {
                continue;
            }
            let before = files(&at);
            menu.set_to(item, to);
            let what = format!("{item:?} -> {}", c.list[to].name);
            assert_eq!(menu.choices(item).unwrap().at, to, "{what}: the row does not have it");
            assert_ne!(files(&at), before, "{what}: no file has it");
            let said = heard.take();
            let read_later = matches!(item.does(), Does::Variable(..)) || matches!(item, Item::Own(Own::Console | Own::See | Own::MenuOpacity)) || matches!(item, Item::Opt(o) if SETTINGS[o].key == "language");
            assert!(!said.is_empty() || read_later, "{what}: nobody hears of it");
            let [settings, style, _] = files(&at);
            let next = crate::given(&settings, &style, Some((2560, 1440)), false, crate::Asked::default());
            for (key, value) in said.iter().filter_map(|said| said.split_once(" = ")) {
                if let Some((_, given)) = next.iter().rev().find(|(of, _)| *of == key) {
                    assert_eq!(*given, value, "{what}: {key} at the next start");
                    kept += 1;
                }
            }
            values += 1;
        }
    }
    assert!(rows > 180 && values > 1000 && kept > 600, "{rows} rows, {values} values, {kept} of them settings");
}

/// The rows only this engine has are on their pages, with the values `rows.rs` takes, the first its own.
#[test]
fn the_rows_of_this_engine_alone_are_in_the_menu() {
    let _one = one();
    let at = Folder::new("own-rows");
    let (mut menu, heard) = menu(&at, "");
    i18n::set_language(Some("en"));
    let shown = every_row(&mut menu);
    let want: [(&str, &[&str]); 4] = [("cores", &["free", "ccd"]), ("fog_filter", &["0", "1"]), ("water_filter", &["0", "1"]), ("path_tracing", &["off", "lite", "full"])];
    for (key, values) in want {
        let i = STARTS.iter().position(|s| s.key == key).unwrap();
        let item = Item::Start(i);
        assert_eq!(shown.iter().filter(|row| **row == item).count(), 1, "{key}");
        assert_eq!(STARTS[i].values.iter().map(|(value, _)| *value).collect::<Vec<_>>(), values, "{key}");
        assert!(matches!(item.does(), Does::Row(row) if row == key), "{key}");
        menu.set_raw(item, 1);
        assert_eq!(heard.take(), [format!("row {key} = {}", values[1])]);
        menu.set_raw(item, 0);
        assert_eq!(heard.take(), [format!("row {key} = {}", values[0])]);
    }
}

/// What only the next start takes is told as it is picked, and not as the game begins: that would be no choice of the player's.
#[test]
fn a_choice_for_the_next_start_is_told_when_it_is_made() {
    let _one = one();
    let at = Folder::new("next-start");
    let (mut menu, heard) = menu(&at, "");
    let i = STARTS.iter().position(|s| s.key == "fg_backend").unwrap();
    let raw = STARTS[i].values.iter().position(|(value, _)| *value == "streamline").unwrap();
    heard.take();
    menu.set_raw(Item::Start(i), raw);
    assert_eq!(heard.take(), ["next start LEONIDA_NATIVE_FG_BACKEND = streamline"]);
    // A click on what is chosen already is a choice too: the log says to pick Streamline again.
    let at_it = menu.choices(Item::Start(i)).unwrap().at;
    menu.place.note = None;
    menu.set_to(Item::Start(i), at_it);
    assert_eq!(heard.take(), ["next start LEONIDA_NATIVE_FG_BACKEND = streamline"]);
    // Nothing else on the page changes by it, so the menu says when it counts.
    assert_eq!(menu.place.note.as_deref(), i18n::lookup("look.fact.next_start"));
    // A row that has its default already is not picked by a reset.
    menu.set_raw(Item::Start(i), 0);
    (menu.place.note, _) = (None, heard.take());
    menu.reset_row(Item::Start(i));
    assert_eq!((menu.start_value(i).0, menu.place.note.take(), heard.take()), (0, None, Vec::<String>::new()));
    menu.set_raw(Item::Start(i), raw);
    let again = Heard::default();
    let menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(again.clone()));
    assert_eq!(menu.start_value(i).0, raw);
    assert!(!again.take().iter().any(|said| said.starts_with("next start")));
}

/// The row of the speed limiter is on the page of the controls, off by itself, counts at once and is said again at the next start.
#[test]
fn the_speed_limiter_has_its_row() {
    let _one = one();
    let at = Folder::new("speed-limiter");
    let (mut menu, heard) = menu(&at, "");
    let i = STARTS.iter().position(|s| s.key == "ds_speed_limiter").unwrap();
    let item = Item::Start(i);
    assert_eq!(every_row(&mut menu).iter().filter(|row| **row == item).count(), 1);
    assert_eq!((STARTS[i].values[0].0, menu.start_value(i).0), ("0", 0));
    heard.take();
    menu.set_raw(item, 1);
    assert_eq!(heard.take(), ["pad Number(\"ds_speed_limiter\") = 1"]);
    let again = Heard::default();
    let _menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(again.clone()));
    assert!(again.take().contains(&"pad Number(\"ds_speed_limiter\") = 1".to_owned()));
}

/// The rows of a Steam Controller are on the page of the controls, count at once, and are said again at the next start from the menu's file.
#[test]
fn a_steam_controller_has_its_rows() {
    let _one = one();
    let at = Folder::new("steam-controller");
    let (mut menu, heard) = menu(&at, "");
    let shown = every_row(&mut menu);
    for (key, usual, other) in [("sc_haptics", "1", "0"), ("sc_gyro", "0", "1.5")] {
        let i = STARTS.iter().position(|s| s.key == key).unwrap();
        let item = Item::Start(i);
        assert_eq!(shown.iter().filter(|row| **row == item).count(), 1, "{key}");
        assert!(item.is_there(), "{key}");
        assert_eq!(STARTS[i].values[0].0, usual, "{key}");
        heard.take();
        menu.set_raw(item, STARTS[i].values.iter().position(|(value, _)| *value == other).unwrap());
        assert_eq!(heard.take(), [format!("pad Number(\"{key}\") = {other}")]);
        let again = Heard::default();
        let _menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(again.clone()));
        assert!(again.take().contains(&format!("pad Number(\"{key}\") = {other}")), "{key}");
    }
}

/// On a processor of one part the row of the cores is grey, says why, and takes nothing.
#[test]
fn a_row_with_nothing_to_choose_here_says_why() {
    let _one = one();
    let at = Folder::new("not-here");
    let heard = Heard(Arc::default(), None, true, false);
    let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
    menu.open();
    heard.take();
    i18n::set_language(Some("en"));
    let item = Item::Start(STARTS.iter().position(|s| s.key == "cores").unwrap());
    every_row(&mut menu);
    go(&mut menu, item);
    let why = i18n::lookup("look.native.not_here.cores").unwrap().to_owned();
    let row = entry(&menu);
    assert_eq!((row.under, row.control, row.idle), (Some((why.clone(), Tone::Info)), Control::Info, true));
    let before = files(&at);
    for act in [Act::Confirm, Act::Right, Act::Left, Act::Reset] {
        menu.act(act);
        assert!(menu.place.choosing.is_none(), "{act:?}");
    }
    menu.set_to(item, 1);
    assert_eq!((files(&at), heard.take(), menu.place.note.clone()), (before, Vec::new(), Some(why)));
}

/// No row is there that this engine has nothing for: not one is grey with "not yet" under it, and what the engine lacks has none.
#[test]
fn no_row_is_there_that_does_nothing() {
    let _one = one();
    let at = Folder::new("grey");
    let (mut menu, _) = menu(&at, "memory_warning = off\n");
    let rows = every_row(&mut menu);
    for &item in &rows {
        assert!(item.is_there() || matches!(item, Item::Fold(_)), "{item:?}");
        go(&mut menu, item);
        assert!(entry(&menu).under.is_none_or(|(text, _)| text != not_yet()), "{item:?}");
    }
    assert!(!rows.contains(&Item::Opt(Menu::option("memory_warning").unwrap())));
    // (The usual engine's choice stays in the player's file.)
    assert!(files(&at)[0].contains("memory_warning = off"));
}

#[test]
fn a_change_goes_to_this_engine_in_its_words_and_into_the_file_in_mandys() {
    let _one = one();
    let at = Folder::new("words");
    let (mut menu, heard) = menu(&at, "; mine\n[picture]\nupscaler_mode = performance\n");
    i18n::set_language(Some("en"));
    let option = |key: &str| Item::Opt(Menu::option(key).unwrap());
    let start = |key: &str| Item::Start(STARTS.iter().position(|s| s.key == key).unwrap());
    let pick = |menu: &mut Menu, item: Item, name: &str| {
        let to = menu.choices(item).unwrap().list.iter().position(|c| c.name == name).unwrap_or_else(|| panic!("{name}: {:?}", menu.choices(item).unwrap().list));
        menu.set_to(item, to);
    };
    pick(&mut menu, option("no_vignette"), "On");
    assert_eq!(heard.take(), ["vignette = off", "dark_edges = off", "aim_vignette = off"]);
    // Back at its default is what the usual engine has then, not what this one has by itself.
    pick(&mut menu, option("upscaler_mode"), "Quality");
    assert_eq!(heard.take(), ["upscaler_mode = quality"]);
    pick(&mut menu, start("dlss_preset"), "M");
    pick(&mut menu, start("ds_speaker"), "Off");
    assert_eq!(heard.take(), ["dlss_preset = m", "pad Number(\"ds_speaker\") = 0"]);
    let [settings, style, _] = files(&at);
    assert_eq!(settings, "; mine\n[picture]\nupscaler_mode = default\nno_vignette = on\n");
    assert_eq!(style, "dlss_preset = M\nds_speaker = 0\n");
}

/// By itself the sharpness of textures goes by DLSS' model, so the row says Auto, and each of its three values can be chosen and stays.
#[test]
fn textures_in_full_can_be_chosen_with_any_model() {
    let _one = one();
    let at = Folder::new("sharpness");
    let (mut menu, heard) = menu(&at, "");
    i18n::set_language(Some("en"));
    let row = Item::Opt(Menu::option("texture_sharpness").unwrap());
    let there = menu.choices(row).unwrap();
    assert_eq!((there.list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), there.at, there.default), (vec!["Auto", "Off", "Soft", "Full"], 0, Some(0)));
    for (to, kept, told) in [(3, "full", "off"), (2, "soft", "auto-soft"), (1, "off", "0"), (3, "full", "off"), (0, "default", "default")] {
        menu.set_to(row, to);
        assert_eq!(files(&at)[0].trim_end().rsplit('\n').next(), Some(format!("texture_sharpness = {kept}").as_str()));
        assert_eq!(heard.take(), [format!("mip_bias = {told}")]);
        assert_eq!(menu.choices(row).unwrap().at, to);
    }
}

#[test]
fn what_waits_for_the_next_start_says_so_until_it_is_taken_back() {
    let _one = one();
    let at = Folder::new("waits");
    let (mut menu, _) = menu(&at, "");
    i18n::set_language(Some("en"));
    let size = Item::Opt(Menu::option("resolution").unwrap());
    go(&mut menu, size);
    assert_eq!(menu.choices(size).unwrap().shown(), "2560 \u{d7} 1440", "the screen's own");
    menu.act(Act::Right);
    let row = entry(&menu);
    assert_eq!(row.under.as_ref().map(|u| u.1), Some(Tone::Warn), "{:?}", row.under);
    assert!(row.under.unwrap().0.contains("2560 \u{d7} 1440") && row.changed);
    assert_eq!(menu.all_waiting(), 1);
    menu.act(Act::Reset);
    assert_eq!((menu.all_waiting(), entry(&menu).changed), (0, false));
}

/// The screen of a MacBook is 16:10 below its camera: a Mac is offered some sizes made for it beside a PC's of that shape, up to as wide as its screen. On a
/// screen beside it and on a PC there are a PC's alone; one that stands in the file is shown everywhere.
#[test]
fn a_mac_is_offered_pictures_of_its_screens_shape() {
    let _one = one();
    i18n::set_language(Some("en"));
    let size = Item::Opt(Menu::option("resolution").unwrap());
    let offered = |mac: Mac, settings: &str| -> Vec<String> {
        let at = Folder::new("mac-sizes");
        let (menu, _) = menu_on(&at, settings, mac);
        let names = menu.choices(size).unwrap().list.into_iter().map(|c| c.name.replace(" \u{d7} ", "x").replace(" \u{b7} MacBook", "").replace(" \u{b7} 16:10", ""));
        names.filter(|name| name.split_once('x').and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))).is_some_and(|(w, h)| w * 10 == h * 16)).collect()
    };
    // (The last is wider than the screen: it stands with those that leave bars.)
    assert_eq!(offered(Some((3456, 2234)), ""), ["3456x2160", "3024x1890", "2560x1600", "2304x1440", "1920x1200", "1728x1080", "1680x1050", "1280x800", "3840x2400"]);
    assert_eq!(offered(Some((3024, 1964)), "")[..3], ["3024x1890", "2560x1600", "2304x1440"]);
    assert_eq!(offered(Some((1728, 1117)), "")[..3], ["1728x1080", "1680x1050", "1280x800"], "one that is not drawn for in its own pixels");
    for other in [None, Some((3840, 2160)), Some((5120, 2880)), Some((3440, 1440))] {
        assert_eq!(offered(other, ""), ["3840x2400", "2560x1600", "1920x1200", "1680x1050", "1280x800"], "{other:?}");
        assert_eq!(offered(other, "resolution = 2304x1440\n"), ["3840x2400", "2560x1600", "2304x1440", "1920x1200", "1680x1050", "1280x800"], "{other:?}");
    }
    // What is chosen goes into the file, and to the engine at the next start.
    let at = Folder::new("mac-size");
    let (mut menu, _) = menu_on(&at, "", Some((3456, 2234)));
    i18n::set_language(Some("en")); // (The menu took the player's.)
    // They are told from the others, and come before them.
    let names: Vec<_> = menu.choices(size).unwrap().list.into_iter().map(|c| c.name).collect();
    assert_eq!(names[..4], ["3456 \u{d7} 2160 \u{b7} MacBook", "3024 \u{d7} 1890 \u{b7} MacBook", "2560 \u{d7} 1600 \u{b7} 16:10", "2304 \u{d7} 1440 \u{b7} MacBook"], "{names:?}");
    assert_eq!(names[8], "5120 \u{d7} 2160 \u{b7} Ultrawide", "{names:?}");
    let to = names.iter().position(|name| name.starts_with("3024")).unwrap();
    menu.set_to(size, to);
    let [settings, ..] = files(&at);
    assert!(settings.contains("resolution = 3024x1890"), "{settings}");
    assert!(crate::given(&settings, "", None, true, crate::Asked::default()).contains(&("resolution", "3024x1890")));
    // With nothing chosen its own screen gets the one that is recommended there, and not the widest one of a PC's that goes into it.
    for (screen, mac, size) in [((3456, 2234), true, "2304x1440"), ((1728, 1117), true, "1728x1080"), ((3840, 2160), true, "3840x2160"), ((3456, 2234), false, "3440x1440")] {
        assert!(crate::given("", "", Some(screen), mac, crate::Asked::default()).contains(&("resolution", size)), "{screen:?} {mac}");
    }
    let (menu, _) = menu_on(&Folder::new("mac-size-default"), "", Some((3456, 2234)));
    assert_eq!(menu.choices(size).unwrap().shown(), "2304 \u{d7} 1440 \u{b7} MacBook");
}

/// A Mac with 16 or 18 GB has half of it for the card: with nothing chosen its picture is no larger than 1920x1080, on whatever screen. What the player chose stays.
#[test]
fn a_small_mac_begins_with_a_small_picture() {
    let _one = one();
    i18n::set_language(Some("en"));
    let begins = |settings: &str, screen: (u32, u32)| {
        let asked = crate::Asked::default().on_a_small_mac(true);
        crate::given(settings, "", Some(screen), true, asked).into_iter().find(|(key, _)| *key == "resolution").unwrap().1
    };
    for (screen, size) in [((3024, 1964), "1728x1080"), (AIR, "1728x1080"), ((3840, 2160), "1920x1080"), ((2560, 1440), "1920x1080"), ((3440, 1440), "1920x1080"), ((1280, 720), "1280x720")] {
        assert_eq!(begins("", screen), size, "{screen:?}");
    }
    assert_eq!(begins("resolution = 2304x1440\n", (3024, 1964)), "2304x1440");
    let size = Item::Opt(Menu::option("resolution").unwrap());
    let (menu, _) = menu_on(&Folder::new("small-mac-size"), "", Some(AIR));
    assert_eq!(menu.choices(size).unwrap().shown(), "1728 \u{d7} 1080 \u{b7} MacBook");
}

/// A Mac's window has a button that gives it a full screen of its own, which one that covers the screen by itself has not: the game begins in one there.
#[test]
fn a_mac_begins_in_a_window() {
    let _one = one();
    i18n::set_language(Some("en"));
    let mode = Item::Start(STARTS.iter().position(|s| s.key == "display_mode").unwrap());
    let told = |style: &str, mac: bool| crate::given("", style, None, mac, crate::Asked::default()).into_iter().rev().find(|(key, _)| *key == "display_mode").unwrap().1;
    assert_eq!((told("", true), told("", false)), ("windowed", "borderless"));
    for mac in [true, false] {
        assert_eq!((told("display_mode = borderless\n", mac), told("display_mode = windowed\n", mac)), ("borderless", "windowed"), "what is chosen goes before it");
    }
    let at = Folder::new("mac-window");
    let (mut menu, heard) = menu_on(&at, "", Some((3456, 2234)));
    let shown = |menu: &Menu| menu.choices(mode).map(|c| (c.at, c.default)).unwrap();
    assert_eq!(shown(&menu), (1, Some(1)));
    heard.take();
    // What is no default is written down, and the default is not.
    menu.set_raw(mode, 0);
    let style = || files(&at)[1].clone();
    assert!(style().contains("display_mode = borderless") && heard.take().contains(&"display_mode = borderless".to_owned()), "{}", style());
    assert_eq!(shown(&menu), (0, Some(1)));
    menu.set_raw(mode, 1);
    assert!(!style().contains("display_mode") && heard.take().contains(&"display_mode = windowed".to_owned()), "{}", style());
}

/// What needs NVIDIA's driver, or a file its maker has for Windows alone, has no row on a Mac, and DLSS goes by the name of what it is there: MetalFX.
#[test]
fn a_mac_has_its_own_rows_and_words() {
    let _one = one();
    let screen = Some((3456, 2234));
    let option = |key: &str| Item::Opt(Menu::option(key).unwrap());
    let start = |key: &str| Item::Start(STARTS.iter().position(|s| s.key == key).unwrap());
    let of_a_pc = [option("reflex"), option("frame_warp"), option("neural_rendering"), option("neural_skin"), option("nvapi_cvv"), start("dlss_preset"), start("rr_preset"), start("fg_backend"), start("mfg_unlocker"), Item::Own(Own::Heap)];
    let of_both = [option("upscaler"), option("frame_generation"), option("color_grain"), start("vsync"), Item::Own(Own::Recommend)];
    let names = |menu: &Menu, key: &str| menu.choices(option(key)).unwrap().list.into_iter().map(|c| c.name).collect::<Vec<_>>();
    for mac in [None, screen] {
        let at = Folder::new("mac-rows");
        let (mut menu, _) = menu_on(&at, "", mac);
        i18n::set_language(Some("en"));
        let rows = every_row(&mut menu);
        assert!(of_both.iter().all(|item| rows.contains(item)));
        // (A PC has those of them this engine has something for; none stands anywhere that says "not yet".)
        assert!(of_a_pc.iter().all(|item| rows.contains(item) == (mac.is_none() && item.is_there())), "{mac:?}");
        assert!(rows.iter().all(|item| item.is_there()));
        assert!(of_a_pc.iter().filter(|item| item.is_there()).count() > 4);
        assert!(menu.tabs().iter().flat_map(|tab| &tab.sections).all(|s| !s.items.is_empty()));
        if mac.is_none() {
            assert_eq!(names(&menu, "upscaler"), ["Off", "DLSS", "FSR", "DittoSR", "XeSS"]);
            assert!(names(&menu, "frame_generator").contains(&"XeFG".to_owned()));
        } else {
            assert_eq!(names(&menu, "upscaler"), ["Off", "MetalFX"]);
            assert_eq!(names(&menu, "frame_generator"), ["MetalFX", "FSR", "MVFG"]);
            assert_eq!(menu.choices(option("frame_generator")).unwrap().shown(), "FSR", "what it takes by itself, with AMD's files");
        }
        go(&mut menu, option("upscaler"));
        let about = menu.view(Live::default(), None).detail.unwrap().text;
        assert_eq!((about.contains("MetalFX"), about.contains("NVIDIA")), (mac.is_some(), mac.is_none()), "{about}");
    }
    // One of the player's own that a Mac has not is shown, as what stands in the file.
    let at = Folder::new("mac-own");
    let (menu, _) = menu_on(&at, "upscaler = fsr\n", screen);
    i18n::set_language(Some("en"));
    assert_eq!((names(&menu, "upscaler"), menu.choices(option("upscaler")).unwrap().shown().to_owned()), (vec!["Off".into(), "MetalFX".into(), "FSR".into()], "FSR".to_owned()));
    menu_on(&at, "", None);
}

/// No text of a row a Mac has speaks of another maker's cards or of Windows. (That those made for a Mac do not in the other languages is a test of theirs.)
#[test]
fn the_words_on_a_mac_are_for_a_mac() {
    let _one = one();
    let at = Folder::new("mac-words");
    let (mut menu, _) = menu_on(&at, "", Some((3456, 2234)));
    i18n::set_language(Some("en"));
    let rows = every_row(&mut menu);
    let mut wrong = Vec::new();
    for item in rows {
        go(&mut menu, item);
        let view = menu.view(Live::default(), None);
        let detail = view.detail.unwrap();
        let headings = view.entries.iter().filter_map(|e| if let Entry::Group(name, _) = e { Some(name) } else { None });
        for text in [&detail.title, &detail.text].into_iter().chain(headings) {
            // (AMD's frame generation runs on a Mac.)
            let own = |word: &str| word == "FSR" && item == Item::Opt(Menu::option("frame_generator").unwrap());
            let words = ["NVIDIA", "DLSS", "XeSS", "FSR", "RTX", "Radeon", "GeForce", "Windows", "G-SYNC", "Your PC", "your PC", "this PC"];
            if words.iter().any(|word| text.contains(word) && !own(word)) {
                wrong.push(format!("{item:?}: {text}"));
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    assert!(wrong.is_empty(), "{wrong:#?}");
    menu_on(&at, "", None);
}

#[test]
fn a_variable_goes_before_the_menu() {
    let _one = one();
    let at = Folder::new("fixed");
    let (mut menu, heard) = menu(&at, "");
    let item = Item::Opt(Menu::option("reflex").unwrap());
    go(&mut menu, item);
    let row = entry(&menu);
    assert_eq!((row.shown.as_str(), row.control), ("boost", Control::Info));
    menu.act(Act::Right);
    assert!(heard.take().is_empty() && menu.place.note.as_ref().unwrap().contains("LEONIDA_NATIVE_REFLEX"));
}

/// The player's keyboard is another one, from the start or while they play: the engine has the keys of it at once, and the file is as it was.
#[test]
fn the_engine_hears_of_the_keys_of_another_keyboard() {
    let _one = one();
    let at = Folder::new("keyboards");
    std::fs::write(at.0.join("controls.ini"), "profile = classic\n").unwrap();
    let (mut menu, heard) = menu(&at, "");
    heard.take();
    menu.has_letters(*b"QBCDEFGHIJKLMNOPARSTUVZXYW");
    let told = heard.take();
    let [whole] = &told[..] else { panic!("once: {told:?}") };
    for line in ["move_up = Z", "move_left = Q", "cover = A, Mouse3", "aim_key = W"] {
        assert!(whole.lines().any(|l| l == line), "{line}: {whole}");
    }
    menu.has_letters(*b"QBCDEFGHIJKLMNOPARSTUVZXYW");
    assert!(heard.take().is_empty(), "the same one says nothing");
    let row = CONTROLS.iter().position(|m| m.key == "move_up").unwrap();
    assert_eq!(menu.key_text(row), "Z");
    // Either click is a key like another one while a key is waited for.
    menu.place.rebind = Some(CONTROLS.iter().position(|m| m.key == "jump").unwrap());
    menu.key(1);
    let told = heard.take().concat();
    assert!(told.contains("jump = Mouse1\n") && told.contains("move_up = Z\n"), "{told}");
    assert_eq!(menu.key_text(CONTROLS.iter().position(|m| m.key == "shoot_key").unwrap()), "X");
}

#[test]
fn a_key_is_bound_by_pressing_it() {
    let _one = one();
    let at = Folder::new("key");
    let (mut menu, heard) = menu(&at, "");
    i18n::set_language(Some("en"));
    let control = |key: &str| Item::Bind(CONTROLS.iter().position(|m| m.key == key).unwrap());
    every_row(&mut menu);
    go(&mut menu, control("horn"));
    menu.act(Act::Confirm);
    assert!(menu.waits_for_key());
    menu.key(b'N');
    assert!(!menu.waits_for_key() && entry(&menu).shown == "N", "{:?}", menu.place.note);
    assert!(heard.take().concat().contains("\nhorn = N\n"));
    // Escape leaves it, Delete leaves none; and the program's own keys are function keys nobody else has.
    for (vk, shown) in [(0x1B, "N"), (0x2E, "none")] {
        menu.act(Act::Confirm);
        menu.key(vk);
        assert_eq!(entry(&menu).shown, shown);
    }
    go(&mut menu, control("menu_key"));
    for (vk, shown) in [(0x2E, "F1"), (b'K', "F1"), (0x72, "F1"), (0x79, "F10")] {
        menu.act(Act::Confirm);
        menu.key(vk);
        assert_eq!(entry(&menu).shown, shown, "{vk:#x}");
    }
    assert_eq!(menu.functions().menu, 0x79);
}

#[test]
fn the_mouse_does_what_it_is_on() {
    let _one = one();
    let at = Folder::new("mouse");
    let (mut menu, heard) = menu(&at, "");
    i18n::set_language(Some("en"));
    let mut painter = Painter::default();
    let mut painted = |menu: &Menu| painter.menu(&menu.view(Live::default(), None), [2560, 1440], 1.0).unwrap().laid;
    let middle = |r: &leonida_menu::style::Rect| ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    // The second page, by its name; then its first slider or gauge, dragged to its end.
    let laid = painted(&menu);
    let (x, y) = middle(&laid.tabs[1]);
    assert!(menu.mouse(Mouse::Click, &laid, x, y));
    assert_eq!(menu.place.tab, 1);
    let laid = painted(&menu);
    let (row, value, r) = laid.choices[0];
    let (x, y) = middle(&r);
    menu.mouse(Mouse::Click, &laid, x, y);
    assert!(!heard.take().is_empty(), "entry {row}, value {value}");
    // The way out.
    let laid = painted(&menu);
    let (x, y) = middle(&laid.close.unwrap());
    menu.mouse(Mouse::Click, &laid, x, y);
    assert!(!menu.is_open());
}

#[test]
fn a_page_goes_back_to_its_defaults_and_the_rest_stays() {
    let _one = one();
    let at = Folder::new("page");
    let (mut menu, heard) = menu(&at, "upscaler_mode = performance\nframe_generation = 2x\ncolor_cine = 0.5\nwater_quality = high\n");
    menu.act(Act::ResetPage);
    assert!(menu.view(Live::default(), None).buttons.len() == 2 && heard.take().is_empty());
    menu.act(Act::Back);
    assert!(menu.is_open() && heard.take().is_empty());
    menu.act(Act::ResetPage);
    menu.act(Act::Confirm);
    let said = heard.take();
    assert!(said.contains(&"upscaler_mode = quality".to_owned()) && said.contains(&"frame_generation = off".to_owned()), "{said:?}");
    let [settings, ..] = files(&at);
    assert!(settings.contains("color_cine = 0.5") && settings.contains("water_quality = high") && settings.contains("upscaler_mode = default"), "{settings}");
}

/// A menu over `settings` with a card that keeps the sun's ray-traced shadows low, or with another.
fn menu_of_a_card(at: &Folder, settings: &str, low: bool) -> (Menu, Heard) {
    std::fs::write(at.0.join("settings.ini"), settings).unwrap();
    let heard = Heard(Default::default(), None, false, low);
    let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
    // (It speaks the player's language as it is made, and these tests read English.)
    i18n::set_language(Some("en"));
    heard.take();
    menu.open();
    menu.place.open = (0..FOLDS.len()).collect();
    (menu, heard)
}

/// F1 shows the player's choice, and beside it what runs: no more than low on a card that is lost above it. On another card not a word of it.
#[test]
fn f1_says_where_the_suns_ray_traced_shadows_stay_low() {
    let _one = one();
    let at = Folder::new("sun-low");
    let under = Some(("Stays at “Low” on this card".to_owned(), Tone::Warn));
    // (The picked row, and how often the card on the right gives the reason.)
    let told = |menu: &Menu| {
        let mut view = menu.view(Live::default(), None);
        let Entry::Setting(row) = view.entries.swap_remove(view.selected.unwrap()) else { panic!("a row") };
        let why = |(says, tone): &&(String, Tone)| *tone == Tone::Warn && says.contains("this kind of card (Radeon RX 6000)") && says.contains("“Low”");
        (row, view.detail.unwrap().status.iter().filter(why).count())
    };
    let sun = Item::of("rt_directional_shadows").unwrap();
    for (chosen, more) in [("ultra", true), ("high", true), ("medium", true), ("low", false), ("default", false)] {
        let (mut menu, _) = menu_of_a_card(&at, &format!("rt_directional_shadows = {chosen}\n"), true);
        go(&mut menu, sun);
        let (row, why) = told(&menu);
        assert_eq!((row.under == under, why), (more, 1), "{chosen}: {:?}", row.under);
        assert!(!row.idle, "it can be chosen ahead");
        let (mut other, _) = menu_of_a_card(&at, &format!("rt_directional_shadows = {chosen}\n"), false);
        go(&mut other, sun);
        let (elsewhere, why) = told(&other);
        assert_eq!((elsewhere.under == under, why), (false, 0), "{chosen} on another card");
        assert_eq!(elsewhere.shown, row.shown, "the choice is shown as it is");
    }
    // No other row has it.
    let (mut menu, _) = menu_of_a_card(&at, "rt_local_shadows = high\ndirectional_shadow_quality = high\n", true);
    for item in every_row(&mut menu).into_iter().filter(|item| *item != sun) {
        go(&mut menu, item);
        let (row, why) = told(&menu);
        assert_eq!((row.under == under, why), (false, 0), "{item:?}");
    }
}

/// What is chosen there is written as ever, and this engine is told it: what becomes of it is the engine's.
#[test]
fn a_choice_above_what_the_card_takes_is_kept() {
    let _one = one();
    let at = Folder::new("sun-kept");
    let (mut menu, heard) = menu_of_a_card(&at, "", true);
    menu.choose("rt_directional_shadows", "high");
    assert_eq!(heard.take(), ["rt_directional_shadows = high"]);
    assert_eq!(files(&at)[0].lines().filter(|line| line.starts_with("rt_directional_shadows")).collect::<Vec<_>>(), ["rt_directional_shadows = high"]);
}

/// (A text that is missing in a language would be the English one.)
#[test]
fn what_f1_says_of_the_suns_shadows_is_there_in_every_language() {
    let _one = one();
    let at = Folder::new("sun-languages");
    let (mut menu, _) = menu_of_a_card(&at, "rt_directional_shadows = high\n", true);
    go(&mut menu, Item::of("rt_directional_shadows").unwrap());
    let mut all = std::collections::BTreeSet::new();
    let tags: Vec<_> = i18n::languages().map(|(tag, _)| tag).collect();
    for tag in &tags {
        i18n::set_language(Some(tag));
        let low = i18n::text("menu.choice.low");
        let under = entry(&menu).under.unwrap().0;
        let status = menu.view(Live::default(), None).detail.unwrap().status;
        let long: Vec<_> = status.iter().filter(|(says, _)| says.contains("RX 6000")).collect();
        assert!(under.contains(low) && !under.contains("look.") && !under.contains('{'), "{tag}: {under}");
        assert!(long.len() == 1 && long[0].0.contains(low) && !long[0].0.contains('{'), "{tag}: {status:?}");
        // (As they stand in the file: with its own word for low in it an English sentence would pass for another.)
        for key in ["look.under.stays", "look.status.sun_low"] {
            assert!(all.insert(i18n::text(key)), "{tag} has no {key} of its own");
        }
    }
    assert!(tags.len() >= 6);
    i18n::set_language(Some("en"));
}

/// The words are the usual engine's: every one a row needs is in the catalogue, in every language.
#[test]
fn every_row_has_its_words_in_every_language() {
    let _one = one();
    let at = Folder::new("languages");
    let (mut menu, _) = menu(&at, "");
    let rows = every_row(&mut menu);
    for (tag, _) in i18n::languages() {
        i18n::set_language(Some(tag));
        for &item in &rows {
            go(&mut menu, item);
            let view = menu.view(Live::default(), None);
            let detail = view.detail.unwrap();
            for text in [&detail.title, &detail.text].into_iter().chain(detail.status.iter().map(|s| &s.0)).chain(detail.facts.iter().map(|f| &f.0)) {
                let key = ["look.", "setting.", "menu.", "online.", "controls."].iter().any(|start| text.starts_with(start) && !text.contains(' '));
                assert!(!key && !text.is_empty(), "{tag}: {item:?}: {text}");
            }
        }
    }
    i18n::set_language(Some("en"));
}

#[test]
fn the_performance_mode_gives_back_what_was_there() {
    let _one = one();
    let at = Folder::new("fast");
    let (mut menu, heard) = menu(&at, "upscaler_mode = quality\n");
    let item = Item::Start(STARTS.iter().position(|s| s.key == "graphics_preset").unwrap());
    menu.set_to(item, 1);
    assert_eq!(heard.take(), ["upscaler_mode = ultra performance", "texture_detail = 2 levels down"]);
    // The next start knows it is on, and what was there.
    let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
    menu.open();
    assert_eq!(menu.choices(item).unwrap().at, 1);
    heard.take();
    menu.set_to(item, 0);
    assert_eq!(heard.take(), ["upscaler_mode = quality", "texture_detail = full"]);
    let [settings, style, _] = files(&at);
    assert!(settings.contains("upscaler_mode = quality") && settings.contains("texture_detail = default"), "{settings}");
    assert!(!style.contains("performance"), "{style}");
}

#[test]
fn a_restart_is_asked_for_twice() {
    let _one = one();
    let at = Folder::new("restart");
    let (mut menu, heard) = menu(&at, "");
    go(&mut menu, Item::Own(Own::Restart));
    menu.act(Act::Confirm);
    menu.act(Act::Down);
    menu.act(Act::Up);
    menu.act(Act::Confirm);
    assert!(heard.take().is_empty(), "the one before was forgotten");
    menu.act(Act::Confirm);
    assert_eq!(heard.take(), ["restart false"]);
}

/// An engine for testing performance mode with a pinned option.
#[derive(Clone)]
struct HeardWithPin(Arc<Mutex<Vec<String>>>, Arc<Mutex<bool>>);

impl HeardWithPin {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(false)))
    }

    fn set_pinned(&self, pinned: bool) {
        *self.1.lock().unwrap() = pinned;
    }

    fn is_pinned(&self) -> bool {
        *self.1.lock().unwrap()
    }

    fn write(&self, what: String) {
        self.0.lock().unwrap().push(what);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

impl Engine for HeardWithPin {
    fn give(&self, key: &str, value: &str) -> Result<(), String> {
        self.write(format!("{key} = {value}"));
        Ok(())
    }

    fn own(&self, _key: &str) -> Option<f64> {
        None
    }

    fn fixed(&self, key: &str) -> Option<(String, &'static str)> {
        (self.is_pinned() && key == "upscaler_mode").then(|| ("ultra performance".into(), "LEONIDA_UPSCALER_MODE"))
    }

    fn row(&self, key: &str, value: &str) -> bool {
        self.write(format!("row {key} = {value}"));
        true
    }

    fn not_here(&self, _key: &str) -> Option<&'static str> {
        None
    }

    fn pad(&self, what: Pad, value: &str) -> bool {
        self.write(format!("pad {what:?} = {value}"));
        true
    }

    fn controls(&self, whole: &str) -> Result<(), String> {
        self.write(format!("controls {whole}"));
        Ok(())
    }

    fn prompts(&self, value: &str) -> Result<(), String> {
        self.write(format!("prompts = {value}"));
        Ok(())
    }

    fn functions(&self, _keys: Functions) {}

    fn trainer(&self, on: bool) {
        self.write(format!("trainer {on}"));
    }

    fn restart(&self, small: bool) {
        self.write(format!("restart {small}"));
    }

    fn runs(&self, _key: &str) -> Option<String> {
        None
    }

    fn before(&self, on: bool) {
        self.write(format!("before {on}"));
    }

    fn size(&self, of: f32) {
        self.write(format!("size {of}"));
    }

    fn large_card(&self) -> bool {
        true
    }

    fn screen(&self) -> Option<(u32, u32)> {
        Some((2560, 1440))
    }

    fn has_dlss(&self) -> bool {
        true
    }

    fn on_mac(&self) -> bool {
        false
    }

    fn small_console(&self) -> bool {
        false
    }
}

#[test]
fn performance_mode_keeps_a_pinned_option_s_old_value_for_later() {
    let _one = one();
    let at = Folder::new("performance-pinned");
    std::fs::write(at.0.join("settings.ini"), "upscaler_mode = quality\n").unwrap();
    let heard = HeardWithPin::new();
    let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
    heard.take();
    menu.open();

    let item = Item::Start(STARTS.iter().position(|s| s.key == "graphics_preset").unwrap());

    // Activate performance mode: upscaler_mode is backed up and set to ultra performance
    menu.set_to(item, 1);
    assert_eq!(heard.take(), ["upscaler_mode = ultra performance", "texture_detail = 2 levels down"]);
    let [settings, style, _] = files(&at);
    assert!(settings.contains("upscaler_mode = ultra performance"), "performance applied: {settings}");
    assert!(style.contains("performance_preset_backup_upscaler_mode = quality"), "backup saved: {style}");

    // Simulate that upscaler_mode becomes pinned by an environment variable
    heard.set_pinned(true);

    // Deactivate performance mode
    heard.take();
    menu.set_to(item, 0);
    let said = heard.take();

    // The pinned option is not applied: the pin says what runs
    assert!(!said.contains(&"upscaler_mode = quality".to_owned()), "pinned option should not be applied: {said:?}");

    // But its old value is written in settings.ini, so it is there once the pin is gone
    let [settings, style, _] = files(&at);
    assert!(settings.contains("upscaler_mode = quality"), "old value kept in settings.ini for after the pin: {settings}");
    assert!(!settings.contains("upscaler_mode = ultra performance"), "the performance value does not stay: {settings}");

    // The backup should be cleaned up
    assert!(!style.contains("performance_preset_backup_upscaler_mode"), "backup removed: {style}");
}
