//! The ready-made looks of the finished picture (`leonida_game::settings::LOOKS`):
//! one row at the head of the colours that gives the rows under it their
//! values together. A look is no setting of its own: the settings file has the
//! rows' values and nothing else, and the look shown is the one they make, or
//! "Custom" where they make none.
//!
//! # The player's own colours
//!
//! What a player made by hand is not lost to a press on the row: as it is left
//! for a look it is put aside in the menu's own file ([`OWN`]), and stands at
//! the end of the list from then on, in this run and the next ones. The last
//! [`KEPT`] are kept, so that a look tried and changed a little does not take
//! the place of the colours that were there before it.

use leonida_game::settings::{Color, LOOKS, Look, Target};

use super::choices;
use super::{Opt, Pick, State, menu};

/// Whether a look sets the option: every colour option is one of its values,
/// the brightness is not.
fn is_of_look(target: Target) -> bool {
    matches!(target, Target::Color(_))
}

/// The value `look` has for the option (none: no look, every option at its
/// default), as the file has it.
fn wanted(look: Option<&Look>, opt: &Opt) -> Pick {
    let (_, text) = look?.values.iter().find(|(key, _)| *key == opt.def.key)?;
    super::parse(opt.def, text)?
}

/// What an option shows with the pick `pick`.
fn shown(opt: &Opt, pick: Pick) -> Option<f64> {
    pick.map(|i| opt.def.choices[i].value)
        .or_else(|| choices::default_value(opt))
}

/// The option of a colour's strength: the colour shows nothing without it.
fn strength_of(part: Color) -> Option<Color> {
    match part {
        Color::TintHue => Some(Color::TintStrength),
        Color::ShadowHue | Color::LightHue => Some(Color::Split),
        _ => None,
    }
}

/// A pick for each option a look sets, by its place among the options.
type Colours = Vec<(usize, Pick)>;

/// The options a look sets now. One the environment fixes is not its to set.
fn colours(s: &State, pick: impl Fn(&Opt) -> Pick) -> Colours {
    s.opts
        .iter()
        .enumerate()
        .filter(|(_, o)| is_of_look(o.def.target) && o.env.is_none())
        .map(|(i, o)| (i, pick(o)))
        .collect()
}

/// Whether the picture has these colours. A colour whose strength is off may
/// be any.
fn is_now(s: &State, colours: &Colours) -> bool {
    let strength_there = |part: Color| {
        let of = strength_of(part)?;
        let (i, pick) = colours
            .iter()
            .find(|(i, _)| s.opts[*i].def.target == Target::Color(of))?;
        shown(&s.opts[*i], *pick)
    };
    colours.iter().all(|&(i, pick)| {
        let o = &s.opts[i];
        let unseen = match o.def.target {
            Target::Color(part) => strength_there(part) == Some(0.0),
            _ => false,
        };
        unseen || shown(o, o.wanted) == shown(o, pick)
    })
}

/// The look the picture has: 0 none, then those of [`LOOKS`]; none of them
/// where the player changed a row or made a look of their own.
pub(super) fn now(s: &State) -> Option<usize> {
    std::iter::once(None)
        .chain(LOOKS.iter().map(Some))
        .position(|look| is_now(s, &colours(s, |o| wanted(look, o))))
}

/// Where the menu's own file keeps the player's own colours: the options that
/// are not at their default, `key:value`, a space between two, and [`APART`]
/// between two sets, the last made first.
const OWN: &str = "own_colors";
const APART: char = '|';
/// How many sets of their own are kept.
const KEPT: usize = 2;

fn text_of(s: &State, colours: &Colours) -> String {
    let one = |&(i, pick): &(usize, Pick)| {
        let def = s.opts[i].def;
        Some(format!("{}:{}", def.key, def.choices[pick?].text))
    };
    colours.iter().filter_map(one).collect::<Vec<_>>().join(" ")
}

/// The sets of the player's own: the colours as they are where they are none
/// of the looks', then those kept.
fn own(s: &State) -> Vec<Colours> {
    let kept = menu::value(s, OWN).unwrap_or_default();
    let read = |text: &str| {
        colours(s, |o| {
            let value = text
                .split_whitespace()
                .filter_map(|v| v.split_once(':'))
                .find(|(key, _)| *key == o.def.key);
            value
                .and_then(|(_, value)| super::parse(o.def, value))
                .flatten()
        })
    };
    let mut sets: Vec<Colours> = kept
        .split(APART)
        .map(read)
        .filter(|set| set.iter().any(|(_, pick)| pick.is_some()))
        .collect();
    if now(s).is_none() && !sets.iter().any(|set| is_now(s, set)) {
        sets.insert(0, colours(s, |o| o.wanted));
    }
    sets.truncate(KEPT);
    sets
}

/// The row's place in its list: the look's, or, after them, that of the
/// player's own colours.
pub(super) fn place(s: &State) -> usize {
    now(s).unwrap_or_else(|| {
        let mine = own(s).iter().position(|set| is_now(s, set));
        LOOKS.len() + 1 + mine.unwrap_or(0)
    })
}

/// The player's own colours put aside, if the picture has some, as they are
/// about to be left (for a look, or for the settings of an import).
pub(super) fn keep(s: &mut State) {
    if now(s).is_some() {
        return;
    }
    let sets: Vec<String> = own(s).iter().map(|set| text_of(s, set)).collect();
    let text = sets.join(&format!(" {APART} "));
    if menu::value(s, OWN).as_deref() != Some(&text) {
        menu::set_value(s, OWN, Some(&text));
    }
}

/// Every colour option set as the list's `to` has it: at once, and written to
/// the settings file.
pub(super) fn take(s: &mut State, to: usize) {
    let picks = match to.checked_sub(LOOKS.len() + 1) {
        Some(mine) => match own(s).into_iter().nth(mine) {
            Some(set) => set,
            None => return,
        },
        None => {
            let look = to.checked_sub(1).and_then(|i| LOOKS.get(i));
            colours(s, |o| wanted(look, o))
        }
    };
    keep(s);
    menu::change_all(s, &picks);
}

/// The look, every colour and the brightness back to their defaults.
pub(super) fn reset(s: &mut State) {
    take(s, 0);
    let brightness = s
        .opts
        .iter()
        .position(|o| o.def.target == Target::Exposure && o.env.is_none());
    if let Some(o) = brightness {
        menu::change(s, o, None);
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

/// The list's names: "None", the looks, and the player's own colours where
/// there are some.
pub(super) fn names(s: &State) -> Vec<String> {
    (0..=LOOKS.len() + own(s).len())
        .map(|at| leonida_core::i18n::text(&format!("look.style.{}.label", key(at))).to_owned())
        .collect()
}

/// What the list's `at` does to the picture, in a few words; none for "None".
pub(super) fn about(at: usize) -> Option<&'static str> {
    let key = if at > LOOKS.len() { "custom" } else { key(at) };
    (at > 0)
        .then(|| leonida_core::i18n::lookup(&format!("look.style.{key}.about")))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::super::cards::tests::state;
    use super::super::look;
    use super::*;

    /// A look taken here is asked of the picture too, which the process has
    /// one of: one test at a time, from a picture as it is.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        for def in leonida_game::settings::SETTINGS
            .iter()
            .filter(|d| is_of_look(d.target))
        {
            super::super::ours(def.target, None);
        }
        one
    }

    fn set(s: &mut State, key: &str, text: Option<&str>) {
        let o = s
            .opts
            .iter()
            .position(|o| o.def.key == key)
            .expect("the option");
        let pick = text.map(|t| {
            s.opts[o]
                .def
                .choices
                .iter()
                .position(|c| c.text == t)
                .expect("a value")
        });
        menu::change(s, o, pick);
    }

    fn text(s: &State, key: &str) -> Option<&'static str> {
        let o = s
            .opts
            .iter()
            .find(|o| o.def.key == key)
            .expect("the option");
        o.wanted.map(|i| o.def.choices[i].text)
    }

    /// The tab that has the row `item`, and where it is there.
    fn row(s: &State, item: look::Item) -> (usize, usize) {
        let tabs = look::tabs(s);
        let places = tabs.iter().enumerate();
        let mut at = places.filter_map(|(tab, t)| Some((tab, look::rows(t).iter().position(|&i| i == item)?)));
        at.next().expect("its row")
    }

    /// The look's place in the list.
    fn at(key: &str) -> usize {
        1 + LOOKS.iter().position(|l| l.key == key).expect("the look")
    }

    /// The player's own colours go aside as a look is taken, and are there again at the end of the list.
    #[test]
    fn the_players_own_colours_come_back() {
        let _one = alone();
        let mut s = state(None);
        let (last, neon) = (LOOKS.len(), at("neon"));
        assert_eq!(
            (names(&s).len(), place(&s)),
            (last + 1, 0),
            "none of their own"
        );
        let mine = [
            ("color_saturation", "1.4"),
            ("color_warmth", "+0.2"),
            ("color_tint", "violet"),
            ("color_tint_strength", "0.2"),
            ("color_grain", "0.1"),
        ];
        for (key, value) in mine {
            set(&mut s, key, Some(value));
        }
        assert_eq!((names(&s).len(), place(&s)), (last + 2, last + 1));
        // One arrow to the left: a look, and theirs stay one arrow away.
        let (tab, style) = row(&s, look::Item::Look);
        look::select(&mut s, tab, style);
        look::act_on(&mut s, menu::LEFT);
        assert_eq!((now(&s), names(&s).len()), (Some(last), last + 2));
        take(&mut s, neon);
        assert_eq!(text(&s, "color_warmth"), None);
        take(&mut s, last + 1);
        assert_eq!((now(&s), place(&s)), (None, last + 1));
        for (key, value) in mine {
            assert_eq!(text(&s, key), Some(value), "{key}");
        }
        let theirs = s
            .opts
            .iter()
            .filter(|o| is_of_look(o.def.target) && o.wanted.is_some())
            .count();
        assert_eq!(theirs, mine.len(), "nothing of the look is left");
        // Back to the picture as the game makes it: they stay in the list.
        reset(&mut s);
        assert_eq!((now(&s), names(&s).len()), (Some(0), last + 2));
    }

    /// A look tried and changed by one row does not take the place of the colours made before it.
    #[test]
    fn the_last_two_of_their_own_are_kept() {
        let _one = alone();
        let mut s = state(None);
        let (last, neon) = (LOOKS.len(), at("neon"));
        set(&mut s, "color_contrast", Some("1.4"));
        take(&mut s, neon);
        set(&mut s, "color_grain", Some("0.2"));
        assert_eq!(
            (names(&s).len(), place(&s)),
            (last + 3, last + 1),
            "the new ones first"
        );
        take(&mut s, at("clean"));
        take(&mut s, last + 2);
        assert_eq!(
            (
                text(&s, "color_contrast"),
                text(&s, "color_grain"),
                place(&s)
            ),
            (Some("1.4"), None, last + 2)
        );
        take(&mut s, last + 1);
        assert_eq!(
            (text(&s, "color_grain"), text(&s, "color_split"), place(&s)),
            (Some("0.2"), Some("0.3"), last + 1)
        );
        // A third: the oldest goes.
        set(&mut s, "color_vignette", Some("0.5"));
        take(&mut s, 0);
        take(&mut s, last + 2);
        assert_eq!(
            (
                text(&s, "color_grain"),
                text(&s, "color_vignette"),
                names(&s).len()
            ),
            (Some("0.2"), None, last + 3)
        );
    }

    /// In the menu's file, for the next start.
    #[test]
    fn their_own_colours_are_there_at_the_next_start() {
        let _one = alone();
        let dir = std::env::temp_dir().join(format!("leonida-own-colours-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let fresh = || {
            let mut s = state(None);
            s.path = dir.join("settings.ini");
            s
        };
        let mut s = fresh();
        set(&mut s, "color_warmth", Some("-0.4"));
        set(&mut s, "color_light_tint", Some("rose"));
        set(&mut s, "color_split", Some("0.2"));
        take(&mut s, at("golden_film"));
        let mut next = fresh();
        let there = names(&next).len();
        take(&mut next, LOOKS.len() + 1);
        let got = [
            text(&next, "color_warmth"),
            text(&next, "color_light_tint"),
            text(&next, "color_split"),
        ];
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            (there, got),
            (LOOKS.len() + 2, [Some("-0.4"), Some("rose"), Some("0.2")])
        );
    }

    /// No value of a colour option breaks the line they are kept on.
    #[test]
    fn every_colour_value_can_be_kept() {
        for def in leonida_game::settings::SETTINGS
            .iter()
            .filter(|d| is_of_look(d.target))
        {
            for c in def.choices {
                assert!(
                    !c.text.contains([':', ' ', '=', APART]),
                    "{}: {}",
                    def.key,
                    c.text
                );
                assert!(super::super::parse(def, c.text).is_some());
            }
        }
    }

    #[test]
    fn a_look_sets_its_rows_and_is_known_by_them() {
        let _one = alone();
        let mut s = state(None);
        assert_eq!(now(&s), Some(0), "nothing set: no look");
        set(&mut s, "exposure", Some("+0.5"));
        for to in (1..=LOOKS.len()).rev().chain([0]) {
            take(&mut s, to);
            assert_eq!(now(&s), Some(to));
            for o in s
                .opts
                .iter()
                .filter(|o| matches!(o.def.target, Target::Color(_)))
            {
                let has = to
                    .checked_sub(1)
                    .and_then(|i| LOOKS[i].values.iter().find(|v| v.0 == o.def.key));
                assert_eq!(
                    o.wanted.map(|i| o.def.choices[i].text),
                    has.map(|v| v.1),
                    "{to}: {}",
                    o.def.key
                );
            }
            // The brightness is the player's.
            assert_eq!(text(&s, "exposure"), Some("+0.5"));
        }
    }

    #[test]
    fn a_row_changed_under_a_look_makes_it_the_players_own() {
        let _one = alone();
        let mut s = state(None);
        let to = at("golden_film");
        take(&mut s, to);
        set(&mut s, "color_saturation", Some("1.3"));
        assert_eq!(now(&s), None);
        // Its default written out is its default.
        set(&mut s, "color_saturation", Some("1.0"));
        assert_eq!(now(&s), Some(to));
        // A colour that nothing shows is no change.
        take(&mut s, 0);
        set(&mut s, "color_tint", Some("violet"));
        assert_eq!(now(&s), Some(0));
        set(&mut s, "color_tint_strength", Some("0.1"));
        assert_eq!(now(&s), None);
        // Taken again, a look sets every row anew.
        take(&mut s, to);
        assert_eq!(
            (
                now(&s),
                text(&s, "color_tint"),
                text(&s, "color_tint_strength")
            ),
            (Some(to), None, None)
        );
    }

    #[test]
    fn a_row_the_environment_fixes_is_left_out() {
        let _one = alone();
        let mut s = state(Some("color_contrast"));
        for to in [at("cold_night"), 0] {
            take(&mut s, to);
            assert_eq!(now(&s), Some(to));
            assert_eq!(text(&s, "color_contrast"), None);
        }
    }

    #[test]
    fn the_picture_before_is_without_the_look_and_the_settings_stay() {
        let _one = alone();
        let mut s = state(None);
        take(&mut s, at("neon"));
        assert!(leonida_gpu::color::active());
        let asked = leonida_gpu::color::Grade::current();
        leonida_gpu::color::show_before(true);
        let before = (
            leonida_gpu::color::active(),
            leonida_gpu::color::Grade::current().is_identity(),
        );
        leonida_gpu::color::show_before(false);
        assert_eq!(before, (false, true));
        assert_eq!(leonida_gpu::color::Grade::current(), asked);
        assert_eq!(now(&s), Some(at("neon")));
        take(&mut s, 0);
        assert!(
            !leonida_gpu::color::active(),
            "no look: nothing is drawn over the picture"
        );
    }

    #[test]
    fn the_reset_row_takes_two_presses_and_nothing_else_with_it() {
        let _one = alone();
        let mut s = state(None);
        take(&mut s, at("cold_night"));
        set(&mut s, "exposure", Some("-0.5"));
        set(&mut s, "motion_blur", Some("off"));
        let (tab, row) = row(&s, look::Item::LookReset);
        look::select(&mut s, tab, row);
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(now(&s), Some(at("cold_night")), "asked first");
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(
            (now(&s), text(&s, "exposure"), text(&s, "motion_blur")),
            (Some(0), None, Some("off"))
        );
        assert!(!leonida_gpu::color::active());
    }

    #[test]
    fn every_look_has_its_words() {
        let mut s = state(None);
        let _one = alone();
        for contrast in ["1.4", "1.3"] {
            set(&mut s, "color_contrast", Some(contrast));
            take(&mut s, 1);
        }
        let names = names(&s);
        assert_eq!(names.len(), LOOKS.len() + 3);
        for (i, name) in names.iter().enumerate() {
            assert!(!name.starts_with("look."), "{name}");
            assert!(names[..i].iter().all(|n| n != name), "{name} twice");
            assert_eq!(about(i).is_some(), i > 0, "{name}");
        }
    }
}
