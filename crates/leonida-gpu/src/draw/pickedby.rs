//! The slots of the view heap's buffer pass that one view, or one range of
//! title memory, names (`crate::draw`, `Picks`): one nearly always.
//!
//! The pass takes some 1,300 slots a frame out of its indexes and puts them
//! back under another view while the title streams (driving, RTX 4070 Laptop).
//! A sorted set of all 80,000 (view, slot) pairs, and a set of its own for
//! each range, cost a walk down a tree of cold memory and an allocation at
//! every one of them.

use std::collections::BTreeSet;

/// From this many slots on they are a set.
const MANY: usize = 32;

/// Slots, each once.
#[derive(Debug)]
pub(super) enum Slots {
    One(u32),
    Few(Vec<u32>),
    Many(BTreeSet<u32>),
}

impl Slots {
    /// Adds `slot`, if it is not there.
    pub(super) fn add(&mut self, slot: u32) {
        match self {
            Slots::One(one) if *one == slot => {}
            Slots::One(one) => *self = Slots::Few(vec![*one, slot]),
            Slots::Few(few) if few.contains(&slot) => {}
            Slots::Few(few) if few.len() < MANY => few.push(slot),
            Slots::Few(few) => *self = Slots::Many(few.iter().copied().chain([slot]).collect()),
            Slots::Many(many) => {
                many.insert(slot);
            }
        }
    }

    /// Takes `slot` out, if it is there. Whether any is left.
    pub(super) fn remove(&mut self, slot: u32) -> bool {
        match self {
            Slots::One(one) => *one != slot,
            Slots::Few(few) => {
                if let Some(at) = few.iter().position(|&s| s == slot) {
                    few.swap_remove(at);
                }
                !few.is_empty()
            }
            Slots::Many(many) => {
                many.remove(&slot);
                !many.is_empty()
            }
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let (list, set) = match self {
            Slots::One(one) => (std::slice::from_ref(one), None),
            Slots::Few(few) => (&few[..], None),
            Slots::Many(many) => (&[][..], Some(many)),
        };
        list.iter().chain(set.into_iter().flatten()).copied()
    }
}

/// Slots by what names them.
pub(super) type By<K> = crate::host::FastMap<K, Slots>;

/// `slot` is named by `key`. Whether it is the first.
pub(super) fn add<K: std::hash::Hash + Eq>(by: &mut By<K>, key: K, slot: u32) -> bool {
    match by.entry(key) {
        std::collections::hash_map::Entry::Occupied(mut at) => {
            at.get_mut().add(slot);
            false
        }
        std::collections::hash_map::Entry::Vacant(at) => {
            at.insert(Slots::One(slot));
            true
        }
    }
}

/// `slot` is named by `key` no more. Whether that names none now, having named
/// one.
pub(super) fn remove<K: std::hash::Hash + Eq>(by: &mut By<K>, key: K, slot: u32) -> bool {
    let std::collections::hash_map::Entry::Occupied(mut at) = by.entry(key) else { return false };
    let left = at.get_mut().remove(slot);
    if !left {
        at.remove();
    }
    !left
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Against a set per key, over adds and removals of few and many slots.
    #[test]
    fn the_same_slots_as_sets() {
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut below = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 8) % n
        };
        let mut by: By<u32> = By::default();
        let mut sets: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        let mut most = 0;
        for round in 0..40_000 {
            // Key 0 has many, the others few; more go than come at the end.
            let key = if below(3) == 0 { 0 } else { below(200) as u32 };
            let slot = below(if key == 0 { 120 } else { 6 }) as u32;
            if below(100) < if round < 30_000 { 60 } else { 20 } {
                let set = sets.entry(key).or_default();
                assert_eq!(add(&mut by, key, slot), set.is_empty());
                set.insert(slot);
                most = most.max(set.len());
            } else {
                let had = sets.get_mut(&key).is_some_and(|set| {
                    set.remove(&slot);
                    set.is_empty()
                });
                if had {
                    sets.remove(&key);
                }
                assert_eq!(remove(&mut by, key, slot), had);
            }
        }
        assert!(most > MANY + 8, "{most}");
        assert_eq!(by.len(), sets.len());
        for (key, set) in &sets {
            let slots: Vec<u32> = by[key].iter().collect();
            assert_eq!(slots.len(), set.len(), "each once");
            assert_eq!(&slots.into_iter().collect::<BTreeSet<u32>>(), set);
        }
        assert!(!remove(&mut by, 9_999, 1), "one never named");
    }

    /// The pass's two indexes as they were and as they are, with 80,000 slots:
    /// 1,300 a pass go to another view of another range.
    /// `cargo test --release -p leonida-gpu --lib bench_against_sets -- --ignored --nocapture`
    #[test]
    #[ignore = "micro-bench"]
    fn bench_against_sets() {
        const SLOTS: u32 = 80_000;
        const WRITTEN: usize = 1_300;
        const PASSES: usize = 400;
        type Range = (u64, u64);
        type Sets = crate::host::FastMap<Range, BTreeSet<u32>>;
        fn against(name: &str, mut change: impl FnMut(u32, Option<(u32, Range)>, (u32, Range))) {
            let mut state = 0x9e37_79b9_7f4a_7c15u64;
            let mut next = move || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state >> 8
            };
            let mut entry = 0;
            let mut named = |n: u64| {
                entry += 1;
                let from = (n % 6_400) << 20 | (n >> 32) % 512 * 256;
                (entry, (from, from + 1024))
            };
            let mut at: Vec<(u32, Range)> = (0..SLOTS).map(|_| named(next())).collect();
            (0..SLOTS).for_each(|slot| change(slot, None, at[slot as usize]));
            let mut times: Vec<f64> = (0..PASSES)
                .map(|_| {
                    let written: Vec<(u32, (u32, Range))> =
                        (0..WRITTEN).map(|_| ((next() % u64::from(SLOTS)) as u32, named(next()))).collect();
                    let began = std::time::Instant::now();
                    for (slot, now) in written {
                        change(slot, Some(std::mem::replace(&mut at[slot as usize], now)), now);
                    }
                    began.elapsed().as_nanos() as f64 / WRITTEN as f64
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!("{name}: {:.0} ns a slot", times[PASSES / 2]);
        }
        let (mut entries, mut watches) = (BTreeSet::<(u32, u32)>::new(), Sets::default());
        against("a set of all pairs, a set for each range", |slot, was, now| {
            if let Some((entry, watch)) = was {
                entries.remove(&(entry, slot));
                if let Some(at) = watches.get_mut(&watch) {
                    at.remove(&slot);
                    if at.is_empty() {
                        watches.remove(&watch);
                    }
                }
            }
            entries.insert((now.0, slot));
            watches.entry(now.1).or_default().insert(slot);
        });
        let (mut entries, mut watches) = (By::<u32>::default(), By::<Range>::default());
        against("slots by what names them", |slot, was, now| {
            if let Some((entry, watch)) = was {
                remove(&mut entries, entry, slot);
                remove(&mut watches, watch, slot);
            }
            add(&mut entries, now.0, slot);
            add(&mut watches, now.1, slot);
        });
        // What a slot written again with a buffer view cost besides.
        let all: BTreeSet<u32> = (0..SLOTS).collect();
        let all = std::sync::Mutex::new(all);
        let began = std::time::Instant::now();
        for n in 0..100_000u32 {
            std::hint::black_box(all.lock().unwrap().insert(n.wrapping_mul(2_654_435_761) % SLOTS));
        }
        println!("a slot put again into the set of 80,000: {:.0} ns", began.elapsed().as_nanos() as f64 / 1e5);
    }
}
