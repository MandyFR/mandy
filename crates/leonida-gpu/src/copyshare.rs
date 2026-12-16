//! Which copies the host queues' waits for the copy queue stood behind, and
//! the copy queue's line once a minute.
//!
//! A host submission's queue goes behind the copy queue's latest fence
//! signal (`crate::host`, `Host::behind_copies`), whatever classes of copies
//! were sent before that signal. [`Share`] keeps, per signal, the classes
//! sent since the signal before it, so that a wait can be counted by what it
//! stood behind: the fed graphics heap's copies alone, those and others',
//! or others' alone. [`Minute`] sums the per-second counts of
//! `crate::host`'s `copy_line` and of `crate::heapfeed`'s `line` and says
//! them at INFO once a minute, in every build and with no switch.

// Not wired yet: the host calls in from the next change on.
#![allow(dead_code)]

/// The bit of copy class `class` (`crate::host::CopyClass as usize`).
pub(crate) const fn bit(class: usize) -> u8 {
    1 << class
}

/// The fed graphics heap's bit (`CopyClass::Heap`).
pub(crate) const HEAP: u8 = bit(0);

/// Signals kept.
const RING: usize = 64;

/// Per fence signal of the copy queue, the classes of the copies sent since
/// the signal before it.
pub(crate) struct Share {
    pending: u8,
    ring: [(u64, u8); RING],
}

/// What a wait stood behind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Behind {
    /// The fed graphics heap's copies and no others.
    HeapAlone = 0,
    /// The fed heap's copies and others'.
    HeapAndOthers = 1,
    /// Others' alone.
    OthersAlone = 2,
    /// A signal in between is no longer kept.
    NotKept = 3,
}

impl Share {
    pub(crate) const fn new() -> Share {
        Share {
            pending: 0,
            ring: [(0, 0); RING],
        }
    }

    /// Copies of `classes` were sent to the copy queue.
    pub(crate) fn sent(&mut self, classes: u8) {
        self.pending |= classes;
    }

    /// The copy queue's fence was signalled with `value`, behind everything
    /// sent so far.
    pub(crate) fn signalled(&mut self, value: u64) {
        self.ring[(value % RING as u64) as usize] = (value, std::mem::take(&mut self.pending));
    }

    /// A queue that was behind `waited` goes behind `value`: the classes of
    /// the copies it newly stands behind; `None` if a signal in
    /// `(waited, value]` is no longer kept.
    pub(crate) fn behind(&self, waited: u64, value: u64) -> Option<u8> {
        if value <= waited {
            return Some(0);
        }
        if value - waited > RING as u64 {
            return None;
        }
        let mut classes = 0;
        for v in waited + 1..=value {
            let (kept, of) = self.ring[(v % RING as u64) as usize];
            if kept != v {
                return None;
            }
            classes |= of;
        }
        Some(classes)
    }
}

/// [`Behind`] of what [`Share::behind`] answered.
pub(crate) fn kind(classes: Option<u8>) -> Behind {
    match classes {
        None => Behind::NotKept,
        Some(c) if c == HEAP => Behind::HeapAlone,
        Some(c) if c & HEAP != 0 => Behind::HeapAndOthers,
        Some(_) => Behind::OthersAlone,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_stands_behind_the_classes_sent_since_the_value_it_had() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(1));
        share.sent(bit(2));
        share.signalled(2);
        share.sent(HEAP);
        share.signalled(3);
        assert_eq!(share.behind(0, 1), Some(HEAP));
        assert_eq!(share.behind(1, 2), Some(bit(1) | bit(2)));
        assert_eq!(share.behind(0, 3), Some(HEAP | bit(1) | bit(2)));
        assert_eq!(share.behind(2, 3), Some(HEAP));
        assert_eq!(share.behind(3, 3), Some(0), "nothing new to stand behind");
    }

    #[test]
    fn classes_sent_after_a_signal_wait_for_the_next_one() {
        let mut share = Share::new();
        share.sent(HEAP);
        share.signalled(1);
        share.sent(bit(3));
        assert_eq!(
            share.behind(0, 1),
            Some(HEAP),
            "the pieces' copies are behind no signal yet"
        );
        share.signalled(2);
        assert_eq!(share.behind(1, 2), Some(bit(3)));
    }

    #[test]
    fn a_signal_no_longer_kept_is_said_so() {
        let mut share = Share::new();
        for value in 1..=(RING as u64 + 5) {
            share.sent(HEAP);
            share.signalled(value);
        }
        assert_eq!(share.behind(0, 3), None, "signals 1 to 3 were overwritten");
        assert_eq!(
            share.behind(0, RING as u64 + 5),
            None,
            "more signals than are kept"
        );
        assert_eq!(share.behind(RING as u64, RING as u64 + 5), Some(HEAP));
        assert_eq!(
            share.behind(RING as u64 + 5, RING as u64 + 7),
            None,
            "a signal never made here (another signaller) is not kept"
        );
    }

    #[test]
    fn a_wait_is_named_by_the_fed_heaps_part_in_it() {
        assert_eq!(kind(Some(HEAP)), Behind::HeapAlone);
        assert_eq!(kind(Some(HEAP | bit(2))), Behind::HeapAndOthers);
        assert_eq!(kind(Some(bit(1) | bit(3))), Behind::OthersAlone);
        assert_eq!(kind(Some(0)), Behind::OthersAlone);
        assert_eq!(kind(None), Behind::NotKept);
    }
}
