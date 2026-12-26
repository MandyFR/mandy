//! The ready-made looks of the finished picture: one row that gives those under it their values together, as with the usual engine
//! (`crates/leonida-hle`, `settings/looks.rs`). The file has the rows' values and nothing else: the look shown is the one they make. Colours made by hand
//! are put aside in the menu's file as they are left, and stand at the end of the list from then on.
use leonida_core::i18n::{self, text as t};
use leonida_game::settings::{Color, LOOKS, Look, SETTINGS, Target};

use crate::menu::Menu;
use crate::rows::{Item, Own};

/// Where the menu's file keeps the player's own colours: those not at their default, `key:value`, a space between two and a `|` between two sets, the last
/// made first; and how many sets.
const OWN: &str = "own_colors";
const APART: char = '|';
const KEPT: usize = 2;

/// A choice for each option a look sets, by its place among the options.
type Colours = Vec<(usize, Option<usize>)>;

fn choice(o: usize, text: &str) -> Option<usize> {
    crate::files::choice(&SETTINGS[o], text).flatten()
}

fn of_look(look: Option<&Look>, o: usize) -> Option<usize> {
    let (_, text) = look?.values.iter().find(|(key, _)| *key == SETTINGS[o].key)?;
    choice(o, text)
}

/// The option of a colour's strength: the colour shows nothing without it.
fn strength_of(part: Color) -> Option<Color> {
    match part {
        Color::TintHue => Some(Color::TintStrength),
        Color::ShadowHue | Color::LightHue => Some(Color::Split),
        _ => None,
    }
}

/// What a place of the list is called in the texts.
fn key(at: usize) -> &'static str {
    match at.checked_sub(LOOKS.len() + 1) {
        Some(0) => "custom",
        Some(_) => "custom_before",
        None => at.checked_sub(1).map_or("none", |i| LOOKS[i].key),
    }
}

impl Menu {
    /// The options a look sets, but for what a variable fixes.
    fn colours(&self, pick: impl Fn(usize) -> Option<usize>) -> Colours {
        let of_a_look = |&(o, def): &(usize, &leonida_game::settings::Setting)| matches!(def.target, Target::Color(_)) && self.fixed(Item::Opt(o)).is_none();
        SETTINGS.iter().enumerate().filter(of_a_look).map(|(o, _)| (o, pick(o))).collect()
    }

    /// Whether the picture has these. A colour whose strength is nought may be any.
    fn has_colours(&self, these: &Colours) -> bool {
        let value = |o: usize, pick: Option<usize>| pick.map(|i| SETTINGS[o].choices[i].value).or_else(|| self.default_of(o));
        let unseen = |o: usize| {
            let Target::Color(part) = SETTINGS[o].target else { return false };
            let strength = strength_of(part).and_then(|of| these.iter().find(|(o, _)| SETTINGS[*o].target == Target::Color(of)));
            strength.is_some_and(|&(o, pick)| value(o, pick) == Some(0.0))
        };
        these.iter().all(|&(o, pick)| unseen(o) || value(o, self.picks[o]) == value(o, pick))
    }

    /// The look the picture has: 0 none; nothing where the colours are the player's own.
    fn look(&self) -> Option<usize> {
        std::iter::once(None).chain(LOOKS.iter().map(Some)).position(|look| self.has_colours(&self.colours(|o| of_look(look, o))))
    }

    /// The player's own sets: the colours as they are where no look has them, then those kept.
    fn own_colours(&self) -> Vec<Colours> {
        let read = |text: &str| self.colours(|o| text.split_whitespace().filter_map(|v| v.split_once(':')).find(|(key, _)| *key == SETTINGS[o].key).and_then(|(_, value)| choice(o, value)));
        let mut sets: Vec<Colours> = self.style.get(OWN).unwrap_or_default().split(APART).map(read).filter(|set| set.iter().any(|(_, pick)| pick.is_some())).collect();
        if self.look().is_none() && !sets.iter().any(|set| self.has_colours(set)) {
            sets.insert(0, self.colours(|o| self.picks[o]));
        }
        sets.truncate(KEPT);
        sets
    }

    /// The names of the row's list, and the one it has.
    pub(crate) fn looks(&self) -> (Vec<String>, usize) {
        let own = self.own_colours();
        let at = self.look().unwrap_or_else(|| LOOKS.len() + 1 + own.iter().position(|set| self.has_colours(set)).unwrap_or(0));
        ((0..=LOOKS.len() + own.len()).map(|at| t(&format!("look.style.{}.label", key(at))).to_owned()).collect(), at)
    }

    /// What the look does to the picture, in a few words; none for "None".
    pub(crate) fn about_look(&self) -> Option<&'static str> {
        let at = self.looks().1;
        let key = if at > LOOKS.len() { "custom" } else { key(at) };
        (at > 0).then(|| i18n::lookup(&format!("look.style.{key}.about"))).flatten()
    }

    /// The player's own colours are put aside as they are about to be left.
    pub(crate) fn keep_colours(&mut self) {
        if self.look().is_some() {
            return;
        }
        let one = |&(o, pick): &(usize, Option<usize>)| Some(format!("{}:{}", SETTINGS[o].key, SETTINGS[o].choices[pick?].text));
        let sets: Vec<String> = self.own_colours().iter().map(|set| set.iter().filter_map(one).collect::<Vec<_>>().join(" ")).collect();
        self.keep(OWN, Some(&sets.join(&format!(" {APART} "))));
    }

    /// Every colour as the list's `to` has it.
    pub(crate) fn take_look(&mut self, to: usize) {
        let picks = match to.checked_sub(LOOKS.len() + 1) {
            Some(mine) => self.own_colours().into_iter().nth(mine),
            None => Some(self.colours(|o| of_look(to.checked_sub(1).and_then(|i| LOOKS.get(i)), o))),
        };
        if let Some(picks) = picks {
            self.keep_colours();
            self.change(&picks);
        }
    }

    /// The look, every colour and the brightness back to their defaults.
    pub(crate) fn reset_look(&mut self) {
        self.take_look(0);
        let brightness = SETTINGS.iter().position(|def| def.target == Target::Exposure).filter(|&o| self.fixed(Item::Opt(o)).is_none());
        self.change(&brightness.map(|o| (o, None)).into_iter().collect::<Vec<_>>());
    }

    /// What is held for the picture without its look and colours: the key for it on the page that has them (C, LT on a pad), or Enter, A or the mouse on its
    /// row. Told again and again while the menu is open. Whether something is to be painted anew.
    pub fn held(&mut self, key: bool, confirm: bool, mouse: bool) -> bool {
        self.place.comparing &= mouse;
        let rows = self.tabs().get(self.place.tab).map_or_else(Vec::new, |tab| tab.rows());
        let free = self.is_open() && self.place.rebind.is_none() && self.place.review.is_none() && !self.place.ask_reset && self.place.choosing.is_none();
        let on = free && (self.place.comparing || rows.contains(&Item::Own(Own::Compare)) && (key || confirm && self.picked() == Some(Item::Own(Own::Compare))));
        self.shows_before(on)
    }

    /// Whether it changed.
    pub(crate) fn shows_before(&mut self, on: bool) -> bool {
        let changed = std::mem::replace(&mut self.place.before, on) != on;
        if changed {
            self.engine.before(on);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Folder;
    use crate::menu::Act;
    use crate::tests::Heard;

    fn at(key: &str) -> usize {
        1 + LOOKS.iter().position(|l| l.key == key).expect("the look")
    }

    fn text(menu: &Menu, key: &str) -> Option<&'static str> {
        let o = Menu::option(key).unwrap();
        menu.picks[o].map(|i| SETTINGS[o].choices[i].text)
    }

    #[test]
    fn a_look_sets_every_colour_and_the_players_own_come_back() {
        let _one = crate::tests::one();
        let folder = Folder::new("looks");
        let heard = Heard::default();
        let mut menu = Menu::new(&folder.0, folder.0.join("controls.ini"), Box::new(heard.clone()));
        menu.open();
        assert_eq!((menu.looks().0.len(), menu.looks().1), (LOOKS.len() + 1, 0));
        let mine = [("color_saturation", "1.4"), ("color_warmth", "+0.2"), ("color_tint", "violet"), ("color_tint_strength", "0.2"), ("color_grain", "0.1")];
        for (key, value) in mine {
            menu.choose(key, value);
        }
        assert_eq!((menu.looks().0.len(), menu.looks().1), (LOOKS.len() + 2, LOOKS.len() + 1));
        heard.take();
        menu.take_look(at("neon"));
        assert_eq!((menu.looks().1, text(&menu, "color_warmth"), menu.looks().0.len()), (at("neon"), None, LOOKS.len() + 2));
        let said = heard.take();
        for (key, value) in LOOKS[at("neon") - 1].values {
            assert!(said.contains(&format!("{key} = {value}")), "{key}: {said:?}");
        }
        // The next start knows them too.
        let mut menu = Menu::new(&folder.0, folder.0.join("controls.ini"), Box::new(heard.clone()));
        menu.open();
        assert_eq!(menu.looks().1, at("neon"));
        menu.take_look(LOOKS.len() + 1);
        for (key, value) in mine {
            assert_eq!(text(&menu, key), Some(value), "{key}");
        }
        menu.choose("exposure", "+0.5");
        menu.reset_look();
        assert_eq!((menu.looks().1, text(&menu, "exposure"), menu.looks().0.len()), (0, None, LOOKS.len() + 2));
    }

    #[test]
    fn the_picture_before_is_there_only_while_it_is_held() {
        let _one = crate::tests::one();
        let folder = Folder::new("compare");
        let heard = Heard::default();
        let mut menu = Menu::new(&folder.0, folder.0.join("controls.ini"), Box::new(heard.clone()));
        menu.open();
        heard.take();
        assert!(!menu.held(true, true, false), "the first page has no colours");
        [Act::NextPage, Act::NextPage].into_iter().for_each(|act| menu.act(act));
        assert!(menu.held(true, false, false) && !menu.held(true, false, false) && menu.held(false, true, false), "Enter is another row's");
        menu.act(Act::Down);
        assert_eq!(menu.picked(), Some(Item::Own(Own::Compare)));
        assert!(menu.held(false, true, false));
        menu.close();
        assert_eq!(heard.take(), ["before true", "before false", "before true", "before false"]);
    }
}
