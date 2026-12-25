//! A notice on the picture when the streaming budget the player asked for is too small for what the game streams.
//!
//! The title is then refused its loads by the ten thousand, asks for them again, and scenery and textures stay missing:
//! a player with a 24 GB card and a budget of 2 000 MB saw streets without buildings, and only the log said why. In plain
//! words, in the player's language: what is missing, and how to put the budget back. Once a run, in the world, in the
//! turn of the other notices ([`crate::fg_notice`]).

use std::sync::Mutex;

use leonida_core::i18n::{format, text};

use crate::rt_notice::{self, Watch};

/// Once a second, `taken` when another notice has the place. Whether this one is on the screen.
pub(crate) fn second(taken: bool) -> bool {
    static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
    rt_notice::turn(&WATCH, crate::pager::starving_budget(), taken, |mb| {
        let menu = crate::overlay::advisor::menu_key_name();
        lines(mb, by_command_line(std::env::args()), &menu, leonida_core::live::on())
    })
}

/// Whether the budget is the launcher's or the command line's (`--stream-budget`), which goes before the menu's: the menu
/// cannot put it back.
fn by_command_line(mut args: impl Iterator<Item = String>) -> bool {
    args.any(|a| a.strip_prefix("--stream-budget").is_some_and(|rest| rest.is_empty() || rest.starts_with('=')))
}

/// What is said of a budget of `mb` MB: the way back is through the settings menu, `menu` its key, in the words its rows
/// have, or through the launcher. `now`: what the menu changes is there at once.
fn lines(mb: u64, launcher: bool, menu: &str, now: bool) -> Vec<String> {
    let back = if launcher {
        text("notice.budget.launcher").to_owned()
    } else {
        let [page, row, value] = ["look.tab.advanced", "look.start.stream_budget.label", "menu.choice.auto"].map(text);
        let key = if now { "notice.budget.menu_now" } else { "notice.budget.menu" };
        format(key, &[&menu, &page, &row, &value])
    };
    vec![format("notice.budget.low", &[&mb]), back]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_back_is_where_the_budget_was_set() {
        let said = |args: &[&str]| by_command_line(args.iter().map(|a| (*a).to_owned()));
        assert!(said(&["leonida", "run", "--stream-budget", "2000"]) && said(&["--stream-budget=2000"]));
        assert!(!said(&["leonida", "run", "game.exe", "--card-budget", "8000"]) && !said(&["--stream-budgets"]));
        for now in [false, true] {
            let [what, back]: [String; 2] = lines(2000, false, "F6", now).try_into().unwrap();
            assert!(what.contains("2000"), "{what}");
            assert!(back.contains("F6") && back.contains(text("look.start.stream_budget.label")), "{back}");
            assert!(!back.contains('{') && !lines(2000, true, "F6", now)[1].contains("F6"));
        }
        // A game to start again is asked for only where it takes one.
        assert_ne!(lines(2000, false, "F6", true), lines(2000, false, "F6", false));
        assert_eq!(lines(2000, true, "F6", true), lines(2000, true, "F6", false), "the launcher's always does");
    }

    /// Each language has its own words, and with everything in its place they fit beside a 4:3 picture.
    #[test]
    fn every_line_is_there_in_every_language_and_fits() {
        rt_notice::tests::fit(&["notice.budget.low", "notice.budget.menu", "notice.budget.menu_now", "notice.budget.launcher"]);
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
            let all = std::fs::read_to_string(&file).unwrap();
            let line = |key: &str| {
                let at = all.find(&format!("\"{key}\": \"")).unwrap_or_else(|| panic!("{file:?}: {key}")) + key.len() + 5;
                all[at..at + all[at..].find('"').unwrap()].to_owned()
            };
            let said = line("notice.budget.menu")
                .replace("{0}", "F12")
                .replace("{1}", &line("look.tab.advanced"))
                .replace("{2}", &line("look.start.stream_budget.label"))
                .replace("{3}", &line("menu.choice.auto"));
            assert!(!said.contains('{') && crate::low_commit::columns(&said) <= 92, "{file:?}: {said}");
        }
    }
}
