//! Whether the lighting's lists are noted where nobody says so (`LEONIDA_LISTS_NOTED` unset): by the processor.
//!
//! The carrier is one thread more beside the title's, and the frame waits for it as it waited for the lighting's own. It
//! needs a processor to itself for as long, 20 ms and more of a frame. So there have to be [`LOGICAL`] logical processors
//! for the title's threads, which are what six cores of two threads have, and [`FAST_CORES`] cores of the fastest kind: on
//! a slower one the carrier takes longer than the title's thread did.
//!
//! Measured: 3.74 ms a frame less, give or take 0.84, on six fast cores of two threads and ten slower ones (Core Ultra 7
//! 155H, RTX 4070 Laptop). The port this comes from measured 1.5 ms less on a processor held to six cores of two threads,
//! and 1.3 to 2.4 on eight. Eight cores of one thread and four of two are full with the title's threads, and nobody
//! measured them: there it is off, and `LEONIDA_LISTS_NOTED=1` tries it. The card has no part in it.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::turns::Said;

const LOGICAL: usize = 12;
const FAST_CORES: usize = 6;

/// What the rule says, for the switch ([`super::NOTED`]).
pub(super) static ROOM: AtomicBool = AtomicBool::new(false);
static OF: OnceLock<Processors> = OnceLock::new();

/// The host's processors.
#[derive(Clone, Copy, Debug)]
pub struct Processors {
    /// The logical ones the title's threads may run on.
    pub logical: usize,
    /// The cores of its fastest kind, all where they are of one kind. None: the host does not say.
    pub fast_cores: Option<usize>,
}

impl Processors {
    fn room(self) -> bool {
        self.logical >= LOGICAL && self.fast_cores.is_none_or(|cores| cores >= FAST_CORES)
    }

    fn said(self) -> String {
        let cores = self.fast_cores.map_or("fast cores the host does not tell of".to_owned(), |cores| format!("{cores} fast cores"));
        format!(
            "{} logical processors for the title's threads and {cores}, where {LOGICAL} and {FAST_CORES} are asked for",
            self.logical
        )
    }
}

/// The rule goes by `processors`. Before the title runs, and before anything asks whether lists are noted.
pub fn goes_by(processors: Processors) {
    ROOM.store(processors.room(), Ordering::Relaxed);
    let _ = OF.set(processors);
}

/// Says in the log who records the lighting in this run, and why. `hooked`: the title's phases are told to the layer as they
/// are recorded, without which no list is noted.
pub fn say(hooked: bool) {
    let (noted, why) = chosen(super::NOTED.said(), OF.get().copied(), hooked);
    tracing::info!("command lists: the lighting's are recorded by {} ({why})", if noted { "a thread of the layer's" } else { "the title's own thread" });
}

fn chosen(said: Said, processors: Option<Processors>, hooked: bool) -> (bool, String) {
    let rule = || processors.map_or("the processor is not known".to_owned(), Processors::said);
    let (noted, why) = match said {
        Said::ByTurns => (true, "LEONIDA_LISTS_NOTED goes on and off by turns: LEONIDA_TURNS".to_owned()),
        Said::Asked(noted) => (noted, format!("LEONIDA_LISTS_NOTED={}; unset it goes by the processor: {}", u8::from(noted), rule())),
        Said::Usual(true) => (true, format!("the processor has room for it: {}; LEONIDA_LISTS_NOTED=0 turns it off", rule())),
        Said::Usual(false) => (false, format!("the processor has no room for a thread more: {}; LEONIDA_LISTS_NOTED=1 tries it", rule())),
    };
    if noted && !hooked {
        return (false, "its phases are not told to the layer, which needs the added recording threads: LEONIDA_SUBRENDER_WORKERS".to_owned());
    }
    (noted, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_room_from_twelve_processors_and_six_fast_cores_on() {
        let room = |logical, fast_cores| Processors { logical, fast_cores }.room();
        // Six and eight cores of two threads; six fast cores of two threads, or of one, and slower ones; a host that does not say.
        assert!([(12, Some(6)), (16, Some(8)), (22, Some(6)), (14, Some(6)), (12, None)].iter().all(|&(l, c)| room(l, c)));
        // Four cores of two threads, eight and six of one; two fast cores and eight slower ones, four and eight.
        assert!(![(8, Some(4)), (8, Some(8)), (6, Some(6)), (12, Some(2)), (16, Some(4)), (8, None)].iter().any(|&(l, c)| room(l, c)));
    }

    #[test]
    fn the_line_says_what_was_chosen_and_why() {
        let few = Some(Processors { logical: 8, fast_cores: Some(4) });
        let many = Some(Processors { logical: 16, fast_cores: Some(8) });
        let (noted, why) = chosen(Said::Usual(true), many, true);
        assert!(noted && why.contains("has room") && why.contains("16 logical") && why.contains("8 fast cores"));
        let (noted, why) = chosen(Said::Usual(false), few, true);
        assert!(!noted && why.contains("no room") && why.contains("LEONIDA_LISTS_NOTED=1 tries it"));
        assert!(chosen(Said::Asked(true), few, true).0 && !chosen(Said::Asked(false), many, true).0);
        assert!(chosen(Said::ByTurns, few, true).0);
        // Nothing tells the layer of the phases: whatever was asked for, none is noted.
        for said in [Said::Usual(true), Said::Asked(true), Said::ByTurns] {
            let (noted, why) = chosen(said, many, false);
            assert!(!noted && why.contains("LEONIDA_SUBRENDER_WORKERS"));
        }
    }
}
