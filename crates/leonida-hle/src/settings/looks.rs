//! The ready-made looks of the finished picture (`leonida_game::settings::LOOKS`):
//! one row at the head of the colours that gives the rows under it their
//! values together. A look is no setting of its own: the settings file has the
//! rows' values and nothing else, and the look shown is the one they make, or
//! "Custom" where they make none.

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

/// Whether the colour options are as `look` sets them. One the environment
/// fixes is not the look's to set, and a colour whose strength is off may be
/// any.
fn is_now(s: &State, look: Option<&Look>) -> bool {
    let of = |part: Color| s.opts.iter().find(|o| o.def.target == Target::Color(part));
    s.opts
        .iter()
        .filter(|o| is_of_look(o.def.target) && o.env.is_none())
        .all(|o| {
            let unseen = match o.def.target {
                Target::Color(part) => strength_of(part)
                    .and_then(of)
                    .is_some_and(|o| shown(o, wanted(look, o)) == Some(0.0)),
                _ => false,
            };
            unseen || shown(o, o.wanted) == shown(o, wanted(look, o))
        })
}

/// The look the picture has: 0 none, then those of [`LOOKS`]; none of them
/// where the player changed a row or made a look of their own.
pub(super) fn now(s: &State) -> Option<usize> {
    std::iter::once(None)
        .chain(LOOKS.iter().map(Some))
        .position(|look| is_now(s, look))
}

/// Every colour option set as the look `to` has it, counted as [`now`] counts:
/// at once, and written to the settings file.
pub(super) fn take(s: &mut State, to: usize) {
    let look = to.checked_sub(1).and_then(|i| LOOKS.get(i));
    let picks: Vec<(usize, Pick)> = s
        .opts
        .iter()
        .enumerate()
        .filter(|(_, o)| is_of_look(o.def.target) && o.env.is_none())
        .map(|(i, o)| (i, wanted(look, o)))
        .collect();
    menu::change_all(s, &picks);
}

/// The look, every colour and the brightness back to their defaults.
pub(super) fn reset(s: &mut State) {
    let picks: Vec<(usize, Pick)> = s
        .opts
        .iter()
        .enumerate()
        .filter(|(_, o)| {
            (is_of_look(o.def.target) || o.def.target == Target::Exposure) && o.env.is_none()
        })
        .map(|(i, _)| (i, None))
        .collect();
    menu::change_all(s, &picks);
}

/// The looks' names, "None" first.
pub(super) fn names() -> Vec<String> {
    let name = |key: &str| leonida_core::i18n::text(&format!("look.style.{key}.label")).to_owned();
    std::iter::once(name("none"))
        .chain(LOOKS.iter().map(|look| name(look.key)))
        .collect()
}

/// What the look `at` does to the picture, in a few words; none for "None".
pub(super) fn about(at: usize) -> Option<String> {
    let look = LOOKS.get(at.checked_sub(1)?)?;
    Some(leonida_core::i18n::text(&format!("look.style.{}.about", look.key)).to_owned())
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

    fn place(key: &str) -> usize {
        1 + LOOKS.iter().position(|l| l.key == key).expect("the look")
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
        let to = place("golden_film");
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
        for to in [place("cold_night"), 0] {
            take(&mut s, to);
            assert_eq!(now(&s), Some(to));
            assert_eq!(text(&s, "color_contrast"), None);
        }
    }

    #[test]
    fn the_picture_before_is_without_the_look_and_the_settings_stay() {
        let _one = alone();
        let mut s = state(None);
        take(&mut s, place("neon"));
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
        assert_eq!(now(&s), Some(place("neon")));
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
        take(&mut s, place("cold_night"));
        set(&mut s, "exposure", Some("-0.5"));
        set(&mut s, "motion_blur", Some("off"));
        let rows = look::rows(&look::tabs(&s)[0]);
        let row = rows
            .iter()
            .position(|&i| i == look::Item::LookReset)
            .expect("its row");
        look::select(&mut s, 0, row);
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(now(&s), Some(place("cold_night")), "asked first");
        look::act_on(&mut s, menu::CONFIRM);
        assert_eq!(
            (now(&s), text(&s, "exposure"), text(&s, "motion_blur")),
            (Some(0), None, Some("off"))
        );
        assert!(!leonida_gpu::color::active());
    }

    #[test]
    fn every_look_has_its_words() {
        let names = names();
        assert_eq!(names.len(), LOOKS.len() + 1);
        for (i, name) in names.iter().enumerate() {
            assert!(!name.starts_with("look."), "{name}");
            assert!(names[..i].iter().all(|n| n != name), "{name} twice");
            assert_eq!(about(i).is_some(), i > 0);
            assert!(about(i).is_none_or(|t| !t.starts_with("look.")), "{name}");
        }
    }
}
