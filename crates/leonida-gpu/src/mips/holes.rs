//! What is still to drop of the kept textures for want of room
//! (`super::Store::trim`), and why the free space inside the streamed textures'
//! heaps counts against it.
//!
//! A hole in a heap that still holds a texture gives nothing back to the system,
//! which speaks for not counting it. But it is where the next textures go, and it
//! is in the card's use as well: the use less the holes is what must fit under
//! the target with the reserve. In 24,746 looks of our own runs on an RTX 4070
//! Laptop 8 GB (one every 5 s) the use was past the target in 95 %, where all
//! goes whichever way the holes count, and they ended the drops in 192, more than
//! half of them with the use under the target. In the model below, at the sizes of those
//! runs, not counting them reads 9 % more textures again and the use past the
//! target stays what it was; so it does in heaps thinned past the reserve, with
//! the holes counted up to it. What does give room is fewer holes: the compaction
//! from fewer free heaps (`LEONIDA_TEXHEAP_COMPACT_SLACK`,
//! `LEONIDA_TEX_COMPACT_FREE_PART`).

/// The bytes still to drop, with `used` on the card, `reserve` kept for the next
/// textures, `holes` inside the heaps and `going` dropped already that the system
/// may count still: until `holes + going >= used + reserve - target`.
pub(super) fn to_drop([used, reserve, target]: [u64; 3], holes: u64, going: u64) -> u64 {
    used.saturating_add(reserve).saturating_sub(target).saturating_sub(holes.saturating_add(going))
}

#[cfg(test)]
mod tests {
    use super::to_drop;
    use std::collections::{HashMap, HashSet, VecDeque};

    const MB: u64 = 1 << 20;

    #[test]
    fn what_is_past_the_target_with_the_reserve_and_not_free_is_dropped() {
        let card = |used: u64| [used * MB, 411 * MB, 6_175 * MB];
        assert_eq!(to_drop(card(7_110), 151 * MB, 8 * MB), (7_110 + 411 - 6_175 - 159) * MB);
        assert_eq!(to_drop(card(5_900), 136 * MB, 0), 0, "the holes hold the reserve");
        assert_eq!(to_drop(card(5_900), 135 * MB, 0), MB);
        assert_eq!(to_drop(card(5_000), 0, 0), 0);
        assert_eq!(to_drop([u64::MAX, u64::MAX, 0], u64::MAX, 1), 0, "no sum wraps");
    }

    /// How the model counts the holes.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Rule {
        Whole,
        ToReserve,
        NotAtAll,
    }

    /// Pages of 64 KiB.
    const PAGE: u64 = 64 << 10;

    /// The streamed textures' heaps: each its pages taken or not and how many are,
    /// `None` for one given back.
    struct Heaps {
        pages: usize,
        maps: Vec<Option<(Vec<bool>, usize)>>,
        taken: usize,
    }

    impl Heaps {
        fn taken_of(&self, i: usize) -> usize {
            self.maps[i].as_ref().map_or(0, |m| m.1)
        }

        fn bytes(&self) -> u64 {
            (self.maps.iter().flatten().count() * self.pages) as u64 * PAGE
        }

        fn holes(&self) -> u64 {
            self.bytes() - self.taken as u64 * PAGE
        }

        /// A run of `n` pages in the first heap of `among` that has one, taken:
        /// the heap and the page.
        fn take(&mut self, n: usize, among: impl Iterator<Item = usize>) -> Option<(usize, usize)> {
            for i in among {
                let Some((map, taken)) = self.maps[i].as_mut().filter(|m| m.1 + n <= self.pages) else { continue };
                let mut run = 0;
                for at in 0..map.len() {
                    run = if map[at] { 0 } else { run + 1 };
                    if run == n {
                        let first = at + 1 - n;
                        map[first..=at].fill(true);
                        *taken += n;
                        self.taken += n;
                        return Some((i, first));
                    }
                }
            }
            None
        }

        fn place(&mut self, n: usize) -> (usize, usize) {
            if let Some(at) = self.take(n, 0..self.maps.len()) {
                return at;
            }
            let i = self.maps.iter().position(Option::is_none).unwrap_or(self.maps.len());
            if i == self.maps.len() {
                self.maps.push(None);
            }
            self.maps[i] = Some((vec![false; self.pages], 0));
            self.take(n, std::iter::once(i)).expect("an empty heap has room")
        }

        /// A heap left empty goes back.
        fn give(&mut self, (i, at): (usize, usize), n: usize) {
            let (map, taken) = self.maps[i].as_mut().expect("a heap with a texture");
            map[at..at + n].fill(false);
            *taken -= n;
            self.taken -= n;
            if *taken == 0 {
                self.maps[i] = None;
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Texture {
        name: u64,
        pages: usize,
        at: (usize, usize),
    }

    #[derive(Debug, Default, PartialEq)]
    struct Told {
        /// Textures read a second time, that were on the card a moment before.
        read_again: u32,
        dropped: u32,
        /// Frames with the use past the target and a texture nothing shows kept.
        over_and_kept: u32,
        most_holes: u64,
        /// The mean of the card's use over the frames past the target.
        use_past: u64,
        past: u32,
        /// The mean of the holes over all frames, and what the compaction moved.
        mean_holes: u64,
        moved: u64,
    }

    /// When the compaction runs a pass (`super::super::guard_lets_from`): the least
    /// MB of holes, and one part in how many of the heaps, not asked past the target.
    type Guard = (u64, u64);

    /// A drive in heaps of `heap_mb`: 600 frames in which the title lets textures
    /// go and asks for others, two in five of them ones it let go lately, while the
    /// other pools' use goes from the first of `others` (MB) to the second and
    /// back. The title shows the first of `shows` MB, then the second. The budget
    /// is our 8 GB card's.
    fn drive(rule: Rule, heap_mb: usize, shows: [u64; 2], others: [u64; 2], compacts: Option<Guard>) -> Told {
        let (target, reserve) = (6_175 * MB, 411 * MB);
        let (frames, each) = (600u32, 24);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        // Pages of a texture, 200 KB as a rule.
        const SIZES: [usize; 20] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 6, 6, 22];
        let mut heaps = Heaps { pages: heap_mb * 16, maps: Vec::new(), taken: 0 };
        let (mut shown, mut kept): (Vec<Texture>, VecDeque<Texture>) = (Vec::new(), VecDeque::new());
        let (mut size_of, mut on_show): (HashMap<u64, usize>, HashSet<u64>) = Default::default();
        let (mut names, mut lately) = (0u64, VecDeque::<u64>::new());
        let mut told = Told::default();
        let mut all = 0;
        while all < shows[0] * MB {
            let pages = SIZES[random(20) as usize];
            shown.push(Texture { name: names, pages, at: heaps.place(pages) });
            size_of.insert(names, pages);
            on_show.insert(names);
            (names, all) = (names + 1, all + pages as u64 * PAGE);
        }
        // Dropped, on the card until what may read them has run.
        let mut going: VecDeque<(u32, Texture)> = VecDeque::new();
        let (mut kept_pages, most_kept) = (0, (target / 24 / PAGE) as usize);
        for frame in 0..frames {
            let half = f64::from(frames) / 2.0;
            let up = 1.0 - (f64::from(frame) - half).abs() / half;
            let others = others[0] * MB + ((others[1] - others[0]) as f64 * up) as u64 * MB;
            while let Some((_, gone)) = going.pop_front_if(|&mut (at, _)| frame >= at + 3) {
                heaps.give(gone.at, gone.pages);
            }
            for _ in 0..each {
                // One goes, to the kept ones, which are looked at then.
                let gone = shown.swap_remove(random(shown.len() as u64) as usize);
                on_show.remove(&gone.name);
                all -= gone.pages as u64 * PAGE;
                kept.push_back(gone);
                kept_pages += gone.pages;
                lately.push_back(gone.name);
                if lately.len() > 1_500 {
                    lately.pop_front();
                }
                let out = going.iter().map(|g| g.1.pages as u64 * PAGE).sum();
                let holes = match rule {
                    Rule::Whole => heaps.holes(),
                    Rule::ToReserve => heaps.holes().min(reserve),
                    Rule::NotAtAll => 0,
                };
                let mut short = to_drop([others + heaps.bytes(), reserve, target], holes, out);
                while (short > 0 || kept_pages > most_kept)
                    && let Some(old) = kept.pop_front()
                {
                    kept_pages -= old.pages;
                    told.dropped += 1;
                    going.push_back((frame, old));
                    short = short.saturating_sub(old.pages as u64 * PAGE);
                }
                // One comes, unless the title shows less now.
                if all > shows[1] * MB {
                    continue;
                }
                let again = random(5) < 2;
                let name = if again { lately[random(lately.len() as u64) as usize] } else { names };
                names += u64::from(!again);
                if !on_show.insert(name) {
                    continue;
                }
                let pages = *size_of.entry(name).or_insert_with(|| SIZES[random(20) as usize]);
                all += pages as u64 * PAGE;
                if let Some(i) = kept.iter().position(|t| t.name == name) {
                    kept_pages -= kept[i].pages;
                    shown.extend(kept.remove(i));
                    continue;
                }
                told.read_again += u32::from(again);
                shown.push(Texture { name, pages, at: heaps.place(pages) });
            }
            told.most_holes = told.most_holes.max(heaps.holes());
            told.mean_holes += heaps.holes();
            let past = others + heaps.bytes() > target;
            let lets = |(mb, part): Guard| heaps.holes() >= mb * MB && (past || heaps.holes() * part >= heaps.bytes());
            if compacts.is_some_and(lets) && others + heaps.bytes() + reserve > target {
                let mut by_fill: Vec<usize> = (0..heaps.maps.len()).filter(|&i| heaps.maps[i].is_some()).collect();
                by_fill.sort_by_key(|&i| heaps.taken_of(i));
                let from = by_fill[0];
                if heaps.taken_of(from) * 4 <= heaps.pages * 3 {
                    for t in shown.iter_mut().filter(|t| t.at.0 == from) {
                        if let Some(to) = heaps.take(t.pages, by_fill[1..].iter().rev().copied()) {
                            heaps.give(std::mem::replace(&mut t.at, to), t.pages);
                            told.moved += t.pages as u64 * PAGE;
                        }
                    }
                }
            }
            let used = others + heaps.bytes();
            if used > target {
                told.past += 1;
                told.use_past += used;
                told.over_and_kept += u32::from(!kept.is_empty());
            }
        }
        told.use_past /= u64::from(told.past.max(1));
        told.mean_holes /= u64::from(frames);
        assert_eq!(on_show.len(), shown.len(), "a texture is shown once");
        told
    }

    /// As in our runs at 1440p: 1,128 MB shown in heaps of 32 MB, the rest of the
    /// card at 4,300 to 5,900.
    #[test]
    fn at_our_sizes_leaving_the_holes_out_only_reads_textures_again() {
        let [whole, to_reserve, not] = [Rule::Whole, Rule::ToReserve, Rule::NotAtAll]
            .map(|rule| drive(rule, 32, [1_128, 1_128], [4_300, 5_900], Some((192, 1_000))));
        println!("whole {whole:?}\nto the reserve {to_reserve:?}\nnot at all {not:?}");
        assert!(whole.past > 100 && whole.most_holes < 411 * MB, "{whole:?}");
        assert_eq!(whole, to_reserve);
        assert!(not.read_again > whole.read_again + 200, "{not:?} {whole:?}");
        assert!(whole.use_past.abs_diff(not.use_past) < 8 * MB, "the use past the target is the same: {not:?} {whole:?}");
    }

    /// As in our runs at 4K output before the compaction: heaps of 64 MB thinned
    /// from 1,128 MB to 470, their holes past the reserve.
    #[test]
    fn dropping_for_holes_past_the_reserve_frees_no_heap() {
        let [whole, to_reserve] =
            [Rule::Whole, Rule::ToReserve].map(|rule| drive(rule, 64, [1_128, 470], [4_700, 5_300], None));
        println!("whole {whole:?}\nto the reserve {to_reserve:?}");
        assert!(whole.most_holes > 411 * MB, "{whole:?}");
        assert!(to_reserve.read_again > 2 * whole.read_again, "{to_reserve:?} {whole:?}");
        assert_eq!((whole.past, whole.use_past), (to_reserve.past, to_reserve.use_past));
    }

    #[test]
    fn compacting_from_fewer_holes_gives_heaps_back_and_reads_nothing_more() {
        let [three, two, one] =
            [192, 128, 64].map(|mb| drive(Rule::Whole, 32, [1_128, 1_128], [4_300, 5_900], Some((mb, 1_000))));
        println!("192 {three:?}\n128 {two:?}\n64 {one:?}");
        assert!(two.use_past + 24 * MB < three.use_past && one.use_past + 40 * MB < three.use_past);
        assert_eq!([two.read_again, one.read_again], [three.read_again; 2]);
    }

    /// A small card's guard, two heaps of 64 MB and an eighth, against three and a
    /// quarter, over 20 s of a drive: the card under its target but not by the
    /// reserve, where the quarter lets no pass run, and on both sides of it.
    #[test]
    fn an_eighth_holds_less_than_a_quarter_for_some_mb_moved_a_second() {
        for shows in [[1_128, 1_128], [1_128, 770], [770, 770]] {
            for others in [[4_700, 4_900], [4_300, 5_900]] {
                let [quarter, eighth] =
                    [(192, 4), (128, 8)].map(|guard| drive(Rule::Whole, 32, shows, others, Some(guard)));
                let [less, moved] = [(quarter.mean_holes - eighth.mean_holes) / MB, (eighth.moved - quarter.moved) / MB];
                println!("shown {shows:?}, others {others:?}: holes {} MB less, {moved} MB more moved", less);
                assert!((25..=80).contains(&less) && moved < 300, "{quarter:?} {eighth:?}");
                assert_eq!(quarter.read_again, eighth.read_again);
            }
        }
    }
}
