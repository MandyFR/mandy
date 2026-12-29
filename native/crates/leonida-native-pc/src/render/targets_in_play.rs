//! Textures the engine asks for again and again while one plays, a few of each made before it asks: only on a Mac (`docs/PC_RENDER.md`, "Textures ahead of need").
//!
//! A texture that is made when it is wanted lies in memory that the lists on their way do not know, and whoever sends the next ones waits for those
//! ([`super::fresh`]). In play the engine wants some five a second. Four in five are of the same five descriptions, 64 or 128 KiB each, and most of the others
//! are shadows: on an M4 Max that was 211 waits with 3 seconds in a minute and a half. One of the stock was there before those lists were sent.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::textures::{Shape, Tex, Textures};

/// So many are kept of a description that takes no more than so much, by its first line that fits. (A tile of the ground's comes with the others of its place.)
const KEPT: [(u64, usize); 2] = [(256 << 10, 12), (3 << 20, 2)];
/// What nobody asked for so long is not kept any more.
const FORGOTTEN: Duration = Duration::from_secs(60);
/// All of them together take no more.
const MOST: u64 = 48 << 20;
const TURN: Duration = Duration::from_millis(20);

/// The textures of one description.
struct Shelf {
    /// What one takes.
    bytes: u64,
    /// How often one was asked for, and when last.
    asked: u32,
    last: Instant,
    there: VecDeque<Tex>,
}

#[derive(Default)]
pub(super) struct InPlay {
    /// Somebody sees to it.
    on: AtomicBool,
    shelves: Mutex<HashMap<Shape, Shelf>>,
    taken: AtomicU64,
    missed: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl InPlay {
    /// The engine wants a texture at `now`: the oldest one there is of that description.
    pub(super) fn take(&self, textures: &Textures, shape: &Shape, now: Instant) -> Option<Tex> {
        if !self.on.load(Relaxed) {
            return None;
        }
        let mut all = lock(&self.shelves);
        let shelf = all.entry(*shape).or_insert_with(|| Shelf { bytes: textures.would_take(shape), asked: 0, last: now, there: VecDeque::new() });
        (shelf.asked, shelf.last) = (shelf.asked.saturating_add(1), now);
        let mut one = shelf.there.pop_front();
        drop(all);
        (if one.is_some() { &self.taken } else { &self.missed }).fetch_add(1, Relaxed);
        // (Nobody has done anything with it: as if it was made now.)
        one.iter_mut().for_each(|t| t.used = super::stale::Used::now());
        one
    }

    /// Makes what is lacking at `now`, and lets go what nobody asks for any more. How many it made.
    fn fill(&self, textures: &Textures, now: Instant) -> usize {
        let (mut gone, mut lacking) = (Vec::new(), Vec::new());
        {
            let mut all = lock(&self.shelves);
            all.retain(|_, s| {
                let stays = now.saturating_duration_since(s.last) < FORGOTTEN;
                if !stays {
                    gone.extend(s.there.drain(..));
                }
                stays
            });
            let mut held: u64 = all.values().map(|s| s.bytes * s.there.len() as u64).sum();
            for (shape, s) in all.iter().filter(|(_, s)| s.asked > 1) {
                let kept = KEPT.iter().find(|(bytes, _)| s.bytes <= *bytes).map_or(0, |k| k.1);
                for _ in s.there.len()..kept {
                    held += s.bytes;
                    if held > MOST {
                        break;
                    }
                    lacking.push(*shape);
                }
            }
        }
        textures.unwanted(&gone);
        let mut made = 0;
        for shape in lacking {
            // (One the card does not take is told of when the engine wants it.)
            let Ok(t) = textures.make(shape, false) else { continue };
            if let Some(s) = lock(&self.shelves).get_mut(&shape) {
                s.there.push_back(t);
                made += 1;
            }
        }
        made
    }

    /// Sees to it from now on. (A thread of its own.)
    pub(super) fn work(&self, textures: &Textures) -> ! {
        self.on.store(true, Relaxed);
        loop {
            std::thread::sleep(TURN);
            self.fill(textures, Instant::now());
        }
    }

    pub(super) fn line(&self) -> String {
        let (count, bytes) = lock(&self.shelves).values().fold((0, 0), |(n, b), s| (n + s.there.len(), b + s.bytes * s.there.len() as u64));
        format!("{} asked for in play were there already and {} not, {count} are kept for it with {} MiB", self.taken.load(Relaxed), self.missed.load(Relaxed), bytes >> 20)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::fresh;
    use super::super::testgpu::Gpu;

    /// As the ground's tiles (BC1), and as shadows are.
    fn tile() -> Shape {
        Shape { dimension: 3, width: 256, height: 256, depth: 1, mips: 9, format: 71, samples: 1, flags: 0 }
    }
    fn shadow(side: u32) -> Shape {
        Shape { dimension: 3, width: side.into(), height: side, depth: 1, mips: 1, format: 53, samples: 1, flags: 2 }
    }

    #[test]
    fn what_is_asked_for_again_is_there_before_the_next_lists() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let (stock, now) = (InPlay::default(), Instant::now());
        // Nobody sees to it: nothing is noted.
        assert!(stock.take(&all, &tile(), now).is_none());
        stock.on.store(true, Relaxed);
        assert_eq!(stock.fill(&all, now), 0);
        // Once is no habit.
        assert!(stock.take(&all, &tile(), now).is_none());
        assert_eq!(stock.fill(&all, now), 0);
        assert!([tile(), shadow(512), shadow(512), shadow(4096), shadow(4096)].iter().all(|s| stock.take(&all, s, now).is_none()));
        // (A large one is made when it is wanted.)
        assert_eq!((stock.fill(&all, now), stock.fill(&all, now)), (14, 0));
        // Lists are sent, and then one is wanted: its memory was there before them.
        fresh::sending();
        let (first, second) = (stock.take(&all, &tile(), now).expect("one"), stock.take(&all, &tile(), now).expect("two"));
        assert!(first.fits(&tile()) && first.id < second.id && first.since < fresh::now(), "the oldest first");
        assert!((0..10).all(|_| stock.take(&all, &tile(), now).is_some()) && stock.take(&all, &tile(), now).is_none());
        assert_eq!((stock.fill(&all, now), stock.taken.load(Relaxed), stock.missed.load(Relaxed)), (12, 12, 7));
        // What nobody asks for any more goes.
        let later = now + FORGOTTEN + Duration::from_secs(1);
        assert!(stock.take(&all, &tile(), later).is_some());
        assert_eq!(stock.fill(&all, later), 1);
        assert_eq!(lock(&stock.shelves).values().map(|s| s.there.len()).sum::<usize>(), 12, "the shadows are gone");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}
