//! Which instructions of ours read title memory and answer for their own faults.
//!
//! The online engine follows the title's pointers, and one may lead to memory that is gone: a few instructions take the
//! bytes, and a fault handler of theirs answers a fault on them with « nothing there » (`leonida_coop`, `reads.rs`). Other
//! handlers serve the title's own accesses, and two of them commit the page that was touched, for good
//! (`leonida_gpu::wcdemand`, `leonida_hle`'s alias pool): a dead pointer would take memory and read as zeroes. Windows asks
//! the handler that was registered last first, and nothing fixes that order. So those two ask here whose the fault is.
//!
//! And some memory is away for a moment, while the runtime changes a view of it (`leonida_gpu::title_memory_remapping`). Who
//! found nothing there has to know whether that was why, without a question to the system: the changes that ended are counted
//! ([`changes_over`]), and one that ended since before the read may have been the reason.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// From the first of the instructions to behind the last.
static FROM: AtomicUsize = AtomicUsize::new(0);
static END: AtomicUsize = AtomicUsize::new(0);

/// These instructions answer for themselves, from now on. Told once, before the first of them runs.
pub fn answer_for_themselves(from: usize, end: usize) {
    END.store(end, Ordering::Release);
    FROM.store(from, Ordering::Release);
}

/// Whether the instruction at `at` does. Takes no lock: it is asked in a fault.
pub fn answers_for_itself(at: usize) -> bool {
    let from = FROM.load(Ordering::Acquire);
    from != 0 && from <= at && at < END.load(Ordering::Acquire)
}

static CHANGES_OVER: AtomicU64 = AtomicU64::new(0);

/// How many changes of what title memory shows have ended.
#[inline]
pub fn changes_over() -> u64 {
    CHANGES_OVER.load(Ordering::Acquire)
}

/// One more: all is mapped again.
pub fn a_change_is_over() {
    CHANGES_OVER.fetch_add(1, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_told_answers_for_itself() {
        assert!(!answers_for_itself(0) && !answers_for_itself(0x1000));
        answer_for_themselves(0x1000, 0x1010);
        assert_eq!([0xFFF, 0x1000, 0x100F, 0x1010].map(answers_for_itself), [false, true, true, false]);
    }
}
