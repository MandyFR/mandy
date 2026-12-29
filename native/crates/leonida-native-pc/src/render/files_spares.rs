//! Textures of the files that nobody has any more, kept a moment for the next of the same shape (`docs/PC_RENDER.md`, "The files' textures").
//!
//! While one drives, a card of 8 GB makes about 2,000 textures a second and lets go of as many. Each is some calls to the driver, which takes one thread
//! at a time. Most are small and of few shapes, so the one let go is what the next one asks for.
//!
//! **Nobody sees another's picture.** What rests here was let go by everybody who showed it, and by every list that read it ([`super::files_card::Made`]):
//! its memory could be anybody's from then on, as it always could. And whoever takes it has bytes in it that are not his own, as he would have in a new
//! piece of a heap: it is shown once it is filled, and not before.
//!
//! **It costs no memory.** What rests here lies in heaps there are, counts as free in them, goes before another heap is made, and is not taken in from a
//! heap that is to become empty. (After an earlier port's, origin: NOTICE.md.)
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC1;

/// The most bytes, and the same while the card is short of memory.
const MOST: [u64; 2] = [64 << 20, 16 << 20];
/// The most textures: somebody has to let go of them one by one in the end.
const MANY: usize = 2048;
/// One rests so long.
pub(super) const RESTS: Duration = Duration::from_secs(3);
/// Larger ones do not: few are of the same shape.
pub(super) const LARGEST: u64 = 8 << 20;
/// So much goes at a time where a texture finds no room, and so many.
const GIVES_WAY: (u64, usize) = (4 << 20, 64);

/// All that tells one texture of the files from another for the card. (The formats it can be shown in follow from its own.)
pub(super) type Shape = (i32, u64, u32, u16, u16, i32);

pub(super) fn shape(d: &D3D12_RESOURCE_DESC1) -> Shape {
    (d.Dimension.0, d.Width, d.Height, d.DepthOrArraySize, d.MipLevels, d.Format.0)
}

/// A stretch of a heap: of which kind and number, where, and how long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) kind: usize,
    pub(super) heap: usize,
    pub(super) at: u64,
    pub(super) bytes: u64,
    /// Calls up to this one were sent before the heap was there ([`super::super::fresh`]).
    pub(super) since: u64,
    /// Its heap has its memory when Windows has come so far ([`super::files_card::Card`]'s `resident`).
    pub(super) ready: u64,
}

struct Rests<T> {
    shape: Shape,
    texture: T,
    place: Place,
    since: Instant,
}

pub(super) struct Spares<T> {
    /// By the order they came in.
    all: BTreeMap<u64, Rests<T>>,
    /// Their numbers, the first that came in front.
    by_shape: HashMap<Shape, VecDeque<u64>>,
    next: u64,
    bytes: u64,
}

impl<T> Default for Spares<T> {
    fn default() -> Self {
        Spares { all: BTreeMap::new(), by_shape: HashMap::new(), next: 0, bytes: 0 }
    }
}

impl<T> Spares<T> {
    pub(super) fn put(&mut self, shape: Shape, texture: T, place: Place, since: Instant) {
        self.next += 1;
        self.bytes += place.bytes;
        self.by_shape.entry(shape).or_default().push_back(self.next);
        self.all.insert(self.next, Rests { shape, texture, place, since });
    }

    /// The last that came of a shape.
    pub(super) fn take(&mut self, shape: &Shape) -> Option<(T, Place)> {
        let number = *self.by_shape.get(shape)?.back()?;
        self.remove(number)
    }

    fn remove(&mut self, number: u64) -> Option<(T, Place)> {
        let it = self.all.remove(&number)?;
        self.bytes -= it.place.bytes;
        if let Some(of) = self.by_shape.get_mut(&it.shape) {
            // (Nearly always the first or the last.)
            if of.back() == Some(&number) {
                of.pop_back();
            } else if let Some(at) = of.iter().position(|&n| n == number) {
                of.remove(at);
            }
            if of.is_empty() {
                self.by_shape.remove(&it.shape);
            }
        }
        Some((it.texture, it.place))
    }

    /// Those that have rested long enough, and the first ones that are too many. (The caller lets go of them with nothing locked.)
    #[must_use]
    pub(super) fn over(&mut self, now: Instant, short: bool) -> Vec<(T, Place)> {
        let mut gone = Vec::new();
        while let Some((&number, first)) = self.all.first_key_value()
            && (self.bytes > MOST[usize::from(short)] || self.all.len() > MANY || now.saturating_duration_since(first.since) >= RESTS)
        {
            gone.extend(self.remove(number));
        }
        gone
    }

    /// Some of the first ones in heaps of a kind, for a texture that finds no room there.
    #[must_use]
    pub(super) fn give_way(&mut self, kind: usize) -> Vec<(T, Place)> {
        let mut bytes = 0;
        let some = self.all.iter().filter(|(_, r)| r.place.kind == kind).take(GIVES_WAY.1).take_while(|(_, r)| {
            let more = bytes < GIVES_WAY.0;
            bytes += r.place.bytes;
            more
        });
        let some: Vec<u64> = some.map(|(&number, _)| number).collect();
        some.into_iter().filter_map(|number| self.remove(number)).collect()
    }

    /// Those in these heaps, by kind and number.
    #[must_use]
    pub(super) fn of_heaps(&mut self, heaps: &[(usize, usize)]) -> Vec<(T, Place)> {
        if heaps.is_empty() {
            return Vec::new();
        }
        let those: Vec<u64> = self.all.iter().filter(|(_, r)| heaps.contains(&(r.place.kind, r.place.heap))).map(|(&number, _)| number).collect();
        those.into_iter().filter_map(|number| self.remove(number)).collect()
    }

    pub(super) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(super) fn len(&self) -> usize {
        self.all.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Shape = (3, 64, 64, 1, 7, 98);
    const B: Shape = (3, 128, 64, 1, 7, 98);

    fn place(kind: usize, heap: usize, bytes: u64) -> Place {
        Place { kind, heap, at: 0, bytes, since: 0, ready: 0 }
    }
    fn names(some: Vec<(u32, Place)>) -> Vec<u32> {
        some.into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn one_is_taken_once_and_only_for_its_own_shape() {
        let (mut s, now) = (Spares::default(), Instant::now());
        for (name, shape) in [(1, A), (2, B), (3, A)] {
            s.put(shape, name, place(0, 0, 10), now);
        }
        for other in [(3, 64, 64, 1, 7, 99), (3, 64, 64, 1, 6, 98), (3, 64, 64, 6, 7, 98), (3, 64, 32, 1, 7, 98), (2, 64, 64, 1, 7, 98)] {
            assert!(s.take(&other).is_none(), "{other:?}");
        }
        assert_eq!([s.take(&A), s.take(&A), s.take(&A)].map(|t| t.map(|(name, _)| name)), [Some(3), Some(1), None]);
        assert_eq!((s.len(), s.bytes(), s.by_shape.len()), (1, 10, 1));
    }

    #[test]
    fn they_go_when_they_have_rested_or_are_too_many() {
        let (mut s, now) = (Spares::default(), Instant::now());
        let at = |seconds: u64| now + Duration::from_secs(seconds);
        for name in 0..6u32 {
            s.put(if name % 2 == 0 { A } else { B }, name, place(1, 0, 6 << 20), at(name.into()));
        }
        assert!(s.over(at(2), false).is_empty());
        assert_eq!(names(s.over(at(4), false)), [0, 1]);
        // 24 MiB are left: too much for a card that is short.
        assert_eq!(names(s.over(at(4), true)), [2, 3]);
        assert_eq!(names(s.over(at(9), true)), [4, 5]);
        assert_eq!((s.len(), s.bytes(), s.by_shape.len()), (0, 0, 0));
        (0..MANY as u32 + 3).for_each(|name| s.put(A, name, place(0, 0, 1), now));
        assert_eq!(names(s.over(now, false)), [0, 1, 2]);
    }

    #[test]
    fn they_give_way_a_few_at_a_time_and_leave_heaps_that_close() {
        let (mut s, now) = (Spares::default(), Instant::now());
        for name in 0..8u32 {
            s.put(A, name, place(name as usize % 2, name as usize / 4, 3 << 20), now);
        }
        assert_eq!(names(s.give_way(1)), [1, 3], "the first of that kind, until it is enough");
        assert_eq!(names(s.of_heaps(&[(0, 1), (1, 0)])), [4, 6]);
        assert!(s.of_heaps(&[]).is_empty());
        assert_eq!([names(s.give_way(0)), names(s.give_way(1))], [[0, 2], [5, 7]]);
        assert!(s.give_way(1).is_empty());
        assert_eq!(s.bytes(), 0);
    }
}
