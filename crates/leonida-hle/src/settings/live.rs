//! The start options (`super::extra::STARTS`) that follow F1 while the title runs.
//!
//! The menu keeps their choice in its own file, and `leonida run` hands each over in its feature's variable before the
//! title starts ([`VARIABLES`]). A feature that keeps what it read in a `leonida_core::live::Live` reads it again as F1
//! gives the variable another value, so its row changes at once ([`ROWS`]); the others wait for the next start, as the
//! menu says. `LEONIDA_LIVE_SETTINGS=0`: these rows wait too.
//!
//! A variable the player set goes first: its row is fixed and F1 gives it nothing ([`follows`]).
//!
//! Adapted from a GPL-3.0 port (docs/credits.md).

use std::sync::{Mutex, OnceLock};

use leonida_game::settings::Target;

/// What a feature's variable is given for a value the menu keeps; none for its default and for what it does not know.
type Given = fn(&str) -> Option<&'static str>;

/// Each start option kept in the menu's own file with its variable. `leonida run` sets those the environment has not
/// before the title starts, and F1 those of [`ROWS`] as they change.
pub const VARIABLES: &[(&str, &str, Given)] = &[
    ("controls", "LEONIDA_CONTROLS", |v| {
        one_of(v, &["mnk", "pad"])
    }),
    ("prompts", "LEONIDA_PROMPTS", |v| {
        one_of(v, &["xbox", "playstation", "keys"])
    }),
    ("ds_triggers", "LEONIDA_DS_TRIGGERS", |v| {
        one_of(v, &["0", "1"])
    }),
    ("ds_trigger_strength", "LEONIDA_DS_TRIGGER_STRENGTH", |v| {
        one_of(v, &["medium", "weak", "stronger", "max", "off"])
    }),
    ("ds_lightbar", "LEONIDA_DS_LIGHTBAR", |v| {
        one_of(v, &["off", "blue", "red", "amber", "magenta", "white"])
    }),
    ("ds_haptics", "LEONIDA_DS_HAPTICS", |v| {
        one_of(v, &["0", "1"])
    }),
    // Off is passed on too: it keeps an MFG Unlocker found in leonida's folders out (`fgtools`).
    ("mfg_unlocker", "LEONIDA_MFG_UNLOCKER", |v| {
        one_of(v, &["1", "0"])
    }),
    // A path chosen in the menu stands against every Streamline pick; its "auto" is no choice.
    ("fg_backend", "LEONIDA_FG_BACKEND", fg_backend),
    // (`leonida_gpu`'s `rtmode`, once a run. On is no choice: what the card has decides then.)
    ("ray_tracing", "LEONIDA_RT", |v| (v == "0").then_some("off")),
    ("advisor", "LEONIDA_NO_ADVISOR", |v| {
        (v == "0").then_some("1")
    }),
    // (Not `sync_interval`, the title's own count of refreshes a frame.)
    ("vsync", "LEONIDA_VSYNC", |v| one_of(v, &["1"])),
    ("stretch", "LEONIDA_STRETCH", |v| one_of(v, &["1"])),
    ("skip_intro", "LEONIDA_SKIP_INTRO", |v| one_of(v, &["1"])),
    ("steadier_sound", "LEONIDA_STEADIER_SOUND", |v| {
        one_of(v, &["1"])
    }),
    // Borderless is the default (unset); a kept `windowed` has to be passed on.
    ("display_mode", "LEONIDA_DISPLAY_MODE", |v| {
        one_of(v, &["windowed", "borderless"])
    }),
    // The models of DLSS Super Resolution and of Ray Reconstruction, apart; the defaults (auto, E) are kept nowhere.
    // (Until 2.2.5 the first one's was K.)
    ("dlss_preset", "LEONIDA_DLSS_PRESET", |v| {
        one_of(v, &["K", "J", "L", "M", "auto"])
    }),
    ("rr_preset", "LEONIDA_DLSS_RR_PRESET", |v| {
        one_of(v, &["D", "F"])
    }),
];

fn one_of(value: &str, words: &[&'static str]) -> Option<&'static str> {
    words.iter().copied().find(|w| *w == value)
}

/// What `LEONIDA_FG_BACKEND` is given for the frame generation path kept by the
/// menu: "own" is leonida's own (NGX), as "ngx" written there by hand;
/// nothing for a menu never touched or on "auto", so that
/// `leonida_gpu::slfg::pick` chooses.
fn fg_backend(kept: &str) -> Option<&'static str> {
    match kept {
        "streamline" => Some("streamline"),
        "own" | "ngx" => Some("ngx"),
        _ => None,
    }
}

/// Whether F1 may change what `var` says while the title runs: the player has not set it themselves, and
/// `LEONIDA_LIVE_SETTINGS` is not off. Asked before the title runs too, by what has to be put in its code then.
pub fn follows(var: &str) -> bool {
    leonida_core::live::on() && !super::extra::set_by_player(var)
}

/// A row that changes at once.
struct Row {
    key: &'static str,
    /// Whether its feature is there to follow in this run.
    there: fn() -> bool,
    /// What is told of the change, its variable given.
    after: fn(),
}

const fn row(key: &'static str) -> Row {
    Row {
        key,
        there: || true,
        after: || {},
    }
}

/// The budgets of memory that change at once, in MB: they have no variable (`leonida run` takes them on its command line,
/// where the row is fixed then). Whether they can in this run, and what is told of the bytes asked for.
const BUDGETS: &[(&str, fn() -> bool, fn(Option<u64>))] = &[
    (
        "stream_budget",
        leonida_gpu::pager::budget_follows,
        leonida_gpu::pager::ask,
    ),
    (
        "card_budget",
        leonida_gpu::cardmem::change_follows,
        leonida_gpu::cardmem::change,
    ),
];

/// The rows whose feature reads its variable again.
const ROWS: &[Row] = &[
    row("controls"),
    Row {
        key: "prompts",
        there: prompts_there,
        after: || {},
    },
    Row {
        key: "ds_triggers",
        there: crate::modules::gameinput::dualsense_triggers_live,
        after: crate::modules::gameinput::dualsense_triggers_changed,
    },
    row("dlss_preset"),
    row("rr_preset"),
    row("stretch"),
    row("steadier_sound"),
    Row {
        key: "advisor",
        there: || ADVICE.get().is_some(),
        after: advise,
    },
];

fn prompts_there() -> bool {
    #[cfg(windows)]
    {
        leonida_game::prompts::hook::placed()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn find(key: &str) -> Option<(&'static Row, &'static str, Given)> {
    let row = ROWS.iter().find(|r| r.key == key)?;
    let &(_, var, given) = VARIABLES.iter().find(|v| v.0 == key)?;
    Some((row, var, given))
}

/// Whether the row `key` changes at once in this run.
pub(super) fn now(key: &str) -> bool {
    match BUDGETS.iter().find(|b| b.0 == key) {
        Some((_, there, _)) => leonida_core::live::on() && there(),
        None => find(key).is_some_and(|(row, var, _)| follows(var) && (row.there)()),
    }
}

/// The bytes of a budget the menu keeps in MB; none for the one the game takes by itself.
fn bytes(kept: &str) -> Option<u64> {
    kept.trim()
        .parse::<u64>()
        .ok()
        .filter(|mb| (1..=1 << 20).contains(mb))
        .map(|mb| mb << 20)
}

/// Gives the feature of the row `key` the value `kept`, as the menu keeps it, at once; false where the row waits for the
/// next start.
pub(super) fn give(key: &str, kept: &str) -> bool {
    if !now(key) {
        return false;
    }
    if let Some((_, _, ask)) = BUDGETS.iter().find(|b| b.0 == key) {
        ask(bytes(kept));
        return true;
    }
    let Some((row, var, given)) = find(key) else {
        return false;
    };
    #[cfg(not(test))]
    {
        super::extra::set_by_menu(var);
        leonida_core::live::give(var, given(kept));
        (row.after)();
    }
    // (The tests of the menu run beside those of the features, and share their variables.)
    #[cfg(test)]
    let _ = (row.after, var, given(kept));
    true
}

/// What takes a change of one of the layer's options that reach into the title: its value, none for the default.
pub type Taker = fn(Option<f64>);

/// The options of [`Target`] that reach into the title and what takes their change, as `apps/leonida` puts its hooks in
/// before the title runs.
static TAKERS: Mutex<Vec<(Target, Taker)>> = Mutex::new(Vec::new());

/// The option of `target` is taken by `takes` from now on: its row changes at once. Told once its hooks are in, for one
/// that `super::changes` says may change. `takes` is called with the menu's state locked: it keeps the value, no more.
pub fn taken_by(target: Target, takes: Taker) {
    TAKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((target, takes));
}

fn taker(target: Target) -> Option<Taker> {
    TAKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|t| t.0 == target)
        .map(|t| t.1)
}

/// Gives the option of `target` its value, where something takes it.
pub(super) fn tell(target: Target, value: Option<f64>) {
    if let Some(takes) = taker(target) {
        takes(value);
    }
}

/// Why the option of `target`, whose change is taken in play, waits for the next start in this run; none where it does
/// not.
pub(super) fn waits(target: Target) -> Option<&'static str> {
    let there = match target {
        Target::NoVignette
        | Target::EffectVignettes
        | Target::NoLetterbox
        | Target::SharpAtSpeed => taker(target).is_some(),
        Target::FullReflections => taker(target).is_some() && leonida_gpu::dlss::resets_in_play(),
        Target::TextureSharpness | Target::Anisotropic16 => leonida_core::live::on(),
        _ => true,
    };
    (!there).then_some("this run has nothing in the game to change it by (another build, or LEONIDA_LIVE_SETTINGS=0)")
}

/// Writes the advice about this PC into the log (`apps/leonida` `advisor.rs`), as at the start.
static ADVICE: OnceLock<fn()> = OnceLock::new();

/// What says the advice about this PC, for F1's row turned on in play.
pub fn advice_by(says: fn()) {
    let _ = ADVICE.set(says);
}

/// (It looks at its variable itself: turned off, nothing is said.)
fn advise() {
    if let Some(says) = ADVICE.get() {
        says();
    }
}

#[cfg(test)]
mod tests {
    use super::super::extra::{STARTS, Store};
    use super::*;

    /// Every row of the menu that is kept for the start and has a variable of `leonida run`'s: the menu's values are
    /// those the variable is given, its default none.
    #[test]
    fn a_variable_is_given_for_each_value_but_the_default() {
        for &(key, var, given) in VARIABLES {
            let o = STARTS
                .iter()
                .find(|o| o.key == key)
                .unwrap_or_else(|| panic!("{key} is a row"));
            assert_eq!((o.store, o.first), (Store::Menu, Some(var)), "{key}");
            let (default, others) = o.values.split_first().expect("values");
            // (Borderless said in words means what it does by itself.)
            if key != "display_mode" {
                assert_eq!(
                    given(default.0),
                    None,
                    "{key}: the default is the feature's own"
                );
            }
            for (value, _) in others {
                // (On, the advice's own default, takes no variable.)
                assert!(given(value).is_some(), "{key}: {value} reaches the feature");
            }
            assert_eq!(given("nonsense"), None, "{key}");
        }
        assert_eq!(fg_backend("own"), Some("ngx"));
        assert_eq!(fg_backend("ngx"), Some("ngx"));
        assert_eq!(fg_backend("Streamline "), None);
    }

    /// No row that is taken in play is said to wait, and each that waits says why.
    #[test]
    fn the_words_are_those_of_what_happens() {
        let said = |key: &str| leonida_core::i18n::lookup(key).unwrap_or_else(|| panic!("{key}: no text"));
        for key in ROWS.iter().map(|r| r.key).chain(BUDGETS.iter().map(|b| b.0)) {
            assert!(!said(&format!("look.start.{key}.about")).contains("next start"), "{key}");
        }
        for why in ["console", "size", "hdr", "shaders", "memory", "nvidia", "film"] {
            assert!(said(&format!("look.why.{why}")).ends_with('.'), "{why}");
        }
    }

    #[test]
    fn a_budget_is_given_in_bytes_and_auto_as_none() {
        assert_eq!(["", "0", "a lot", "1048577"].map(bytes), [None; 4]);
        assert_eq!(bytes(" 3000 "), Some(3000 << 20));
        for (key, ..) in BUDGETS {
            let o = STARTS
                .iter()
                .find(|o| o.key == *key)
                .unwrap_or_else(|| panic!("{key} is a row"));
            assert!(o.first.is_some_and(|f| f.starts_with("--")), "{key}");
            assert_eq!(bytes(o.values[0].0), None, "{key}: its default");
            assert!(o.values[1..].iter().all(|v| bytes(v.0).is_some()), "{key}");
            assert!(ROWS.iter().all(|r| r.key != *key), "{key} is told one way");
        }
    }

    #[test]
    fn each_dlss_feature_takes_its_own_model() {
        let given = |key: &str, kept: &str| find(key).and_then(|(_, _, given)| given(kept));
        for kept in ["K", "J", "L", "M", "auto"] {
            assert_eq!(given("dlss_preset", kept), Some(kept));
            assert_eq!(given("rr_preset", kept), None, "a model of the other's");
        }
        for kept in ["D", "F"] {
            assert_eq!(given("rr_preset", kept), Some(kept));
            assert_eq!(given("dlss_preset", kept), None, "a model of the other's");
        }
        // The defaults, and what no feature has, are passed on to neither.
        for kept in ["", "E", "A", "13", "default"] {
            assert_eq!(
                (given("dlss_preset", kept), given("rr_preset", kept)),
                (None, None),
                "{kept:?}"
            );
        }
    }
}
