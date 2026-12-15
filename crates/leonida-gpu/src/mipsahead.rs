//! Mip handles' host textures made ahead of the drain that needs them, on
//! workers of their own (`LEONIDA_MIPS_AHEAD`, off by default).
//!
//! A mip handle's host texture (`crate::texevents::Hosted`) is made by the
//! first that needs it, for most the drain ahead of a submission
//! (`Host::mips_send`): its first look at a copy queued into the texture
//! places it in a heap (or makes a committed one) on the submitting thread.
//! A world load or a fast drive queues hundreds of them between two
//! submissions, and the frame waits for every one.
//!
//! With the switch on, queuing such a copy also hands its texture to the
//! workers here ([`hand`]). A worker makes it with no lock of the handles'
//! held and keeps it aside in the texture's own cell ([`Ahead`]), counted
//! nowhere else. The drain takes it from there ([`Ahead::take`]): one still
//! being made is waited for (the rest of that one making, never a second
//! one); one no worker reached yet, one the bounds refused and one the host
//! had no memory for are made by the drain as before, and none is made
//! ahead after the drain's ask. The texture is the same either way: the
//! same description placed by the same call (`Hosted::make_texture`), in
//! the copy destination state, with the same levels; only when it is made
//! changes.
//!
//! Bounds ([`Bounds`]): textures made ahead and not taken yet are at most
//! [`MOST_HELD`] and `LEONIDA_MIPS_AHEAD_MB` (64 MiB by default) of the
//! card's memory, reserved by the device's size for the description before
//! the make; and none is made ahead while the streamed textures' heaps may
//! not grow (`crate::cardmem::may_grow`), so a texture made ahead never
//! adds a heap that the frame's trim, which runs ahead of the drain, would
//! have spared. A texture made ahead and never taken (its handle let go
//! before a drain needed it) is let go with its cell and counted.
//!
//! The counts go on an INFO line every 5 s where anything was handed
//! ([`line`]).
//!
//! Idea adapted from a GPL-3.0 port (see README.md, Credits); written here.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};

use crate::texevents::Hosted;

/// `LEONIDA_MIPS_AHEAD`: the workers here make mip handles' textures ahead
/// of the drain (module doc). Off by default; read once.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| leonida_core::switch::on("LEONIDA_MIPS_AHEAD"))
}

/// Textures made ahead and not taken yet, at most.
pub(crate) const MOST_HELD: u64 = 512;
/// Their bytes on the card at most without `LEONIDA_MIPS_AHEAD_MB`.
const DEFAULT_MB: u64 = 64;
/// `LEONIDA_MIPS_AHEAD_MB`'s largest value.
const MOST_MB: u64 = 1024;
/// Textures waiting for a worker, at most: past it a texture is left to
/// the drain ([`NO_PLACE`]).
const QUEUE_PLACES: usize = 4096;

/// The bytes `LEONIDA_MIPS_AHEAD_MB` says (`value`, read already): its
/// MiB from 1 to [`MOST_MB`]; the default for none, an empty value, 0
/// or anything not a number (a larger number is [`MOST_MB`]).
fn parse_mb(value: Option<&str>) -> u64 {
    let mb = value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&mb| mb > 0).unwrap_or(DEFAULT_MB);
    mb.min(MOST_MB) << 20
}

/// What [`Ahead`] counts, by index in [`Bounds`]' counts.
/// Taken by a drain made already.
pub(crate) const TAKEN: usize = 0;
/// Needed by a drain before a worker reached it (made by the drain).
pub(crate) const NOT_REACHED: usize = 1;
/// Made ahead in vain, the host having no memory for it then (made by the
/// drain, which asks again after the frame's trim).
pub(crate) const NO_MEMORY: usize = 2;
/// Refused ahead by the bounds or the card's budget (made by the drain).
pub(crate) const REFUSED: usize = 3;
/// Of [`REFUSED`] at the make, the card's budget's refusals.
pub(crate) const REFUSED_CARD: usize = 4;
/// Left to the drain at the hand-over: the workers' queue was full.
pub(crate) const NO_PLACE: usize = 5;
/// Made ahead and never taken: let go with their cell.
pub(crate) const DISCARDED: usize = 6;
/// Made ahead.
pub(crate) const MADE: usize = 7;
const COUNTS: usize = 8;

/// What a value made ahead must say for its bounds, and how it is let go
/// unused.
pub(crate) trait Held {
    /// Its bytes on the card.
    fn bytes(&self) -> u64;
    /// Lets it go: never taken, no list names it.
    fn let_go(self);
}

impl Held for (windows::Win32::Graphics::Direct3D12::ID3D12Resource, u64) {
    fn bytes(&self) -> u64 {
        self.1
    }
    fn let_go(self) {
        // No list names it, but the layer's own way of letting a texture go
        // is kept: it costs nothing more here.
        crate::host::retire(self.0);
    }
}

/// The bounds of what is made ahead and not taken yet, and the counts.
pub(crate) struct Bounds {
    /// At most: textures, and their bytes.
    most: [u64; 2],
    /// Held now: textures made ahead (or being made) not taken, and their
    /// bytes (as reserved while being made, as made after).
    held: [AtomicU64; 2],
    counts: [AtomicU64; COUNTS],
}

impl Bounds {
    pub(crate) const fn new(textures: u64, bytes: u64) -> Bounds {
        Bounds { most: [textures, bytes], held: [const { AtomicU64::new(0) }; 2], counts: [const { AtomicU64::new(0) }; COUNTS] }
    }

    /// Takes a place for a texture of `bytes`: whether the bounds had one.
    fn reserve(&self, bytes: u64) -> bool {
        let most = self.most;
        if self.held[0].fetch_update(Relaxed, Relaxed, |n| (n < most[0]).then_some(n + 1)).is_err() {
            return false;
        }
        let fits = |b: u64| b.checked_add(bytes).filter(|&sum| sum <= most[1]);
        if self.held[1].fetch_update(Relaxed, Relaxed, fits).is_err() {
            self.held[0].fetch_sub(1, Relaxed);
            return false;
        }
        true
    }

    /// A place of `reserved` bytes taken by a texture of `bytes`.
    fn settle(&self, reserved: u64, bytes: u64) {
        if bytes >= reserved {
            self.held[1].fetch_add(bytes - reserved, Relaxed);
        } else {
            self.held[1].fetch_sub(reserved - bytes, Relaxed);
        }
    }

    /// Gives a place of `bytes` back.
    fn give_back(&self, bytes: u64) {
        self.held[0].fetch_sub(1, Relaxed);
        self.held[1].fetch_sub(bytes, Relaxed);
    }

    fn add(&self, count: usize) {
        self.counts[count].fetch_add(1, Relaxed);
    }

    /// The count `count` since the start.
    pub(crate) fn count(&self, count: usize) -> u64 {
        self.counts[count].load(Relaxed)
    }

    /// Held now: textures and bytes.
    pub(crate) fn held(&self) -> [u64; 2] {
        [self.held[0].load(Relaxed), self.held[1].load(Relaxed)]
    }

    /// At most: textures and bytes.
    pub(crate) fn most(&self) -> [u64; 2] {
        self.most
    }
}

/// The bounds of the mip handles' textures (`LEONIDA_MIPS_AHEAD_MB` read
/// once).
pub(crate) fn bounds() -> &'static Bounds {
    static BOUNDS: OnceLock<Bounds> = OnceLock::new();
    BOUNDS.get_or_init(|| {
        let mb = std::env::var("LEONIDA_MIPS_AHEAD_MB").ok();
        Bounds::new(MOST_HELD, parse_mb(mb.as_deref()))
    })
}

/// Where a cell stands.
enum State<T> {
    /// Nothing made, none asked for it.
    Open,
    /// Made ahead, not taken.
    Ready(T),
    /// Made ahead in vain: the host had no memory for it.
    NoMemory,
    /// Refused ahead by the bounds or the card's budget.
    Refused,
    /// Its need came: nothing is made ahead from now on.
    Closed,
}

/// What a worker's try gave ([`Ahead::make`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tried {
    Made,
    NoMemory,
    Refused,
    /// The need came first, or another try was made: nothing made.
    Late,
}

/// The cell of a value made ahead of the one that needs it.
///
/// A worker makes it under the cell's lock ([`Ahead::make`]), so the need
/// ([`Ahead::take`]) that comes meanwhile waits for that one make and
/// takes it: a value is never made twice, and none is made ahead once the
/// need has asked.
pub(crate) struct Ahead<T: Held> {
    /// Handed to a worker ([`Ahead::ask`]).
    asked: AtomicBool,
    state: Mutex<State<T>>,
    bounds: &'static Bounds,
}

impl<T: Held> Ahead<T> {
    /// A cell under the mip handles' bounds ([`bounds`]).
    pub(crate) fn new() -> Ahead<T> {
        Ahead::with(bounds())
    }

    /// A cell under `bounds`.
    pub(crate) fn with(bounds: &'static Bounds) -> Ahead<T> {
        Ahead { asked: AtomicBool::new(false), state: Mutex::new(State::Open), bounds }
    }

    /// Marks it handed to a worker: whether it was not before.
    pub(crate) fn ask(&self) -> bool {
        !self.asked.swap(true, Relaxed)
    }

    /// A worker's try: `make` runs unless a try or the need came before,
    /// within the bounds for a value of `estimate` bytes and with `room`
    /// (the card's budget lets the heaps grow). The value is kept for the
    /// need; one the host had no memory for is left to it.
    pub(crate) fn make(&self, estimate: u64, room: bool, make: impl FnOnce() -> Option<T>) -> Tried {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(*state, State::Open) {
            return Tried::Late;
        }
        if !room || !self.bounds.reserve(estimate) {
            if !room {
                self.bounds.add(REFUSED_CARD);
            }
            *state = State::Refused;
            return Tried::Refused;
        }
        match make() {
            Some(value) => {
                self.bounds.settle(estimate, value.bytes());
                self.bounds.add(MADE);
                *state = State::Ready(value);
                Tried::Made
            }
            None => {
                self.bounds.give_back(estimate);
                *state = State::NoMemory;
                Tried::NoMemory
            }
        }
    }

    /// The need's ask: the value made ahead, if one was (taken out of the
    /// bounds). A make in the air is waited for. `None`: the need makes it
    /// itself; counted by why when it was handed to a worker.
    pub(crate) fn take(&self) -> Option<T> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *state, State::Closed) {
            State::Ready(value) => {
                self.bounds.give_back(value.bytes());
                self.bounds.add(TAKEN);
                Some(value)
            }
            State::NoMemory => {
                self.bounds.add(NO_MEMORY);
                None
            }
            State::Refused => {
                self.bounds.add(REFUSED);
                None
            }
            State::Open if self.asked.load(Relaxed) => {
                self.bounds.add(NOT_REACHED);
                None
            }
            State::Open | State::Closed => None,
        }
    }
}

impl<T: Held> Drop for Ahead<T> {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if let State::Ready(value) = std::mem::replace(state, State::Closed) {
            self.bounds.give_back(value.bytes());
            self.bounds.add(DISCARDED);
            value.let_go();
        }
    }
}

/// A queue of at most `places` items for workers that wait on it.
struct Queue<W> {
    items: Mutex<VecDeque<W>>,
    wake: Condvar,
    places: usize,
}

impl<W> Queue<W> {
    const fn new(places: usize) -> Queue<W> {
        Queue { items: Mutex::new(VecDeque::new()), wake: Condvar::new(), places }
    }

    /// Puts what `item` gives at the end, if there is a place and `item`
    /// gives one (it runs under the queue's lock, so a place is never
    /// asked for by two). Whether there was a place.
    fn offer(&self, item: impl FnOnce() -> Option<W>) -> bool {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if items.len() >= self.places {
            return false;
        }
        if let Some(item) = item() {
            items.push_back(item);
            drop(items);
            self.wake.notify_one();
        }
        true
    }

    /// The first item, waited for.
    fn next(&self) -> W {
        let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(item) = items.pop_front() {
                return item;
            }
            items = self.wake.wait(items).unwrap_or_else(|e| e.into_inner());
        }
    }
}

static QUEUE: Queue<Weak<Hosted>> = Queue::new(QUEUE_PLACES);

/// The workers, started by the first call with the switch on: whether
/// there is one. Called by `crate::mips` ahead of the handles' lock, so the
/// start is paid with no lock of theirs held.
pub(crate) fn start() -> bool {
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        if !on() {
            return false;
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let workers = if cores >= 8 { 2 } else { 1 };
        let mut started = 0;
        for i in 0..workers {
            let work = || {
                crate::host::frame_thread();
                loop {
                    serve(&QUEUE.next());
                }
            };
            match std::thread::Builder::new().name(format!("leonida-mips-ahead-{i}")).spawn(work) {
                Ok(_) => started += 1,
                Err(e) => tracing::warn!("mip handles: a worker to make textures ahead could not start: {e}"),
            }
        }
        let [most, bytes] = bounds().most();
        tracing::info!(
            workers = started,
            most,
            mb = bytes >> 20,
            "mip handles: their textures are made ahead of the drains, off the submitting thread (LEONIDA_MIPS_AHEAD)"
        );
        started > 0
    })
}

/// One texture for a worker: made ahead if it still lives and none made it.
fn serve(item: &Weak<Hosted>) {
    let Some(hosted) = item.upgrade() else { return };
    if !hosted.settled() {
        hosted.make_ahead();
    }
}

/// Has the workers make `hosted`'s texture before the drain that sends its
/// copies needs it. Waits for no make; with no place in the workers' queue
/// it is left to the drain, counted ([`NO_PLACE`]). Handed as a `Weak`, so a
/// texture let go before a worker reaches it is not made and lives no
/// longer. Called under the queue of the handles' copies (`crate::mips`):
/// takes the workers' queue's lock and the texture's flag, nothing else.
pub(crate) fn hand(hosted: &Arc<Hosted>) {
    if !start() || hosted.settled() {
        return;
    }
    let placed = QUEUE.offer(|| hosted.ask_ahead().then(|| Arc::downgrade(hosted)));
    if !placed {
        bounds().add(NO_PLACE);
    }
}

/// The counts at the last line, for the next one's differences.
static LAST: Mutex<[u64; COUNTS]> = Mutex::new([0; COUNTS]);

/// The 5 s INFO line, with the switch on and something done since the last.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let b = bounds();
    let now: [u64; COUNTS] = std::array::from_fn(|i| b.count(i));
    let since: [u64; COUNTS] = {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let since = std::array::from_fn(|i| now[i].saturating_sub(last[i]));
        *last = now;
        since
    };
    if since.iter().all(|&n| n == 0) {
        return;
    }
    tracing::info!("{}", line_text(&since, b.held(), b.most()));
}

/// [`line`]'s text from the counts `since` the last line and what is held.
fn line_text(since: &[u64; COUNTS], held: [u64; 2], most: [u64; 2]) -> String {
    let fallback = since[NOT_REACHED] + since[NO_MEMORY] + since[REFUSED] + since[NO_PLACE];
    format!(
        "mip handles' textures made ahead over 5 s: taken ready {}, made by the drain instead {fallback} (not reached \
         {}, no card memory then {}, refused {} of which by the card's budget {}, no place in the queue {}), let go \
         unused {}; made {}; held now {} ({:.1} MB) of at most {} ({} MB)",
        since[TAKEN],
        since[NOT_REACHED],
        since[NO_MEMORY],
        since[REFUSED],
        since[REFUSED_CARD],
        since[NO_PLACE],
        since[DISCARDED],
        since[MADE],
        held[0],
        held[1] as f64 / 1e6,
        most[0],
        most[1] >> 20,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;

    /// How long a test waits for another thread before it fails.
    const BOUND: Duration = Duration::from_secs(60);

    /// A value of `bytes` that counts its letting go in `gone`.
    struct Piece {
        bytes: u64,
        id: u32,
        gone: Arc<AtomicU64>,
    }
    impl Held for Piece {
        fn bytes(&self) -> u64 {
            self.bytes
        }
        fn let_go(self) {
            self.gone.fetch_add(1, Relaxed);
        }
    }

    fn leaked(textures: u64, bytes: u64) -> &'static Bounds {
        Box::leak(Box::new(Bounds::new(textures, bytes)))
    }

    fn piece(bytes: u64, id: u32, gone: &Arc<AtomicU64>) -> Piece {
        Piece { bytes, id, gone: gone.clone() }
    }

    #[test]
    fn a_value_made_ahead_is_the_one_the_need_takes() {
        let b = leaked(4, 1000);
        let gone = Arc::new(AtomicU64::new(0));
        let cell = Ahead::with(b);
        assert!(cell.ask());
        assert!(!cell.ask(), "handed once");
        assert_eq!(cell.make(100, true, || Some(piece(90, 7, &gone))), Tried::Made);
        assert_eq!(b.held(), [1, 90], "held at its real size once made");
        assert_eq!(cell.make(100, true, || panic!("made twice")), Tried::Late);
        let taken = cell.take().expect("made ahead");
        assert_eq!((taken.id, taken.bytes), (7, 90));
        assert_eq!(b.held(), [0, 0], "out of the bounds once taken");
        assert_eq!((b.count(TAKEN), b.count(MADE), b.count(DISCARDED)), (1, 1, 0));
        drop(cell);
        assert_eq!(gone.load(Relaxed), 0, "a taken value is the taker's");
    }

    #[test]
    fn a_need_during_a_make_waits_for_it_and_makes_none() {
        let b = leaked(4, 1000);
        let gone = Arc::new(AtomicU64::new(0));
        let cell = Ahead::with(b);
        let (started_tx, started) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        std::thread::scope(|s| {
            let cell = &cell;
            let gone = &gone;
            let worker = s.spawn(move || {
                cell.make(10, true, || {
                    started_tx.send(()).expect("the test waits");
                    release_rx.recv_timeout(BOUND).expect("released");
                    Some(piece(10, 3, gone))
                })
            });
            started.recv_timeout(BOUND).expect("the make starts");
            let need = s.spawn(move || cell.take().map(|p| p.id));
            // The need is blocked on the cell while the make is in the air.
            std::thread::sleep(Duration::from_millis(50));
            assert!(!need.is_finished(), "the need waits for the make in the air");
            release.send(()).expect("the make waits");
            assert_eq!(worker.join().expect("worker"), Tried::Made);
            assert_eq!(need.join().expect("need"), Some(3));
        });
        assert_eq!(b.count(NOT_REACHED), 0);
    }

    #[test]
    fn a_need_that_comes_first_closes_the_cell() {
        let b = leaked(4, 1000);
        let gone = Arc::new(AtomicU64::new(0));
        let cell: Ahead<Piece> = Ahead::with(b);
        assert!(cell.ask());
        assert!(cell.take().is_none());
        assert_eq!(b.count(NOT_REACHED), 1, "handed and not reached: the drain made it");
        assert_eq!(cell.make(10, true, || Some(piece(10, 1, &gone))), Tried::Late);
        assert_eq!(b.held(), [0, 0]);
        // One never handed is counted nowhere.
        let quiet: Ahead<Piece> = Ahead::with(b);
        assert!(quiet.take().is_none());
        assert_eq!(b.count(NOT_REACHED), 1);
    }

    #[test]
    fn a_make_with_no_memory_is_left_to_the_need() {
        let b = leaked(4, 1000);
        let cell: Ahead<Piece> = Ahead::with(b);
        assert_eq!(cell.make(500, true, || None), Tried::NoMemory);
        assert_eq!(b.held(), [0, 0], "the place is given back");
        assert!(cell.take().is_none());
        assert_eq!(b.count(NO_MEMORY), 1);
    }

    #[test]
    fn the_bounds_hold_in_count_and_in_bytes() {
        let gone = Arc::new(AtomicU64::new(0));
        // Two textures at most.
        let b = leaked(2, 1 << 30);
        let cells: Vec<Ahead<Piece>> = (0..3).map(|_| Ahead::with(b)).collect();
        assert_eq!(cells[0].make(10, true, || Some(piece(10, 0, &gone))), Tried::Made);
        assert_eq!(cells[1].make(10, true, || Some(piece(10, 1, &gone))), Tried::Made);
        assert_eq!(cells[2].make(10, true, || panic!("past the count")), Tried::Refused);
        assert_eq!(b.held(), [2, 20]);
        // Taking one gives its place back.
        assert!(cells[0].take().is_some());
        let again = Ahead::with(b);
        assert_eq!(again.make(10, true, || Some(piece(10, 9, &gone))), Tried::Made);
        assert_eq!(b.held()[0], 2);
        // 100 bytes at most: reserved by the estimate before the make.
        let b = leaked(100, 100);
        let one = Ahead::with(b);
        let two: Ahead<Piece> = Ahead::with(b);
        let big: Ahead<Piece> = Ahead::with(b);
        assert_eq!(one.make(60, true, || Some(piece(60, 0, &gone))), Tried::Made);
        assert_eq!(two.make(41, true, || panic!("past the bytes")), Tried::Refused);
        assert_eq!(big.make(101, true, || panic!("larger than the bounds")), Tried::Refused);
        assert!(b.held()[1] <= b.most()[1]);
        assert!(two.take().is_none());
        assert_eq!(b.count(REFUSED), 1);
        // The card's budget refuses too, counted apart.
        let card: Ahead<Piece> = Ahead::with(b);
        assert_eq!(card.make(1, false, || panic!("no room on the card")), Tried::Refused);
        assert_eq!(b.count(REFUSED_CARD), 1);
        // Bounds held from many threads at once.
        let b = leaked(8, 1 << 30);
        let cells: Vec<Ahead<Piece>> = (0..64).map(|_| Ahead::with(b)).collect();
        let made = AtomicU64::new(0);
        std::thread::scope(|s| {
            for chunk in cells.chunks(8) {
                let (gone, made) = (&gone, &made);
                s.spawn(move || {
                    for c in chunk {
                        if c.make(1, true, || Some(piece(1, 0, gone))) == Tried::Made {
                            made.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        assert_eq!(made.load(Relaxed), 8);
        assert_eq!(b.held(), [8, 8]);
    }

    #[test]
    fn a_value_never_taken_is_let_go_with_its_cell() {
        let b = leaked(4, 1000);
        let gone = Arc::new(AtomicU64::new(0));
        let cell = Ahead::with(b);
        assert_eq!(cell.make(10, true, || Some(piece(12, 0, &gone))), Tried::Made);
        assert_eq!(b.held(), [1, 12]);
        drop(cell);
        assert_eq!(gone.load(Relaxed), 1, "let go once");
        assert_eq!(b.held(), [0, 0], "its place given back");
        assert_eq!(b.count(DISCARDED), 1);
        // One taken, one refused, one never made: nothing let go.
        for state in 0..3 {
            let cell = Ahead::with(b);
            match state {
                0 => {
                    cell.make(1, true, || Some(piece(1, 0, &gone)));
                    let _ = cell.take();
                }
                1 => {
                    cell.make(1, false, || None);
                }
                _ => {}
            }
        }
        assert_eq!(gone.load(Relaxed), 1);
        assert_eq!(b.count(DISCARDED), 1);
    }

    #[test]
    fn the_queue_keeps_its_places_and_order() {
        let q: Queue<u32> = Queue::new(2);
        assert!(q.offer(|| Some(1)));
        assert!(q.offer(|| None), "a place, nothing put");
        assert!(q.offer(|| Some(2)));
        assert!(!q.offer(|| panic!("no place: not asked")));
        assert_eq!(q.next(), 1);
        assert_eq!(q.next(), 2);
        // A waiting worker is woken.
        std::thread::scope(|s| {
            let w = s.spawn(|| q.next());
            std::thread::sleep(Duration::from_millis(20));
            assert!(q.offer(|| Some(5)));
            assert_eq!(w.join().expect("worker"), 5);
        });
    }

    #[test]
    fn the_megabytes_parse_with_bounds() {
        assert_eq!(parse_mb(None), 64 << 20);
        assert_eq!(parse_mb(Some("")), 64 << 20);
        assert_eq!(parse_mb(Some("0")), 64 << 20);
        assert_eq!(parse_mb(Some("x")), 64 << 20);
        assert_eq!(parse_mb(Some(" 128 ")), 128 << 20);
        assert_eq!(parse_mb(Some("99999")), 1024 << 20);
    }

    #[test]
    fn the_line_says_the_fallbacks_in_all() {
        let mut since = [0; COUNTS];
        since[TAKEN] = 40;
        since[NOT_REACHED] = 3;
        since[NO_MEMORY] = 1;
        since[REFUSED] = 2;
        since[REFUSED_CARD] = 1;
        since[NO_PLACE] = 4;
        since[DISCARDED] = 5;
        since[MADE] = 45;
        let text = line_text(&since, [2, 3_000_000], [512, 64 << 20]);
        assert!(text.contains("taken ready 40, made by the drain instead 10 "), "{text}");
        assert!(text.contains("let go unused 5"), "{text}");
        assert!(text.contains("held now 2 (3.0 MB) of at most 512 (64 MB)"), "{text}");
    }

    /// The texture a worker makes ahead and the one the drain makes are
    /// made by the same call from the same description: on a device, a
    /// texture made through the cell on another thread has the description
    /// of one made directly (`Hosted::make_texture` is the one call of both
    /// paths; this checks that the cell hands it on as made).
    #[test]
    fn a_texture_made_ahead_has_the_description_of_one_made_directly() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_BC7_UNORM, DXGI_SAMPLE_DESC};
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a plain creation call; the out pointer is ours.
        if unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
            eprintln!("skipped: no D3D12 device");
            return;
        }
        let device = device.expect("device");
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 512,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 10,
            Format: DXGI_FORMAT_BC7_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let make = || -> Option<(ID3D12Resource, u64)> {
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let mut texture: Option<ID3D12Resource> = None;
            // SAFETY: plain creation and query calls on a live device.
            unsafe {
                device
                    .CreateCommittedResource(
                        &heap,
                        D3D12_HEAP_FLAG_NONE,
                        &desc,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        None,
                        &mut texture,
                    )
                    .ok()?;
                let bytes = device.GetResourceAllocationInfo(0, &[desc]).SizeInBytes;
                Some((texture?, bytes))
            }
        };
        let (direct, direct_bytes) = make().expect("a texture made directly");
        let b = leaked(4, 1 << 30);
        let cell = Ahead::with(b);
        // SAFETY: a plain query on a live device.
        let estimate = unsafe { device.GetResourceAllocationInfo(0, &[desc]).SizeInBytes };
        let tried = std::thread::scope(|s| s.spawn(|| cell.make(estimate, true, make)).join().expect("worker"));
        assert_eq!(tried, Tried::Made);
        let (ahead, ahead_bytes) = cell.take().expect("made ahead");
        // SAFETY: plain queries on live resources.
        let (a, d) = unsafe { (ahead.GetDesc(), direct.GetDesc()) };
        let key = |r: &D3D12_RESOURCE_DESC| {
            (r.Dimension, r.Alignment, r.Width, r.Height, r.DepthOrArraySize, r.MipLevels, r.Format, r.SampleDesc.Count, r.Layout, r.Flags)
        };
        assert_eq!(key(&a), key(&d));
        assert_eq!(ahead_bytes, direct_bytes);
        assert_eq!(b.held(), [0, 0]);
    }
}
