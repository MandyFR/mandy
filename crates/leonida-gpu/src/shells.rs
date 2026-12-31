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
//! - `1`: drawn as it is.

use std::sync::OnceLock;

/// `MSNC_VS_TransformSkinD` of the game's material with shells.
const MESH: &str = "6ce785f9a3e65af2";

const SWITCH: &str = "LEONIDA_RTX50_SHELLS";

/// What holds on an RTX 50 with the switch not set.
const BY_ITSELF: Shells = Shells::AsTheyAre;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shells {
    WithoutWideProducts,
    AsTheyAre,
}

/// The words of the switch.
const WORDS: [(&str, Shells); 2] = [("32bit", Shells::WithoutWideProducts), ("1", Shells::AsTheyAre)];

/// On an RTX 50 or not, with the switch at `asked`. Every other card draws them as they are, whatever it says.
fn of(rtx_50: bool, asked: Option<&str>) -> Shells {
    let asked = asked.and_then(|word| WORDS.iter().find(|w| w.0 == word)).map(|w| w.1);
    if rtx_50 { asked.unwrap_or(BY_ITSELF) } else { Shells::AsTheyAre }
}

fn said(shells: Shells) -> String {
    let what = match shells {
        Shells::WithoutWideProducts => "drawn, its division made without 64-bit numbers",
        Shells::AsTheyAre => "drawn as it is",
    };
    format!("GeForce RTX 50: mesh program {MESH}, new in the lists such cards were lost in: {what} ({SWITCH}: 32bit, or 1 as it is)")
}

static HERE: OnceLock<Shells> = OnceLock::new();

/// The card is an RTX 50 or not: settles what holds, for good, tells the translator, and says it in the log. Called before
/// anything asks the translator what it does on this host.
pub(crate) fn card_is(rtx_50: bool) {
    let shells = *HERE.get_or_init(|| of(rtx_50, leonida_core::switch::word(SWITCH, &WORDS.map(|w| w.0))));
    leonida_shader::emit::set_halved_products(shells == Shells::WithoutWideProducts);
    if rtx_50 {
        tracing::info!("{}", said(shells));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_rtx_50_does_what_the_switch_says_and_no_other_card_does() {
        let rtx_50 = [Some("32bit"), Some("1"), None, Some("")].map(|asked| of(true, asked));
        assert_eq!(rtx_50, [Shells::WithoutWideProducts, Shells::AsTheyAre, BY_ITSELF, BY_ITSELF]);
        assert_eq!([Some("32bit"), Some("1"), None].map(|asked| of(false, asked)), [Shells::AsTheyAre; 3]);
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
            ("blackwell", "1", Shells::AsTheyAre, false),
            ("blackwell", "", BY_ITSELF, BY_ITSELF == Shells::WithoutWideProducts),
            ("ada", "32bit", Shells::AsTheyAre, false),
        ] {
            let line = told(card, asked);
            assert!(line.ends_with(&format!("holds {holds:?}, products of halves {halves}")), "{card} {asked:?}: {line}");
        }
    }

    #[test]
    fn the_log_says_what_holds() {
        let says = [(Shells::WithoutWideProducts, ": drawn, its division"), (Shells::AsTheyAre, ": drawn as it is")];
        for (shells, part) in says {
            assert!([part, MESH, "LEONIDA_RTX50_SHELLS: 32bit"].iter().all(|part| said(shells).contains(part)), "{}", said(shells));
        }
    }
}
