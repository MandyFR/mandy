//! What the threads that submit spend on the account of title memory that
//! goes up, for the copy queue's minute line (`crate::copyshare`), in
//! every build: whether the bytes are written in place (`crate::cardwrite`)
//! or staged for the copy queue, the time is read the same way, so the two
//! can be set side by side.
//!
//! - Buffer objects used under an open write lock go up at the submission
//!   that runs their lists (`Host::submit`), on the submitting thread:
//!   their number and time, when one went up ([`open_uses_took`]); and the
//!   copies a submission records and sends to the copy queue, their time
//!   ([`sends_took`]).
//! - Write-lock closes of buffer objects and taken buffers that go up, on
//!   the thread that closes (`crate::wcheap`): their number and time, and
//!   the same for the closes made on a thread that handed the title's lists
//!   over in this frame or the one before ([`closed`],
//!   [`title_submits`]).
//! - An enqueue of the title's lists announces its transient pages on the
//!   thread that enqueues (`crate::heapfeed::enqueue_took`); the time from
//!   the last such end to that thread's next submission reaching its lists
//!   ([`enqueue_ended`], [`lists_reached`]) is what that thread did in
//!   between. Marks older than [`STALE`] (a load, a thread that enqueues
//!   and seldom submits) are counted apart and left out of the time.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Buffer objects used under an open write lock that went up at
/// submissions, and the nanoseconds of the submissions' loops that sent
/// one.
pub(crate) const OPEN_USES: usize = 0;
pub(crate) const OPEN_USES_NS: usize = 1;
/// The nanoseconds submissions spent recording and sending copies to the
/// copy queue (buffer objects', taken buffers', the fed heap's).
pub(crate) const SENDS_NS: usize = 2;
/// Write-lock closes that went up, their nanoseconds; those on a thread
/// that handed the title's lists over in this frame or the one before, and
/// theirs.
pub(crate) const CLOSES: usize = 3;
pub(crate) const CLOSES_NS: usize = 4;
pub(crate) const CLOSES_SUBMITTER: usize = 5;
pub(crate) const CLOSES_SUBMITTER_NS: usize = 6;
/// Enqueues that announced bytes; of them, those whose thread reached a
/// submission's lists within [`STALE`] of the last.
pub(crate) const ENQUEUES: usize = 7;
pub(crate) const ENQUEUES_REACHED: usize = 8;
/// Lists reached after an enqueue on their thread within [`STALE`], and the
/// nanoseconds from that enqueue's end; lists reached later, left out.
pub(crate) const REACHES: usize = 9;
pub(crate) const ENQUEUE_TO_LISTS_NS: usize = 10;
pub(crate) const STALE_REACHES: usize = 11;
/// How many counts [`taken`] hands over.
pub(crate) const COUNTS: usize = 12;

/// An enqueue's mark older than this when its thread's lists come is not
/// timed ([`STALE_REACHES`]).
pub(crate) const STALE: Duration = Duration::from_millis(100);

/// The process's counts, or a test's own.
type Counts = [AtomicU64; COUNTS];

static COUNT: Counts = [const { AtomicU64::new(0) }; COUNTS];

thread_local! {
    /// 1 + the frame (`crate::queue::presented`) in which this thread last
    /// handed the title's lists over; 0: never.
    static SUBMITTER: Cell<u64> = const { Cell::new(0) };
    /// The end of this thread's last enqueue that announced bytes, and how
    /// many came since its last lists.
    static ENQUEUED: Cell<Option<(Instant, u64)>> = const { Cell::new(None) };
}

fn add(count: &Counts, at: usize, n: u64) {
    count[at].fetch_add(n, Relaxed);
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// The calling thread hands the title's lists over (the title's
/// `ExecuteCommandLists`, `crate::queue`) in frame `frame`.
pub(crate) fn title_submits(frame: u64) {
    SUBMITTER.set(frame.saturating_add(1));
}

/// An enqueue that announced bytes ended on the calling thread.
pub(crate) fn enqueue_ended() {
    enqueue_ended_into(&COUNT, Instant::now());
}

fn enqueue_ended_into(count: &Counts, now: Instant) {
    add(count, ENQUEUES, 1);
    // Enqueues since a mark older than the bound were never reached here.
    let since = ENQUEUED
        .get()
        .filter(|&(ended, _)| now.saturating_duration_since(ended) <= STALE)
        .map_or(0, |(_, n)| n);
    ENQUEUED.set(Some((now, since + 1)));
}

/// The calling thread's submission reached its lists (before
/// `crate::heapfeed::before_lists`, which in place may wait).
pub(crate) fn lists_reached() {
    if ENQUEUED.get().is_some() {
        lists_reached_into(&COUNT, Instant::now());
    }
}

/// The calling thread's title submission was held whole (its lists run
/// later, maybe elsewhere): its enqueue mark is dropped.
pub(crate) fn lists_held() {
    ENQUEUED.set(None);
}

fn lists_reached_into(count: &Counts, now: Instant) {
    let Some((ended, enqueues)) = ENQUEUED.take() else {
        return;
    };
    let gap = now.saturating_duration_since(ended);
    if gap > STALE {
        add(count, STALE_REACHES, 1);
        return;
    }
    add(count, ENQUEUES_REACHED, enqueues);
    add(count, REACHES, 1);
    add(count, ENQUEUE_TO_LISTS_NS, nanos(gap));
}

/// `n` buffer objects used under an open write lock went up at a
/// submission, whose loop took `took`; nothing is counted when none did.
pub(crate) fn open_uses_took(n: u64, took: Duration) {
    open_uses_took_into(&COUNT, n, took);
}

fn open_uses_took_into(count: &Counts, n: u64, took: Duration) {
    if n > 0 {
        add(count, OPEN_USES, n);
        add(count, OPEN_USES_NS, nanos(took));
    }
}

/// A submission recorded and sent its copies in `took`.
pub(crate) fn sends_took(took: Duration) {
    sends_took_into(&COUNT, took);
}

fn sends_took_into(count: &Counts, took: Duration) {
    add(count, SENDS_NS, nanos(took));
}

/// A write-lock close went up in `took`, on the calling thread.
pub(crate) fn closed(took: Duration) {
    closed_into(&COUNT, took, crate::queue::presented());
}

fn closed_into(count: &Counts, took: Duration, frame: u64) {
    let ns = nanos(took);
    add(count, CLOSES, 1);
    add(count, CLOSES_NS, ns);
    // 1 + the frame of this thread's last handing over; this frame or the
    // one before.
    let last = SUBMITTER.get();
    if last != 0 && frame <= last {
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
        SUBMITTER.set(0);
        ENQUEUED.set(None);
    }

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn an_enqueue_then_lists_on_the_same_thread_count_the_time_between() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        lists_reached_into(&k, t + 3 * MS);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS],
                c[STALE_REACHES]
            ],
            [1, 1, 1, 3_000_000, 0]
        );
    }

    #[test]
    fn lists_with_no_enqueue_before_them_count_nothing() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        lists_reached_into(&k, t);
        enqueue_ended_into(&k, t);
        lists_reached_into(&k, t + MS);
        lists_reached_into(&k, t + 2 * MS);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS]
            ],
            [1, 1, 1, 1_000_000],
            "only the lists after the enqueue take it"
        );
    }

    #[test]
    fn an_enqueue_whose_lists_come_on_another_thread_is_not_reached() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        std::thread::scope(|s| {
            s.spawn(|| lists_reached_into(&k, t + MS));
        });
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS]
            ],
            [1, 0, 0, 0]
        );
        reset_here();
    }

    /// Every enqueue before the lists reached them; the time is from the
    /// last, the tightest window a write after it had.
    #[test]
    fn enqueues_before_the_lists_all_reach_them_and_are_timed_from_the_last() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        enqueue_ended_into(&k, t + 30 * MS);
        enqueue_ended_into(&k, t + 40 * MS);
        lists_reached_into(&k, t + 45 * MS);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS]
            ],
            [3, 3, 1, 5_000_000]
        );
    }

    /// A mark older than [`STALE`] when the lists come (a load, a thread
    /// that seldom submits) is counted apart, its time left out, and its
    /// enqueues not reached.
    #[test]
    fn a_stale_mark_is_left_out_of_the_time() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        enqueue_ended_into(&k, t + MS);
        lists_reached_into(&k, t + MS + STALE + MS);
        enqueue_ended_into(&k, t + 200 * MS);
        lists_reached_into(&k, t + 200 * MS + STALE);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS],
                c[STALE_REACHES]
            ],
            [3, 1, 1, nanos(STALE), 1],
            "the first lists stale, the second at the bound timed"
        );
    }

    /// An enqueue after a mark older than [`STALE`] counts from 1 again: the
    /// enqueues before it were never reached on this thread.
    #[test]
    fn an_enqueue_after_a_stale_mark_counts_from_one_again() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        enqueue_ended_into(&k, t + MS);
        enqueue_ended_into(&k, t + 200 * MS);
        lists_reached_into(&k, t + 201 * MS);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[ENQUEUE_TO_LISTS_NS]
            ],
            [3, 1, 1, 1_000_000]
        );
    }

    /// The title's lists held at a wait run later, maybe on another thread:
    /// the mark is dropped, and the thread's next lists take none.
    #[test]
    fn a_held_submission_drops_the_mark() {
        reset_here();
        let k = counts();
        let t = Instant::now();
        enqueue_ended_into(&k, t);
        lists_held();
        lists_reached_into(&k, t + MS);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[ENQUEUES],
                c[ENQUEUES_REACHED],
                c[REACHES],
                c[STALE_REACHES]
            ],
            [1, 0, 0, 0]
        );
    }

    /// A submission given to its queue (`submit_cut`) drops its thread's
    /// mark last, once what of it was free ran here (and took the mark):
    /// what is still held runs later, maybe on another thread.
    #[test]
    fn the_titles_held_submission_drops_the_mark() {
        let code = include_str!("queue.rs").replace("\r\n", "\n");
        let from = code.find("\nfn submit_cut(").expect("submit_cut");
        let body = &code[from..from + code[from..].find("\n}\n").expect("its end")];
        let released = body.rfind("    release_held(false, Releaser::Queue);\n").expect("what is free runs");
        let dropped = body.rfind("    crate::submitpath::lists_held();").expect("the mark dropped");
        assert!(released < dropped, "after what is free ran here: {body}");
        assert!(body[dropped..].trim_end().ends_with("crate::submitpath::lists_held();"), "the last thing done: {body}");
        assert_eq!(code.matches("crate::submitpath::lists_held()").count(), 1, "once, in submit_cut");
    }

    /// The lists a thread reached take its enqueue mark; without a mark
    /// nothing is taken.
    #[test]
    fn the_lists_reached_take_this_threads_mark() {
        reset_here();
        enqueue_ended();
        assert!(ENQUEUED.get().is_some(), "marked");
        lists_reached();
        assert!(ENQUEUED.get().is_none(), "taken");
        lists_reached();
        assert!(ENQUEUED.get().is_none(), "nothing to take");
    }

    /// A close counts on the submitters' line only on a thread that handed
    /// the title's lists over in this frame or the one before.
    #[test]
    fn a_close_counts_as_the_submitters_only_on_a_thread_that_submitted_lately() {
        reset_here();
        let k = counts();
        let us = Duration::from_micros(1);
        closed_into(&k, 5 * us, 10);
        title_submits(10);
        closed_into(&k, 7 * us, 10);
        closed_into(&k, 11 * us, 11);
        closed_into(&k, 13 * us, 12);
        let c = taken_from(&k);
        assert_eq!(
            [
                c[CLOSES],
                c[CLOSES_NS],
                c[CLOSES_SUBMITTER],
                c[CLOSES_SUBMITTER_NS]
            ],
            [4, 36_000, 2, 18_000],
            "frame 10 and 11 count, frame 12 is two frames on"
        );
        reset_here();
    }

    #[test]
    fn a_thread_that_never_submitted_is_not_the_submitters_even_at_frame_0() {
        reset_here();
        let k = counts();
        closed_into(&k, MS, 0);
        let c = taken_from(&k);
        assert_eq!([c[CLOSES], c[CLOSES_SUBMITTER]], [1, 0]);
    }

    #[test]
    fn open_uses_add_their_number_and_time_only_when_one_went_up() {
        reset_here();
        let k = counts();
        let us = Duration::from_micros(1);
        open_uses_took_into(&k, 3, 40 * us);
        open_uses_took_into(&k, 0, us);
        let c = taken_from(&k);
        assert_eq!([c[OPEN_USES], c[OPEN_USES_NS]], [3, 40_000]);
    }

    #[test]
    fn sends_add_their_time() {
        let k = counts();
        sends_took_into(&k, 2 * MS);
        sends_took_into(&k, MS);
        assert_eq!(taken_from(&k)[SENDS_NS], 3_000_000);
    }

    #[test]
    fn taken_counts_from_zero_again() {
        reset_here();
        let k = counts();
        closed_into(&k, MS, 0);
        enqueue_ended_into(&k, Instant::now());
        assert_ne!(taken_from(&k), [0; COUNTS]);
        assert_eq!(taken_from(&k), [0; COUNTS]);
        reset_here();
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

    /// The minute line takes the counts as it sums each second, before it
    /// says the minute.
    #[test]
    fn the_minute_line_takes_these_counts() {
        let code = include_str!("copyshare.rs").replace("\r\n", "\n");
        let second = span(&code, "\npub(crate) fn second(", "\n}\n");
        assert_eq!(
            second.matches("crate::submitpath::taken()").count(),
            1,
            "{second}"
        );
        let into = span(&code, "\nfn second_into(", "\n}\n");
        let added = into.find("minute.add_submit(submit);").expect("summed");
        let said = into.find("minute.said(").expect("said");
        assert!(added < said, "summed before the minute is said: {into}");
    }

    /// The title's own submission marks its thread with the frame.
    #[test]
    fn the_titles_submission_marks_its_thread() {
        let code = include_str!("queue.rs").replace("\r\n", "\n");
        let execute = span(&code, "\nextern \"system\" fn execute(this: This,", "\n}\n");
        let marked = execute
            .find("crate::submitpath::title_submits(presented());")
            .expect("marked");
        let cut = execute
            .find("submit_cut(this, lists);")
            .expect("the submission");
        assert!(marked < cut, "before the lists go: {execute}");
        assert_eq!(code.matches("crate::submitpath::title_submits(").count(), 1);
    }

    /// The lists take the thread's last enqueue right before the fed heap's
    /// writes in flight are met (in place that may wait: the wait is not
    /// part of the time), once a submission.
    #[test]
    fn a_submissions_lists_take_the_enqueue_before_the_writes_in_flight() {
        let host = include_str!("host.rs").replace("\r\n", "\n");
        let body = submit_body(&host);
        assert_eq!(
            body.matches(
                "\n        crate::submitpath::lists_reached();\n        crate::heapfeed::before_lists();\n"
            )
            .count(),
            1
        );
        assert_eq!(
            host.matches("crate::submitpath::lists_reached()").count(),
            1
        );
    }

    /// The uploads of objects used under an open write lock are timed
    /// around the loop that sends them; an object counts when it went up.
    #[test]
    fn a_submissions_open_uses_are_timed() {
        let host = include_str!("host.rs").replace("\r\n", "\n");
        let body = submit_body(&host);
        let began = body
            .find("let open_uses_began = std::time::Instant::now();")
            .expect("the clock read before the loop");
        let sent = span(
            body,
            "if matches!(crate::shadow::at_submission(|| crate::shadow::object_written(object)), crate::bufobj::Closed::Sent) {",
            "}",
        );
        assert!(
            sent.contains("open_uses_sent += 1;"),
            "counted where it went up: {sent}"
        );
        let took = body
            .find("crate::submitpath::open_uses_took(open_uses_sent, open_uses_began.elapsed());")
            .expect("their time");
        let sends = body
            .find("crate::submitzones::to(crate::submitzones::Place::SmallSend);")
            .expect("sends");
        assert!(
            began < took && took < sends,
            "around the loop, before the sends"
        );
        assert_eq!(body.matches("open_uses_sent += 1;").count(), 1);
    }

    /// The copies a submission sends, the slab clears' among them, are
    /// timed from the small sends' stage to the lists.
    #[test]
    fn a_submissions_sends_are_timed() {
        let host = include_str!("host.rs").replace("\r\n", "\n");
        let body = submit_body(&host);
        let small = body
            .find("crate::submitzones::to(crate::submitzones::Place::SmallSend);")
            .expect("stage");
        let began = body
            .find("let sends_began = std::time::Instant::now();")
            .expect("the clock");
        let heap = body
            .find("crate::heapfeed::send(self, this_submission);")
            .expect("the heap's copies");
        let zeros = body
            .find("self.flush_slab_zeros(this_submission);")
            .expect("the slab clears' copies");
        let took = body
            .find("crate::submitpath::sends_took(sends_began.elapsed());")
            .expect("the time");
        let reached = body
            .find("crate::submitpath::lists_reached();")
            .expect("lists");
        assert!(
            small < began && began < heap && heap < zeros && zeros < took && took < reached,
            "around the sends"
        );
    }

    /// Both closes, a buffer object's and a taken buffer's, are timed
    /// around the call that sends them, and counted when they went up.
    #[test]
    fn the_closes_that_go_up_are_timed() {
        let code = include_str!("wcheap.rs").replace("\r\n", "\n");
        assert!(code.contains(
            "        let began = std::time::Instant::now();\n        \
             let how = crate::shadow::object_written(&object);\n        \
             if matches!(how, crate::bufobj::Closed::Sent) {\n            \
             crate::submitpath::closed(began.elapsed());\n        }\n"
        ));
        assert!(code.contains(
            "        let began = std::time::Instant::now();\n        \
             let now = crate::shadow::taken_written(resource.memory as u64);\n        \
             if now == Some(true) {\n            \
             crate::submitpath::closed(began.elapsed());\n        }\n"
        ));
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
}
