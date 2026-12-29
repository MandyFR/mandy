//! What suits this PC, offered and never applied unasked: the usual engine's table (its source, read as it stands: `build.rs`), shown and taken here.
use leonida_core::i18n::{self, text as t};
use leonida_game::settings::SETTINGS;
use leonida_game::tune::{self, Ask, Lever, Stop, Tuner, Verdict};
use leonida_menu::settings::{ButtonKind, Control, Detail, Device, Entry, Hit, MenuView, Setting, Tone};

use crate::hwinfo::{self, Hardware};
use crate::menu::{Act, Menu, Mouse};
use crate::rows::{Item, Own};
use crate::usual::{STARTS, vk_name};
use crate::does;

mod taken {
    #![allow(clippy::all, dead_code, reason = "another crate's source")]
    use leonida_game::settings::SETTINGS;

    use crate::hwinfo::{Hardware, Os, Vendor};

    include!(concat!(env!("OUT_DIR"), "/recommend.rs"));
}

/// The source above asks for two things of the rest of its crate by these names.
fn parse(def: &leonida_game::settings::Setting, text: &str) -> Option<Option<usize>> {
    crate::files::choice(def, text)
}

mod look {
    use crate::usual::{FOLDS, LAYOUT};

    /// The page a row is on, by its key.
    pub(super) fn page_of(key: &str) -> Option<&'static str> {
        let has = |keys: &[&str]| {
            let kept = |k: &str| k.strip_prefix('>').and_then(|name| FOLDS.iter().find(|f| f.0 == name));
            keys.iter().any(|&k| k == key || kept(k).is_some_and(|f| f.2.contains(&key)))
        };
        LAYOUT.iter().find(|(_, sections)| sections.iter().any(|(_, keys)| has(keys))).map(|tab| tab.0)
    }
}

use taken::{Advice, Compared, Guard, Line, Place, Proposal, changes, hardware_line, propose};

/// In the menu's file: the player's answer, which the launcher asks a new install for once.
const ANSWER: &str = "recommend_prompt";

/// What would change, and where the cursor is.
pub(crate) struct Review {
    pc: String,
    changes: Vec<Compared>,
    advice: Vec<Advice>,
    picked: usize,
    button: usize,
    /// What a measuring in the game said, in the place of the table's reasons.
    answer: Option<tune::Answer>,
    /// The minutes one would take; none: it is not offered.
    minutes: Option<u32>,
    /// There is something to bring back.
    undo: bool,
}

/// What is measured in the game, and how each value of the menu's is said to this engine.
pub struct Measuring {
    pub tuner: Tuner,
    /// The player's key for the menu.
    pub key: String,
    /// By an option and its value: this engine's settings and their words.
    words: Vec<(&'static str, &'static str, Vec<Said>)>,
    /// The same for what the player has.
    own: Vec<(&'static str, Vec<Said>)>,
}

type Said = (&'static str, &'static str);

impl Measuring {
    /// This engine's settings and their words for these values, and of the other options of the run for the player's.
    pub fn words(&self, values: &[(&'static str, &'static str)]) -> Vec<Said> {
        let of = |key: &str| values.iter().find(|v| v.0 == key).and_then(|v| self.words.iter().find(|w| (w.0, w.1) == *v));
        self.own.iter().flat_map(|(key, own)| of(key).map_or(own, |w| &w.2)).copied().collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Button {
    Apply,
    Measure,
    Undo,
    Cancel,
    Close,
}

impl Review {
    fn buttons(&self) -> Vec<Button> {
        let applies = self.changes.iter().any(Compared::applies);
        let all = [(Button::Apply, applies), (Button::Measure, self.minutes.is_some()), (Button::Undo, self.undo), (Button::Cancel, applies), (Button::Close, !applies)];
        all.into_iter().filter(|b| b.1).map(|b| b.0).collect()
    }

    /// The cursor begins on the button that changes nothing.
    fn rests(mut self) -> Review {
        self.button = self.buttons().iter().position(|b| matches!(b, Button::Cancel | Button::Close)).unwrap_or(0);
        self
    }

    fn pick(&mut self, by: i64) -> bool {
        let to = (self.picked as i64 + by).clamp(0, self.changes.len().saturating_sub(1) as i64) as usize;
        std::mem::replace(&mut self.picked, to) != to
    }
}

/// The row a line is about.
fn row(place: Place, key: &str) -> Option<Item> {
    match (place, key) {
        (Place::Menu, "console") => Some(Item::Own(Own::Console)),
        (Place::Menu, key) => STARTS.iter().position(|s| s.key == key).map(Item::Start),
        (Place::Settings, key) => Menu::option(key).map(Item::Opt),
    }
}

/// A value as the rows show it.
fn shown(place: Place, key: &str, value: &str) -> String {
    let usual = || t("menu.value.default").to_owned();
    match (place, value) {
        (Place::Menu, "series-s") => "Xbox Series S".to_owned(),
        (Place::Menu, "series-x") => "Xbox Series X".to_owned(),
        (Place::Menu, "default" | "") => usual(),
        (Place::Menu, on) if key == "ray_tracing" => t(if on == "0" { "menu.choice.off" } else { "menu.choice.on" }).to_owned(),
        (Place::Menu, mb) => format!("{mb} MB"),
        (Place::Settings, _) => match SETTINGS.iter().find(|s| s.key == key).and_then(|def| Some((def, parse(def, value)?))) {
            Some((_, None)) => usual(),
            Some((def, Some(i))) => crate::choices::name_of(def, i),
            None => value.to_owned(),
        },
    }
}

impl Menu {
    /// Shows it over the menu.
    pub(crate) fn recommend(&mut self) {
        static PC: std::sync::OnceLock<Hardware> = std::sync::OnceLock::new();
        self.review(PC.get_or_init(hwinfo::detect));
        let (minutes, undo) = (tune::offered().then(|| tune::length(&self.levers())), self.style.get(tune::UNDO_KEY).is_some());
        self.place.review = self.place.review.take().map(|review| Review { minutes, undo, ..review }.rests());
    }

    /// What can be tried while the game runs.
    fn levers(&self) -> Vec<Lever> {
        let lever = |key| {
            let o = Menu::option(key)?;
            let item = Item::Opt(o);
            if !item.is_there() || self.fixed(item).is_some() || self.waits_for_start(item) != Some(false) {
                return None;
            }
            let wanted = self.picks[o].map(|i| &SETTINGS[o].choices[i]);
            Lever::of(key, wanted.map(|c| c.text), wanted.map(|c| c.value).or_else(|| self.default_of(o))?)
        };
        tune::keys().filter_map(lever).collect()
    }

    /// What this engine is told for a choice of an option; none: it cannot have it.
    fn words(&self, o: usize, pick: Option<usize>) -> Option<Vec<Said>> {
        let def = &SETTINGS[o];
        does::settings_of(does::of_option(def.key), def.key).into_iter().map(|(key, r#as)| Some((key, does::told(def, r#as, key, pick, self.instead(o))?))).collect()
    }

    /// The run in the game: the menu closes for it. An error: the key of why there is none.
    fn measure(&mut self) -> Result<(), &'static str> {
        let cap = self.engine.can_measure().ok_or("tune.not_now")?;
        let levers = self.levers();
        if levers.is_empty() {
            return Err("tune.nothing_to_try");
        }
        let (mut words, mut own) = (Vec::new(), Vec::new());
        for lever in &levers {
            let Some(o) = Menu::option(lever.key) else { continue };
            own.extend(self.words(o, self.picks[o]).map(|said| (lever.key, said)));
            let said = |value: &'static str| Some((lever.key, value, self.words(o, parse(&SETTINGS[o], value)?)?));
            words.extend(lever.rungs.iter().filter_map(|rung| said(rung.value)));
        }
        let run = Measuring { tuner: Tuner::new(Ask { levers, cap }), key: vk_name(self.controls.functions().menu), words, own };
        self.close();
        self.engine.measure(run);
        Ok(())
    }

    /// What the run came to: shown as the table's proposal is, and nothing is changed yet.
    pub fn measured(&mut self, levers: &[Lever], end: &Result<Verdict, Stop>) {
        let off = Menu::option("frame_generation").is_some_and(|o| self.picks[o].is_none_or(|i| SETTINGS[o].choices[i].value == 0.0));
        let answer = tune::said(levers, end, off);
        let changes = answer.changes.iter().map(|c| {
            let line = Line { place: Place::Settings, key: c.key, value: c.value, guard: Guard::Always, why: "tune.about", source: "measured in the game" };
            let from = Some(self.has_now(line.place, line.key)).filter(|from| !from.is_empty()).unwrap_or_else(|| "default".into());
            Compared { line, from, change: true, fixed: None }
        });
        let review = Review { pc: String::new(), changes: changes.collect(), advice: Vec::new(), picked: 0, button: 0, answer: Some(answer), minutes: None, undo: false };
        self.place.review = Some(review.rests());
    }

    /// One option has a value from now on, as its row would give it. False: there is no such option or value.
    fn given(&mut self, place: Place, key: &str, value: &str) -> bool {
        let Some(item) = row(place, key) else { return false };
        let raw = match item {
            Item::Opt(o) => parse(&SETTINGS[o], value).map(|pick| pick.map_or(0, |i| i + 1)),
            Item::Start(i) => STARTS[i].values.iter().position(|(v, _)| *v == if value == "default" { "" } else { value }),
            _ => Some(usize::from(value != "series-s")),
        };
        raw.map(|raw| self.set_raw(item, raw)).is_some()
    }

    /// Brings back what was before the last time something was applied. How many.
    fn undoes(&mut self) -> usize {
        let Some(before) = self.style.get(tune::UNDO_KEY).map(str::to_owned) else { return 0 };
        self.keep(tune::UNDO_KEY, None);
        let place = |file: &str| [Place::Settings, Place::Menu].into_iter().find(|p| p.file() == file);
        tune::undo_of(&before).into_iter().filter(|&(file, key, value)| place(file).is_some_and(|place| self.given(place, key, value))).count()
    }

    /// (The driver's room for shaders is not looked at: this engine asks the driver for it by itself.)
    fn review(&mut self, pc: &Hardware) {
        let Proposal { advice, .. } = propose(pc, None, false);
        let mut list = changes(&propose(pc, None, false), &|place, key| self.has_now(place, key));
        for c in &mut list {
            let item = row(c.line.place, c.line.key);
            c.fixed = item.and_then(|item| self.fixed(item)).map(|(_, variable)| variable.to_owned());
            // (What this engine has nothing for is not offered as if it did something.)
            if c.fixed.is_none() && !item.is_some_and(Item::is_there) {
                c.change = false;
            }
        }
        list.retain(|c| c.change || c.fixed.is_some());
        let review = Review { pc: hardware_line(pc), changes: list, advice, picked: 0, button: 0, answer: None, minutes: None, undo: false }.rests();
        let all: Vec<_> = review.changes.iter().map(|c| format!("{} = {} (now {})", c.line.key, c.line.value, c.from)).collect();
        tracing::info!("menu: recommended for {}: {}", review.pc, all.join(", "));
        self.place.review = Some(review);
    }

    fn has_now(&self, place: Place, key: &str) -> String {
        match (place, key) {
            (Place::Settings, key) => Menu::option(key).and_then(|o| self.picks[o].map(|i| SETTINGS[o].choices[i].text.to_owned())).unwrap_or_default(),
            (Place::Menu, "console") => if self.console() == 0 { "series-s" } else { "series-x" }.to_owned(),
            (Place::Menu, key) => self.style.get(key).unwrap_or_default().to_owned(),
        }
    }

    /// The answer. The menu stays open either way.
    fn answered(&mut self, with: Button) {
        let Some(review) = self.place.review.take() else { return };
        match with {
            Button::Cancel | Button::Close => {}
            Button::Measure => {
                if let Err(why) = self.measure() {
                    self.place.note = Some(t(why).to_owned());
                }
            }
            Button::Undo => {
                let n = self.undoes();
                self.place.note = Some(i18n::format("tune.undone", &[&n]));
            }
            Button::Apply => {
                let applied: Vec<_> = review.changes.iter().filter(|c| c.applies()).filter(|c| self.given(c.line.place, c.line.key, c.line.value)).collect();
                if !applied.is_empty() {
                    let before = tune::undo_text(applied.iter().map(|c| (c.line.place.file(), c.line.key, c.from.as_str())));
                    self.keep(tune::UNDO_KEY, Some(&before));
                }
                let n = applied.len();
                self.keep(ANSWER, Some("done"));
                self.place.note = Some(i18n::format("recommend.applied", &[&n]));
            }
        }
    }

    /// A press while it is shown. False: it is not.
    pub(crate) fn review_act(&mut self, act: Act) -> bool {
        let Some(review) = &mut self.place.review else { return false };
        let buttons = review.buttons();
        let n = buttons.len();
        match act {
            Act::Left => review.button = (review.button + n - 1) % n,
            Act::Right => review.button = (review.button + 1) % n,
            Act::Up => _ = review.pick(-1),
            Act::Down => _ = review.pick(1),
            Act::Confirm => {
                let with = buttons[review.button.min(n - 1)];
                self.answered(with);
            }
            Act::Back => self.answered(Button::Cancel),
            _ => {}
        }
        true
    }

    /// The mouse over it, `on` what it is on. Whether something is to be painted anew; none: it is not shown.
    pub(crate) fn review_mouse(&mut self, what: Mouse, on: Option<Hit>) -> Option<bool> {
        let review = self.place.review.as_mut()?;
        Some(match (what, on) {
            (Mouse::Click, Some(Hit::Button(b))) => {
                if let Some(&with) = review.buttons().get(b) {
                    self.answered(with);
                }
                true
            }
            (Mouse::Click, Some(Hit::Close)) => {
                self.answered(Button::Cancel);
                true
            }
            (Mouse::Click, Some(Hit::Entry(e) | Hit::Choice { entry: e, .. } | Hit::Slide { entry: e, .. } | Hit::Step { entry: e, .. })) => {
                // (The first entry is the heading.)
                let to = e.checked_sub(1).filter(|&i| i < review.changes.len());
                to.is_some_and(|to| std::mem::replace(&mut review.picked, to) != to)
            }
            (Mouse::Wheel(n), _) => review.pick(-i64::from(n)),
            _ => false,
        })
    }

    /// It as it is to be painted: a card for each change with what it is and what it would be, the reason beside it, and the answers below.
    pub(crate) fn review_view(&self) -> Option<MenuView> {
        let review = self.place.review.as_ref()?;
        let name = |c: &Compared| row(c.line.place, c.line.key).map_or_else(|| c.line.key.to_owned(), |item| crate::view::label(self, item));
        let mut entries = vec![Entry::Group(t("recommend.changes").to_owned(), String::new())];
        for c in &review.changes {
            let [from, to] = [&*c.from, c.line.value].map(|value| shown(c.line.place, c.line.key, value));
            let control = if c.fixed.is_some() { Control::Info } else { Control::Choice };
            entries.push(Entry::Setting(Setting { label: name(c), shown: to.clone(), values: vec![from, to], chosen: Some(1), control, ..Default::default() }));
        }
        let answer = review.answer.as_ref();
        let measured = answer.into_iter().flat_map(|a| a.lines.iter().cloned());
        let about = [review.minutes.map(|n| i18n::format("tune.about", &[&n])), review.undo.then(|| t("tune.undo.about").to_owned())];
        let advice = measured.chain(review.advice.iter().map(|a| a.text())).chain(about.into_iter().flatten()).map(|text| (text, Tone::Info));
        let picked = review.changes.get(review.picked);
        let mut status: Vec<_> = picked.and_then(|c| c.fixed.as_ref()).map(|by| (i18n::format("recommend.fixed", &[by]), Tone::Warn)).into_iter().collect();
        status.extend(advice);
        let said = |usual: &str| answer.map_or_else(|| t(usual).to_owned(), |a| a.title.clone());
        let why = |c: &Compared| answer.and_then(|a| a.changes.get(review.picked)).map_or_else(|| t(c.line.why).to_owned(), |c| c.why.clone());
        let (title, text) = picked.map_or_else(|| (t("recommend.title").to_owned(), said("recommend.none")), |c| (name(c), why(c)));
        let button = |b: &Button| match b {
            Button::Apply => (t("recommend.button.apply").to_owned(), ButtonKind::Primary),
            Button::Measure => (t("tune.button.measure").to_owned(), ButtonKind::Ghost),
            Button::Undo => (t("tune.button.undo").to_owned(), ButtonKind::Ghost),
            Button::Cancel => (t("recommend.button.cancel").to_owned(), ButtonKind::Ghost),
            Button::Close => (t("recommend.button.close").to_owned(), ButtonKind::Ghost),
        };
        Some(MenuView {
            pages: vec![t("recommend.title").to_owned()],
            heading: Some((said("recommend.ask"), review.pc.clone())),
            entries,
            selected: picked.map(|_| review.picked + 1),
            buttons: review.buttons().iter().map(button).collect(),
            button: Some(review.button),
            device: if self.place.pad { Device::Pad } else { Device::Keyboard },
            lang: leonida_menu::i18n::Lang::En,
            detail: Some(Detail { title, text, status, ..Detail::default() }),
            opacity: Some(self.opacity()),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Folder;
    use crate::hwinfo::{Os, Vendor};
    use crate::tests::Heard;

    fn pc(gpu: &str, vendor: Vendor, vram_mb: u64) -> Hardware {
        Hardware { gpu: gpu.into(), vendor, vram_mb, ram_gb: 32, threads: 16, os: Os::Windows11, display: None }
    }

    /// D3DMetal calls every Mac's card "AMD Compatibility Mode", which is none of the cards the table knows.
    #[test]
    fn a_mac_is_offered_what_was_measured_on_one() {
        let _one = crate::tests::one();
        let at = Folder::new("recommend-mac");
        std::fs::write(at.0.join("settings.ini"), "resolution = 3840x2160\nupscaler_mode = quality\nframe_generation = 4x\n").unwrap();
        let heard = Heard::on_a_mac((3456, 2234));
        let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
        menu.open();
        let mac = Hardware { os: Os::Mac, ..pc("AMD Compatibility Mode", Vendor::Amd, 28753) };
        let display = |width, height| Some(crate::hwinfo::Display { width, height, refresh_hz: 0, hdr: false });
        // On its own screen the size that fills it, which was the faster one too; beside it the one of a PC's screen.
        for (display, size) in [(display(3456, 2234), "2304x1440"), (display(3840, 2160), "2560x1440")] {
            menu.review(&Hardware { display, ..mac.clone() });
            assert_eq!(menu.place.review.as_ref().unwrap().changes[0].line.value, size);
        }
        menu.review(&mac);
        let review = menu.place.review.as_ref().unwrap();
        let lines: Vec<_> = review.changes.iter().map(|c| (c.line.key, c.line.value)).collect();
        assert_eq!(lines, [("resolution", "2560x1440"), ("upscaler", "dlss"), ("upscaler_mode", "performance")], "what the player generates stays");
        assert!(review.advice.is_empty() && !review.pc.contains("AMD"), "{}", review.pc);
        Menu::new(&at.0, at.0.join("controls.ini"), Box::new(Heard::default()));
    }

    #[test]
    fn it_is_offered_and_taken_only_on_a_yes() {
        let _one = crate::tests::one();
        let at = Folder::new("recommend");
        std::fs::write(at.0.join("settings.ini"), "resolution = 3840x2160\n").unwrap();
        std::fs::write(at.0.join("menu_style.ini"), "console = series-x\nstream_budget = 5000\n").unwrap();
        let heard = Heard::default();
        let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(heard.clone()));
        heard.take();
        i18n::set_language(Some("en"));
        menu.open();
        let laptop = pc("NVIDIA GeForce RTX 4070 Laptop GPU", Vendor::Nvidia, 8 * 1024 - 100);
        let files = || ["settings.ini", "menu_style.ini"].map(|name| std::fs::read_to_string(at.0.join(name)).unwrap());
        let before = files();
        menu.review(&laptop);
        let view = menu.view(Default::default(), None);
        assert_eq!((view.entries.len(), view.buttons.len(), view.button), (1 + 4, 2, Some(1)), "{:?}", view.entries);
        // Enter is on the button that changes nothing; Escape is a no as well, and leaves the menu open.
        for act in [Act::Confirm, Act::Back] {
            menu.review(&laptop);
            menu.act(act);
            assert!(menu.is_open() && menu.place.review.is_none() && files() == before && heard.take().is_empty());
        }
        menu.review(&laptop);
        [Act::Down, Act::Left, Act::Confirm].into_iter().for_each(|act| menu.act(act));
        let said = heard.take();
        for word in ["resolution = 1920x1080", "upscaler_mode = quality"] {
            assert!(said.iter().any(|s| s == word), "{word}: {said:?}");
        }
        let [settings, style] = files();
        assert!(settings.contains("resolution = 1920x1080") && settings.contains("upscaler_mode = quality"));
        let before = "settings.ini/resolution=3840x2160; settings.ini/upscaler_mode=default";
        assert!(style.contains("console = series-s") && style.contains("recommend_prompt = done") && style.contains(before) && !style.contains("stream_budget ="), "{style}");
        // Nothing is left to do then.
        menu.review(&laptop);
        assert_eq!((menu.view(Default::default(), None).buttons.len(), menu.place.review.as_ref().unwrap().changes.len()), (1, 0));
        // The way back, once.
        menu.answered(Button::Undo);
        let [settings, style] = files();
        assert!(settings.contains("resolution = 3840x2160") && settings.contains("upscaler_mode = default"), "{settings}");
        assert!(style.contains("console = series-x") && style.contains("stream_budget = 5000") && !style.contains(tune::UNDO_KEY), "{style}");
        assert_eq!(menu.undoes(), 0);
    }

    /// What is tried is said in this engine's words, and what is not tried is the player's.
    #[test]
    fn a_measuring_has_the_words_of_this_engine_and_writes_nothing() {
        let _one = crate::tests::one();
        let at = Folder::new("measure");
        std::fs::write(at.0.join("settings.ini"), "upscaler_mode = quality\n").unwrap();
        let mut menu = Menu::new(&at.0, at.0.join("controls.ini"), Box::new(Heard::default()));
        i18n::set_language(Some("en"));
        let levers = menu.levers();
        let mode = levers.iter().find(|l| l.key == "upscaler_mode").unwrap();
        assert!(mode.chosen && mode.rungs[mode.own].value == "quality", "{levers:?}");
        // The game does not run here: it is said why, and the menu stays open.
        menu.open();
        menu.review(&pc("NVIDIA GeForce RTX 4070", Vendor::Nvidia, 12 * 1024));
        menu.answered(Button::Measure);
        assert_eq!((menu.place.note.as_deref(), menu.is_open()), (Some(t("tune.not_now")), true));
        let o = Menu::option("upscaler_mode").unwrap();
        let words = |value| ("upscaler_mode", value, menu.words(o, parse(&SETTINGS[o], value).unwrap()).unwrap());
        let run = Measuring { tuner: Tuner::new(Ask { levers: levers.clone(), cap: None }), key: "F1".into(), words: vec![words("performance")], own: vec![("upscaler_mode", words("quality").2)] };
        assert_eq!(run.words(&[("upscaler_mode", "performance")]), [("upscaler_mode", "performance")]);
        assert_eq!(run.words(&[]), [("upscaler_mode", "quality")]);
        // The answer is shown with its figures, and taken on a yes alone.
        let mut pick: Vec<usize> = levers.iter().map(|l| l.own).collect();
        let i = levers.iter().position(|l| l.key == "upscaler_mode").unwrap();
        pick[i] = mode.rungs.len() - 1;
        let rate = |fps| Some(tune::Rate { fps, low: fps / 2.0 });
        menu.measured(&levers, &Ok(Verdict::made(tune::Outcome::Faster, pick, rate(40.0), rate(62.0))));
        let view = menu.review_view().unwrap();
        assert_eq!((view.entries.len(), view.buttons.len(), view.button), (2, 2, Some(1)));
        let detail = view.detail.unwrap();
        assert!(detail.status.iter().any(|(text, _)| text.contains("40") && text.contains("62")) && detail.text.contains(t("tune.why.chosen")), "{detail:?}");
        let file = || std::fs::read_to_string(at.0.join("settings.ini")).unwrap();
        assert!(file().contains("upscaler_mode = quality"));
        menu.answered(Button::Apply);
        assert!(file().contains("upscaler_mode = performance"));
    }
}
