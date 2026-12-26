//! The waits ahead of the exposure's programs (`LEONIDA_EXPOSURE_WAIT`): one on every card, two on some Intel ones.
//!
//! The title clears the two buffers of its exposure histograms with one dispatch and adds into them with the next, with
//! no barrier between the two. A console runs them one behind the other all the same, and so do NVIDIA's and AMD's cards as
//! far as is known; Direct3D 12 promises it on none. On an Intel Arc card they may run side by side: the exposure runs away
//! and everything but the interface turns white, mostly from a cut of the camera on (429 of 969 pictures of a B580 were
//! white, none of 768 with the wait). So the wait the title leaves out stands there on every card. And the barrier the title
//! does give, ahead of these dispatches, names no access that waits for what was just stored: a B580 stopped there, and a
//! wait for everything earlier stands there on that card and its like.
//!
//! A wait orders work and changes no result: one a frame, of compute work behind compute work; about two on those cards.
// Adapted: see docs/credits.md.

use super::{
    ACCESS_COMMON, ACCESS_UNORDERED_ACCESS, Global, SYNC_ALL, SYNC_COMPUTE_SHADING,
};
use crate::arc::Card;
use crate::host::HostList;

/// A step of the exposure (asked once a pipeline: `HostPipeline::exposure`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The program that adds the histograms of 15 groups into the two buffers another has just cleared.
    Sums,
    /// The program that meters the exposure from them.
    Meters,
}

/// The step the compute program `hash` is, if it is one.
pub(crate) fn step(hash: &str) -> Option<Step> {
    if hash.eq_ignore_ascii_case("214cae4f6e1ef745") {
        Some(Step::Sums)
    } else if hash.eq_ignore_ascii_case("e622b718b6d9b057") {
        Some(Step::Meters)
    } else {
        None
    }
}

/// Everything recorded before, then compute work.
const BEHIND_ALL: Global = Global { sync: [SYNC_ALL, SYNC_COMPUTE_SHADING], access: [ACCESS_COMMON, ACCESS_COMMON] };

/// What compute work stored, then compute work that reads it or adds to it: the wait the title leaves out.
const BEHIND_STORES: Global = Global {
    sync: [SYNC_COMPUTE_SHADING, SYNC_COMPUTE_SHADING],
    access: [ACCESS_UNORDERED_ACCESS, ACCESS_UNORDERED_ACCESS],
};

/// The barriers ahead of `step`, with the switch saying `asked` and on the Intel card `card` (none: another's): an Arc of
/// the A series ran without the first, which has the card do nothing else for a moment.
fn waits(asked: Option<bool>, card: Option<Card>, step: Step) -> impl Iterator<Item = Global> {
    let all = asked.unwrap_or(card.is_some_and(Card::careful));
    let stores = step == Step::Sums && asked.unwrap_or(true);
    all.then_some(BEHIND_ALL).into_iter().chain(stores.then_some(BEHIND_STORES))
}

/// Ahead of a dispatch of `step` on `list`.
pub(crate) fn before(list: &HostList, step: Step) {
    static ASKED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let asked = leonida_shader::emit::amd::switch_word(std::env::var("LEONIDA_EXPOSURE_WAIT").ok().as_deref());
        if waits(asked, crate::arc::on_windows(), Step::Sums).next().is_some() {
            tracing::info!("exposure: waits ahead of its programs (LEONIDA_EXPOSURE_WAIT=0: the title's barriers alone)");
        }
        asked
    });
    for wait in waits(asked, crate::arc::on_windows(), step) {
        list.noted_barrier();
        #[cfg(feature = "diagnostics")]
        {
            list.note_op(|| format!("wait (ours, before the exposure's {step:?}): global {}", wait.text()));
            super::other_barrier(list);
        }
        list.list.barrier(&[wait], &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_programs_of_the_exposure_are_steps_of_it() {
        assert_eq!(step("214cae4f6e1ef745"), Some(Step::Sums));
        assert_eq!(step("214CAE4F6E1EF745"), Some(Step::Sums));
        assert_eq!(step("e622b718b6d9b057"), Some(Step::Meters));
        // (The program that clears the buffers: nothing stands ahead of it.)
        for other in ["d511f57ab09c0a90", "214cae4f6e1ef746", ""] {
            assert_eq!(step(other), None, "{other}");
        }
    }

    #[test]
    fn every_card_waits_ahead_of_the_sums_and_some_intel_cards_for_more() {
        let of = |asked, vendor, device, step| waits(asked, crate::arc::of_ids(vendor, device), step).collect::<Vec<_>>();
        let both = [BEHIND_ALL, BEHIND_STORES];
        assert_eq!(of(None, 0x8086, 0xE20B, Step::Sums), both, "B580");
        assert_eq!(of(None, 0x8086, 0xE20B, Step::Meters), [BEHIND_ALL]);
        assert_eq!(of(None, 0x8086, 0x56A1, Step::Sums), [BEHIND_STORES], "A750");
        assert_eq!(of(None, 0x8086, 0x56A1, Step::Meters), []);
        for (vendor, device) in [(0x10DE, 0x2820), (0x1002, 0x7550), (0, 0)] {
            assert_eq!(of(None, vendor, device, Step::Sums), [BEHIND_STORES], "{vendor:#06x}");
            assert_eq!(of(None, vendor, device, Step::Meters), [], "{vendor:#06x}: the title's barrier alone");
        }
        for step in [Step::Sums, Step::Meters] {
            assert_eq!(of(Some(false), 0x8086, 0xE20B, step), []);
            assert_eq!(of(Some(false), 0x10DE, 0x2820, step), []);
        }
        assert_eq!(of(Some(true), 0x10DE, 0x2820, Step::Sums), both);
    }

    /// They stand between the bind of a dispatch and the dispatch.
    #[test]
    fn a_dispatch_asks_for_them_behind_its_bind() {
        let text = include_str!("../draw.rs").replace("\r\n", "\n");
        let mut from = 0;
        for part in [
            "pub(crate) fn dispatch(&mut self",
            "if !self.bind(list, p, true) {",
            "crate::barriers::exposure::before(list, step);",
            "unsafe { list.list.Dispatch(x, y, z) },",
        ] {
            from += text[from..].find(part).unwrap_or_else(|| panic!("`{part}` is missing, or out of order")) + part.len();
        }
    }
}
