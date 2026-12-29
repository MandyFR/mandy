//! Textures the engine asks for again and again while one plays, a few of each made before it asks: only on a Mac (`docs/PC_RENDER.md`, "Textures ahead of need").
//!
//! A texture that is made when it is wanted lies in memory that the lists on their way do not know, and whoever sends the next ones waits for those
//! ([`super::fresh`]). In play the engine wants some five a second. Four in five are of the same five descriptions, 64 or 128 KiB each, and most of the others
//! are shadows: on an M4 Max that was 211 waits with 3 seconds in a minute and a half. One of the stock was there before those lists were sent.
//!
//! It is nearly the same from run to run: in 100 s on foot 27 descriptions were not there when they were wanted, each of them twice, until the stock knew them. So they are
//! written down, and there before the world is ([`InPlay::knows`]). The other texture that shaders write a depth texture through ([`Twins`]) is wanted as suddenly, and is kept as well.
use std::cmp::Reverse;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::targets_ahead::{keep, read};
use super::textures::{Shape, Tex, Textures, Twins};

/// So many are kept of a description that takes no more than so much, by its first line that fits. (A tile of the ground's comes with the others of its place: some twenty in a second.)
/// (The shadows of what drives by come five in a second, and one that was just made has to be waited for like none. Those of a street's lamps take 2 and 8 MiB each.)
const KEPT: [(u64, usize); 4] = [(256 << 10, 24), (1 << 20, 8), (3 << 20, 6), (9 << 20, 2)];
/// What nobody asked for so long is not kept any more.
const FORGOTTEN: Duration = Duration::from_secs(60);
/// All of them together take no more. (Of what a walk through a street at night asked for, 122 calls would wait for one with 128 MiB dealt out by chance, 49 with those that
/// were asked for last going first, and 32 with this much.)
const MOST: u64 = 192 << 20;
const TURN: Duration = Duration::from_millis(20);
/// How often what was asked for is written down, if there is anything new; how many descriptions, and the mark of one whose twins were wanted.
const WRITES: Duration = Duration::from_secs(5);
const NOTED: usize = 128;
const TWINS: u32 = 1 << 31;

/// The textures of one description, or their twins.
struct Shelf<T> {
    /// What one takes.
    bytes: u64,
    /// How often one was asked for, and when last.
    asked: u32,
    last: Instant,
    /// It was asked for in the last run: it stays.
    known: bool,
    there: VecDeque<T>,
}

type Shelves<T> = HashMap<Shape, Shelf<T>>;

impl<T> Shelf<T> {
    fn new(bytes: u64, now: Instant) -> Shelf<T> {
        Shelf { bytes, asked: 0, last: now, known: false, there: VecDeque::new() }
    }

    /// Somebody wants one at `now`: the oldest.
    fn take(&mut self, now: Instant) -> Option<T> {
        (self.asked, self.last) = (self.asked.saturating_add(1), now);
        self.there.pop_front()
    }

    fn held(&self) -> u64 {
        self.bytes * self.there.len() as u64
    }
}

/// What nobody asks for any more at `now` is `gone`.
fn forget<T>(all: &mut Shelves<T>, now: Instant, gone: &mut Vec<T>) {
    all.retain(|_, s| {
        let stays = s.known || now.saturating_duration_since(s.last) < FORGOTTEN;
        if !stays {
            gone.extend(s.there.drain(..));
        }
        stays
    });
}

/// What it is a habit to ask for: when that was last, what one takes, and whether it is `twins`.
fn habits<T>(all: &Shelves<T>, twins: bool) -> impl Iterator<Item = (Instant, u64, bool, Shape)> {
    all.iter().filter(|(_, s)| s.known || s.asked > 1).map(move |(shape, s)| (s.last, s.bytes, twins, *shape))
}

/// How many there are to be of each, by the bytes one takes: no more than [`MOST`] together, one of each before the second of any, and the first in the row goes first.
fn goals(bytes: &[u64]) -> Vec<usize> {
    let kept: Vec<usize> = bytes.iter().map(|b| KEPT.iter().find(|(most, _)| b <= most).map_or(0, |k| k.1)).collect();
    let (mut goals, mut room) = (vec![0; bytes.len()], MOST);
    for n in 0..kept.iter().copied().max().unwrap_or(0) {
        for i in 0..bytes.len() {
            if goals[i] == n && n < kept[i] && bytes[i] <= room {
                goals[i] += 1;
                room -= bytes[i];
            }
        }
    }
    goals
}

/// There are to be so many of `shape`: how many are lacking. What is over is `gone`, the newest first.
fn settle<T>(all: &mut Shelves<T>, shape: &Shape, goal: usize, gone: &mut Vec<T>) -> usize {
    let Some(s) = all.get_mut(shape) else { return 0 };
    gone.extend(s.there.drain(goal.min(s.there.len())..));
    goal - s.there.len()
}

#[derive(Default)]
pub(super) struct InPlay {
    /// Somebody plays, and somebody sees to it.
    on: AtomicBool,
    shelves: Mutex<Shelves<Tex>>,
    twins: Mutex<Shelves<Twins>>,
    taken: AtomicU64,
    missed: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl InPlay {
    /// These were asked for in the last run ([`Self::noted`]): from now on there are some of each.
    pub(super) fn knows(&self, textures: &Textures, shapes: &[Shape], now: Instant) {
        for s in shapes {
            let shape = Shape { flags: s.flags & !TWINS, ..*s };
            if s.flags & TWINS == 0 {
                lock(&self.shelves).entry(shape).or_insert_with(|| Shelf::new(textures.would_take(&shape), now)).known = true;
            } else {
                lock(&self.twins).entry(shape).or_insert_with(|| Shelf::new(textures.twins_would_take(&shape), now)).known = true;
            }
        }
    }

    /// The world is there: what is asked for from here on is what is asked for in play.
    pub(super) fn begins(&self) {
        self.on.store(true, Relaxed);
    }

    /// The engine wants a texture at `now`: the oldest one there is of that description.
    pub(super) fn take(&self, textures: &Textures, shape: &Shape, now: Instant) -> Option<Tex> {
        if !self.on.load(Relaxed) {
            return None;
        }
        let mut one = lock(&self.shelves).entry(*shape).or_insert_with(|| Shelf::new(textures.would_take(shape), now)).take(now);
        self.counts(one.is_some());
        // (Nobody has done anything with it: as if it was made now.)
        one.iter_mut().for_each(|t| t.used = super::stale::Used::now());
        one
    }

    /// Shaders write a depth texture of that description for the first time, at `now`: its twins.
    pub(super) fn take_twins(&self, textures: &Textures, shape: &Shape, now: Instant) -> Option<Twins> {
        if !self.on.load(Relaxed) {
            return None;
        }
        let one = lock(&self.twins).entry(*shape).or_insert_with(|| Shelf::new(textures.twins_would_take(shape), now)).take(now);
        self.counts(one.is_some());
        one
    }

    fn counts(&self, there: bool) {
        (if there { &self.taken } else { &self.missed }).fetch_add(1, Relaxed);
    }

    /// Makes what is lacking at `now`, and lets go what nobody asks for any more, or what has to give way to what was asked for later. How many it made.
    pub(super) fn fill(&self, textures: &Textures, now: Instant) -> usize {
        let (mut gone, mut gone_twins, mut lacking) = (Vec::new(), Vec::new(), Vec::new());
        {
            let (mut shelves, mut twins) = (lock(&self.shelves), lock(&self.twins));
            forget(&mut shelves, now, &mut gone);
            forget(&mut twins, now, &mut gone_twins);
            let mut all: Vec<_> = habits(&shelves, false).chain(habits(&twins, true)).collect();
            all.sort_unstable_by_key(|&(last, bytes, ..)| (Reverse(last), bytes));
            let goals = goals(&all.iter().map(|a| a.1).collect::<Vec<_>>());
            for (&(_, _, twin, shape), goal) in all.iter().zip(goals) {
                let n = if twin { settle(&mut twins, &shape, goal, &mut gone_twins) } else { settle(&mut shelves, &shape, goal, &mut gone) };
                lacking.extend(std::iter::repeat_n((twin, shape), n));
            }
        }
        textures.unwanted(&gone);
        let mut made = 0;
        // (Nobody waits for the shelves meanwhile. One the card does not take is told of when the engine wants it.)
        for (twin, shape) in lacking {
            if twin {
                if let Ok(t) = textures.twins_ahead(&shape)
                    && let Some(s) = lock(&self.twins).get_mut(&shape)
                {
                    s.there.push_back(t);
                    made += 1;
                }
            } else if let Ok(t) = textures.make(shape, false)
                && let Some(s) = lock(&self.shelves).get_mut(&shape)
            {
                s.there.push_back(t);
                made += 1;
            }
        }
        made
    }

    /// What the next run has to know: what was asked for in this one, and then what it knew itself.
    fn noted(&self) -> Vec<Shape> {
        fn of<T>(all: &Shelves<T>, mark: u32) -> Vec<(bool, Shape)> {
            all.iter().filter(|(_, s)| s.known || s.asked > 0).map(|(shape, s)| (s.asked == 0, Shape { flags: shape.flags | mark, ..*shape })).collect()
        }
        let mut all = of(&lock(&self.shelves), 0);
        all.extend(of(&lock(&self.twins), TWINS));
        // (In one order, so that the same is the same.)
        all.sort_unstable_by_key(|(old, s)| (*old, s.flags, s.format, s.width, s.height, s.depth, s.mips));
        all.truncate(NOTED);
        all.into_iter().map(|a| a.1).collect()
    }

    /// Sees to it from now on. `path`: where it is written down. (A thread of its own.)
    pub(super) fn work(&self, textures: &Textures, path: &Path) -> ! {
        let (mut there, mut last) = (std::fs::read(path).map(|b| read(&b)).unwrap_or_default(), Instant::now());
        loop {
            std::thread::sleep(TURN);
            let now = Instant::now();
            self.fill(textures, now);
            if now.saturating_duration_since(last) >= WRITES {
                last = now;
                let noted = self.noted();
                if noted != there {
                    if let Err(why) = keep(path, &noted) {
                        tracing::warn!(%why, "PC renderer: the textures that play asks for are not written down");
                    }
                    there = noted;
                }
            }
        }
    }

    pub(super) fn line(&self) -> String {
        let textures = lock(&self.shelves).values().map(|s| (s.there.len(), s.held())).collect::<Vec<_>>();
        let all = textures.into_iter().chain(lock(&self.twins).values().map(|s| (s.there.len(), s.held())).collect::<Vec<_>>());
        let (count, bytes) = all.fold((0, 0), |(n, b), s| (n + s.0, b + s.1));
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
        assert_eq!((stock.fill(&all, now), stock.fill(&all, now)), (32, 0));
        // Lists are sent, and then one is wanted: its memory was there before them.
        fresh::sending();
        let (first, second) = (stock.take(&all, &tile(), now).expect("one"), stock.take(&all, &tile(), now).expect("two"));
        assert!(first.fits(&tile()) && first.id < second.id && first.since < fresh::now(), "the oldest first");
        assert!((0..22).all(|_| stock.take(&all, &tile(), now).is_some()) && stock.take(&all, &tile(), now).is_none());
        assert_eq!((stock.fill(&all, now), stock.taken.load(Relaxed), stock.missed.load(Relaxed)), (24, 24, 7));
        // What nobody asks for any more goes.
        let later = now + FORGOTTEN + Duration::from_secs(1);
        assert!(stock.take(&all, &tile(), later).is_some());
        assert_eq!(stock.fill(&all, later), 1);
        assert_eq!(lock(&stock.shelves).values().map(|s| s.there.len()).sum::<usize>(), 24, "the shadows are gone");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn each_gets_one_before_any_gets_a_second() {
        const MIB: u64 = 1 << 20;
        assert_eq!(goals(&[]), Vec::<usize>::new());
        assert_eq!(goals(&[MIB / 8, MIB, 2 * MIB, 8 * MIB, 10 * MIB]), [24, 8, 6, 2, 0], "there is room for all");
        let many = goals(&[8 * MIB; 30]);
        assert_eq!((&many[..24], &many[24..]), (&[1; 24][..], &[0; 6][..]), "the first in the row");
        // (What is small finds room behind something large that has none.)
        let mut last = vec![8 * MIB; 24];
        last.extend([8 * MIB, MIB / 8]);
        last[0] = 8 * MIB - MIB / 2;
        assert_eq!(goals(&last)[24..], [0, 4]);
    }

    /// What other runs asked for, and nobody does in this one, gives way to what is wanted now: at night other shadows are than by day.
    #[test]
    fn what_was_asked_for_last_has_the_room() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let now = Instant::now();
        let old: Vec<Shape> = (0..30).map(|n| shadow(2048 - 8 * n)).collect();
        let (stock, written) = (InPlay::default(), Shape { flags: 6, ..shadow(1024) });
        stock.knows(&all, &old, now);
        stock.fill(&all, now);
        let held = || lock(&stock.shelves).values().map(Shelf::held).sum::<u64>() + lock(&stock.twins).values().map(Shelf::held).sum::<u64>();
        assert!(held() <= MOST && held() + (8 << 20) > MOST, "full of what other runs asked for: {} MiB", held() >> 20);
        stock.begins();
        let later = now + Duration::from_secs(1);
        for s in [&written, &written, &tile(), &tile()] {
            assert!(stock.take(&all, s, later).is_none() && (s.flags == 0 || stock.take_twins(&all, s, later).is_none()));
        }
        stock.fill(&all, later);
        assert!(held() <= MOST, "{} MiB", held() >> 20);
        fresh::sending();
        assert!([&written, &tile()].iter().all(|s| stock.take(&all, s, later).is_some()) && stock.take_twins(&all, &written, later).is_some());
        assert_eq!(stock.fill(&all, later), 3, "and one more of each");
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }

    #[test]
    fn what_the_last_run_asked_for_is_there_before_the_world_is() {
        let Some(gpu) = Gpu::get() else { return };
        let all = Textures::new(&gpu.device).expect("textures");
        let now = Instant::now();
        let written = Shape { flags: 6, ..shadow(512) };
        let last = InPlay::default();
        last.begins();
        assert!(last.take(&all, &tile(), now).is_none() && last.take(&all, &written, now).is_none() && last.take_twins(&all, &written, now).is_none());
        let noted = last.noted();
        assert_eq!(noted, [tile(), written, Shape { flags: 6 | TWINS, ..written }]);
        // The next run: before anybody plays, and so before the lists of the world are sent.
        let stock = InPlay::default();
        stock.knows(&all, &noted, now);
        assert_eq!((stock.fill(&all, now), stock.fill(&all, now)), (40, 0));
        assert!(stock.take(&all, &tile(), now).is_none(), "the game loads: that is no habit of play");
        stock.begins();
        fresh::sending();
        let one = stock.take(&all, &written, now).expect("a shadow");
        assert!(one.since < fresh::now() && one.twins().is_none());
        assert!(stock.take_twins(&all, &written, now).is_some_and(|t| t.since < fresh::now() && t.of[0].is_some()));
        assert_eq!((stock.missed.load(Relaxed), stock.taken.load(Relaxed)), (0, 2));
        // What the last run asked for stays, and is written down again behind what this one did.
        let later = now + FORGOTTEN + Duration::from_secs(1);
        assert_eq!(stock.fill(&all, later), 2);
        assert_eq!(stock.noted(), [written, Shape { flags: 6 | TWINS, ..written }, tile()]);
        assert_eq!(gpu.complaints(), Vec::<String>::new());
    }
}
