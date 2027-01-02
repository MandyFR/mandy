//! What each thread waited in the frame that goes on, for a long frame's line (`docs/PC_RENDER.md`, "Long frames").
//!
//! [`super::slow`] has the longest wait of each kind. Seventy short ones of one thread hold a frame up as well as one long one does, and the longest of
//! them says nothing of that. All threads together say too much: they stand side by side. So each thread has a sum of its own here.
//!
//! A frame is the time between two pictures the window shows, for every thread the same. Of a wait that had begun before, only what lies behind the
//! frame's beginning counts. One that still goes on when the picture is shown did not keep that picture, and counts in the frame it ends in.
//!
//! A thread writes only to its own place, without a lock and without an instruction that locks the others out. The sums of the frame before stay while
//! the next one's are made: whoever shows the picture reads them there.
use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::time::Instant;

use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use super::slow::{KINDS, Sums};

/// So many threads have a place. (The engine has some forty that come here.) Those beyond that are left out.
const PLACES: usize = 128;
/// A thread's last waits, of which some may lie inside the next one that is noted.
const LAST: usize = 8;
/// A place where nothing was noted for so long (nanoseconds) may go to another thread: threads end, and nobody says so.
const GONE: u64 = 30_000_000_000;

/// One frame of a thread's: which (when it began), and of each kind how long (nanoseconds) and how often.
struct Frame {
    of: AtomicU64,
    waited: [[AtomicU64; 2]; KINDS],
}

/// (On lines of its own: nobody else writes there.)
#[repr(align(128))]
struct Place {
    /// Who has it (nought: nobody), by the number he was given here, and by Windows' number.
    who: AtomicU32,
    thread: AtomicU32,
    /// This frame and the one before.
    frames: [Frame; 2],
    /// The last waits that lie inside no other: when each began, and how much of the frame it was. How many there were, and how many of them count.
    last: [[AtomicU64; 2]; LAST],
    top: AtomicUsize,
    kept: AtomicUsize,
}

pub(super) struct Books {
    /// When the frame began that goes on (nanoseconds), but for the last bit, which changes with each: that is the half of a place it has.
    begins: AtomicU64,
    given: AtomicU32,
    places: [Place; PLACES],
}

/// A thread's place, and the number it has it by.
type Mine = Cell<(u32, u32)>;

impl Place {
    const fn new() -> Place {
        Place {
            who: AtomicU32::new(0),
            thread: AtomicU32::new(0),
            frames: [const { Frame { of: AtomicU64::new(0), waited: [const { [const { AtomicU64::new(0) }; 2] }; KINDS] } }; 2],
            last: [const { [const { AtomicU64::new(0) }; 2] }; LAST],
            top: AtomicUsize::new(0),
            kept: AtomicUsize::new(0),
        }
    }

    /// The part of a wait that began at `began` which was noted already: other waits lie inside it, and ended before it did. In their place it counts
    /// itself from now on, with `all`.
    fn inside(&self, began: u64, all: u64) -> u64 {
        let (mut top, mut kept, mut noted) = (self.top.load(Relaxed), self.kept.load(Relaxed), 0);
        while kept > 0 && self.last[(top - 1) % LAST][0].load(Relaxed) >= began {
            top -= 1;
            kept -= 1;
            noted += self.last[top % LAST][1].load(Relaxed);
        }
        self.last[top % LAST][0].store(began, Relaxed);
        self.last[top % LAST][1].store(all, Relaxed);
        self.top.store(top + 1, Relaxed);
        self.kept.store((kept + 1).min(LAST), Relaxed);
        noted
    }
}

impl Books {
    pub(super) const fn new() -> Books {
        Books { begins: AtomicU64::new(0), given: AtomicU32::new(0), places: [const { Place::new() }; PLACES] }
    }

    /// The calling thread waited for `on` from `began` until `over`, and says so at once.
    #[inline]
    fn note(&self, mine: &Mine, on: usize, began: u64, over: u64) {
        let (at, who) = mine.get();
        let had = &self.places[at as usize % PLACES];
        let Some(place) = (if who != 0 && had.who.load(Relaxed) == who { Some(had) } else { self.place(mine) }) else { return };
        let begins = self.begins.load(Relaxed);
        let frame = &place.frames[(begins & 1) as usize];
        if frame.of.load(Relaxed) != begins {
            frame.waited.iter().flatten().for_each(|n| n.store(0, Relaxed));
            // (What was noted in another frame is not in this one's sums.)
            place.kept.store(0, Relaxed);
            frame.of.store(begins, Release);
        }
        let all = over.saturating_sub(began.max(begins));
        let own = all.saturating_sub(place.inside(began, all));
        // (Nobody else writes here.)
        let [time, times] = &frame.waited[on];
        time.store(time.load(Relaxed) + own, Relaxed);
        times.store(times.load(Relaxed) + 1, Relaxed);
    }

    /// A place for a thread that has none, or whose place went to another while it noted nothing.
    #[cold]
    fn place(&self, mine: &Mine) -> Option<&Place> {
        let (begins, who) = (self.begins.load(Relaxed), self.given.fetch_add(1, Relaxed) + 1);
        let at = self.places.iter().position(|p| {
            let had = p.who.load(Relaxed);
            let used = p.frames.iter().map(|f| f.of.load(Relaxed)).max().unwrap_or(0);
            (had == 0 || used + GONE < begins) && p.who.compare_exchange(had, who, Relaxed, Relaxed).is_ok()
        })?;
        // SAFETY: always there.
        self.places[at].thread.store(unsafe { GetCurrentThreadId() }, Relaxed);
        mine.set((at as u32, who));
        Some(&self.places[at])
    }

    /// A picture is shown, `now`: the next frame begins. The one that is over, for [`Self::threads`].
    pub(super) fn next(&self, now: u64) -> u64 {
        let was = self.begins.load(Relaxed);
        self.begins.store((now & !1 | !was & 1).max(was + 1), Release);
        was
    }

    /// Who waited in the frame that has just ended: the threads by Windows' numbers and what each waited, the longest first.
    pub(super) fn threads(&self, of: u64) -> Vec<(u32, Sums)> {
        let half = (of & 1) as usize;
        let those = self.places.iter().filter(|p| p.who.load(Relaxed) != 0 && p.frames[half].of.load(Acquire) == of);
        let mut all: Vec<_> = those.map(|p| (p.thread.load(Relaxed), p.frames[half].waited.each_ref().map(|k| k.each_ref().map(|n| n.load(Relaxed))))).collect();
        all.sort_by_key(|(_, sums)| std::cmp::Reverse(sums.iter().map(|[time, _]| time).sum::<u64>()));
        all
    }
}

pub(super) static BOOKS: Books = Books::new();

/// Nanoseconds since the first question.
pub(crate) fn clock(at: Instant) -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    at.saturating_duration_since(*FIRST.get_or_init(|| at)).as_nanos() as u64
}

/// The calling thread waited so long, and has just gone on.
#[inline]
pub(super) fn waited(on: usize, began: Instant, over: Instant) {
    thread_local!(static MINE: Mine = const { Cell::new((0, 0)) });
    // (The later one last: whoever asks first sets the clock.)
    let (began, over) = (clock(began), clock(over));
    MINE.with(|mine| BOOKS.note(mine, on, began, over));
    crate::engine::round::noted(on, began, over);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    fn mine() -> Mine {
        Cell::new((0, 0))
    }

    /// Of one kind, in whole milliseconds, and how often.
    fn of(sums: &Sums, on: usize) -> (u64, u64) {
        ((sums[on][0] + MS / 2) / MS, sums[on][1])
    }

    #[test]
    fn each_thread_has_a_sum_of_its_own_and_begins_anew_with_each_frame() {
        let books = Box::new(Books::new());
        // (Two threads, as far as the books know.)
        let (one, other) = (mine(), mine());
        let first = books.next(1000 * MS);
        assert!(books.threads(first).is_empty());
        for i in 0..70 {
            let at = (1000 + 2 * i) * MS;
            books.note(&one, 0, at, at + 2 * MS);
            books.note(&other, 1, at, at + MS);
        }
        let frame = books.next(1200 * MS);
        books.note(&one, 0, 1201 * MS, 1204 * MS);
        let all = books.threads(frame);
        assert_eq!(all.len(), 2);
        assert_eq!((of(&all[0].1, 0), of(&all[0].1, 1)), ((140, 70), (0, 0)), "the one that waited longest comes first");
        assert_eq!((of(&all[1].1, 0), of(&all[1].1, 1)), ((0, 0), (70, 70)));
        let next = books.next(1300 * MS);
        let all = books.threads(next);
        assert_eq!((all.len(), of(&all[0].1, 0)), (1, (3, 1)), "the other noted nothing in this one");
        let last = books.next(1400 * MS);
        assert!(books.threads(last).is_empty());
    }

    #[test]
    fn of_a_wait_that_goes_over_a_frames_end_each_frame_has_its_part() {
        let books = Box::new(Books::new());
        let one = mine();
        books.next(1000 * MS);
        books.note(&one, 0, 1010 * MS, 1030 * MS);
        // It waits from 1090 on, and the picture is shown at 1100: the wait did not keep that one.
        let before = books.next(1100 * MS);
        assert_eq!(of(&books.threads(before)[0].1, 0), (20, 1));
        books.note(&one, 0, 1090 * MS, 1150 * MS);
        // One that lasts longer than whole frames is no longer than the frame it ends in.
        let frame = books.next(1200 * MS);
        assert_eq!(of(&books.threads(frame)[0].1, 0), (50, 1));
        books.next(1300 * MS);
        books.note(&one, 0, 1160 * MS, 1340 * MS);
        let frame = books.next(1350 * MS);
        assert_eq!(of(&books.threads(frame)[0].1, 0), (40, 1));
    }

    #[test]
    fn a_wait_inside_another_counts_once() {
        let books = Box::new(Books::new());
        let one = mine();
        books.next(1000 * MS);
        // Beside each other; then two inside a third, which has one more inside itself with the next.
        books.note(&one, 0, 1000 * MS, 1010 * MS);
        books.note(&one, 1, 1021 * MS, 1025 * MS);
        books.note(&one, 1, 1026 * MS, 1030 * MS);
        books.note(&one, 2, 1020 * MS, 1040 * MS);
        books.note(&one, 3, 1015 * MS, 1050 * MS);
        books.note(&one, 0, 1050 * MS, 1060 * MS);
        let frame = books.next(1100 * MS);
        let sums = books.threads(frame)[0].1;
        assert_eq!([0, 1, 2, 3].map(|on| of(&sums, on)), [(20, 2), (8, 2), (12, 1), (15, 1)]);
        // One that began in the frame before has inside it what was noted there: that is not taken off here.
        books.note(&one, 1, 1110 * MS, 1190 * MS);
        books.next(1200 * MS);
        books.note(&one, 1, 1205 * MS, 1210 * MS);
        books.note(&one, 2, 1105 * MS, 1220 * MS);
        let frame = books.next(1300 * MS);
        let sums = books.threads(frame)[0].1;
        assert_eq!([1, 2].map(|on| of(&sums, on)), [(5, 1), (15, 1)]);
    }

    #[test]
    fn a_place_nobody_uses_goes_to_another_thread() {
        let books = Box::new(Books::new());
        let all: Vec<Mine> = (0..PLACES).map(|_| mine()).collect();
        books.next(1000 * MS);
        all.iter().for_each(|one| books.note(one, 0, 1000 * MS, 1001 * MS));
        let late = mine();
        books.note(&late, 0, 1000 * MS, 1009 * MS);
        let frame = books.next(1100 * MS);
        assert_eq!(books.threads(frame).len(), PLACES, "no place is left");
        // Half a minute on only the first is still there; what comes gets the second's place, and the second another.
        books.next(1100 * MS + GONE);
        books.note(&all[0], 0, 1100 * MS + GONE, 1101 * MS + GONE);
        books.next(1200 * MS + GONE);
        books.note(&late, 0, 1200 * MS + GONE, 1207 * MS + GONE);
        books.note(&all[1], 0, 1200 * MS + GONE, 1203 * MS + GONE);
        books.note(&all[0], 0, 1200 * MS + GONE, 1201 * MS + GONE);
        assert_eq!((late.get().0, all[1].get().0, all[0].get().0), (1, 2, 0));
        let frame = books.next(1300 * MS + GONE);
        assert_eq!(books.threads(frame).iter().map(|t| of(&t.1, 0).0).collect::<Vec<_>>(), [7, 3, 1]);
    }

    /// A million of them. (It takes some hundredths of a second; the limit is for a busy PC and a build nobody made fast.)
    #[test]
    fn a_note_costs_next_to_nothing() {
        let books = Box::new(Books::new());
        let one = mine();
        let began = Instant::now();
        for i in 0..1_000_000u64 {
            books.note(&one, (i % 8) as usize, 1000 * i, 1000 * i + 500);
        }
        let took = began.elapsed();
        println!("a note of a wait: {:.1} ns", took.as_nanos() as f64 / 1e6);
        assert!(took.as_secs() < 2, "{took:?} for a million");
        assert_eq!(books.given.load(Relaxed), 1, "one place, asked for once");
    }

    #[test]
    fn a_thread_notes_what_it_waited_itself() {
        let id = std::thread::spawn(|| {
            let began = Instant::now();
            std::thread::sleep(std::time::Duration::from_millis(5));
            waited(0, began, Instant::now());
            // SAFETY: always there.
            unsafe { GetCurrentThreadId() }
        });
        let id = id.join().unwrap();
        assert!(BOOKS.places.iter().any(|p| p.thread.load(Relaxed) == id));
    }
}
