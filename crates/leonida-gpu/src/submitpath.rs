//! What the threads that submit spend on the account of title memory that
//! goes up, for the copy queue's minute line (`crate::copyshare`), in
//! every build: whether the bytes are written in place (`crate::cardwrite`)
//! or staged for the copy queue, the time is read the same way, so the two
//! can be set side by side.
//!
//! - Buffer objects used under an open write lock go up at the submission
//!   that runs their lists (`Host::submit`), on the submitting thread:
//!   their number and time ([`open_uses_took`]).
//! - Write-lock closes of buffer objects and taken buffers go up on the
//!   thread that closes (`crate::wcheap`): their number and time, and the
//!   same for the closes made on a thread that has submitted
//!   ([`closed`], [`submitting`]).
//! - An enqueue of the title's lists announces its transient pages on the
//!   thread that enqueues (`crate::heapfeed::enqueue_took`); the time from
//!   its end to that thread's next submission reaching its lists
//!   ([`enqueue_ended`], [`lists_reached`]) is what that thread had for
//!   other work in between.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Buffer objects used under an open write lock that went up at
/// submissions, and their nanoseconds.
pub(crate) const OPEN_USES: usize = 0;
pub(crate) const OPEN_USES_NS: usize = 1;
/// Write-lock closes that went up (or were looked up), their nanoseconds;
/// those on a thread that has submitted, and theirs.
pub(crate) const CLOSES: usize = 2;
pub(crate) const CLOSES_NS: usize = 3;
pub(crate) const CLOSES_SUBMITTER: usize = 4;
pub(crate) const CLOSES_SUBMITTER_NS: usize = 5;
/// Enqueues that announced bytes; those whose thread reached a
/// submission's lists next, and the nanoseconds from the enqueue's end to
/// that point.
pub(crate) const ENQUEUES: usize = 6;
pub(crate) const ENQUEUES_REACHED: usize = 7;
pub(crate) const ENQUEUE_TO_LISTS_NS: usize = 8;
/// How many counts [`taken`] hands over.
pub(crate) const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    /// This thread has made a host submission.
    static SUBMITTER: Cell<bool> = const { Cell::new(false) };
    /// The end of this thread's last enqueue that announced bytes, until
    /// its next submission reaches its lists.
    static ENQUEUED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The process's counts, or a test's own.
type Counts = [AtomicU64; COUNTS];

fn add(count: &Counts, at: usize, n: u64) {
    count[at].fetch_add(n, Relaxed);
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// The calling thread makes a host submission (`Host::submit`).
pub(crate) fn submitting() {
    SUBMITTER.set(true);
}

/// An enqueue that announced bytes ended on the calling thread.
pub(crate) fn enqueue_ended() {
    enqueue_ended_into(&COUNT);
}

fn enqueue_ended_into(count: &Counts) {
    add(count, ENQUEUES, 1);
    ENQUEUED.set(Some(Instant::now()));
}

/// The calling thread's submission reached its lists (after
/// `crate::heapfeed::before_lists`): the time since this thread's last
/// enqueue, if one came since its last lists.
pub(crate) fn lists_reached() {
    lists_reached_into(&COUNT);
}

fn lists_reached_into(count: &Counts) {
    if let Some(ended) = ENQUEUED.take() {
        add(count, ENQUEUES_REACHED, 1);
        add(count, ENQUEUE_TO_LISTS_NS, nanos(ended.elapsed()));
    }
}

/// `n` buffer objects used under an open write lock went up at a
/// submission, in `took`.
pub(crate) fn open_uses_took(n: u64, took: Duration) {
    open_uses_took_into(&COUNT, n, took);
}

fn open_uses_took_into(count: &Counts, n: u64, took: Duration) {
    add(count, OPEN_USES, n);
    add(count, OPEN_USES_NS, nanos(took));
}

/// A write-lock close went up (or was looked up) in `took`, on the calling
/// thread.
pub(crate) fn closed(took: Duration) {
    closed_into(&COUNT, took);
}

fn closed_into(count: &Counts, took: Duration) {
    let ns = nanos(took);
    add(count, CLOSES, 1);
    add(count, CLOSES_NS, ns);
    if SUBMITTER.get() {
        add(count, CLOSES_SUBMITTER, 1);
        add(count, CLOSES_SUBMITTER_NS, ns);
    }
}

/// The counts since the last call ([`COUNTS`]), from 0 again.
pub(crate) fn taken() -> [u64; COUNTS] {
    taken_from(&COUNT)
}

fn taken_from(count: &Counts) -> [u64; COUNTS] {
    std::array::from_fn(|i| count[i].swap(0, Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test's own counts: the process's are also counted by other tests'
    /// threads (an enqueue's time, a close), which run at the same time.
    fn counts() -> Counts {
        [const { AtomicU64::new(0) }; COUNTS]
    }

    fn reset_here() {
        SUBMITTER.set(false);
        ENQUEUED.set(None);
    }

    #[test]
    fn an_enqueue_then_lists_on_the_same_thread_count_the_time_between() {
        reset_here();
        let k = counts();
        enqueue_ended_into(&k);
        std::thread::sleep(Duration::from_millis(3));
        lists_reached_into(&k);
        let c = taken_from(&k);
        assert_eq!((c[ENQUEUES], c[ENQUEUES_REACHED]), (1, 1));
        assert!(
            c[ENQUEUE_TO_LISTS_NS] >= 3_000_000,
            "{}",
            c[ENQUEUE_TO_LISTS_NS]
        );
        assert!(
            c[ENQUEUE_TO_LISTS_NS] < 1_000_000_000,
            "{}",
            c[ENQUEUE_TO_LISTS_NS]
        );
    }

    #[test]
    fn lists_with_no_enqueue_before_them_count_nothing() {
        reset_here();
        let k = counts();
        lists_reached_into(&k);
        enqueue_ended_into(&k);
        lists_reached_into(&k);
        lists_reached_into(&k);
        let c = taken_from(&k);
        assert_eq!(
            (c[ENQUEUES], c[ENQUEUES_REACHED]),
            (1, 1),
            "only the lists after the enqueue take it"
        );
    }

    #[test]
    fn an_enqueue_whose_lists_come_on_another_thread_is_not_reached() {
        reset_here();
        let k = counts();
        enqueue_ended_into(&k);
        std::thread::scope(|t| {
            t.spawn(|| lists_reached_into(&k));
        });
        let c = taken_from(&k);
        assert_eq!(
            (c[ENQUEUES], c[ENQUEUES_REACHED], c[ENQUEUE_TO_LISTS_NS]),
            (1, 0, 0)
        );
        reset_here();
    }

    #[test]
    fn a_second_enqueue_before_the_lists_counts_twice_and_reaches_once_from_the_last() {
        reset_here();
        let k = counts();
        enqueue_ended_into(&k);
        std::thread::sleep(Duration::from_millis(30));
        enqueue_ended_into(&k);
        lists_reached_into(&k);
        let c = taken_from(&k);
        assert_eq!((c[ENQUEUES], c[ENQUEUES_REACHED]), (2, 1));
        assert!(
            c[ENQUEUE_TO_LISTS_NS] < 30_000_000,
            "timed from the last enqueue: {}",
            c[ENQUEUE_TO_LISTS_NS]
        );
    }

    #[test]
    fn a_close_counts_on_the_submitters_line_only_on_a_thread_that_submitted() {
        reset_here();
        let k = counts();
        closed_into(&k, Duration::from_micros(5));
        submitting();
        closed_into(&k, Duration::from_micros(7));
        let c = taken_from(&k);
        assert_eq!(
            [
                c[CLOSES],
                c[CLOSES_NS],
                c[CLOSES_SUBMITTER],
                c[CLOSES_SUBMITTER_NS]
            ],
            [2, 12_000, 1, 7_000]
        );
        reset_here();
    }

    #[test]
    fn open_uses_add_their_number_and_time() {
        reset_here();
        let k = counts();
        open_uses_took_into(&k, 3, Duration::from_micros(40));
        open_uses_took_into(&k, 0, Duration::from_micros(1));
        let c = taken_from(&k);
        assert_eq!([c[OPEN_USES], c[OPEN_USES_NS]], [3, 41_000]);
    }

    /// The text from `start` to the first `end` after it, in `source`.
    fn span<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
        let from = source.find(start).unwrap_or_else(|| panic!("{start}"));
        let to = from
            + source[from..]
                .find(end)
                .unwrap_or_else(|| panic!("the end of {start}"));
        &source[from..to]
    }

    fn submit_body(host: &str) -> &str {
        span(host, "\n    fn submit<'a>(", "\n    }\n")
    }

    /// The minute line takes the counts at each second it sums.
    #[test]
    fn the_minute_line_takes_these_counts() {
        let code = include_str!("copyshare.rs").replace("\r\n", "\n");
        let second = span(&code, "\nfn second_into(", "\n}\n");
        assert_eq!(
            second
                .matches("minute.add_submit(crate::submitpath::taken());")
                .count(),
            1,
            "{second}"
        );
    }

    /// A submission marks its thread first, and its lists take the
    /// thread's last enqueue right after the fed heap's writes in flight
    /// are met.
    #[test]
    fn a_submission_marks_its_thread_and_its_lists_take_the_enqueue() {
        let host = include_str!("host.rs").replace("\r\n", "\n");
        let body = submit_body(&host);
        let marked = body
            .find("\n        crate::submitpath::submitting();\n")
            .expect("the thread marked");
        let first_lock = body.find(".lock()").unwrap_or(usize::MAX);
        assert!(
            marked < first_lock,
            "marked before the submission waits for anything"
        );
        assert_eq!(
            body.matches("\n        crate::heapfeed::before_lists();\n        crate::submitpath::lists_reached();\n").count(),
            1,
            "the lists reached right after the writes in flight are met"
        );
    }

    /// The uploads of objects used under an open write lock are timed
    /// around the loop that sends them, with the number sent.
    #[test]
    fn a_submissions_open_uses_are_timed() {
        let host = include_str!("host.rs").replace("\r\n", "\n");
        let body = submit_body(&host);
        let began = body
            .find("let open_uses_began = std::time::Instant::now();")
            .expect("the clock read before the loop");
        let sent = body
            .find("crate::bufobj::sent_at_submission(")
            .expect("the uploads");
        let took = body
            .find("crate::submitpath::open_uses_took(open_uses_sent, open_uses_began.elapsed());")
            .expect("their time");
        assert!(began < sent && sent < took, "around the loop");
        assert_eq!(
            body.matches("open_uses_sent += 1;").count(),
            1,
            "each object sent counted once"
        );
    }

    /// Both closes that go up, a buffer object's and a taken buffer's, are
    /// timed where `crate::wcheap` sends them.
    #[test]
    fn the_closes_that_go_up_are_timed() {
        let code = include_str!("wcheap.rs").replace("\r\n", "\n");
        let object = span(
            &code,
            "let how = crate::shadow::object_written(&object);",
            "return;",
        );
        assert!(object.contains("crate::submitpath::closed("), "{object}");
        let taken = span(
            &code,
            "let now = crate::shadow::taken_written(resource.memory as u64);",
            "return;",
        );
        assert!(taken.contains("crate::submitpath::closed("), "{taken}");
        assert_eq!(code.matches("crate::submitpath::closed(").count(), 2);
    }

    /// An enqueue that announced bytes ends on its thread where its time is
    /// counted.
    #[test]
    fn an_enqueues_end_is_noted_where_its_time_is_counted() {
        let code = include_str!("heapfeed.rs").replace("\r\n", "\n");
        let took = span(&code, "\npub fn enqueue_took(", "\n}\n");
        assert_eq!(
            took.matches("crate::submitpath::enqueue_ended();").count(),
            1,
            "{took}"
        );
    }

    #[test]
    fn taken_counts_from_zero_again() {
        reset_here();
        let k = counts();
        closed_into(&k, Duration::from_micros(2));
        enqueue_ended_into(&k);
        assert_ne!(taken_from(&k), [0; COUNTS]);
        assert_eq!(taken_from(&k), [0; COUNTS]);
        reset_here();
    }
}
