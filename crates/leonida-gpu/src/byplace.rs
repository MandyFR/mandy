//! What is kept by where it lies: title memory by address, in order, and mip
//! handles beside it, each found at once.
//!
//! A mip handle stands where a texture's address was (`crate::mips`: bit 62,
//! which no address has), and most of the textures the title streams are at
//! one. The maps of the texture registry and of the staged views' entries
//! held both in one ordered map, and every texture swapped or let go walked it
//! some ten times, on the title's render thread at the end of its frame. No
//! range of memory reaches a handle, and nothing asks for a range of them.

use std::collections::BTreeMap;
use std::ops::RangeBounds;

use crate::host::FastMap;
use crate::mips::is_handle;

pub(crate) struct ByPlace<T> {
    memory: BTreeMap<u64, T>,
    handles: FastMap<u64, T>,
}

impl<T> Default for ByPlace<T> {
    fn default() -> Self {
        ByPlace { memory: BTreeMap::new(), handles: FastMap::default() }
    }
}

impl<T> ByPlace<T> {
    pub(crate) fn get(&self, place: &u64) -> Option<&T> {
        if is_handle(*place) { self.handles.get(place) } else { self.memory.get(place) }
    }

    pub(crate) fn get_mut(&mut self, place: &u64) -> Option<&mut T> {
        if is_handle(*place) { self.handles.get_mut(place) } else { self.memory.get_mut(place) }
    }

    pub(crate) fn contains_key(&self, place: &u64) -> bool {
        self.get(place).is_some()
    }

    pub(crate) fn insert(&mut self, place: u64, it: T) -> Option<T> {
        if is_handle(place) { self.handles.insert(place, it) } else { self.memory.insert(place, it) }
    }

    pub(crate) fn remove(&mut self, place: &u64) -> Option<T> {
        if is_handle(*place) { self.handles.remove(place) } else { self.memory.remove(place) }
    }

    /// What is at `place`, `T::default` put there if nothing was.
    pub(crate) fn at(&mut self, place: u64) -> &mut T
    where
        T: Default,
    {
        if is_handle(place) { self.handles.entry(place).or_default() } else { self.memory.entry(place).or_default() }
    }

    /// Those in a range of title memory, in order (no mip handle's).
    pub(crate) fn range(&self, places: impl RangeBounds<u64>) -> std::collections::btree_map::Range<'_, u64, T> {
        self.memory.range(places)
    }

    /// The places of `[start, end)` something is at: of title memory in order,
    /// or the one mip handle `start` is.
    pub(crate) fn places(&self, start: u64, end: u64) -> Places {
        if is_handle(start) {
            debug_assert_eq!(end, start + 1, "a range of mip handles");
            return Places { one: self.handles.contains_key(&start).then_some(start), all: Vec::new().into_iter() };
        }
        Places { one: None, all: self.memory.range(start..end).map(|(place, _)| *place).collect::<Vec<_>>().into_iter() }
    }

    /// How many mip handles something is at.
    pub(crate) fn handles(&self) -> usize {
        self.handles.len()
    }

    #[cfg(any(test, feature = "diagnostics"))]
    pub(crate) fn len(&self) -> usize {
        self.memory.len() + self.handles.len()
    }
}

/// [`ByPlace::places`]: nothing allocated for a handle's one.
pub(crate) struct Places {
    one: Option<u64>,
    all: std::vec::IntoIter<u64>,
}

impl Iterator for Places {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        self.one.take().or_else(|| self.all.next())
    }
}

/// A few things at one place, the first two held in it: most mip handles have
/// a view or two (as their texture is made, as its levels are swapped in), and
/// a list of its own was memory asked for at every texture.
pub(crate) struct Few<T> {
    held: [Option<T>; 2],
    more: Vec<T>,
}

impl<T> Default for Few<T> {
    fn default() -> Self {
        Few { held: [None, None], more: Vec::new() }
    }
}

impl<T> Few<T> {
    pub(crate) fn push(&mut self, it: T) {
        match self.held.iter_mut().find(|h| h.is_none()) {
            Some(free) => *free = Some(it),
            None => self.more.push(it),
        }
    }

    /// In the order they came.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.held.iter().flatten().chain(&self.more)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_come_back_in_their_order() {
        for n in 0..6 {
            let mut few = Few::default();
            (0..n).for_each(|i| few.push(i));
            assert_eq!(few.iter().copied().collect::<Vec<i32>>(), (0..n).collect::<Vec<_>>());
        }
    }

    /// Every answer is the one ordered map's, of memory and of handles.
    #[test]
    fn it_answers_as_one_ordered_map() {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) % n
        };
        let (mut two, mut one) = (ByPlace::<u64>::default(), BTreeMap::<u64, u64>::new());
        for n in 0..40_000 {
            let place = match next(2) {
                0 => 0x7F00_0000_0000 + next(300) * 0x1000,
                _ => crate::mips::HANDLE | (1 + next(3)) << 24 | next(300),
            };
            match next(6) {
                0 | 1 => assert_eq!(two.insert(place, n), one.insert(place, n)),
                2 => assert_eq!(two.remove(&place), one.remove(&place)),
                3 => {
                    *two.at(place) += 1;
                    *one.entry(place).or_default() += 1;
                }
                4 => {
                    assert_eq!(two.get(&place), one.get(&place));
                    assert_eq!(two.get_mut(&place).copied(), one.get(&place).copied());
                    assert_eq!(two.contains_key(&place), one.contains_key(&place));
                }
                _ => {
                    let end = if is_handle(place) { place + 1 } else { place + next(20) * 0x800 };
                    let there: Vec<u64> = one.range(place..end).map(|(p, _)| *p).collect();
                    assert_eq!(two.places(place, end).collect::<Vec<_>>(), there);
                    if !is_handle(place) {
                        assert_eq!(two.range(place..end).map(|(p, _)| *p).collect::<Vec<_>>(), there);
                        assert_eq!(two.range(..place).next_back(), one.range(..place).next_back());
                    }
                }
            }
            assert_eq!(two.len(), one.len());
        }
    }
}
