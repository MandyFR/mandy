//! `LEONIDA_FED_FLOOR`: the part of a transient page sent to the card that
//! was never written. A context fills a page from the top down, so what lies
//! below its cursor when it leaves the page is that page's floor. `count`
//! only counts it, `check` also compares it with what was sent of the page
//! before, `1` does not send it. Any doubt sends the whole page. No title
//! memory is read here: the detours of [`super`] pass in what they read.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Mode {
    Off,
    Count,
    Check,
    Trim,
}

impl Mode {
    pub fn of(word: Option<&str>) -> Mode {
        match word {
            Some("count") => Mode::Count,
            Some("check") => Mode::Check,
            Some("1") => Mode::Trim,
            _ => Mode::Off,
        }
    }

    /// The mode in force: the one asked only with all five detours ready.
    pub fn armed(self, stands: &[bool; 5]) -> Mode {
        if stands.iter().all(|&s| s) {
            self
        } else {
            Mode::Off
        }
    }

    /// How far below the cursor read before a close its floor is put: the
    /// close may still allocate a few bytes. None for a count.
    pub fn close_margin(self) -> usize {
        match self {
            Mode::Off | Mode::Count => 0,
            Mode::Check | Mode::Trim => CLOSE_MARGIN,
        }
    }
}

/// A power of two.
const CLOSE_MARGIN: usize = 4096;

/// Set in a floor that is only the mark of a "page full" function running:
/// it reads as unknown, and no user address has this bit.
const TOKEN: usize = 1 << (usize::BITS - 1);

/// A context's current page as a detour read it (record 0: no page).
#[derive(Clone, Copy)]
pub(super) struct Page {
    pub record: usize,
    pub memory: usize,
    pub cursor: usize,
}

/// Per page of the pool, the cursor its context had when it left it (0:
/// unknown). Atomics, as the pages' marks: a floor is stored by the
/// context's thread and taken by the thread that releases the page.
pub(super) struct Floors {
    base: usize,
    page: usize,
    of: Box<[AtomicUsize]>,
    /// Set once the page went up with nothing held back.
    whole: Box<[AtomicBool]>,
    /// For `check`, made at its first send.
    copies: OnceLock<Box<[Mutex<Kept>]>>,
    tokens: AtomicUsize,
}

/// For `check`: what was last sent of a page. `bytes[from..to]` is known.
#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    from: usize,
    to: usize,
}

impl Floors {
    pub fn new(base: usize, page: usize, count: usize) -> Self {
        Floors {
            base,
            page,
            of: (0..count).map(|_| AtomicUsize::new(0)).collect(),
            whole: (0..count).map(|_| AtomicBool::new(false)).collect(),
            copies: OnceLock::new(),
            tokens: AtomicUsize::new(0),
        }
    }

    fn index(&self, memory: usize) -> Option<usize> {
        let offset = memory.wrapping_sub(self.base);
        if !offset.is_multiple_of(self.page) {
            return None;
        }
        Some(offset / self.page).filter(|&i| i < self.of.len())
    }

    /// The floor of the page at `memory`, if it is a page of the pool.
    fn slot(&self, memory: usize) -> Option<&AtomicUsize> {
        self.index(memory).map(|i| &self.of[i])
    }

    /// The page at `memory` has no floor: taken again.
    pub fn forget(&self, memory: usize) {
        if let Some(slot) = self.slot(memory) {
            slot.store(0, Ordering::Release);
        }
    }

    /// The page at `memory` goes back with its bytes not sent: the card may
    /// not have them, so the page's next send is whole.
    pub fn discard(&self, memory: usize) {
        let Some(i) = self.index(memory) else {
            return;
        };
        self.of[i].store(0, Ordering::Release);
        self.whole[i].store(false, Ordering::Release);
        if let Some(copies) = self.copies.get() {
            let mut copy = copies[i].lock().unwrap_or_else(PoisonError::into_inner);
            (copy.from, copy.to) = (0, 0);
        }
    }

    /// Before a "page full" function: the current page's floor becomes a
    /// token of this call alone (0: no page to mark).
    pub fn entering(&self, before: Page) -> usize {
        let Some(slot) = self.slot(before.memory).filter(|_| before.record != 0) else {
            return 0;
        };
        let token = TOKEN | (self.tokens.fetch_add(1, Ordering::Relaxed) + 1);
        slot.store(token, Ordering::Release);
        token
    }

    /// A "page full" function ran: `before` and `after` are the context's
    /// page around it, `token` what [`Floors::entering`] answered. Another
    /// record means the old page is left at its cursor, stored only if the
    /// token still stands: the function has dropped the page, so it may
    /// have been released, or taken again, since. The new page starts with
    /// no floor.
    pub fn page_full(&self, token: usize, before: Page, after: Page) {
        let left = before.record != after.record;
        if token != 0
            && let Some(slot) = self.slot(before.memory)
        {
            let to = if left { before.cursor } else { 0 };
            // A failure is a release or a take: they have the last word.
            let _ = slot.compare_exchange(token, to, Ordering::AcqRel, Ordering::Relaxed);
        }
        if left && after.record != 0 {
            self.forget(after.memory);
        }
    }

    /// A close is about to run on `before`; it lets the page go unless it
    /// `keeps` it. With a `margin`, the floor is put that far below the
    /// cursor and aligned down to it, never below the page. The page is
    /// still the context's, so no release can come first.
    pub fn close(&self, before: Page, keeps: bool, margin: usize) {
        if keeps || before.record == 0 {
            return;
        }
        let Some(slot) = self.slot(before.memory) else {
            return;
        };
        let mut floor = before.cursor;
        // A cursor outside its page is stored as it is, to be refused.
        if margin > 0 && floor.wrapping_sub(before.memory) <= self.page {
            floor = (floor.saturating_sub(margin) & !(margin - 1)).max(before.memory);
        }
        slot.store(floor, Ordering::Release);
    }

    /// Of a send of `len` bytes from the page's start whose `below` first
    /// bytes lie below its floor, how many may be held back: none at the
    /// page's first send, so that the card has all of its memory once.
    fn spared(&self, memory: usize, len: usize, below: usize) -> usize {
        match self.index(memory) {
            Some(i) if len > 0 && self.whole[i].swap(true, Ordering::AcqRel) => below,
            _ => 0,
        }
    }

    /// For `check`: `[memory + offset, + len)` of the page at `memory` goes
    /// up, of which the page's first `below` bytes are under its floor.
    /// Those of them that were sent before are compared with what was sent,
    /// then what goes up is kept. `read` fills a buffer from title memory.
    #[allow(clippy::too_many_arguments)]
    pub fn check(
        &self,
        counts: &Counts,
        memory: usize,
        offset: usize,
        len: usize,
        below: usize,
        read: &dyn Fn(usize, &mut [u8]) -> bool,
    ) {
        let Some(i) = self.index(memory) else {
            return;
        };
        if len == 0 || offset.saturating_add(len) > self.page {
            return;
        }
        let copies = self
            .copies
            .get_or_init(|| (0..self.of.len()).map(|_| Mutex::default()).collect());
        let mut copy = copies[i].lock().unwrap_or_else(PoisonError::into_inner);
        let mut now = vec![0; len];
        if !read(memory + offset, &mut now) {
            add(&counts.unreadable, 1);
            (copy.from, copy.to) = (0, 0);
            return;
        }
        if copy.bytes.is_empty() {
            copy.bytes = vec![0; self.page];
            add(&counts.kept, self.page as u64);
        }
        let end = offset + len;
        let (from, to) = (offset.max(copy.from), below.min(end).min(copy.to));
        let compared = to.saturating_sub(from);
        add(&counts.compared, compared as u64);
        add(&counts.unknown, (below.min(end).saturating_sub(offset) - compared) as u64);
        if compared > 0 {
            let old = &copy.bytes[from..to];
            let new = &now[from - offset..to - offset];
            let mut first = None;
            let mut differ = 0u64;
            for (at, (a, b)) in old.iter().zip(new).enumerate() {
                if a != b {
                    first.get_or_insert(from + at);
                    differ += 1;
                }
            }
            if let Some(first) = first {
                add(&counts.differ, differ);
                add(&counts.differing_sends, 1);
                // How far under the floor, plus 1: 0 is none yet.
                let under = (below - first) as u64 + 1;
                let _ = counts
                    .first_under
                    .compare_exchange(0, under, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
        copy.bytes[offset..end].copy_from_slice(&now);
        // One stretch is known: joined if they meet, else the new one.
        if copy.to > copy.from && offset <= copy.to && end >= copy.from {
            (copy.from, copy.to) = (copy.from.min(offset), copy.to.max(end));
        } else {
            (copy.from, copy.to) = (offset, end);
        }
    }
}

/// What was sent since the last line.
#[derive(Default)]
pub(super) struct Counts {
    pages: AtomicU64,
    bytes: AtomicU64,
    below: AtomicU64,
    without: AtomicU64,
    outside_page: AtomicU64,
    above_mark: AtomicU64,
    outside_pool: AtomicU64,
    /// `1`: bytes held back.
    spared: AtomicU64,
    /// `check`.
    compared: AtomicU64,
    unknown: AtomicU64,
    differ: AtomicU64,
    differing_sends: AtomicU64,
    first_under: AtomicU64,
    unreadable: AtomicU64,
    /// Bytes of copies kept, since the start.
    kept: AtomicU64,
    frames: AtomicU64,
    /// Milliseconds, on the caller's clock, at the last line.
    since: AtomicU64,
}

/// The milliseconds between two lines.
const EVERY_MS: u64 = 60_000;

fn add(to: &AtomicU64, n: u64) {
    to.fetch_add(n, Ordering::Relaxed);
}

impl Counts {
    pub const fn new() -> Self {
        Counts {
            pages: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            below: AtomicU64::new(0),
            without: AtomicU64::new(0),
            outside_page: AtomicU64::new(0),
            above_mark: AtomicU64::new(0),
            outside_pool: AtomicU64::new(0),
            spared: AtomicU64::new(0),
            compared: AtomicU64::new(0),
            unknown: AtomicU64::new(0),
            differ: AtomicU64::new(0),
            differing_sends: AtomicU64::new(0),
            first_under: AtomicU64::new(0),
            unreadable: AtomicU64::new(0),
            kept: AtomicU64::new(0),
            frames: AtomicU64::new(0),
            since: AtomicU64::new(0),
        }
    }

    /// What goes up of `[memory, memory + len)`, the send of a page at its
    /// release (`last`) or retirement as it is without the switch: where and
    /// how many bytes, `None` for nothing. `mark` as for [`Counts::sent`].
    /// `read` is for `check`.
    #[allow(clippy::too_many_arguments)]
    pub fn goes(
        &self,
        mode: Mode,
        floors: Option<&Floors>,
        memory: usize,
        len: usize,
        mark: usize,
        last: bool,
        read: &dyn Fn(usize, &mut [u8]) -> bool,
    ) -> Option<(usize, usize)> {
        let mut skip = 0;
        if mode != Mode::Off {
            let below = self.sent(floors, memory, len, mark, last);
            match (mode, floors) {
                (Mode::Trim, Some(f)) => {
                    skip = f.spared(memory, len, below);
                    add(&self.spared, skip as u64);
                }
                (Mode::Check, Some(f)) => f.check(self, memory, 0, len, below, read),
                _ => {}
            }
        }
        (len > skip).then(|| (memory + skip, len - skip))
    }

    /// Counts that `[memory, memory + len)` of one page goes up. `mark` is the page's
    /// mark (0: none; one outside the page is of an earlier lifetime and
    /// says nothing). `last`: this send releases the page, which takes its
    /// floor.
    pub fn sent(
        &self,
        floors: Option<&Floors>,
        memory: usize,
        len: usize,
        mark: usize,
        last: bool,
    ) -> usize {
        let slot = floors.and_then(|f| f.slot(memory).map(|s| (s, f.page)));
        // Taken even when nothing goes up, so that it cannot outlive the page.
        let floor = slot.map(|(s, page)| {
            let floor = if last {
                s.swap(0, Ordering::AcqRel)
            } else {
                s.load(Ordering::Acquire)
            };
            (floor, page)
        });
        if len == 0 {
            return 0;
        }
        add(&self.pages, 1);
        add(&self.bytes, len as u64);
        match floor {
            None => add(&self.outside_pool, 1),
            Some((floor, _)) if floor == 0 || floor & TOKEN != 0 => add(&self.without, 1),
            Some((floor, page)) => {
                let end = memory + page;
                if !(memory..=end).contains(&floor) {
                    add(&self.outside_page, 1);
                } else if (memory..=end).contains(&mark) && floor > mark {
                    add(&self.above_mark, 1);
                } else {
                    let below = (floor - memory).min(len);
                    add(&self.below, below as u64);
                    return below;
                }
            }
        }
        0
    }

    /// One frame ended at `now_ms`: the line, once a minute, of what was
    /// counted since the one before, which starts over.
    pub fn frame(&self, mode: Mode, now_ms: u64) -> Option<String> {
        add(&self.frames, 1);
        let since = self.since.load(Ordering::Relaxed);
        let span = now_ms.saturating_sub(since);
        if span < EVERY_MS {
            return None;
        }
        self.since.store(now_ms, Ordering::Relaxed);
        let take = |a: &AtomicU64| a.swap(0, Ordering::Relaxed);
        let frames = take(&self.frames).max(1);
        let per = |a: &AtomicU64| take(a) as f64 / frames as f64;
        let (pages, bytes, below, without) = (
            per(&self.pages),
            per(&self.bytes),
            per(&self.below),
            per(&self.without),
        );
        let spared = per(&self.spared);
        let mut line = format!(
            "fed floor (LEONIDA_FED_FLOOR={}), {} s, {frames} frames: sends of transient \
             pages at their release a frame {pages:.1} (those at a kick are not counted), bytes {bytes:.0}, of them \
             below the floor {below:.0}; sends without a floor a frame {without:.1}; floors refused since the last line: outside the page {}, above the mark {}, page outside the pool {}",
            match mode {
                Mode::Trim => "1",
                Mode::Check => "check, all sent",
                _ => "count, counted only",
            },
            span / 1000,
            take(&self.outside_page),
            take(&self.above_mark),
            take(&self.outside_pool),
        );
        if mode == Mode::Trim {
            line += &format!("; a frame, bytes sent {:.0}, spared {spared:.0}", bytes - spared);
        }
        if mode == Mode::Check {
            let differ = take(&self.differ);
            line += &format!(
                "; bytes below the floor compared {}, not sent before {}, different {differ}, sends that differ {}",
                take(&self.compared),
                take(&self.unknown),
                take(&self.differing_sends),
            );
            let first = take(&self.first_under);
            if first > 0 {
                line += &format!(", the first difference {} bytes under its floor", first - 1);
            }
            line += &format!(
                "; sends not read {}; copies kept {} MiB",
                take(&self.unreadable),
                self.kept.load(Ordering::Relaxed) >> 20,
            );
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x10_0000;
    const SIZE: usize = 0x2_0000;

    fn floors() -> Floors {
        Floors::new(BASE, SIZE, 4)
    }

    fn at(record: usize, index: usize, offset: usize) -> Page {
        let memory = BASE + index * SIZE;
        Page {
            record,
            memory,
            cursor: memory.wrapping_add(offset),
        }
    }

    /// A "page full" function as its detour runs it.
    fn full(f: &Floors, before: Page, after: Page) {
        let token = f.entering(before);
        f.page_full(token, before, after);
    }

    fn unread(_: usize, _: &mut [u8]) -> bool {
        panic!("only check reads")
    }

    /// pages, bytes, below, without, outside the page, above the mark,
    /// outside the pool.
    fn read(c: &Counts) -> [u64; 7] {
        [
            &c.pages,
            &c.bytes,
            &c.below,
            &c.without,
            &c.outside_page,
            &c.above_mark,
            &c.outside_pool,
        ]
        .map(|a| a.load(Ordering::Relaxed))
    }

    #[test]
    fn a_full_page_is_left_at_its_cursor_only_when_the_record_changes() {
        let (f, c) = (floors(), Counts::new());
        // The allocation fit: the cursor moved, nothing is known.
        full(&f, at(1, 0, 0x8000), at(1, 0, 0x7000));
        c.sent(Some(&f), BASE, SIZE, 0, false);
        assert_eq!(read(&c), [1, SIZE as u64, 0, 1, 0, 0, 0]);
        // Another record: the old page's floor is its cursor before, and the
        // release takes it.
        full(&f, at(1, 0, 0x7000), at(2, 1, SIZE - 0x18));
        c.sent(Some(&f), BASE, SIZE, 0, true);
        assert_eq!(read(&c), [2, 2 * SIZE as u64, 0x7000, 1, 0, 0, 0]);
        c.sent(Some(&f), BASE, SIZE, 0, true);
        assert_eq!(read(&c)[2..4], [0x7000, 2], "taken once");
    }

    #[test]
    fn a_close_gives_a_floor_only_when_it_lets_the_page_go() {
        let (f, c) = (floors(), Counts::new());
        f.close(at(1, 0, 0x3000), true, 0);
        c.sent(Some(&f), BASE, SIZE, 0, false);
        assert_eq!(read(&c)[2..4], [0, 1], "kept: no floor");
        f.close(at(1, 0, 0x3000), false, 0);
        c.sent(Some(&f), BASE, SIZE, 0, false);
        assert_eq!(read(&c)[2..4], [0x3000, 1]);
        f.close(at(0, 1, 0x3000), false, 0);
        c.sent(Some(&f), BASE + SIZE, SIZE, 0, false);
        assert_eq!(read(&c)[2..4], [0x3000, 2], "no record, no page");
    }

    #[test]
    fn a_page_taken_again_or_discarded_has_no_floor() {
        let (f, c) = (floors(), Counts::new());
        f.close(at(1, 1, 0x3000), false, 0);
        full(&f, at(0, 0, 0), at(2, 1, SIZE - 0x18));
        c.sent(Some(&f), BASE + SIZE, SIZE, 0, true);
        assert_eq!(read(&c)[2..4], [0, 1], "taken again");
        f.close(at(1, 1, 0x3000), false, 0);
        f.forget(BASE + SIZE);
        c.sent(Some(&f), BASE + SIZE, SIZE, 0, true);
        assert_eq!(read(&c)[2..4], [0, 2], "discarded");
    }

    #[test]
    fn a_cursor_that_fell_after_the_mark_is_the_floor() {
        let (f, c) = (floors(), Counts::new());
        // Kicked at 0x9000, then filled down to 0x4000 and closed.
        f.close(at(1, 0, 0x4000), false, 0);
        c.sent(Some(&f), BASE, 0x9000, BASE + 0x9000, true);
        assert_eq!(read(&c), [1, 0x9000, 0x4000, 0, 0, 0, 0]);
        // Never more than what goes up.
        f.close(at(1, 0, 0x4000), false, 0);
        c.sent(Some(&f), BASE, 0x100, 0, true);
        assert_eq!(read(&c)[2], 0x4100);
    }

    #[test]
    fn a_stale_floor_is_refused_by_reason() {
        let (f, c) = (floors(), Counts::new());
        // Above the mark.
        f.close(at(1, 0, 0x9000), false, 0);
        c.sent(Some(&f), BASE, 0x4000, BASE + 0x4000, true);
        assert_eq!(read(&c), [1, 0x4000, 0, 0, 0, 1, 0]);
        // A mark outside the page says nothing.
        f.close(at(1, 0, 0x9000), false, 0);
        c.sent(Some(&f), BASE, SIZE, BASE + 2 * SIZE, true);
        assert_eq!(read(&c)[2], 0x9000);
        // Outside the page, above and below; both ends are inside.
        for offset in [SIZE + 16, 0usize.wrapping_sub(16), SIZE, 0] {
            f.close(at(1, 1, offset), false, 0);
            c.sent(Some(&f), BASE + SIZE, SIZE, 0, true);
        }
        assert_eq!(read(&c)[2], (0x9000 + SIZE) as u64);
        assert_eq!(read(&c)[4], 2);
    }

    #[test]
    fn a_page_outside_the_pool_is_counted_apart() {
        let (f, c) = (floors(), Counts::new());
        for memory in [BASE + 4 * SIZE, BASE - SIZE, BASE + 16] {
            f.close(
                Page {
                    record: 1,
                    memory,
                    cursor: memory + 0x1000,
                },
                false,
                0,
            );
            c.sent(Some(&f), memory, SIZE, 0, true);
        }
        c.sent(None, BASE, SIZE, 0, true);
        assert_eq!(read(&c), [4, 4 * SIZE as u64, 0, 0, 0, 0, 4]);
        c.sent(Some(&f), BASE, SIZE, 0, false);
        assert_eq!(read(&c)[3], 1, "no floor spilled onto a page of the pool");
    }

    /// A send that carries nothing still takes the floor, and is not a page.
    #[test]
    fn an_empty_release_takes_the_floor() {
        let (f, c) = (floors(), Counts::new());
        f.close(at(1, 0, 0x3000), false, 0);
        c.sent(Some(&f), BASE, 0, BASE, true);
        assert_eq!(read(&c), [0; 7]);
        c.sent(Some(&f), BASE, SIZE, 0, true);
        assert_eq!(read(&c)[2..4], [0, 1]);
    }

    #[test]
    fn two_threads_take_each_floor_once() {
        const PAGES: usize = 1 << 16;
        let f = Floors::new(BASE, SIZE, PAGES);
        let c = Counts::new();
        for i in 0..PAGES {
            f.close(at(1, i, 0x10), false, 0);
        }
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    start.wait();
                    for i in 0..PAGES {
                        c.sent(Some(&f), BASE + i * SIZE, SIZE, 0, true);
                    }
                });
            }
        });
        assert_eq!(read(&c)[2..4], [0x10 * PAGES as u64, PAGES as u64]);
    }

    #[test]
    fn the_line_comes_once_a_minute_and_starts_over() {
        let (f, c) = (floors(), Counts::new());
        f.close(at(1, 0, 0x1000), false, 0);
        c.sent(Some(&f), BASE, 0x2000, 0, true);
        assert_eq!(c.frame(Mode::Count, 30_000), None);
        let line = c.frame(Mode::Count, 60_000).expect("a minute");
        assert!(line.contains("60 s, 2 frames"), "{line}");
        assert!(
            line.contains("a frame 0.5 (those at a kick are not counted), bytes 4096, of them below the floor 2048"),
            "{line}"
        );
        assert_eq!(read(&c), [0; 7]);
        assert_eq!(c.frame(Mode::Count, 119_999), None);
        assert!(
            c.frame(Mode::Count, 120_000)
                .is_some_and(|l| l.contains("below the floor 0"))
        );
    }

    /// Sends the page's first `len` bytes at its release, in `1`.
    fn trim(c: &Counts, f: &Floors, index: usize, len: usize, mark: usize) -> Option<(usize, usize)> {
        c.goes(Mode::Trim, Some(f), BASE + index * SIZE, len, mark, true, &unread)
    }

    /// The page's first send, which is whole, so that the next may be cut.
    fn first(c: &Counts, f: &Floors) {
        assert_eq!(trim(c, f, 0, SIZE, 0), Some((BASE, SIZE)));
    }

    #[test]
    fn only_what_is_above_a_known_floor_goes_up() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        full(&f, at(1, 0, 0x8000), at(2, 1, SIZE - 0x18));
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE + 0x8000, SIZE - 0x8000)));
        assert_eq!(c.spared.load(Ordering::Relaxed), 0x8000);
    }

    #[test]
    fn any_doubt_sends_the_whole_page() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        // Unknown.
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        // Outside the page.
        f.close(at(1, 0, SIZE + 16), false, 0);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        // Above the mark: what went up without the switch still does.
        f.close(at(1, 0, 0x9000), false, 0);
        assert_eq!(trim(&c, &f, 0, 0x4000, BASE + 0x4000), Some((BASE, 0x4000)));
        // Outside the pool, and no pool.
        assert_eq!(trim(&c, &f, 4, SIZE, 0), Some((BASE + 4 * SIZE, SIZE)));
        assert_eq!(c.goes(Mode::Trim, None, BASE, SIZE, 0, true, &unread), Some((BASE, SIZE)));
    }

    #[test]
    fn one_hook_missing_turns_every_mode_off() {
        for mode in [Mode::Count, Mode::Check, Mode::Trim] {
            assert_eq!(mode.armed(&[true; 5]), mode);
            for missing in 0..5 {
                let mut stands = [true; 5];
                stands[missing] = false;
                assert_eq!(mode.armed(&stands), Mode::Off);
            }
        }
        assert_eq!(
            [Some("count"), Some("check"), Some("1"), Some("0"), Some("off"), None].map(Mode::of),
            [Mode::Count, Mode::Check, Mode::Trim, Mode::Off, Mode::Off, Mode::Off]
        );
    }

    #[test]
    fn a_close_floor_is_a_margin_under_the_cursor_and_never_under_the_page() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        let margin = Mode::Trim.close_margin();
        f.close(at(1, 0, 0x8010), false, margin);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE + 0x7000, SIZE - 0x7000)));
        f.close(at(1, 0, 0x800), false, margin);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        // A cursor outside its page is not brought inside by the margin.
        f.close(at(1, 0, SIZE + 16), false, margin);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        assert_eq!(c.outside_page.load(Ordering::Relaxed), 1);
        assert_eq!(Mode::Check.close_margin(), margin);
        assert_eq!(Mode::Count.close_margin(), 0);
    }

    /// The page is dropped inside the function: a release, or a release and
    /// a new take, may come before the floor is stored.
    #[test]
    fn a_floor_stored_after_a_release_or_a_take_is_dropped() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        let (before, after) = (at(1, 0, 0x8000), at(2, 1, SIZE - 0x18));
        let token = f.entering(before);
        // While it runs: unknown.
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        f.page_full(token, before, after);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)), "the next lifetime");
        // Taken again before the store.
        let token = f.entering(before);
        f.forget(BASE);
        f.page_full(token, before, after);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        // Taken again and already being left by its next context: that
        // call's token is not this one's.
        let token = f.entering(before);
        let other = f.entering(at(3, 0, 0x100));
        f.page_full(token, before, after);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        assert_ne!(token, other);
        // The allocation fit: the token is taken back.
        let token = f.entering(before);
        f.page_full(token, before, before);
        assert_eq!(f.of[0].load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_pages_first_send_is_whole_and_so_is_the_one_after_a_discard() {
        let (f, c) = (floors(), Counts::new());
        f.close(at(1, 0, 0x8000), false, 0);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
        f.close(at(1, 0, 0x8000), false, 0);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE + 0x8000, SIZE - 0x8000)));
        f.discard(BASE);
        f.close(at(1, 0, 0x8000), false, 0);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)));
    }

    /// The kick sends from its cursor up; the release must reach it from
    /// the floor.
    #[test]
    fn a_kick_and_the_release_cover_all_from_the_floor_up() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        let kicked = 0x9000;
        for left_at in [0x4000, kicked] {
            f.close(at(1, 0, left_at), false, 0);
            let released = trim(&c, &f, 0, kicked, BASE + kicked);
            let (from, len) = released.unwrap_or((BASE + kicked, 0));
            assert_eq!((from, from + len), (BASE + left_at, BASE + kicked));
        }
    }

    #[test]
    fn nothing_to_send_is_no_send_and_still_takes_the_floor() {
        let (f, c) = (floors(), Counts::new());
        first(&c, &f);
        f.close(at(1, 0, 0x4000), false, 0);
        assert_eq!(trim(&c, &f, 0, 0x4000, BASE + 0x4000), None);
        assert_eq!(c.spared.load(Ordering::Relaxed), 0x4000);
        assert_eq!(trim(&c, &f, 0, SIZE, 0), Some((BASE, SIZE)), "taken");
    }

    #[test]
    fn check_compares_what_lies_below_the_floor_with_what_was_sent() {
        let (f, c) = (floors(), Counts::new());
        let title = std::cell::RefCell::new(vec![7u8; SIZE]);
        let read = |at: usize, out: &mut [u8]| {
            out.copy_from_slice(&title.borrow()[at - BASE..at - BASE + out.len()]);
            true
        };
        let send = || c.goes(Mode::Check, Some(&f), BASE, SIZE, 0, true, &read);
        f.close(at(1, 0, 0x8000), false, 0);
        assert_eq!(send(), Some((BASE, SIZE)), "all sent");
        let n = |a: &AtomicU64| a.load(Ordering::Relaxed);
        assert_eq!((n(&c.compared), n(&c.unknown), n(&c.differ)), (0, 0x8000, 0));
        title.borrow_mut()[0x7FF0] = 8;
        title.borrow_mut()[0x7FF8] = 8;
        // At the floor and above: written this time, not compared.
        title.borrow_mut()[0x8000] = 8;
        f.close(at(1, 0, 0x8000), false, 0);
        send();
        assert_eq!((n(&c.compared), n(&c.differ), n(&c.differing_sends)), (0x8000, 2, 1));
        assert_eq!(n(&c.first_under), 0x10 + 1);
        assert_eq!(n(&c.kept), SIZE as u64);
        // Kept as sent: no difference the next time.
        f.close(at(1, 0, 0x8000), false, 0);
        send();
        assert_eq!(n(&c.differ), 2);
        // What a kick sent is kept too.
        title.borrow_mut()[SIZE - 1] = 9;
        f.check(&c, BASE, SIZE - 16, 16, 0, &read);
        f.close(at(1, 0, SIZE), false, 0);
        send();
        assert_eq!(n(&c.differ), 2);
        // Discarded: nothing is known.
        f.discard(BASE);
        let unknown = n(&c.unknown);
        f.close(at(1, 0, 0x100), false, 0);
        send();
        assert_eq!(n(&c.unknown), unknown + 0x100);
        let line = c.frame(Mode::Check, 60_000).expect("a minute");
        assert!(line.contains("different 2, sends that differ 1, the first difference 16 bytes under"), "{line}");
    }
}
