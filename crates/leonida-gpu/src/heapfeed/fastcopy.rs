//! An enqueue's batch of in-place writes shared with helper threads.
//!
//! The thread that enqueues the title's lists announces that enqueue's
//! released and retired transient pages itself, and written in place it
//! then writes them over the bus itself, on the path of the submission
//! (`crate::heapfeed::written_all`). A batch large enough, whose pieces
//! neither write one byte of the card buffer twice nor read one page of
//! title memory twice, is handed to a pool here: the announcing thread and
//! the pool's helpers take pieces from one index and write them at once,
//! and the call returns only when every piece has landed and every writer
//! has run its store fence. One batch is shared at a time; a second one at
//! the same moment is written by its own thread.
//!
//! The pieces are written through the feed's own mapping
//! (`crate::cardwrite::CardBytes`), which this file can hand to a copier
//! and nothing else: it holds no address of the card buffer.
//!
//! Adapted from a GPL-3.0-or-later port (see docs/credits.md).

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use crate::cardwrite::{CardBytes, Wrote};

const DEFAULT_HELPERS: usize = 2;
const MOST_HELPERS: usize = 8;
/// The least bytes of a batch that is shared: under it, waking a parked
/// helper costs more than it saves.
pub(super) const MIN_BYTES: usize = 256 << 10;
/// How long a helper spins for the next batch before it parks, and the
/// announcing thread for the last piece before it blocks.
const SPIN: Duration = Duration::from_micros(20);
const PAGE: usize = 4096;

/// Writes `len` bytes of title memory at `src` to offset `at` of the card
/// buffer: `(card, at, src, len)`.
pub(super) type Copier = fn(&CardBytes, usize, usize, usize) -> Wrote;

fn parse_count(value: Option<&str>, default: usize, most: usize) -> usize {
    value.and_then(|v| v.parse::<usize>().ok()).unwrap_or(default).min(most)
}

/// One piece of a batch: `len` bytes of title memory at `src`, to offset
/// `at` of the card buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Piece {
    pub(super) src: usize,
    pub(super) at: usize,
    pub(super) len: usize,
}

/// Whether any two pieces write one byte of the card buffer.
pub(super) fn overlapping(pieces: &[Piece]) -> bool {
    let mut spans: Vec<(usize, usize)> = pieces.iter().filter(|p| p.len > 0).map(|p| (p.at, p.at + p.len)).collect();
    spans.sort_unstable();
    spans.windows(2).any(|w| w[1].0 < w[0].1)
}

/// Whether any two pieces read one page of title memory.
pub(super) fn sharing_a_page(pieces: &[Piece]) -> bool {
    let mut pages: Vec<(usize, usize)> =
        pieces.iter().filter(|p| p.len > 0).map(|p| (p.src / PAGE, (p.src + p.len - 1) / PAGE)).collect();
    pages.sort_unstable();
    pages.windows(2).any(|w| w[1].0 <= w[0].1)
}

/// [`Wrote`] as one byte, for the writers' answers.
fn code(wrote: Wrote) -> u8 {
    match wrote {
        Wrote::Whole => 0,
        Wrote::AfterFault => 1,
        Wrote::Zeros => 2,
        Wrote::Outside => 3,
    }
}

fn decoded(code: u8) -> Wrote {
    match code {
        0 => Wrote::Whole,
        1 => Wrote::AfterFault,
        2 => Wrote::Zeros,
        _ => Wrote::Outside,
    }
}

#[repr(align(64))]
struct Line<T>(T);

/// A batch landed: how each piece was written, and whether a helper wrote
/// any of them.
pub(super) struct Landed {
    pub(super) wrote: Vec<Wrote>,
    pub(super) helped: bool,
}

struct Job {
    card: &'static CardBytes,
    pieces: Vec<Piece>,
    next: Line<AtomicUsize>,
    done: Line<AtomicUsize>,
    wrote: Vec<AtomicU8>,
    helped: AtomicBool,
    copy: Copier,
    lock: Mutex<()>,
    landed: Condvar,
}

impl Job {
    /// Takes pieces until none is left and writes them; whoever wrote one
    /// runs its store fence before it reports them done. Whether the batch
    /// has landed with them.
    fn work(&self, helper: bool) -> bool {
        let mut copied = 0;
        loop {
            let i = self.next.0.fetch_add(1, Ordering::Relaxed);
            let Some(p) = self.pieces.get(i) else { break };
            let how = (self.copy)(self.card, p.at, p.src, p.len);
            self.wrote[i].store(code(how), Ordering::Relaxed);
            copied += 1;
        }
        if copied == 0 {
            return false;
        }
        if helper {
            self.helped.store(true, Ordering::Relaxed);
        }
        crate::cardwrite::fence();
        self.done.0.fetch_add(copied, Ordering::Release) + copied >= self.pieces.len()
    }

    fn finished(&self) -> bool {
        self.done.0.load(Ordering::Acquire) >= self.pieces.len()
    }

    fn tell_landed(&self) {
        let _held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.landed.notify_all();
    }

    fn wait_landed(&self, spin: Duration) {
        let waiting = Instant::now();
        while !self.finished() {
            if waiting.elapsed() >= spin {
                let mut held = self.lock.lock().unwrap_or_else(|e| e.into_inner());
                while !self.finished() {
                    held = self.landed.wait_timeout(held, Duration::from_millis(1)).unwrap_or_else(|e| e.into_inner()).0;
                }
                return;
            }
            std::hint::spin_loop();
        }
    }
}

/// The helper threads, started at the first batch offered.
pub(super) struct Pool {
    helpers: usize,
    spin: Duration,
    threads: OnceLock<Vec<Thread>>,
    job: Mutex<Option<Arc<Job>>>,
    generation: AtomicUsize,
    busy: AtomicBool,
}

impl Pool {
    pub(super) fn new(helpers: usize, spin: Duration) -> Self {
        Pool { helpers, spin, threads: OnceLock::new(), job: Mutex::new(None), generation: AtomicUsize::new(0), busy: AtomicBool::new(false) }
    }

    fn threads(&'static self) -> &'static [Thread] {
        self.threads.get_or_init(|| {
            let seen = self.generation.load(Ordering::Acquire);
            (0..self.helpers)
                .filter_map(|i| {
                    std::thread::Builder::new()
                        .name(format!("leonida-heapfeed-copy-{i}"))
                        .spawn(crate::ending::waited_for(move || self.serve(seen)))
                        .ok()
                        .map(|h| h.thread().clone())
                })
                .collect()
        })
    }

    fn serve(&'static self, mut seen: usize) {
        loop {
            let idle = Instant::now();
            while self.generation.load(Ordering::Acquire) == seen {
                if idle.elapsed() < self.spin {
                    std::hint::spin_loop();
                } else {
                    std::thread::park();
                }
            }
            seen = self.generation.load(Ordering::Acquire);
            let job = self.job.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(job) = job
                && job.work(true)
            {
                job.tell_landed();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn has_helpers(&self) -> bool {
        self.helpers > 0
    }

    /// `pieces` written to `card` by this thread and the helpers together,
    /// each through `copy`: returns once every piece has landed and its
    /// writer has fenced. `None`, with nothing written: no helper could be
    /// started, or another batch is being shared.
    pub(super) fn run(&'static self, card: &'static CardBytes, pieces: &[Piece], copy: Copier) -> Option<Landed> {
        let threads = self.threads();
        if threads.is_empty() || self.busy.swap(true, Ordering::Acquire) {
            return None;
        }
        let job = Arc::new(Job {
            card,
            pieces: pieces.to_vec(),
            next: Line(AtomicUsize::new(0)),
            done: Line(AtomicUsize::new(0)),
            wrote: pieces.iter().map(|_| AtomicU8::new(0)).collect(),
            helped: AtomicBool::new(false),
            copy,
            lock: Mutex::new(()),
            landed: Condvar::new(),
        });
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.clone());
        self.generation.fetch_add(1, Ordering::Release);
        for t in threads {
            t.unpark();
        }
        job.work(false);
        job.wait_landed(self.spin);
        *self.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.busy.store(false, Ordering::Release);
        Some(Landed { wrote: job.wrote.iter().map(|w| decoded(w.load(Ordering::Relaxed))).collect(), helped: job.helped.load(Ordering::Relaxed) })
    }
}

/// The process's pool: `LEONIDA_FED_INPLACE_HELPER_THREADS` helpers (2;
/// at most 8).
pub(super) fn shared() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let asked = std::env::var("LEONIDA_FED_INPLACE_HELPER_THREADS").ok().map(|v| v.trim().to_owned());
        Pool::new(parse_count(asked.as_deref(), DEFAULT_HELPERS, MOST_HELPERS), SPIN)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: usize = 64 << 10;

    fn plain_copy(card: &CardBytes, at: usize, src: usize, len: usize) -> Wrote {
        card.write_known(at, src, len)
    }

    fn on_helper() -> bool {
        std::thread::current().name().is_some_and(|n| n.starts_with("leonida-heapfeed-copy"))
    }

    static HELPER_STARTED: AtomicUsize = AtomicUsize::new(0);
    static HELPER_LANDED: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicBool = AtomicBool::new(false);

    fn until(what: &str, done: impl Fn() -> bool) {
        let waiting = Instant::now();
        while !done() {
            assert!(waiting.elapsed() < Duration::from_secs(10), "{what}");
            std::hint::spin_loop();
        }
    }

    fn helper_held_on_a_latch(card: &CardBytes, at: usize, src: usize, len: usize) -> Wrote {
        if on_helper() {
            HELPER_STARTED.fetch_add(1, Ordering::SeqCst);
            until("the latch was never released", || RELEASED.load(Ordering::SeqCst));
            let how = plain_copy(card, at, src, len);
            HELPER_LANDED.fetch_add(1, Ordering::SeqCst);
            return how;
        }
        until("no helper took a piece", || HELPER_STARTED.load(Ordering::SeqCst) > 0);
        plain_copy(card, at, src, len)
    }

    /// A helper that panics with a piece in its hands: the batch never landed, and who shared it out waited for good.
    #[test]
    fn a_helper_that_panics_ends_the_run() {
        use crate::ending::tests::{ends_with_the_report, in_child};
        fn faulty(card: &CardBytes, at: usize, src: usize, len: usize) -> Wrote {
            assert!(!on_helper(), "a fault of ours");
            std::thread::sleep(Duration::from_millis(20));
            plain_copy(card, at, src, len)
        }
        in_child(|_| {
            let src = noise(8 * UNIT, 7);
            let pieces: Vec<Piece> = (0..8).map(|i| Piece { src: src.as_ptr() as usize + i * UNIT, at: i * UNIT, len: UNIT }).collect();
            leaked(2).run(a_card(src.len(), 0).0, &pieces, faulty);
        });
        ends_with_the_report("heapfeed::fastcopy::tests::a_helper_that_panics_ends_the_run", "1");
    }

    fn leaked(helpers: usize) -> &'static Pool {
        Box::leak(Box::new(Pool::new(helpers, Duration::from_micros(50))))
    }

    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// A mapping over `len` bytes of `fill` that outlive the test's
    /// threads, and the bytes.
    fn a_card(len: usize, fill: u8) -> (&'static CardBytes, &'static [u8]) {
        let memory: &'static mut [u8] = vec![fill; len].leak();
        // SAFETY: the test's own bytes, written through the mapping alone.
        let card = unsafe { CardBytes::new(memory.as_mut_ptr(), len) }.expect("a mapping");
        (Box::leak(Box::new(card)), memory)
    }

    fn pieces_over(src: &[u8], seed: u64) -> Vec<Piece> {
        let mut x = seed | 1;
        let mut next = |most: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x as usize) % most
        };
        let mut out = Vec::new();
        let mut at = 0;
        while at < src.len() {
            let gap = next(97);
            let len = (1 + next(3 * UNIT + 4099)).min(src.len().saturating_sub(at + gap));
            if len == 0 {
                break;
            }
            let from = at + gap;
            out.push(Piece { src: src.as_ptr() as usize + from, at: from, len });
            at = from + len;
        }
        out
    }

    fn serial(card: &CardBytes, pieces: &[Piece]) {
        for p in pieces {
            plain_copy(card, p.at, p.src, p.len);
        }
    }

    static POISON: AtomicUsize = AtomicUsize::new(usize::MAX);

    fn poisoned_copy(card: &CardBytes, at: usize, src: usize, len: usize) -> Wrote {
        let poison = POISON.load(Ordering::SeqCst);
        let how = plain_copy(card, at, src, len);
        if (src..src + len).contains(&poison) { Wrote::AfterFault } else { how }
    }

    #[test]
    fn each_piece_that_faults_is_reported_and_only_that_one() {
        let src = noise(16 * UNIT, 11);
        for helpers in [1, 2, 4] {
            let pool = leaked(helpers);
            let (card, _) = a_card(src.len(), 0);
            let pieces: Vec<Piece> = (0..16).map(|i| Piece { src: src.as_ptr() as usize + i * UNIT, at: i * UNIT, len: UNIT }).collect();
            for at in [0, 7 * UNIT + 1, 16 * UNIT - 1] {
                POISON.store(src.as_ptr() as usize + at, Ordering::SeqCst);
                let wrote = pool.run(card, &pieces, poisoned_copy).map(|l| l.wrote);
                POISON.store(usize::MAX, Ordering::SeqCst);
                let want: Vec<Wrote> = (0..16).map(|i| if i == at / UNIT { Wrote::AfterFault } else { Wrote::Whole }).collect();
                assert_eq!(wrote, Some(want), "helpers {helpers}: fault at {at}");
            }
            assert_eq!(pool.run(card, &pieces, poisoned_copy).map(|l| l.wrote), Some(vec![Wrote::Whole; 16]));
        }
    }

    #[test]
    fn a_pool_without_helpers_shares_nothing_and_copies_nothing() {
        let src = noise(4 * UNIT, 3);
        let (card, bytes) = a_card(src.len(), 0);
        let pieces = pieces_over(&src, 5);
        assert!(!leaked(0).has_helpers() && leaked(2).has_helpers());
        assert!(leaked(0).run(card, &pieces, plain_copy).is_none());
        assert!(bytes.iter().all(|&b| b == 0));
    }

    #[test]
    fn overlapping_finds_any_two_pieces_writing_one_byte() {
        let p = |src: usize, at: usize, len: usize| Piece { src, at, len };
        assert!(!overlapping(&[]));
        assert!(!overlapping(&[p(0, 5000, 100), p(0, 4000, 1000), p(9, 5100, 1)]));
        assert!(!overlapping(&[p(0, 5000, 100), p(0, 5050, 0)]));
        assert!(overlapping(&[p(0, 5000, 100), p(7, 4000, 1001)]));
        assert!(overlapping(&[p(0, 5000, 100), p(0, 5000, 100)]));
        assert!(overlapping(&[p(0, 9000, 1), p(0, 5000, 100), p(100, 5099, 3)]));
    }

    #[test]
    fn sharing_a_page_finds_any_two_pieces_reading_one_source_page() {
        let p = |src: usize, len: usize| Piece { src, at: 0, len };
        assert!(!sharing_a_page(&[]));
        assert!(!sharing_a_page(&[p(2 * PAGE, PAGE), p(0, 2 * PAGE), p(3 * PAGE, 1)]));
        assert!(!sharing_a_page(&[p(0, PAGE), p(PAGE - 1, 0)]));
        assert!(sharing_a_page(&[p(0, PAGE + 1), p(2 * PAGE - 1, 1)]));
        assert!(sharing_a_page(&[p(5 * PAGE, 10), p(0, 1), p(5 * PAGE + 10, 1)]));
        assert!(sharing_a_page(&[p(7, 1), p(7, 1)]));
    }

    #[test]
    fn pool_copy_is_byte_identical_to_serial_copy() {
        let src = noise(5 << 20, 0x5eed);
        for helpers in [1, 3] {
            let pool = leaked(helpers);
            for seed in 1..6u64 {
                let (want_card, want) = a_card(src.len(), 0xa5);
                let (got_card, got) = a_card(src.len(), 0xa5);
                let pieces = pieces_over(&src, seed);
                serial(want_card, &pieces);
                assert_eq!(pool.run(got_card, &pieces, plain_copy).map(|l| l.wrote), Some(vec![Wrote::Whole; pieces.len()]));
                assert!(want == got, "helpers {helpers} seed {seed}: bytes differ from the serial copy");
            }
        }
    }

    #[test]
    fn run_returns_only_after_helpers_land_their_pieces() {
        let pool = leaked(3);
        let src: &'static [u8] = noise(32 * UNIT, 7).leak();
        for round in 0..3 {
            HELPER_STARTED.store(0, Ordering::SeqCst);
            HELPER_LANDED.store(0, Ordering::SeqCst);
            RELEASED.store(false, Ordering::SeqCst);
            let (card, dst) = a_card(src.len(), 0);
            let pieces: Vec<Piece> = (0..32).map(|i| Piece { src: src.as_ptr() as usize + i * UNIT, at: i * UNIT, len: UNIT }).collect();
            let returned = Arc::new(AtomicBool::new(false));
            let watcher = {
                let returned = returned.clone();
                std::thread::spawn(move || {
                    until("no helper took a piece", || HELPER_STARTED.load(Ordering::SeqCst) > 0);
                    std::thread::sleep(Duration::from_millis(50));
                    let early = returned.load(Ordering::SeqCst);
                    RELEASED.store(true, Ordering::SeqCst);
                    early
                })
            };
            let landed = pool.run(card, &pieces, helper_held_on_a_latch);
            returned.store(true, Ordering::SeqCst);
            let early = watcher.join().expect("the watcher panicked");
            let started = HELPER_STARTED.load(Ordering::SeqCst);
            until("a held helper never landed", || HELPER_LANDED.load(Ordering::SeqCst) == started);
            assert!(!early, "round {round}: run returned while a helper held a piece");
            assert!(landed.is_some_and(|l| l.helped));
            assert!(dst[..] == src[..], "round {round}: bytes differ");
        }
    }

    #[test]
    fn concurrent_batches_each_copy_all_their_bytes() {
        let pool = leaked(2);
        let src: &'static [u8] = noise(2 << 20, 99).leak();
        let handles: Vec<_> = (0..6u64)
            .map(|seed| {
                std::thread::spawn(move || {
                    for round in 0..20u64 {
                        let (want_card, want) = a_card(src.len(), 0);
                        let (got_card, got) = a_card(src.len(), 0);
                        let pieces = pieces_over(src, seed * 31 + round);
                        serial(want_card, &pieces);
                        match pool.run(got_card, &pieces, plain_copy) {
                            Some(landed) => assert!(landed.wrote.iter().all(|&w| w == Wrote::Whole)),
                            None => serial(got_card, &pieces),
                        }
                        assert!(want == got, "batch {seed}/{round} differs");
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().expect("a batch thread panicked");
        }
    }

    #[test]
    fn the_helper_count_has_its_default_and_its_cap() {
        // (The switch itself is read by `crate::perf_flags`, whose tests
        // hold its values; here, the count of helpers.)
        assert_eq!(parse_count(None, 2, 8), 2);
        assert_eq!(parse_count(Some("5"), 2, 8), 5);
        assert_eq!(parse_count(Some("99"), 2, 8), 8);
        assert_eq!(parse_count(Some("x"), 2, 8), 2);
        assert_eq!(parse_count(Some("0"), 2, 8), 0);
    }

    /// Each writer of a shared batch fences its own stores before it
    /// reports its pieces done: the announcing thread, which leaves the
    /// count of writes in flight once all are done, then leaves it with
    /// every store on the bus.
    #[test]
    fn each_writer_of_a_shared_batch_fences_before_it_reports() {
        let source = include_str!("fastcopy.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        let from = code.find("\n    fn work(&self, helper: bool) -> bool {\n").expect("the writers' loop");
        let work = &code[from..from + code[from..].find("\n    }\n").expect("its end")];
        let fence = work.find("crate::cardwrite::fence();").expect("the fence");
        assert!(work.find("(self.copy)(").expect("the write") < fence, "{work}");
        assert!(fence < work.find("self.done.0.fetch_add(").expect("the report"), "{work}");
    }

    /// The helpers write through the feed's own mapping: this file holds
    /// no address of the card buffer, makes no mapping and no clone of
    /// one, and writes nothing itself; what writes is the copier it is
    /// handed.
    #[test]
    fn the_helpers_write_through_the_feeds_own_mapping() {
        let source = include_str!("fastcopy.rs").replace("\r\n", "\n");
        let code = source.split("#[cfg(test)]\nmod tests {").next().expect("the code before the tests");
        for forbidden in ["*mut u8", "*const u8", "as_ptr", "as_mut_ptr", "from_raw", "copy_nonoverlapping", "CardBytes::new", "map_whole", "card.clone()", ".write(", ".zero(", ".write_title(", ".write_known("] {
            assert!(!code.contains(forbidden), "`{forbidden}` in fastcopy.rs outside its tests");
        }
        assert!(code.contains("card: &'static CardBytes,"), "the job borrows the feed's mapping");
        assert_eq!(code.matches("(self.copy)(self.card, p.at, p.src, p.len)").count(), 1, "one place writes, through the copier");
        let feed = include_str!("../heapfeed.rs").replace("\r\n", "\n");
        assert!(feed.contains("fn in_place_copy(card: &crate::cardwrite::CardBytes, at: usize, src: usize, len: usize) -> crate::cardwrite::Wrote {\n    card.write_known(at, src, len)\n}\n"));
    }
}
