//! Of the title's one long write-back a frame into the fed graphics heap,
//! only what changed goes up (`LEONIDA_FED_CHANGED=1`, off by default; only
//! where the heap is fed by copies under the feed's lock).
//!
//! The title writes the whole of its GPU pool back from the CPU's caches
//! once a frame, whatever of it it wrote. On the console a line the CPU did
//! not write goes nowhere; here each write-back was a copy of all of it,
//! 12 MB a frame of which 0.14 differ (RTX 4060, 1080p). The feed keeps in
//! the PC's memory what it last sent of the range ([`Changed`]), compares
//! the title's bytes with it and queues the stretches that differ. Read
//! back from the card ahead of each send (`crate::fedback`), the card still
//! held every block left out.
//!
//! The range is that length alone, once it came [`TIMES`] times running at
//! one place with nothing else announced over it; anything else announced
//! there, or bytes that could not be read, and it goes up whole again until
//! then. A copy or a write of the title's lists into it, which the feed
//! does not see the bytes of, ends it for good.
//!
//! `LEONIDA_FED_CHANGED=look` sends it whole, as without the switch, and
//! times that at the same place: what the comparison is held against.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The length of the title's write-back. The card was read back for this
/// one only.
const LENGTH: usize = 12_042_624;
/// Bytes compared at once, out of the title's memory into the CPU's cache.
const CHUNK: usize = 4096;
/// The unit compared: a cache line, as the write-back's.
const LINE: usize = 64;
/// Alike stretches of at least this many bytes are left out.
const GAP: usize = 4096;
/// Announcements running, at one place, before the range is followed.
const TIMES: u32 = 3;
/// Announcements of the range between two lines in the log.
const SAID_EVERY: u64 = 600;

/// The range that comes `[from, to)` in title memory (0: none yet), for
/// [`card_writes`], which takes no lock.
static FOLLOWED: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
/// A list of the title's writes into the range: it goes up whole for good.
static ENDED: AtomicBool = AtomicBool::new(false);

/// What came of the ranges and why one was let go.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
struct Counts {
    /// Ranges sent whole to be followed; ranges timed (by what changed, or
    /// with `look` whole); copies and bytes of the former.
    whole: u64,
    timed: u64,
    copies: u64,
    bytes: u64,
    /// The time these took to queue, under the feed's lock.
    ns: u64,
    /// Let go: another range over it, another place, bytes not readable.
    over: u64,
    moved: u64,
    unread: u64,
}

pub(crate) struct Changed {
    /// Where the range last began, and how often running it came there.
    at: usize,
    times: u32,
    /// What went up last, where `trusted`.
    model: Vec<u8>,
    trusted: bool,
    /// `look`: sent whole, only timed.
    look: bool,
    /// The range being queued counts among the timed.
    timing: bool,
    /// What tries at it that wanted upload memory first took so far.
    spent: std::time::Duration,
    counts: Counts,
}

/// What to do with a range announced.
#[derive(PartialEq, Eq, Debug)]
pub(crate) enum Way {
    /// As without this.
    AsBefore,
    /// The whole of it, out of the model ([`Changed::whole`]).
    Whole,
    /// What changed ([`Changed::next`]).
    Changed,
}

impl Changed {
    pub(crate) const fn new(look: bool) -> Changed {
        Changed {
            at: 0,
            times: 0,
            model: Vec::new(),
            trusted: false,
            look,
            timing: false,
            spent: std::time::Duration::ZERO,
            counts: Counts { whole: 0, timed: 0, copies: 0, bytes: 0, ns: 0, over: 0, moved: 0, unread: 0 },
        }
    }

    /// The title announced `[from, to)`; under the feed's lock, before
    /// anything of it is queued. Every announcement must come here;
    /// `again`: the one before, asked anew with upload memory made for it.
    pub(crate) fn announced(&mut self, from: usize, to: usize, again: bool) -> Way {
        self.timing = false;
        if to - from != LENGTH {
            if self.times > 0 && from < self.at + LENGTH && to > self.at {
                self.counts.over += 1;
                self.forget();
            }
            return Way::AsBefore;
        }
        if self.times > 0 && from != self.at {
            self.counts.moved += 1;
            self.forget();
        }
        self.at = from;
        self.times = self.times.saturating_add(u32::from(!again)).max(1);
        if self.look {
            self.timing = self.times >= TIMES;
            return Way::AsBefore;
        }
        // From the first time on: a list recorded before the range is
        // trusted may run after.
        FOLLOWED[0].store(from, Ordering::Relaxed);
        FOLLOWED[1].store(to, Ordering::Release);
        if self.times < TIMES {
            return Way::AsBefore;
        }
        if ENDED.load(Ordering::Acquire) {
            self.trusted = false;
            self.model = Vec::new();
            return Way::AsBefore;
        }
        if self.trusted { Way::Changed } else { Way::Whole }
    }

    /// What is known of the range no longer holds: it goes up whole until it
    /// came [`TIMES`] times running again.
    pub(crate) fn forget(&mut self) {
        self.times = 0;
        self.trusted = false;
    }

    /// The range's bytes taken into the model and handed to be sent; `None`
    /// where they could not all be read. Trusted once sent
    /// ([`Changed::sent_whole`]).
    pub(crate) fn whole(&mut self) -> Option<&[u8]> {
        self.model.resize(LENGTH, 0);
        if !crate::safecopy::copy_known(self.at as *const u8, self.model.as_mut_ptr(), LENGTH) {
            self.counts.unread += 1;
            self.forget();
            return None;
        }
        Some(&self.model)
    }

    pub(crate) fn sent_whole(&mut self) {
        self.trusted = true;
        self.counts.whole += 1;
    }

    /// The first stretch at or after offset `at` that differs from the
    /// model: `Ok(None)` with none left; `Err` where the title's bytes could
    /// not be read. A stretch ends ahead of [`GAP`] alike bytes.
    pub(crate) fn next(&mut self, mut at: usize) -> Result<Option<(usize, usize)>, ()> {
        debug_assert!(at.is_multiple_of(LINE));
        let mut now = [0u8; CHUNK];
        let mut run: Option<(usize, usize)> = None;
        while at < LENGTH {
            // Alike bytes are left behind where they lie, copied nowhere.
            if run.is_none() {
                match crate::safecopy::same_known((self.at + at) as *const u8, &self.model[at..]) {
                    Some(same) => at += same,
                    None => {
                        self.counts.unread += 1;
                        self.forget();
                        return Err(());
                    }
                }
                if at == LENGTH {
                    break;
                }
            }
            let len = CHUNK.min(LENGTH - at);
            if !crate::safecopy::copy_known((self.at + at) as *const u8, now.as_mut_ptr(), len) {
                self.counts.unread += 1;
                self.forget();
                return Err(());
            }
            let was = &self.model[at..at + len];
            if now[..len] != *was {
                for (i, (new, old)) in now[..len].chunks(LINE).zip(was.chunks(LINE)).enumerate() {
                    if new == old {
                        continue;
                    }
                    let (a, b) = (at + i * LINE, at + i * LINE + new.len());
                    match &mut run {
                        Some((_, to)) if a - *to < GAP => *to = b,
                        Some(run) => return Ok(Some(*run)),
                        None => run = Some((a, b)),
                    }
                }
            }
            at += len;
            if let Some(run) = run.filter(|run| at - run.1 >= GAP) {
                return Ok(Some(run));
            }
        }
        Ok(run)
    }

    /// The title's bytes `[a, b)` of the range taken into the model, to be
    /// sent from there: what is sent and what is compared with next are one.
    /// `None` where they could not all be read.
    pub(crate) fn take(&mut self, a: usize, b: usize) -> Option<&[u8]> {
        if !crate::safecopy::copy_known((self.at + a) as *const u8, self.model[a..b].as_mut_ptr(), b - a) {
            self.counts.unread += 1;
            self.forget();
            return None;
        }
        self.counts.copies += 1;
        self.counts.bytes += (b - a) as u64;
        Some(&self.model[a..b])
    }

    /// The range went up by what changed.
    pub(crate) fn sent_changed(&mut self) {
        self.timing = true;
    }

    /// A try at the range took `took` and stopped for upload memory: the
    /// try that ends it counts this one too.
    pub(crate) fn stopped(&mut self, took: std::time::Duration) {
        self.spent += took;
    }

    /// The range announced last was queued; its last try took `took`.
    pub(crate) fn took(&mut self, took: std::time::Duration) {
        let took = took + std::mem::take(&mut self.spent);
        if !std::mem::take(&mut self.timing) {
            return;
        }
        self.counts.timed += 1;
        self.counts.ns += took.as_nanos() as u64;
        if self.counts.timed.is_multiple_of(SAID_EVERY) {
            tracing::info!("{}", said(&self.counts, self.look, ENDED.load(Ordering::Relaxed)));
        }
    }

    #[cfg(test)]
    pub(crate) fn timed_so_far(&self) -> u64 {
        self.counts.timed
    }
}

/// Whether `[from, to)` is of the length followed, and so timed.
#[inline]
pub(crate) fn timed(from: usize, to: usize) -> bool {
    to - from == LENGTH
}

/// The range followed and its end are the process's own: the tests that
/// follow one take turns.
#[cfg(test)]
pub(crate) fn turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    ENDED.store(false, Ordering::Relaxed);
    turn
}

fn said(c: &Counts, look: bool, ended: bool) -> String {
    let n = c.timed.max(1) as f64;
    if look {
        return format!(
            "the fed graphics heap's long write-back sent whole and timed (LEONIDA_FED_CHANGED=look), since the start: {} so, each \
             {:.3} ms; let go for another range over it {}, moved {}",
            c.timed,
            c.ns as f64 / n / 1e6,
            c.over,
            c.moved,
        );
    }
    format!(
        "the fed graphics heap's long write-back sent by what changed (LEONIDA_FED_CHANGED), since the start: {} so, each {:.1} copies \
         and {:.3} of {:.3} MB in {:.3} ms, {} whole; let go for another range over it {}, moved {}, not readable {}, ended {ended}",
        c.timed,
        c.copies as f64 / n,
        c.bytes as f64 / n / 1e6,
        LENGTH as f64 / 1e6,
        c.ns as f64 / n / 1e6,
        c.whole,
        c.over,
        c.moved,
        c.unread,
    )
}

/// A list of the title's copies or writes a value into `[at, at + len)` of
/// title memory on the card, told as it is recorded: over the range followed
/// it ends the following, for the list runs at a time the feed does not know.
#[inline]
pub(crate) fn card_writes(at: usize, len: usize) {
    let to = FOLLOWED[1].load(Ordering::Acquire);
    if to != 0 && at < to && at.saturating_add(len) > FOLLOWED[0].load(Ordering::Relaxed) && !ENDED.swap(true, Ordering::AcqRel) {
        tracing::warn!("a list writes into the fed heap's long write-back: it goes up whole from here on (LEONIDA_FED_CHANGED)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> Vec<u8> {
        (0..LENGTH + 8192).map(|i| (i / 7) as u8).collect()
    }

    /// The stretches that differ, each taken.
    fn stretches(changed: &mut Changed) -> Vec<(usize, usize)> {
        let (mut all, mut at) = (Vec::new(), 0);
        while let Some((a, b)) = changed.next(at).expect("readable") {
            all.push((a, b));
            changed.take(a, b).expect("readable");
            at = b;
        }
        all
    }

    #[test]
    fn the_long_write_back_goes_up_by_what_changed_once_it_is_known() {
        let _turn = turn();
        let mut title = pool();
        let from = title.as_ptr() as usize;
        let to = from + LENGTH;
        let mut c = Changed::new(false);
        assert_eq!(c.announced(from, to - 64, false), Way::AsBefore, "another length");
        assert_eq!((c.announced(from, to, false), c.announced(from, to, false)), (Way::AsBefore, Way::AsBefore));
        assert_eq!(c.announced(from, to, true), Way::AsBefore, "the second, asked anew");
        assert_eq!(c.announced(from, to, false), Way::Whole, "the third running");
        assert_eq!(c.announced(from, to, false), Way::Whole, "not sent: whole again");
        assert_eq!(c.whole().expect("readable"), &title[..LENGTH]);
        c.sent_whole();
        assert_eq!(c.announced(from, to, false), Way::Changed);
        assert_eq!(stretches(&mut c), []);

        // By lines; near ones together, apart from [`GAP`] on; the ends.
        let (near, apart) = (20_000 / 64 * 64, 60_000 / 64 * 64);
        for at in [0, 200, near + 32, near + GAP, apart, apart + 64 + GAP, LENGTH - 1] {
            title[at] ^= 0x55;
        }
        assert_eq!(
            stretches(&mut c),
            [(0, 256), (near, near + GAP + 64), (apart, apart + 64), (apart + 64 + GAP, apart + 128 + GAP), (LENGTH - 64, LENGTH)]
        );
        assert_eq!(c.model, title[..LENGTH], "what was sent is what is compared with next");
        assert_eq!(stretches(&mut c), []);

        // Another range beside it changes nothing; over it, it is let go.
        assert_eq!(c.announced(from - 64, from, false), Way::AsBefore);
        assert_eq!(c.announced(to, to + 64, false), Way::AsBefore);
        assert_eq!(c.announced(from, to, false), Way::Changed);
        for (a, b) in [(from - 64, from + 1), (to - 1, to + 64), (from + 64, from + 128)] {
            assert_eq!(c.announced(a, b, false), Way::AsBefore);
            assert!(!c.trusted);
            assert_eq!((c.announced(from, to, false), c.announced(from, to, false), c.announced(from, to, false)), (Way::AsBefore, Way::AsBefore, Way::Whole));
            c.whole().expect("readable");
            c.sent_whole();
        }
        assert_eq!((c.counts.over, c.counts.moved, c.counts.whole), (3, 0, 4));
        // Elsewhere: counted anew there.
        assert_eq!(c.announced(from + 64, to + 64, false), Way::AsBefore);
        assert_eq!((c.counts.moved, c.trusted), (1, false));
        assert_eq!((c.announced(from + 64, to + 64, false), c.announced(from + 64, to + 64, false)), (Way::AsBefore, Way::Whole));
        c.whole().expect("readable");
        c.sent_whole();
        assert_eq!(c.announced(from + 64, to + 64, false), Way::Changed);

        // A list's write beside it is nothing to it; into it, the end.
        card_writes(from, 64);
        card_writes(to + 64, 64);
        assert_eq!(c.announced(from + 64, to + 64, false), Way::Changed);
        card_writes(to + 63, 1);
        for _ in 0..5 {
            assert_eq!(c.announced(from + 64, to + 64, false), Way::AsBefore, "whole for good");
        }
        assert!(c.model.is_empty() && !c.trusted);
        ENDED.store(false, Ordering::Relaxed);

        // Told from the first time it came: a list recorded before it is
        // trusted may run after.
        let mut early = Changed::new(false);
        early.announced(from, to, false);
        card_writes(from + 5, 1);
        early.announced(from, to, false);
        assert_eq!(early.announced(from, to, false), Way::AsBefore);
        ENDED.store(false, Ordering::Relaxed);
    }

    /// Only what went by what changed, or with `look` whole from the third
    /// time on, is timed.
    #[test]
    fn what_is_timed() {
        let _turn = turn();
        let ms = std::time::Duration::from_millis;
        const AT: usize = 1 << 40;
        let mut c = Changed::new(true);
        for _ in 0..2 {
            assert_eq!(c.announced(AT, AT + LENGTH, false), Way::AsBefore);
            c.took(ms(9));
        }
        for _ in 0..4 {
            assert_eq!(c.announced(AT, AT + LENGTH, false), Way::AsBefore);
            c.took(ms(2));
            c.took(ms(9));
        }
        assert_eq!((c.counts.timed, c.counts.ns, c.trusted), (4, 8_000_000, false));
        // A try that stopped for upload memory counts with the one that
        // ended, and with that one only.
        c.announced(AT, AT + LENGTH, false);
        c.stopped(ms(3));
        c.announced(AT, AT + LENGTH, true);
        c.took(ms(2));
        c.announced(AT, AT + LENGTH, false);
        c.took(ms(2));
        assert_eq!((c.counts.timed, c.counts.ns), (6, 15_000_000));
        let mut c = Changed { look: false, counts: Counts::default(), ..c };
        c.sent_whole();
        c.took(ms(9));
        assert_eq!(c.announced(AT, AT + LENGTH, false), Way::Changed);
        c.sent_changed();
        c.took(ms(2));
        assert_eq!(c.announced(AT, AT + LENGTH, false), Way::Changed);
        c.took(ms(9));
        assert_eq!((c.counts.timed, c.counts.ns), (1, 2_000_000), "not one that did not all go so");
        assert!(timed(AT, AT + LENGTH) && !timed(AT, AT + LENGTH - 64));
    }

    /// Bytes that cannot be read: not trusted, and whole as before.
    #[test]
    fn a_range_not_readable_is_let_go() {
        // The process's first pages are never mapped.
        let mut c = Changed { at: 0x1000, times: TIMES, model: vec![0; LENGTH], trusted: true, look: false, timing: false, spent: std::time::Duration::ZERO, counts: Counts::default() };
        assert_eq!(c.next(0), Err(()));
        assert!(!c.trusted && c.times == 0 && c.counts.unread == 1);
        c.trusted = true;
        assert!(c.take(0, 64).is_none() && !c.trusted && c.counts.copies == 0);
        c.trusted = true;
        assert!(c.whole().is_none() && !c.trusted);
    }

    #[test]
    fn the_line_says_a_range_s_share() {
        let c = Counts { whole: 2, timed: 4, copies: 160, bytes: 560_000, ns: 2_000_000, over: 1, moved: 3, unread: 5 };
        let look = said(&c, true, false);
        assert!(look.contains("(LEONIDA_FED_CHANGED=look), since the start: 4 so, each 0.500 ms; let go for another range over it 1, moved 3"), "{look}");
        let line = said(&c, false, true);
        assert!(line.contains("4 so, each 40.0 copies and 0.140 of 12.043 MB in 0.500 ms, 2 whole; "), "{line}");
        assert!(line.contains("over it 1, moved 3, not readable 5, ended true"), "{line}");
    }

    /// Every write of the title's lists by address is told.
    #[test]
    fn a_list_s_writes_are_told() {
        let bufobj = include_str!("bufobj.rs").replace("\r\n", "\n");
        assert!(bufobj.contains("pub(crate) fn destination(at: usize, len: usize) {\n    crate::fedchanged::card_writes(at, len);"));
    }
}
