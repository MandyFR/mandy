//! Whether the numbers of an indirect call can be trusted (`LEONIDA_INDIRECT_MISSING_GUARD`).
//!
//! The title's compute programs write how much an indirect call runs, and the call runs in place, as the title made it
//! (`crate::draw` `State::execute_indirect`). A dispatch that is left out writes nothing: the driver refused its
//! program, it is one that is kept out, or a table or a view it reads could not be bound. What the call reads then is what
//! the memory held before, which can be four billion groups or vertices: the card does not come back from that, and Windows
//! resets it.
//!
//! Asked for, calls are bounded on the card (`crate::indirect` `bound_call`) while a dispatch waits for its program, and for
//! [`KEPT`] frames after one was left out: numbers written in one frame are read in the next ones too, and a list
//! recorded beside the one with the dispatch may run after it. A senseless number runs nothing then, any other runs as it
//! is. With no program missing a call reads two words here and runs as the title made it.
//!
//! Off by default: a clamp and its barrier for each of the title's mesh records took an RTX 4070 from 37 frames a second to
//! 11, and a program the driver refuses for good would keep it there. For a card that is lost with a program missing.
//! A dispatch of the rays that is left out for want of a structure does not count (`State::note_unbound`).
//!
//! Asked for or not, how many were left out and the last of them are kept, and said when the card is lost ([`said`],
//! `crate::host` `removal_context`): whether a lost card had read such numbers is otherwise in no report.
//!
//! Adapted from a GPL-3.0-or-later port (docs/credits.md).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError, TryLockError};

const SWITCH: &str = "LEONIDA_INDIRECT_MISSING_GUARD";

/// Frames after a dispatch went without its program in which calls are bounded.
const KEPT: u64 = 60;

/// What an indirect call may do with its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Numbers {
    /// Run them: every program that writes some was there.
    Written,
    /// Bound them, and run them as they are where that cannot be done: a dispatch waits for its program.
    Waited,
    /// Bound them, and leave the call out where that cannot be done: a dispatch went without its program.
    Missing,
}

/// The dispatches that wait, and the frame until which one left out counts (0: none was).
struct Watch {
    waiting: AtomicU32,
    until: AtomicU64,
}

static WATCH: Watch = Watch::new();

impl Watch {
    const fn new() -> Self {
        Watch { waiting: AtomicU32::new(0), until: AtomicU64::new(0) }
    }

    fn left_out(&self, frame: u64) {
        self.until.fetch_max(frame.saturating_add(KEPT + 1), Relaxed);
    }

    /// `frame` is asked for only once a dispatch was left out.
    #[inline]
    fn numbers(&self, frame: impl FnOnce() -> u64) -> Numbers {
        let until = self.until.load(Relaxed);
        if until != 0 && frame() < until {
            Numbers::Missing
        } else if self.waiting.load(Relaxed) != 0 {
            Numbers::Waited
        } else {
            Numbers::Written
        }
    }

    fn wait(&self) -> Waiting<'_> {
        self.waiting.fetch_add(1, Relaxed);
        Waiting(self)
    }
}

/// A dispatch waits for its program as long as this lives.
pub(crate) struct Waiting<'a>(&'a Watch);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.waiting.fetch_sub(1, Relaxed);
    }
}

/// The dispatches left out so far: how many, and the last one's program and frame.
struct Gone(Mutex<(u64, String, u64)>);

static GONE: Gone = Gone(Mutex::new((0, String::new(), 0)));

impl Gone {
    fn note(&self, program: &str, frame: u64) {
        let mut gone = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        gone.0 += 1;
        if gone.1 != program {
            program.clone_into(&mut gone.1);
        }
        gone.2 = frame;
    }

    /// Not waited for: a lost card is told of by a thread that must not stand.
    fn said(&self, now: u64) -> String {
        let gone = match self.0.try_lock() {
            Ok(gone) => gone,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return "a dispatch was being left out at that moment".into(),
        };
        let (count, program, frame) = &*gone;
        if *count == 0 {
            return "no dispatch that writes buffers was left out in this run (those of the rays without a structure aside)".into();
        }
        format!(
            "{count} dispatches that write buffers were left out in this run (those of the rays without a structure aside), the \
             last of {program} {} frames before (frame {frame})",
            now.saturating_sub(*frame)
        )
    }
}

/// For the report of a lost card: whether an indirect call may have read numbers that no program wrote.
pub(crate) fn said() -> String {
    GONE.said(crate::frame::current())
}

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on(SWITCH))
}

/// What the indirect call recorded now may do with its numbers.
#[inline]
pub(crate) fn numbers() -> Numbers {
    WATCH.numbers(crate::frame::current)
}

/// A dispatch waits for its program until what this returns is dropped.
pub(crate) fn waits() -> Option<Waiting<'static>> {
    on().then(|| WATCH.wait())
}

/// A dispatch of `program` was left out: it is not there, or what it reads could not be bound.
#[cold]
pub(crate) fn left_out(program: &str) {
    let frame = crate::frame::current();
    GONE.note(program, frame);
    if !on() {
        return;
    }
    WATCH.left_out(frame);
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        tracing::warn!(
            program,
            frame,
            "indirect calls: a dispatch was left out; what it writes is old memory, so the numbers of indirect \
             calls are bounded for {KEPT} frames after each such dispatch (said once; {SWITCH})"
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dispatch_left_out_is_remembered_for_the_frames_after_it() {
        let watch = Watch::new();
        assert_eq!(watch.numbers(|| panic!("no frame is asked for while nothing is missing")), Numbers::Written);
        watch.left_out(100);
        for (frame, expected) in [(100, Numbers::Missing), (160, Numbers::Missing), (161, Numbers::Written)] {
            assert_eq!(watch.numbers(|| frame), expected, "frame {frame}");
        }
        // A thread that is a frame behind does not shorten it, a later one makes it longer.
        watch.left_out(99);
        assert_eq!(watch.numbers(|| 160), Numbers::Missing);
        watch.left_out(130);
        assert_eq!((watch.numbers(|| 190), watch.numbers(|| 191)), (Numbers::Missing, Numbers::Written));
    }

    #[test]
    fn the_report_of_a_lost_card_says_how_many_were_left_out_and_the_last() {
        let gone = Gone(Mutex::new((0, String::new(), 0)));
        assert!(gone.said(7).starts_with("no dispatch that writes buffers was left out"));
        gone.note("a", 5);
        gone.note("b", 9);
        let text = gone.said(12);
        assert!(text.starts_with("2 dispatches") && text.ends_with(" the last of b 3 frames before (frame 9)"), "{text}");
        let held = gone.0.lock().unwrap();
        assert_eq!(gone.said(12), "a dispatch was being left out at that moment");
        drop(held);
    }

    #[test]
    fn one_left_out_is_in_the_report_without_being_asked_for() {
        assert!(!on(), "{SWITCH} is set for the tests");
        left_out("one of this test");
        assert_eq!(WATCH.numbers(|| 0), Numbers::Written);
        assert!(!crate::host::removal_context().contains("no dispatch that writes buffers"));
    }

    #[test]
    fn a_wait_counts_until_it_ends_and_less_than_a_dispatch_left_out() {
        let watch = Watch::new();
        let (first, second) = (watch.wait(), watch.wait());
        drop(first);
        assert_eq!(watch.numbers(|| 5), Numbers::Waited);
        watch.left_out(5);
        assert_eq!(watch.numbers(|| 5), Numbers::Missing);
        assert_eq!(watch.numbers(|| 5 + KEPT + 1), Numbers::Waited);
        drop(second);
        assert_eq!(watch.numbers(|| 5 + KEPT + 1), Numbers::Written);
    }

    /// The first frame of a run is number 0 too.
    #[test]
    fn a_dispatch_left_out_in_the_first_frame_counts() {
        let watch = Watch::new();
        watch.left_out(0);
        assert_eq!(watch.numbers(|| 0), Numbers::Missing);
    }

    /// Every way a dispatch is left out for want of its program says so, and the calls ask before they run their numbers.
    #[test]
    fn the_dispatches_and_the_calls_are_told() {
        let text = include_str!("draw.rs").replace("\r\n", "\n");
        let of = |from: &str, to: &str| {
            let (_, rest) = text.split_once(from).expect("the function");
            rest.split_once(to).expect("its end").0.to_owned()
        };
        let direct = of("pub(crate) fn dispatch(&mut self", "// One relaxed load without");
        assert_eq!(direct.matches("note_unwritten(self.pipeline as This)").count(), 2, "skipped, and no host pipeline");
        assert_eq!(direct.matches("self.note_unbound()").count(), 1, "what it reads is not bound");
        let indirect = of("pub(crate) fn execute_indirect(", "\n/// The thread groups that hold `threads`");
        assert_eq!(indirect.matches("note_unwritten(self.pipeline as This)").count(), 5, "its record or count not found, and not bounded");
        assert_eq!(indirect.matches("self.note_unbound()").count(), 1, "what it reads is not bound");
        assert!(indirect.find("crate::unwritten::numbers()").unwrap() < indirect.find("ExecuteIndirect(").unwrap());
    }
}
