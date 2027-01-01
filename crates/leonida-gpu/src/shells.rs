//! What an RTX 50 does with one mesh program: `LEONIDA_RTX50_SHELLS`.
//!
//! [`MESH`] draws thin shells with holes, one above the other, on a thing that bones move: a nap, or what is frayed. 21 of the
//! 22 reports of a lost NVIDIA card that name the list it was at have it in that list, by the count of the one who keeps the
//! reports, and all 21 are GeForce RTX 50 cards. In the two logs that say when it was first drawn (`crate::pairdrawn`) the card
//! did not answer any more from about that moment on. There is no log of an RTX 50 that drew it and went on. That is not to say
//! that it is what the card stops at: in the one report that tells it, another program was as new, and the last one begun was a
//! third.
//!
//! Why such a card stops is not known. The program's loops end by themselves, whatever its buffers hold. It alone of its near
//! kin always divides by way of 64-bit products, and nobody has seen that division run in the game on an RTX 50 without a loss:
//! its sister for things that stand still can go round it, and did in the three draws of hers that were read, all of one scene.
//! Against it: outside the game, with simple data, an RTX 5070 Ti drew the program 32,007 times in each of three forms; 64-bit
//! numbers as such are in other mesh programs too; and NVIDIA's compiler may put the products of the halves together again, which
//! nobody here can see.
//!
//! `LEONIDA_FIRST_DRAW_ALONE` (`crate::firstalone`) is on by itself on the same cards. So a card that goes on does not say which
//! of the two did it: with one of them off (`LEONIDA_FIRST_DRAW_ALONE=0`, or `LEONIDA_RTX50_SHELLS=1`) it points to the other.
//!
//! - `32bit`: drawn, its division made without 64-bit numbers, the same to the bit for every input
//!   (`leonida_shader::emit::set_halved_products`). That it helps is not known. One program is translated again.
//! - `0`: left out.
//! - `1`: drawn as it is.
//!
//! In 2.2.7, with `32bit` and the draw alone, two cards were lost at it all the same, 4 and 6 ms after it was sent; so neither
//! the 64-bit products nor what runs beside it is the reason. In the 17 losses at it with the page fault data kept, the
//! system told of no page fault. Its sister for things that stand still was drawn with the same pixel program, outputs and
//! states for thousands of frames on a card that was then lost at this one. With the switch not set a card is therefore lost
//! at it once, and the next start leaves it out ([`kept`]).
//!
//! Left out, nothing is drawn with it and nothing else changes. No player has said yet whether the card holds then, nor
//! whether the thing under the shells is still there. The log says when the first such draw was left out: a game that goes on
//! behind that line came past the place where the others were lost.

mod kept;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// `MSNC_VS_TransformSkinD` of the game's material with shells.
pub(crate) const MESH: &str = "6ce785f9a3e65af2";

const SWITCH: &str = "LEONIDA_RTX50_SHELLS";

/// What holds on an RTX 50 with the switch not set, until a card was lost at it ([`kept`]).
const BY_ITSELF: Shells = Shells::WithoutWideProducts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shells {
    LeftOut,
    WithoutWideProducts,
    AsTheyAre,
}

/// The words of the switch.
const WORDS: [(&str, Shells); 3] = [("0", Shells::LeftOut), ("32bit", Shells::WithoutWideProducts), ("1", Shells::AsTheyAre)];

/// On an RTX 50 or not, with the switch at `asked`, where a run before this one ended at such a draw or not. Every other card
/// draws them as they are, whatever the switch says.
fn of(rtx_50: bool, asked: Option<&str>, lost_before: bool) -> Shells {
    let asked = asked.and_then(|word| WORDS.iter().find(|w| w.0 == word)).map(|w| w.1);
    match (rtx_50, asked) {
        (false, _) => Shells::AsTheyAre,
        (true, Some(asked)) => asked,
        (true, None) if lost_before => Shells::LeftOut,
        (true, None) => BY_ITSELF,
    }
}

fn said(shells: Shells) -> String {
    let what = match shells {
        Shells::LeftOut => "nothing is drawn with it",
        Shells::WithoutWideProducts => "drawn, its division made without 64-bit numbers",
        Shells::AsTheyAre => "drawn as it is",
    };
    format!("GeForce RTX 50: mesh program {MESH}, new in the lists such cards were lost in: {what} ({SWITCH}: 0 left out, 32bit, 1 as it is)")
}

#[cfg(test)]
thread_local! {
    /// For the tests on this thread, whatever the card and the switch say.
    pub(crate) static TEST: std::cell::Cell<Option<Shells>> = const { std::cell::Cell::new(None) };
}

static HERE: OnceLock<Shells> = OnceLock::new();
/// For a run that draws on an RTX 50.
static KEPT: OnceLock<kept::Kept> = OnceLock::new();

/// The card is an RTX 50 or not: settles what holds, for good, tells the translator, and says it in the log. Called before
/// anything asks the translator what it does on this host. `driver`: the version of its driver, where there is a device.
pub(crate) fn card_is(rtx_50: bool, driver: Option<i64>) {
    let kept = driver.filter(|_| rtx_50).and_then(|driver| {
        let data = leonida_core::Config::load().ok()?.data_subdir("card").ok()?;
        Some(KEPT.get_or_init(|| kept::Kept::of(&data, driver)))
    });
    let lost_before = kept.is_some_and(kept::Kept::lost_before);
    let shells = *HERE.get_or_init(|| of(rtx_50, leonida_core::switch::word(SWITCH, &WORDS.map(|w| w.0)), lost_before));
    leonida_shader::emit::set_halved_products(shells == Shells::WithoutWideProducts);
    if rtx_50 {
        tracing::info!("{}", said(shells));
        if lost_before {
            tracing::info!("GeForce RTX 50: a run before this one ended at the first draw with mesh program {MESH}, with this driver; left out from then on, unless {SWITCH} is set");
        }
    }
}

/// A first draw with the pipeline `name` is the next thing sent to the card, alone (`crate::firstalone`).
pub(crate) fn first_goes(name: &str) {
    if let Some(kept) = KEPT.get().filter(|_| name.contains(MESH)) {
        kept.goes();
    }
}

/// The card is through with it.
pub(crate) fn first_ran(name: &str) {
    if let Some(kept) = KEPT.get().filter(|_| name.contains(MESH)) {
        kept.ran(crate::frame::current());
    }
}

/// A frame of the title's begins.
#[inline]
pub(crate) fn frame_begins(frame: u64) {
    if KEPT.get().is_some_and(|kept| kept.frame_begins(frame)) {
        tracing::info!(frame, "GeForce RTX 50: the game goes on after the first draw with mesh program {MESH}");
    }
}

/// What holds here, asked where a pipeline has the program.
fn here() -> Shells {
    #[cfg(test)]
    if let Some(shells) = TEST.get() {
        return shells;
    }
    // (The card is known once the host's device is there: [`card_is`].)
    let _ = crate::host::host();
    HERE.get().copied().unwrap_or(Shells::AsTheyAre)
}

/// Whether nothing is drawn with a pipeline of `programs`.
pub(crate) fn left_out<'a>(programs: impl IntoIterator<Item = &'a str>) -> bool {
    programs.into_iter().any(|program| program.eq_ignore_ascii_case(MESH)) && here() == Shells::LeftOut
}

/// Whether the log has said that such a draw was left out.
static TOLD: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn told() -> bool {
    TOLD.load(Relaxed)
}

/// A draw asks for a pipeline of `programs` for the first time, in frame `frame`: says once that such a draw was left out.
pub(crate) fn asked_for<'a>(frame: u64, programs: impl IntoIterator<Item = &'a str>) {
    if left_out(programs)
        && let Some(line) = first_left_out(&TOLD, frame)
    {
        tracing::info!("{line}");
    }
}

fn first_left_out(told: &AtomicBool, frame: u64) -> Option<String> {
    (!told.swap(true, Relaxed)).then(|| {
        format!("GeForce RTX 50: the first draw with mesh program {MESH} was left out in frame {frame}; it was new in the lists such cards were lost in ({SWITCH}=1: drawn)")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_rtx_50_does_what_the_switch_says_and_no_other_card_does() {
        let rtx_50 = [Some("0"), Some("32bit"), Some("1"), None, Some("")].map(|asked| of(true, asked, false));
        assert_eq!(rtx_50, [Shells::LeftOut, Shells::WithoutWideProducts, Shells::AsTheyAre, BY_ITSELF, BY_ITSELF]);
        assert_eq!([Some("0"), Some("32bit"), Some("1"), None].map(|asked| of(false, asked, true)), [Shells::AsTheyAre; 4]);
        // Where a card was lost at it, it is left out, but what the player says holds.
        let lost = [Some("0"), Some("32bit"), Some("1"), None, Some("")].map(|asked| of(true, asked, true));
        assert_eq!(lost, [Shells::LeftOut, Shells::WithoutWideProducts, Shells::AsTheyAre, Shells::LeftOut, Shells::LeftOut]);
    }

    /// The card settles it once, and the translator is told: each time in a process of its own, with no device.
    #[test]
    fn the_translator_makes_the_products_of_halves_on_an_rtx_50_alone() {
        const CHILD: &str = "LEONIDA_TEST_SHELLS_CHILD";
        if std::env::var_os(CHILD).is_some() {
            crate::by_generation::as_on();
            println!("holds {:?}, products of halves {}", HERE.get().expect("settled"), leonida_shader::emit::halved_products());
            return;
        }
        let told = |card: &str, asked: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "shells::tests::the_translator_makes_the_products_of_halves_on_an_rtx_50_alone", "--nocapture"]);
            let out = child.env(CHILD, "1").env("LEONIDA_HOST_GENERATION", card).env(SWITCH, asked).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            said.lines().find(|line| line.contains("holds ")).unwrap_or_else(|| panic!("{said}")).to_owned()
        };
        for (card, asked, holds, halves) in [
            ("blackwell", "32bit", Shells::WithoutWideProducts, true),
            ("blackwell", "0", Shells::LeftOut, false),
            ("blackwell", "1", Shells::AsTheyAre, false),
            ("blackwell", "", BY_ITSELF, BY_ITSELF == Shells::WithoutWideProducts),
            ("ada", "32bit", Shells::AsTheyAre, false),
            ("ada", "0", Shells::AsTheyAre, false),
        ] {
            let line = told(card, asked);
            assert!(line.ends_with(&format!("holds {holds:?}, products of halves {halves}")), "{card} {asked:?}: {line}");
        }
    }

    #[test]
    fn only_a_pipeline_with_the_program_is_left_out() {
        let pixel = "a5650efaef2741c6";
        let out = |programs: &[&str]| left_out(programs.iter().copied());
        TEST.set(Some(Shells::LeftOut));
        assert!(out(&[MESH, pixel]) && out(&["6CE785F9A3E65AF2", "7e298c4058831916"]) && out(&[MESH]));
        assert!(!out(&["4e12d1e7c112dfc2", pixel]) && !out(&[pixel]) && !out(&[]), "its sister, and its pixel program alone");
        for drawn in [Shells::AsTheyAre, Shells::WithoutWideProducts] {
            TEST.set(Some(drawn));
            assert!(!out(&[MESH, pixel]), "{drawn:?}");
        }
        TEST.set(None);
    }

    /// With them left out the trial of a first draw alone watches the other program (`crate::firstalone`).
    #[test]
    fn the_first_draw_alone_is_left_with_the_other_program() {
        TEST.set(Some(Shells::LeftOut));
        let watched: Vec<&str> = crate::firstalone::PROGRAMS.into_iter().filter(|program| !left_out([*program])).collect();
        TEST.set(None);
        assert_eq!(watched, ["6004555f2283c316"]);
    }

    #[test]
    fn the_log_says_what_holds_and_once_that_a_draw_was_left_out() {
        let says = [(Shells::LeftOut, ": nothing is drawn"), (Shells::WithoutWideProducts, ": drawn, its division"), (Shells::AsTheyAre, ": drawn as it is")];
        for (shells, part) in says {
            assert!([part, MESH, "LEONIDA_RTX50_SHELLS: 0 left out"].iter().all(|part| said(shells).contains(part)), "{}", said(shells));
        }
        let told = AtomicBool::new(false);
        assert!(first_left_out(&told, 62_949).is_some_and(|line| line.contains(MESH) && line.contains("in frame 62949")));
        assert_eq!(first_left_out(&told, 62_950), None);
    }
}
