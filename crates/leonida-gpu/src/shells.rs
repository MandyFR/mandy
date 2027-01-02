//! What an RTX 50 does with one mesh program: `LEONIDA_RTX50_SHELLS`.
//!
//! [`MESH`] draws thin shells with holes, one above the other, on a thing that bones move: a nap, or what is frayed. By the
//! count of 31 December 2026 of the one who keeps the reports, 21 of 22 of a lost NVIDIA card in the Stable that name the list
//! it was at have it in that list, and all 21 are GeForce RTX 50 cards. Five more with it came by 2 January, all of such cards. In the two logs that say when it was first drawn (`crate::pairdrawn`) the card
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
//! `LEONIDA_FIRST_DRAW_ALONE` (`crate::firstalone`) is on by itself on the same cards. So a card that goes on does not say what
//! did it: the draw alone, the corners or the division. One at a time is taken off to tell: `LEONIDA_FIRST_DRAW_ALONE=0` takes off
//! the first, `32bit` the corners, `1` the corners and the division.
//!
//! - `0`, what holds by itself: left out.
//! - `bounds`: as `32bit`, and the corners it gives out are held within what Direct3D says can be
//!   clipped and divided (`leonida_shader::emit::set_bounded_positions`). A sound corner keeps its bits. A triangle
//!   with one beyond that, endless or no number is not drawn, or a part of it where its others are wild as well.
//! - `32bit`: drawn, its division made without 64-bit numbers, the same to the bit for every input
//!   (`leonida_shader::emit::set_halved_products`).
//! - `1`: drawn as it is.
//!
//! Why the corners: with made-up bones of old memory the program gives out finite corners far beyond that, and Windows'
//! software card is lost at one triangle of them. That is measured there and nowhere else. That the bones are ever like that in
//! the game, and that an RTX 50 stops at it, is NOT shown. Against it: the near twin [`TWIN`], for the same models without the
//! layers, gives out the same corners, and no lost card is known to have stopped at it. Its corners are held too, whatever the
//! switch says but `32bit` and `1`. With `bounds` no corner of the two beyond that, endless or no number goes to the
//! card: one that is lost all the same was not lost at such a place. What else a corner has (colours, directions) goes as it is.
//!
//! In 2.2.7, with `32bit`, three cards were lost at it all the same. Two of them had the draw alone, and were lost 4 and 6 ms
//! after it was sent; so neither the 64-bit products nor what runs beside it is the reason. The third is lost there each time
//! its player comes to one place of the game, by his word (reports 750 and 751, which came after the count above). In the 17
//! losses at it with the page fault data kept, the system told of no page fault. Its sister for things that stand still was
//! drawn with the same pixel program, outputs and states for thousands of frames on a card that was then lost at this one.
//!
//! So it is left out by itself: no form that draws it is known to hold, and `bounds` was in no release. Nothing is noted of a
//! loss then, for nothing is drawn by itself that could be lost, and a note that lies there is neither read nor taken away
//! ([`kept`]). Who sets `bounds`, `32bit` or `1` by hand gets it, each time, whatever happened before.
//!
//! Left out, nothing is drawn with it and nothing else changes. No player has said yet whether the card holds then, nor
//! whether the thing under the shells is still there. The log says when the first such draw was left out: a game that goes on
//! behind that line came past the place where the others were lost.

mod kept;

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// `MSNC_VS_TransformSkinD` of the game's material with shells.
pub(crate) const MESH: &str = "6ce785f9a3e65af2";

/// Its near twin, drawn with the same bones. It is never left out here, and no note is kept of it ([`kept`]).
const TWIN: &str = "6004555f2283c316";

const SWITCH: &str = "LEONIDA_RTX50_SHELLS";

/// What holds on an RTX 50 with the switch not set. Is it a form that draws, then until a card was lost at it ([`kept`]), and
/// with a new one [`kept`]'s number of the form goes up by one.
const BY_ITSELF: Shells = Shells::LeftOut;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shells {
    LeftOut,
    /// As [`Shells::WithoutWideProducts`], and its corners held within bounds.
    WithinBounds,
    WithoutWideProducts,
    AsTheyAre,
}

/// The words of the switch.
const WORDS: [(&str, Shells); 4] =
    [("0", Shells::LeftOut), ("bounds", Shells::WithinBounds), ("32bit", Shells::WithoutWideProducts), ("1", Shells::AsTheyAre)];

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

/// The line at the start. `by_itself`: the switch does not say so.
fn said(shells: Shells, by_itself: bool) -> String {
    let what = match shells {
        Shells::LeftOut => format!("nothing is drawn with it, and the corners of its twin {TWIN} are held within bounds"),
        Shells::WithinBounds => format!("drawn, its division made without 64-bit numbers, and its corners and those of its twin {TWIN} held within bounds"),
        Shells::WithoutWideProducts => "drawn, its division made without 64-bit numbers".to_owned(),
        Shells::AsTheyAre => "drawn as it is".to_owned(),
    };
    let back = match (shells, by_itself) {
        (Shells::LeftOut, true) => format!(". It is left out by itself: the nap or the fraying of some things that move is missing, and perhaps more. {SWITCH}=bounds draws it again, from the next start on"),
        _ => String::new(),
    };
    format!("GeForce RTX 50: mesh program {MESH}, new in the lists such cards were lost in: {what} ({SWITCH}: 0 left out, bounds, 32bit, 1 as it is){back}")
}

#[cfg(test)]
thread_local! {
    /// For the tests on this thread, whatever the card and the switch say.
    pub(crate) static TEST: std::cell::Cell<Option<Shells>> = const { std::cell::Cell::new(None) };
}

static HERE: OnceLock<Shells> = OnceLock::new();
/// For a run on an RTX 50 that draws what is drawn by itself, or would but for a loss before ([`card_is`]): none where nothing is.
static KEPT: OnceLock<kept::Kept> = OnceLock::new();

/// The card is an RTX 50 or not: settles what holds, for good, tells the translator, and says it in the log. Called before
/// anything asks the translator what it does on this host. `driver`: the version of its driver, where there is a device.
pub(crate) fn card_is(rtx_50: bool, driver: Option<i64>) {
    let asked = leonida_core::switch::word(SWITCH, &WORDS.map(|w| w.0));
    let here = |lost_before| of(rtx_50, asked, lost_before);
    // (A run that draws another form than the one drawn by itself, or none, says nothing of that one: it is noted nowhere, and the
    // note of a loss before stays.)
    let draws = BY_ITSELF != Shells::LeftOut;
    let kept = driver.filter(|_| rtx_50 && draws && here(false) == BY_ITSELF).and_then(|driver| {
        let data = leonida_core::Config::load().ok()?.data_subdir("card").ok()?;
        Some(KEPT.get_or_init(|| kept::Kept::of(&data, driver)))
    });
    let lost_before = kept.is_some_and(kept::Kept::lost_before);
    let shells = *HERE.get_or_init(|| here(lost_before));
    // (Where the shells are left out their pipelines are made beforehand all the same, `crate::pipeline::known`: in the form of
    // `bounds`, which is then there for who sets that. And the twin is drawn.)
    leonida_shader::emit::set_halved_products(shells != Shells::AsTheyAre);
    leonida_shader::emit::set_bounded_positions(matches!(shells, Shells::WithinBounds | Shells::LeftOut));
    if rtx_50 {
        tracing::info!("{}", said(shells, asked.is_none()));
        if lost_before {
            tracing::info!(
                "GeForce RTX 50: a run before this one ended within frames of the first draw with mesh program {MESH}, with this driver: the card was lost, or the game was closed just then. \
                 Left out from then on, unless {SWITCH} is set; with card/rtx50-first-draw.txt deleted from the data folder it is tried again"
            );
        }
    }
}

/// A first draw with the pipeline `name` is the next thing sent to the card, alone (`crate::firstalone`), or is recorded
/// (`crate::pairdrawn`: it may not go alone).
pub(crate) fn first_goes(name: &str) {
    if let Some(kept) = KEPT.get().filter(|_| name.contains(MESH)) {
        kept.goes();
    }
}

/// The card is through with it, in frame `frame`.
pub(crate) fn first_ran(name: &str, frame: u64) {
    if let Some(kept) = KEPT.get().filter(|_| name.contains(MESH)) {
        kept.ran(frame);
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
        format!("GeForce RTX 50: the first draw with mesh program {MESH} was left out in frame {frame}; it was new in the lists such cards were lost in ({SWITCH}=bounds: drawn)")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_rtx_50_does_what_the_switch_says_and_no_other_card_does() {
        let asked = [Some("0"), Some("bounds"), Some("32bit"), Some("1"), None, Some("")];
        let said = [Shells::LeftOut, Shells::WithinBounds, Shells::WithoutWideProducts, Shells::AsTheyAre];
        let rtx_50 = asked.map(|asked| of(true, asked, false));
        assert_eq!((&rtx_50[..4], &rtx_50[4..]), (&said[..], &[Shells::LeftOut; 2][..]), "left out by itself, and what the player says holds");
        assert_eq!(asked.map(|asked| of(false, asked, true)), [Shells::AsTheyAre; 6]);
        // The same where a card was lost at it.
        let lost = asked.map(|asked| of(true, asked, true));
        assert_eq!((&lost[..4], &lost[4..]), (&said[..], &[Shells::LeftOut; 2][..]));
    }

    /// The card settles it once, and the translator is told: each time in a process of its own, with no device.
    #[test]
    fn the_translator_is_told_on_an_rtx_50_alone() {
        const CHILD: &str = "LEONIDA_TEST_SHELLS_CHILD";
        if std::env::var_os(CHILD).is_some() {
            crate::by_generation::as_on();
            let (halves, held) = (leonida_shader::emit::halved_products(), leonida_shader::emit::bounded_positions());
            println!("holds {:?}, products of halves {halves}, corners held {held}", HERE.get().expect("settled"));
            return;
        }
        let told = |card: &str, asked: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "shells::tests::the_translator_is_told_on_an_rtx_50_alone", "--nocapture"]);
            let out = child.env(CHILD, "1").env("LEONIDA_HOST_GENERATION", card).env(SWITCH, asked).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            said.lines().find(|line| line.contains("holds ")).unwrap_or_else(|| panic!("{said}")).to_owned()
        };
        for (card, asked, holds, halves, held) in [
            // (Both programs have the form they have with `bounds`.)
            ("blackwell", "", Shells::LeftOut, true, true),
            ("blackwell", "bounds", Shells::WithinBounds, true, true),
            ("blackwell", "32bit", Shells::WithoutWideProducts, true, false),
            ("blackwell", "0", Shells::LeftOut, true, true),
            ("blackwell", "1", Shells::AsTheyAre, false, false),
            ("ada", "", Shells::AsTheyAre, false, false),
            ("ada", "bounds", Shells::AsTheyAre, false, false),
            ("ada", "32bit", Shells::AsTheyAre, false, false),
            ("ada", "0", Shells::AsTheyAre, false, false),
        ] {
            let line = told(card, asked);
            assert!(line.ends_with(&format!("holds {holds:?}, products of halves {halves}, corners held {held}")), "{card} {asked:?}: {line}");
        }
    }

    /// By way of [`card_is`], each run a process of its own in one data folder. Nothing is drawn by itself, so no run notes a
    /// loss. A note that lies there, from a build that did draw it by itself, changes nothing and stays. And who sets a form by
    /// hand gets it, with such a note as well.
    #[test]
    fn no_run_notes_a_loss_and_a_note_that_is_there_changes_nothing() {
        const CHILD: &str = "LEONIDA_TEST_SHELLS_FORM";
        if std::env::var_os(CHILD).is_some() {
            card_is(true, Some(1));
            first_goes(MESH);
            println!("holds {:?}", HERE.get().expect("settled"));
            return;
        }
        let data = tempfile::tempdir().unwrap();
        let file = data.path().join("card/rtx50-first-draw.txt");
        let run = |asked: &str| {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args(["--exact", "shells::tests::no_run_notes_a_loss_and_a_note_that_is_there_changes_nothing", "--nocapture"]);
            let out = child.env(CHILD, "1").env("LEONIDA_DATA_DIR", data.path()).env(SWITCH, asked).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            let holds = said.split_once("holds ").unwrap_or_else(|| panic!("{said}")).1.lines().next().unwrap().to_owned();
            (holds, std::fs::read_to_string(&file).ok())
        };
        // (As [`kept`] writes it for this driver.)
        let note = format!("mesh program {MESH}, form 2, driver 0.0.0.1\n");
        for there in [None, Some(&note)] {
            if let Some(note) = there {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, note).unwrap();
            }
            for (asked, holds) in [("", "LeftOut"), ("bounds", "WithinBounds"), ("32bit", "WithoutWideProducts"), ("1", "AsTheyAre"), ("0", "LeftOut"), ("", "LeftOut")] {
                assert_eq!(run(asked), (holds.to_owned(), there.cloned()), "{asked:?}");
            }
        }
    }

    /// The note is there from the moment the pair's first draw is recorded, whether it goes to the card alone or not, and goes
    /// once the game went on. In a process of its own: a run has one note and one first draw.
    #[test]
    fn a_first_draw_that_does_not_go_alone_is_noted_too() {
        const CHILD: &str = "LEONIDA_TEST_SHELLS_NOTE";
        if let Some(data) = std::env::var_os(CHILD) {
            let kept = KEPT.get_or_init(|| kept::Kept::of(data.as_ref(), 1));
            let first = crate::frame::current();
            crate::pairdrawn::drawn(false);
            let noted = kept.lost_before();
            // (As `crate::frame::wait` tells of each.)
            let gone = (first + 1..first + 60).find(|&frame| {
                crate::pairdrawn::frame_begins(frame);
                frame_begins(frame);
                !kept.lost_before()
            });
            println!("noted {noted}, gone after {:?} frames", gone.map(|frame| frame - first));
            return;
        }
        let data = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "shells::tests::a_first_draw_that_does_not_go_alone_is_noted_too", "--nocapture"]);
        let said = String::from_utf8_lossy(&child.env(CHILD, data.path()).output().unwrap().stdout).into_owned();
        assert!(said.contains("noted true, gone after Some(20) frames"), "{said}");
    }

    #[test]
    fn only_a_pipeline_with_the_program_is_left_out() {
        let pixel = "a5650efaef2741c6";
        let out = |programs: &[&str]| left_out(programs.iter().copied());
        TEST.set(Some(Shells::LeftOut));
        assert!(out(&[MESH, pixel]) && out(&["6CE785F9A3E65AF2", "7e298c4058831916"]) && out(&[MESH]));
        assert!(!out(&["4e12d1e7c112dfc2", pixel]) && !out(&[pixel]) && !out(&[]), "its sister, and its pixel program alone");
        assert!(!out(&[TWIN, pixel]), "its twin");
        for drawn in [Shells::AsTheyAre, Shells::WithoutWideProducts, Shells::WithinBounds] {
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
        assert_eq!(watched, [TWIN]);
    }

    #[test]
    fn the_log_says_what_holds_and_once_that_a_draw_was_left_out() {
        let says = [
            (Shells::LeftOut, ": nothing is drawn", true),
            (Shells::WithinBounds, ": drawn, its division made without 64-bit numbers, and its corners", true),
            (Shells::WithoutWideProducts, ": drawn, its division made without 64-bit numbers (", false),
            (Shells::AsTheyAre, ": drawn as it is", false),
        ];
        for (shells, part, held) in says {
            let said = said(shells, false);
            assert!([part, MESH, "LEONIDA_RTX50_SHELLS: 0 left out, bounds, 32bit, 1 as it is"].iter().all(|part| said.contains(part)), "{said}");
            assert_eq!(said.contains(TWIN) && said.contains("held within bounds"), held, "{said}");
            assert!(!said.contains("by itself"), "the player said so: {said}");
        }
        // Where nobody asked for it the line says that as well, what is missing, and how to have it back.
        let alone = said(BY_ITSELF, true);
        assert!([": nothing is drawn", "left out by itself", "is missing, and perhaps more", "LEONIDA_RTX50_SHELLS=bounds draws it again"].iter().all(|part| alone.contains(part)), "{alone}");
        let told = AtomicBool::new(false);
        assert!(first_left_out(&told, 62_949).is_some_and(|line| line.contains(MESH) && line.contains("in frame 62949")));
        assert_eq!(first_left_out(&told, 62_950), None);
    }
}
