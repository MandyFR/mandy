//! What builds of structures for rays work in, for the lists of the title's compute contexts ([`super::recorder::structures`]).
//!
//! Lists of the graphics queue run one behind the other, and the wait around builds keeps two batches apart: so a recorder of that queue has one piece of memory
//! for them and begins it anew with every batch. A compute context's lists go to one of four queues, and no wait of ours stands between two of those: a second
//! batch in the same memory could write into what the first still works in. So there the memory is the list's. It goes along with the list ([`Held`], in
//! [`super::recorder::Open`]), and is anybody's again when the card is through with the last list that has it, on whatever queue.
//!
//! Nobody waits for one. Where none is free one is made, up to [`MOST`] bytes; then, or where the card gives none, the list works in what the same context's last
//! one works in, which is what all did before, and the log says so each time. (A piece whose last list went to the queue this one will go to would do as well. But
//! the title picks the queue when it hands its lists over, and that is not known while they are recorded. Nor does this one's queue wait for the other list: that
//! one may stand behind a word that is written only behind this.)
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12Resource};

use super::{frames, rays};

/// So many stay for good: as many as there were when each of the contexts that are lent for these queues had one. (In two games a list with builds came about once a
/// frame, and the card was mostly through with a list within 26 and 28 ms of its beginning: two or three are out at once.)
const STAY: u64 = 5;
/// All of them together take no more than this, but for a build that fits into none, and for a context with no list at the card: it has nothing to share, and gets
/// one. Made for a load: there the card was through with a list 219 ms after its beginning,
/// and beside five of 32 MiB this has room for 44 small ones. Who has this queue has 10 GiB or has asked for it, and what is not used goes ([`RESTS`]).
const MOST: u64 = 512 << 20;
/// Beyond those that stay one has at least so much, or what its build needs.
const SMALL: u64 = 8 << 20;
/// One that nobody took for so many frames goes, if more than [`STAY`] are there. (What a frame needs comes again in the next: it is not made anew each time.)
const RESTS: u64 = 300;
/// So often it is said each time that two lists share one, and later every hundredth time.
const SAID: u64 = 50;

pub(super) struct Piece {
    pub(super) buffer: ID3D12Resource,
    pub(super) va: u64,
    pub(super) bytes: u64,
}

#[derive(Default)]
struct Books {
    /// Those nobody has, and since which frame.
    free: Vec<(Piece, u64)>,
    /// All there are, and their bytes.
    there: u64,
    bytes: u64,
    /// The most that lists had at once, and the most bytes there were.
    out: u64,
    full: u64,
    /// The context and the queue of each list that has some and that a queue was given.
    at_the_card: Vec<(usize, usize)>,
}

impl Books {
    /// There will be one more, of so many bytes.
    fn one_more(&mut self, bytes: u64) -> u64 {
        (self.there, self.bytes) = (self.there + 1, self.bytes + bytes);
        (self.out, self.full) = (self.out.max(self.there - self.free.len() as u64), self.full.max(self.bytes));
        bytes
    }
}

/// See the module.
#[derive(Default)]
pub(crate) struct Benches {
    books: Mutex<Books>,
    frame: AtomicU64,
    asked: AtomicU64,
    /// Since the world was drawn: how many were made, and the longest that took, in microseconds.
    made: AtomicU64,
    longest: AtomicU64,
    /// How often a list got what another one still had, and how often of those because the card gave none.
    shared: AtomicU64,
    refused: AtomicU64,
    /// Lists that a queue was given while one of the same context's was at another queue: what each works in was the same before.
    met: AtomicU64,
    /// The card gives none (tests).
    #[cfg(test)]
    pub(super) none: std::sync::atomic::AtomicBool,
}

impl Benches {
    fn books(&self) -> MutexGuard<'_, Books> {
        self.books.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Room for a build that needs `bytes`, for the list that is recorded. `usual`: how large one is made; `last`: what the context's last one had.
    pub(super) fn lend(self: &Arc<Self>, device: &ID3D12Device, bytes: u64, usual: u64, last: &Weak<Lent>) -> Result<Arc<Lent>, String> {
        self.asked.fetch_add(1, Relaxed);
        let size = {
            let mut b = self.books();
            // (The largest, and of those the one that was used last: so small ones rest and go.)
            let fits = (0..b.free.len()).filter(|&n| b.free[n].0.bytes >= bytes).max_by_key(|&n| (b.free[n].0.bytes, b.free[n].1));
            if let Some(n) = fits {
                let (piece, _) = b.free.swap_remove(n);
                b.out = b.out.max(b.there - b.free.len() as u64);
                drop(b);
                return Ok(self.lent(piece));
            }
            let size = bytes.next_power_of_two().max(if b.there < STAY { usual } else { SMALL.min(usual) });
            // (It is counted with the books in hand: others ask at the same time.)
            (b.there < STAY || b.bytes + size <= MOST).then(|| b.one_more(size))
        };
        let refused = match size.map(|size| self.make(device, size)) {
            Some(Ok(lent)) => return Ok(lent),
            Some(Err(why)) => Some(why),
            None => None,
        };
        if let Some(last) = last.upgrade().filter(|last| last.piece().bytes >= bytes) {
            let n = self.shared.fetch_add(1, Relaxed) + 1;
            self.refused.fetch_add(u64::from(refused.is_some()), Relaxed);
            if n <= SAID || n.is_multiple_of(100) {
                let why = refused.unwrap_or_else(|| format!("there are {} MiB of it, and that is the most", self.books().bytes >> 20));
                tracing::warn!("PC renderer: a list builds structures in memory that the same context's last list may still build in, for the {n}th time: {why}");
            }
            return Ok(last);
        }
        // (Nobody had one it fits into. What the card refused it is not asked for again: the build is left out, and whoever asked says so.)
        refused.map_or_else(
            || {
                let size = self.books().one_more(bytes.next_power_of_two());
                self.make(device, size)
            },
            Err,
        )
    }

    /// Makes one that is counted already. (Not with the books in hand: it takes a while, and the thread that wakes the title's gives pieces back.)
    fn make(self: &Arc<Self>, device: &ID3D12Device, bytes: u64) -> Result<Arc<Lent>, String> {
        let began = Instant::now();
        #[cfg(test)]
        let none = self.none.load(Relaxed);
        #[cfg(not(test))]
        let none = false;
        let buffer = if none { Err("the card gives none".to_owned()) } else { rays::own_buffer(device, bytes) };
        let buffer = buffer.inspect_err(|_| {
            let mut b = self.books();
            (b.there, b.bytes) = (b.there - 1, b.bytes - bytes);
        })?;
        self.took(began.elapsed(), frames::world_drawn());
        // SAFETY: a plain query.
        let va = unsafe { buffer.GetGPUVirtualAddress() };
        Ok(self.lent(Piece { buffer, va, bytes }))
    }

    /// One was made in so long. (What is made before the world is drawn nobody feels.)
    fn took(&self, long: Duration, in_the_world: bool) {
        if in_the_world {
            self.made.fetch_add(1, Relaxed);
            self.longest.fetch_max(long.as_micros() as u64, Relaxed);
        }
    }

    fn lent(self: &Arc<Self>, piece: Piece) -> Arc<Lent> {
        Arc::new(Lent { piece: Some(piece), of: self.clone() })
    }

    /// A frame ended: what is to go, as nobody took it for long. (The card is through with it.)
    pub(super) fn frame(&self) -> Option<ID3D12Resource> {
        let now = self.frame.fetch_add(1, Relaxed) + 1;
        let mut b = self.books();
        if b.there <= STAY {
            return None;
        }
        let rested = (0..b.free.len()).filter(|&n| b.free[n].1 + RESTS <= now).min_by_key(|&n| b.free[n].0.bytes)?;
        let (piece, _) = b.free.swap_remove(rested);
        (b.there, b.bytes) = (b.there - 1, b.bytes - piece.bytes);
        Some(piece.buffer)
    }

    /// For the log. (Nothing where no list for a compute queue ever built.)
    pub(super) fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        if n(&self.asked) == 0 {
            return String::new();
        }
        let b = self.books();
        format!(
            "; lists for the compute queues have theirs from {} of {} MiB, at most {} at once and {} MiB, {} made since the world was drawn and the longest in {:.1} ms; {} times a list got what the \
             last one still had ({} of them because the card gave none); {} times one went to a queue while the same context's was at another",
            b.there,
            b.bytes >> 20,
            b.out,
            b.full >> 20,
            n(&self.made),
            n(&self.longest) as f64 / 1000.0,
            n(&self.shared),
            n(&self.refused),
            n(&self.met)
        )
    }
}

/// A piece somebody has. It is free again when the last one lets go: who records, and each list that works in it.
pub(super) struct Lent {
    /// (None only while it goes.)
    piece: Option<Piece>,
    of: Arc<Benches>,
}

impl Lent {
    pub(super) fn piece(&self) -> &Piece {
        self.piece.as_ref().expect("it is there until it goes")
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if let Some(piece) = self.piece.take() {
            let now = self.of.frame.load(Relaxed);
            self.of.books().free.push((piece, now));
        }
    }
}

/// What a list works in, as long as somebody records it or the card has it.
pub(crate) struct Held {
    of: Arc<Benches>,
    context: usize,
    pieces: Vec<Arc<Lent>>,
    queue: Option<usize>,
}

impl Held {
    pub(super) fn new(of: &Arc<Benches>, context: usize) -> Held {
        Held { of: of.clone(), context, pieces: Vec::new(), queue: None }
    }

    pub(super) fn keeps(&mut self, lent: &Arc<Lent>) {
        if !self.pieces.iter().any(|one| Arc::ptr_eq(one, lent)) {
            self.pieces.push(lent.clone());
        }
    }

    /// What its last batch worked in, if a build of so many bytes fits: behind the wait in front of the next one that may begin it anew.
    pub(super) fn again(&self, bytes: u64) -> Option<Arc<Lent>> {
        self.pieces.last().filter(|last| last.piece().bytes >= bytes).cloned()
    }

    /// The list is given to this queue.
    pub(super) fn goes(&mut self, queue: usize) {
        let mut b = self.of.books();
        if b.at_the_card.iter().any(|&(context, other)| context == self.context && other != queue) {
            self.of.met.fetch_add(1, Relaxed);
        }
        b.at_the_card.push((self.context, queue));
        self.queue = Some(queue);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let Some(queue) = self.queue else { return };
        let mut b = self.of.books();
        if let Some(n) = b.at_the_card.iter().position(|&one| one == (self.context, queue)) {
            b.at_the_card.swap_remove(n);
        }
    }
}

#[cfg(test)]
#[path = "benches_tests.rs"]
mod tests;
