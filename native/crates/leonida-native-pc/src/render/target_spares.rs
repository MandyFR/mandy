//! Small textures the engine draws into, one or two of a kind made before they are wanted (`docs/PC_RENDER.md`, "Textures ahead of need").
//!
//! The engine has some hundred shadow maps for its lamps, in a handful of sizes, and first draws into one when a lamp comes near. The thread that records made
//! the texture for it then, and waited: a tenth of a millisecond as a rule, and many when Windows was busy with the card's memory. So one or two of each
//! description that comes again lie ready here. Nobody has ever done anything with them: what is handed out is what would have been made, empty as Windows
//! gives it, and one that is not wanted can go at any time without a word to the card.
//!
//! Who takes one never waits, neither for the lock nor for the thread that makes up for it ([`work`]). How much lies ready goes by the card's memory
//! ([`Limit`]), and a minute after the last of a kind was wanted it goes.
//!
//! `LEONIDA_NATIVE_TARGET_SPARES=0`: each is made when it is needed. (Origin: NOTICE.md.) What the entry to the world wants is another matter
//! ([`super::targets_ahead`]).
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use super::card;
use super::textures::{DEPTH, Shape, Tex, Textures};

/// Descriptions that are remembered.
const LINES: usize = 64;
/// Nobody wanted one for so long: it may go for another; and after the longer time it goes in any case.
const OLD: Duration = Duration::from_secs(5);
const GOES: Duration = Duration::from_secs(60);
/// So often the thread looks after what lies ready.
const LOOKS: Duration = Duration::from_millis(250);
/// So many wait for the thread. One more is forgotten: it was only a guess.
const WAITING: usize = 16;
/// So many times who wants one looks at the lock before the texture is made where it is wanted.
const TRIES: usize = 64;

/// After so many were made there will be more. The lamps' shadow maps come in sets, so one is enough. Of anything else it takes two: what the engine makes
/// when its settings change is mostly one of a kind.
fn after(s: &Shape) -> u32 {
    let lamp = s.flags & DEPTH != 0 && s.width == u64::from(s.height) && s.width <= 1024 && s.samples == 1;
    if lamp { 1 } else { 2 }
}

/// What may lie ready.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Limit {
    /// In all.
    bytes: u64,
    /// Of one description, if it is small.
    each: usize,
}

impl Limit {
    /// Two of one description only up to this size.
    const SMALL: u64 = 1 << 20;

    /// `small`, `short`: as [`card`] says it. `full`: a larger card has next to nothing left.
    fn of(small: bool, short: bool, full: bool) -> Limit {
        match (small, short) {
            _ if full => Limit { bytes: 0, each: 0 },
            (_, true) => Limit { bytes: 2 << 20, each: 1 },
            (true, _) => Limit { bytes: 6 << 20, each: 1 },
            _ => Limit { bytes: 24 << 20, each: 2 },
        }
    }

    fn now() -> Limit {
        let small = card::small();
        Limit::of(small, card::short(), !small && card::no_stock())
    }

    /// How many of `bytes` each may lie ready: none of those that would take more than a third of all there is.
    fn count(self, bytes: u64) -> usize {
        match bytes {
            0 => 0,
            _ if bytes > self.bytes / 3 => 0,
            _ if bytes > Limit::SMALL => self.each.min(1),
            _ => self.each,
        }
    }
}

struct Line<T> {
    shape: Shape,
    bytes: u64,
    ready: Vec<T>,
    /// How many the engine wanted, and when the last.
    seen: u32,
    asked: Instant,
}

impl<T> Line<T> {
    fn held(&self) -> u64 {
        self.bytes * self.ready.len() as u64
    }
}

/// What lies ready, by description, and what was wanted before. What leaves it is handed to the caller, so that nothing is given back under the lock.
struct Shelf<T>(Vec<Line<T>>);

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Shelf(Vec::new())
    }
}

impl<T> Shelf<T> {
    fn held(&self) -> u64 {
        self.0.iter().map(Line::held).sum()
    }

    fn of(&mut self, shape: &Shape) -> Option<&mut Line<T>> {
        self.0.iter_mut().find(|l| l.shape == *shape)
    }

    fn take(&mut self, shape: &Shape) -> Option<T> {
        self.of(shape)?.ready.pop()
    }

    /// The engine wanted one of `bytes`.
    #[must_use]
    fn ask(&mut self, shape: &Shape, bytes: u64, now: Instant) -> Vec<T> {
        if let Some(line) = self.of(shape) {
            (line.seen, line.asked) = (line.seen.saturating_add(1), now);
            return Vec::new();
        }
        let oldest = (0..self.0.len()).min_by_key(|&i| self.0[i].asked).filter(|_| self.0.len() >= LINES);
        let gone = oldest.map_or_else(Vec::new, |i| self.0.swap_remove(i).ready);
        self.0.push(Line { shape: *shape, bytes, ready: Vec::new(), seen: 1, asked: now });
        gone
    }

    /// Whether one more is to be made, and what goes for it: of descriptions nobody wanted lately, those first that wait longest. (If all are wanted none
    /// goes: they would only take turns.)
    #[must_use]
    fn make_room(&mut self, shape: &Shape, limit: Limit, now: Instant) -> (bool, Vec<T>) {
        let mut free = limit.bytes.saturating_sub(self.held());
        let Some(line) = self.of(shape) else { return (false, Vec::new()) };
        let bytes = line.bytes;
        if line.seen < after(shape) || line.ready.len() >= limit.count(bytes) {
            return (false, Vec::new());
        }
        if free >= bytes {
            return (true, Vec::new());
        }
        let mut old: Vec<_> = self.0.iter_mut().filter(|l| !l.ready.is_empty() && now.saturating_duration_since(l.asked) >= OLD).collect();
        if free + old.iter().map(|l| l.held()).sum::<u64>() < bytes {
            return (false, Vec::new());
        }
        old.sort_unstable_by_key(|l| l.asked);
        let mut gone = Vec::new();
        for line in old {
            if free >= bytes {
                break;
            }
            free += line.held();
            gone.append(&mut line.ready);
        }
        (true, gone)
    }

    /// One was made. It comes back if there is no place for it any more.
    fn put(&mut self, shape: &Shape, made: T, limit: Limit) -> Option<T> {
        let held = self.held();
        match self.of(shape) {
            Some(line) if held + line.bytes <= limit.bytes && line.ready.len() < limit.count(line.bytes) => {
                line.ready.push(made);
                None
            }
            _ => Some(made),
        }
    }

    /// It could not be made: as if nobody had ever wanted it.
    fn forget(&mut self, shape: &Shape) {
        self.0.retain(|l| l.shape != *shape || !l.ready.is_empty());
    }

    /// What nobody wanted in a minute, and what is over the limit, those first that wait longest.
    #[must_use]
    fn trim(&mut self, limit: Limit, now: Instant) -> Vec<T> {
        let mut held = self.held();
        let mut all: Vec<_> = self.0.iter_mut().filter(|l| !l.ready.is_empty()).collect();
        all.sort_unstable_by_key(|l| l.asked);
        let mut gone = Vec::new();
        for line in all {
            if held > limit.bytes || now.saturating_duration_since(line.asked) >= GOES {
                held -= line.held();
                gone.append(&mut line.ready);
            }
        }
        gone
    }
}

/// See the module.
#[derive(Default)]
pub(crate) struct Spares {
    shelf: Mutex<Shelf<Tex>>,
    /// To the thread, while there is one.
    asks: OnceLock<SyncSender<(Shape, u64)>>,
    made: AtomicU64,
    used: AtomicU64,
}

impl Spares {
    fn shelf(&self) -> MutexGuard<'_, Shelf<Tex>> {
        self.shelf.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One that lies ready. Never waits: whoever has the lock only moves a few words, and if he was put to sleep with it, it is as if there was none.
    pub(super) fn take(&self, shape: &Shape) -> Option<Tex> {
        self.asks.get()?;
        for _ in 0..TRIES {
            let mut shelf = match self.shelf.try_lock() {
                Ok(shelf) => shelf,
                Err(TryLockError::Poisoned(e)) => e.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    std::hint::spin_loop();
                    continue;
                }
            };
            let mut t = shelf.take(shape)?;
            drop(shelf);
            // (Nobody has done anything with it: as if it was made now.)
            t.used = super::stale::Used::now();
            self.used.fetch_add(1, Relaxed);
            return Some(t);
        }
        None
    }

    /// The engine wanted one of `bytes`, and has it, from here or not: the thread makes up for it. Never waits.
    pub(super) fn ask(&self, shape: &Shape, bytes: u64) {
        if let Some(asks) = self.asks.get() {
            let _ = asks.try_send((*shape, bytes));
        }
    }

    /// For the log; nothing where nothing of this is done.
    pub(super) fn line(&self) -> String {
        if self.asks.get().is_none() {
            return String::new();
        }
        format!("; {} made ahead, {} of them used, {} KiB lie ready", self.made.load(Relaxed), self.used.load(Relaxed), self.shelf().held() >> 10)
    }
}

/// The thread that makes them. It comes back only where nothing of this is wanted.
pub(super) fn work(textures: &Textures) {
    if !super::stays_on("LEONIDA_NATIVE_TARGET_SPARES") {
        return;
    }
    let (asks, asked) = sync_channel(WAITING);
    if textures.spares.asks.set(asks).is_ok() {
        serve(textures, &asked, &Limit::now);
    }
}

/// Until nobody can ask any more. Everything is made and given back outside the lock.
fn serve(textures: &Textures, asked: &Receiver<(Shape, u64)>, limit: &dyn Fn() -> Limit) {
    let spares = &textures.spares;
    let goes = |gone: Vec<Tex>| textures.unwanted(&gone);
    let mut holds = false;
    loop {
        let next = if holds { asked.recv_timeout(LOOKS) } else { asked.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        if next == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        let gone = spares.shelf().trim(limit(), Instant::now());
        goes(gone);
        if let Ok((shape, bytes)) = next {
            let gone = spares.shelf().ask(&shape, bytes, Instant::now());
            goes(gone);
            loop {
                let (more, gone) = spares.shelf().make_room(&shape, limit(), Instant::now());
                goes(gone);
                if !more {
                    break;
                }
                let Ok(one) = textures.make(shape, false) else {
                    spares.shelf().forget(&shape);
                    break;
                };
                // (The card's memory may have become short while the driver was at it.)
                let back = spares.shelf().put(&shape, one, limit());
                if let Some(back) = back {
                    goes(vec![back]);
                    break;
                }
                spares.made.fetch_add(1, Relaxed);
            }
        }
        holds = spares.shelf().held() != 0;
    }
}

#[cfg(test)]
mod tests {
    use super::super::testgpu::Gpu;
    use super::*;

    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const ROOMY: Limit = Limit { bytes: 24 * MIB, each: 2 };

    fn lamp(side: u32) -> Shape {
        Shape { dimension: 3, width: side.into(), height: side, depth: 1, mips: 1, format: 55, samples: 1, flags: DEPTH }
    }
    fn target(side: u32) -> Shape {
        Shape { format: 10, flags: 1, ..lamp(side) }
    }

    #[test]
    fn a_full_card_keeps_next_to_nothing_ready() {
        assert_eq!(Limit::of(false, false, false), ROOMY);
        assert_eq!([Limit::of(true, false, false).bytes, Limit::of(true, true, false).bytes, Limit::of(false, true, true).bytes], [6 * MIB, 2 * MIB, 0]);
        assert_eq!([0, 64 * KIB, MIB, MIB + 1, 8 * MIB, 8 * MIB + 1].map(|bytes| ROOMY.count(bytes)), [0, 2, 2, 1, 1, 0]);
        let short = Limit::of(true, true, false);
        assert_eq!([512 * KIB, MIB].map(|bytes| short.count(bytes)), [1, 0]);
    }

    /// One of a lamp's shadow maps is made once the first was wanted, anything else once two were; and never more than there may be.
    #[test]
    fn what_comes_again_lies_ready() {
        let (mut shelf, now) = (Shelf::default(), Instant::now());
        let wanted = |shelf: &mut Shelf<u32>, shape: Shape, limit| {
            assert!(shelf.ask(&shape, 512 * KIB, now).is_empty());
            let mut made = 0;
            while shelf.make_room(&shape, limit, now).0 {
                assert_eq!(shelf.put(&shape, made, limit), None);
                made += 1;
            }
            made
        };
        assert_eq!(wanted(&mut shelf, lamp(512), ROOMY), 2);
        assert_eq!([0, 1, 2].map(|_| wanted(&mut shelf, target(512), ROOMY)), [0, 2, 0]);
        assert!(shelf.take(&lamp(256)).is_none() && shelf.take(&target(512)).is_some());
        assert_eq!(shelf.held(), 3 * 512 * KIB);
        // Of a kind that lies ready there is no more, and none where the card has no room.
        assert_eq!(wanted(&mut shelf, lamp(512), Limit::of(true, true, false)), 0);
        assert_eq!(wanted(&mut shelf, lamp(1024), Limit::of(false, true, true)), 0);
        // (It was made, and there is no room any more: it comes back.)
        assert_eq!(shelf.put(&lamp(1024), 9, Limit::of(false, true, true)), Some(9));
        assert_eq!(shelf.put(&lamp(64), 9, ROOMY), Some(9), "nobody wanted one");
    }

    #[test]
    fn what_nobody_wants_goes_for_what_somebody_does_and_after_a_minute() {
        let (mut shelf, then) = (Shelf::default(), Instant::now());
        let limit = Limit { bytes: 6 * MIB, each: 1 };
        for (n, side) in [64, 128, 256].into_iter().enumerate() {
            let _ = shelf.ask(&lamp(side), 2 * MIB, then + Duration::from_secs(n as u64));
            assert_eq!(shelf.put(&lamp(side), side, limit), None);
        }
        let soon = then + Duration::from_secs(4);
        let _ = shelf.ask(&lamp(512), 2 * MIB, soon);
        assert_eq!(shelf.make_room(&lamp(512), limit, soon), (false, vec![]), "all of them were wanted just now");
        assert_eq!(shelf.make_room(&lamp(512), limit, then + OLD), (true, vec![64]), "the one that waits longest");
        assert_eq!(shelf.put(&lamp(512), 512, limit), None);
        assert_eq!(shelf.trim(Limit { bytes: 4 * MIB, each: 1 }, soon), [128]);
        assert_eq!(shelf.trim(limit, then + Duration::from_secs(2) + GOES), [256]);
        assert_eq!((shelf.held(), shelf.take(&lamp(512))), (2 * MIB, Some(512)));
        // No more descriptions are remembered than so many, and the oldest goes.
        for side in 0..LINES as u32 + 8 {
            let _ = shelf.ask(&target(1000 + side), KIB, soon + Duration::from_secs(side.into()));
        }
        assert!(shelf.0.len() == LINES && shelf.of(&lamp(512)).is_none());
        shelf.forget(&target(1000 + LINES as u32));
        assert!(shelf.of(&target(1000 + LINES as u32)).is_none());
    }

    /// A real one is what would have been made, and nobody has it twice.
    #[test]
    fn one_that_lies_ready_is_the_texture_the_engine_wanted() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        assert!(all.spares.take(&lamp(256)).is_none() && all.spares.line().is_empty(), "nobody makes any");
        let (asks, asked) = sync_channel(WAITING);
        assert!(all.spares.asks.set(asks.clone()).is_ok());
        let first = all.make(lamp(256), false).expect("a texture");
        all.spares.ask(&lamp(256), first.bytes);
        // (What was asked for is made, and then nobody asks any more.)
        let (told, all_asked) = sync_channel(WAITING);
        asked.try_iter().for_each(|one| told.send(one).unwrap());
        drop(told);
        serve(&all, &all_asked, &|| ROOMY);
        let (a, b) = (all.spares.take(&lamp(256)).expect("one"), all.spares.take(&lamp(256)).expect("two"));
        assert!(a.id != b.id && a.id != first.id && all.spares.take(&lamp(256)).is_none() && all.spares.take(&lamp(512)).is_none());
        for t in [&a, &b] {
            assert!(t.fits(&lamp(256)) && (t.format, t.flags, t.planes, t.near, t.bytes) == (first.format, first.flags, first.planes, first.near, first.bytes));
            // SAFETY: plain questions of live textures.
            assert_eq!(unsafe { t.resource.GetDesc() }, unsafe { first.resource.GetDesc() });
        }
        assert!(all.spares.line().starts_with("; 2 made ahead, 2 of them used, 0 KiB"), "{}", all.spares.line());
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}
